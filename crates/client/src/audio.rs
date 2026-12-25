use crate::music::{AdaptiveMusicSynth, MusicMood};
use bevy::prelude::*;
use sim_core::Faction;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering},
    Arc,
};
use std::time::Instant;

const SAMPLE_RATE: u32 = 44_100;
const CHUNK_FRAMES: usize = 512; // ~11.6 ms chunks for crisp low-latency SFX
const MAX_VOICES: usize = 32;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum SfxKind {
    Plasma = 0,
    Shell = 1,
    Artillery = 2,
    AcuBlast = 3,
    ExplosionSmall = 4,
    ExplosionBig = 5,
    AcuNuke = 6,
    UiClick = 7,
    BuildComplete = 8,
    StrategicNukeBlast = 9,
    NukeLaunchSiren = 10,
    MavorBoom = 11,
    BeamMicrowave = 12,
    BeamPhason = 13,
    LightningCrackle = 14,
    FlakPop = 15,
    MissileWhoosh = 16,
    AlertAttack = 17,
    AlertExperimental = 18,
    SmdIntercept = 19,
    StormThunder = 20,
    CybranPulse = 21,
    CybranHeavyLaser = 22,
    CybranArtillery = 23,
    AeonPulse = 24,
    AeonOblivion = 25,
    AeonArtillery = 26,
    SeraphimBolter = 27,
    SeraphimHeavy = 28,
    SeraphimArtillery = 29,
    BuildCompleteCybran = 30,
    BuildCompleteAeon = 31,
    BuildCompleteSeraphim = 32,
    OrderConfirmUef = 33,
    OrderConfirmCybran = 34,
    OrderConfirmAeon = 35,
    OrderConfirmSeraphim = 36,
    WaveHorn = 37,
    UiToggle = 38,
}

const SFX_COUNT: usize = 39;

struct PlayRequest {
    kind: SfxKind,
    gain: f32,
    /// Stereo pan in `[-1.0 (left), +1.0 (right)]`.
    pan: f32,
}

/// Real-time procedural stereo SFX + Adaptive Soundtrack engine streaming mixed PCM to PipeWire (`pw-play`) / PulseAudio (`paplay`).
///
/// Requires zero external audio files or C dev headers; gracefully silent if no audio daemon is active.
#[derive(Resource)]
pub struct AudioEngine {
    tx: Option<Sender<PlayRequest>>,
    muted: Arc<AtomicBool>,
    master_volume: Arc<AtomicU32>,
    music_muted: Arc<AtomicBool>,
    music_volume: Arc<AtomicU32>,
    music_intensity: Arc<AtomicU32>,
    music_faction: Arc<AtomicU8>,
    music_mood: Arc<AtomicU8>,
    music_paused: Arc<AtomicBool>,
    ambient_rumble: Arc<AtomicU32>,
    ambient_base_hum: Arc<AtomicU32>,
    last_trigger: [Option<Instant>; SFX_COUNT],
}

impl AudioEngine {
    pub fn start() -> Self {
        let muted = Arc::new(AtomicBool::new(false));
        let master_volume = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let music_muted = Arc::new(AtomicBool::new(false));
        let music_volume = Arc::new(AtomicU32::new(0.50f32.to_bits()));
        let music_intensity = Arc::new(AtomicU32::new(0.16f32.to_bits()));
        let music_faction = Arc::new(AtomicU8::new(Faction::Uef as u8));
        let music_mood = Arc::new(AtomicU8::new(MusicMood::Lobby as u8));
        let music_paused = Arc::new(AtomicBool::new(false));
        let ambient_rumble = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let ambient_base_hum = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let (tx, rx) = mpsc::channel::<PlayRequest>();

        // Try spawning a single persistent PipeWire (`pw-play`) or PulseAudio (`paplay`) raw PCM sink.
        let child = Command::new("pw-play")
            .args([
                "--raw",
                "--rate",
                "44100",
                "--channels",
                "2",
                "--format",
                "s16",
                "--latency",
                "30ms",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .or_else(|_| {
                Command::new("paplay")
                    .args([
                        "--raw",
                        "--rate=44100",
                        "--channels=2",
                        "--format=s16le",
                        "--latency-msec=30",
                    ])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
            });

        let active_tx = match child {
            Ok(mut proc) => {
                if let Some(mut stdin) = proc.stdin.take() {
                    let muted_clone = Arc::clone(&muted);
                    let vol_clone = Arc::clone(&master_volume);
                    let m_muted_clone = Arc::clone(&music_muted);
                    let m_vol_clone = Arc::clone(&music_volume);
                    let m_int_clone = Arc::clone(&music_intensity);
                    let m_fac_clone = Arc::clone(&music_faction);
                    let m_mood_clone = Arc::clone(&music_mood);
                    let m_pause_clone = Arc::clone(&music_paused);
                    let amb_rumble_clone = Arc::clone(&ambient_rumble);
                    let amb_hum_clone = Arc::clone(&ambient_base_hum);
                    std::thread::Builder::new()
                        .name("radimcom-audio-mixer".into())
                        .spawn(move || {
                            let bank = build_sfx_bank();
                            let mut music = AdaptiveMusicSynth::new(SAMPLE_RATE);
                            let mut sfx_duck = 1.0f32;
                            let mut amb_rng = NoiseRng(0xA1B2_C3D4);
                            let mut amb_lp = 0.0f32;
                            let mut amb_lp2 = 0.0f32;
                            let mut amb_phase = 0.0f32;
                            let mut amb_rumble_smooth = 0.0f32;
                            let mut amb_hum_smooth = 0.0f32;
                            let mut voices: Vec<(usize, usize, f32, f32)> =
                                Vec::with_capacity(MAX_VOICES);
                            let mut pcm_bytes = vec![0u8; CHUNK_FRAMES * 4];

                            loop {
                                while let Ok(req) = rx.try_recv() {
                                    if voices.len() < MAX_VOICES {
                                        voices.push((req.kind as usize, 0, req.gain, req.pan));
                                    }
                                }

                                let is_muted = muted_clone.load(Ordering::Relaxed);
                                let master_vol =
                                    f32::from_bits(vol_clone.load(Ordering::Relaxed)).clamp(0.0, 1.5);
                                let m_muted = m_muted_clone.load(Ordering::Relaxed);
                                let m_vol =
                                    f32::from_bits(m_vol_clone.load(Ordering::Relaxed)).clamp(0.0, 1.0);
                                let m_int =
                                    f32::from_bits(m_int_clone.load(Ordering::Relaxed)).clamp(0.0, 1.0);
                                let m_fac = match m_fac_clone.load(Ordering::Relaxed) {
                                    1 => Faction::Cybran,
                                    2 => Faction::Aeon,
                                    3 => Faction::Seraphim,
                                    _ => Faction::Uef,
                                };
                                let m_mood = MusicMood::from_u8(m_mood_clone.load(Ordering::Relaxed));
                                let pause_mul = if m_pause_clone.load(Ordering::Relaxed) {
                                    0.55
                                } else {
                                    1.0
                                };
                                let rumble_tgt =
                                    f32::from_bits(amb_rumble_clone.load(Ordering::Relaxed)).clamp(0.0, 1.0);
                                let hum_tgt =
                                    f32::from_bits(amb_hum_clone.load(Ordering::Relaxed)).clamp(0.0, 1.0);

                                for f in 0..CHUNK_FRAMES {
                                    let mut sfx_l = 0.0f32;
                                    let mut sfx_r = 0.0f32;

                                    if !is_muted && master_vol > 0.001 {
                                        for v in &mut voices {
                                            let clip = &bank[v.0];
                                            if v.1 < clip.len() {
                                                let s = clip[v.1] * v.2;
                                                let l_gain = ((1.0 - v.3) * 0.5).sqrt();
                                                let r_gain = ((1.0 + v.3) * 0.5).sqrt();
                                                sfx_l += s * l_gain;
                                                sfx_r += s * r_gain;
                                                v.1 += 1;
                                            }
                                        }
                                    } else {
                                        for v in &mut voices {
                                            v.1 += 1;
                                        }
                                    }

                                    // Smoothly duck soundtrack by up to 26% during loud explosions/nukes so SFX punch clearly!
                                    let sfx_mag = sfx_l.abs().max(sfx_r.abs());
                                    let tgt_duck = (1.0 - sfx_mag * 0.38).clamp(0.74, 1.0);
                                    let duck_rate = if tgt_duck < sfx_duck { 0.004 } else { 0.00018 };
                                    sfx_duck += (tgt_duck - sfx_duck) * duck_rate;

                                    let music_gain = if is_muted || m_muted || master_vol <= 0.001 {
                                        0.0
                                    } else {
                                        m_vol * pause_mul * sfx_duck * 0.54
                                    };
                                    let (mus_l, mus_r) = music.next_frame(m_fac, m_mood, m_int, music_gain);

                                    // Gentle spatial battlefield ambience bed: distant artillery rumble + industrial/shield hum!
                                    amb_rumble_smooth += (rumble_tgt - amb_rumble_smooth) * 0.00012;
                                    amb_hum_smooth += (hum_tgt - amb_hum_smooth) * 0.00015;
                                    let (amb_l, amb_r) = if is_muted || master_vol <= 0.001 {
                                        (0.0, 0.0)
                                    } else {
                                        let n = amb_rng.next_f32();
                                        amb_lp = amb_lp * 0.992 + n * 0.008;
                                        amb_lp2 = amb_lp2 * 0.985 + amb_lp * 0.015;
                                        amb_phase += std::f32::consts::TAU / SAMPLE_RATE as f32;
                                        if amb_phase > std::f32::consts::TAU * 64.0 {
                                            amb_phase -= std::f32::consts::TAU * 64.0;
                                        }
                                        let rumble_swell = 0.72 + 0.28 * (amb_phase * 0.28).sin();
                                        let rumble = amb_lp2 * amb_rumble_smooth * rumble_swell * 0.42;
                                        let hum_wave = (amb_phase * 55.0).sin() * 0.55
                                            + (amb_phase * 110.2).sin() * 0.25
                                            + (amb_phase * 82.4).sin() * 0.14;
                                        let hum = hum_wave * amb_hum_smooth * 0.032 * pause_mul;
                                        (rumble + hum * 0.96, rumble * 0.94 + hum * 1.04)
                                    };

                                    let left = sfx_l + mus_l + amb_l;
                                    let right = sfx_r + mus_r + amb_r;

                                    // Smooth soft-clipping (`tanh`) keeps loud 200v200 battles + soundtrack clean!
                                    let l_i16 =
                                        ((left * master_vol * 0.72).tanh() * 30_000.0) as i16;
                                    let r_i16 =
                                        ((right * master_vol * 0.72).tanh() * 30_000.0) as i16;
                                    let off = f * 4;
                                    pcm_bytes[off..off + 2].copy_from_slice(&l_i16.to_le_bytes());
                                    pcm_bytes[off + 2..off + 4]
                                        .copy_from_slice(&r_i16.to_le_bytes());
                                }

                                voices.retain(|v| v.1 < bank[v.0].len());

                                if stdin.write_all(&pcm_bytes).is_err() {
                                    break;
                                }
                            }
                            let _ = proc.kill();
                            let _ = proc.wait();
                        })
                        .ok();
                    Some(tx)
                } else {
                    let _ = proc.kill();
                    None
                }
            }
            Err(_) => None,
        };

        Self {
            tx: active_tx,
            muted,
            master_volume,
            music_muted,
            music_volume,
            music_intensity,
            music_faction,
            music_mood,
            music_paused,
            ambient_rumble,
            ambient_base_hum,
            last_trigger: [None; SFX_COUNT],
        }
    }

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.master_volume.load(Ordering::Relaxed))
    }

    pub fn set_volume(&self, vol: f32) {
        let clamped = vol.clamp(0.0, 1.0);
        self.master_volume.store(clamped.to_bits(), Ordering::Relaxed);
        self.muted.store(clamped <= 0.001, Ordering::Relaxed);
    }

    pub fn is_music_muted(&self) -> bool {
        self.music_muted.load(Ordering::Relaxed)
    }

    pub fn music_volume(&self) -> f32 {
        f32::from_bits(self.music_volume.load(Ordering::Relaxed))
    }

    pub fn set_music_volume(&self, vol: f32) {
        let clamped = vol.clamp(0.0, 1.0);
        self.music_volume.store(clamped.to_bits(), Ordering::Relaxed);
        self.music_muted.store(clamped <= 0.001, Ordering::Relaxed);
    }

    pub fn toggle_music_mute(&self) {
        let prev = self.music_muted.load(Ordering::Relaxed);
        self.music_muted.store(!prev, Ordering::Relaxed);
        if prev && self.music_volume() <= 0.001 {
            self.music_volume.store(0.50f32.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn music_intensity(&self) -> f32 {
        f32::from_bits(self.music_intensity.load(Ordering::Relaxed))
    }

    pub fn music_mood(&self) -> MusicMood {
        MusicMood::from_u8(self.music_mood.load(Ordering::Relaxed))
    }

    pub fn set_music_state(&self, faction: Faction, mood: MusicMood, intensity: f32, paused: bool) {
        self.music_faction.store(faction as u8, Ordering::Relaxed);
        self.music_mood.store(mood as u8, Ordering::Relaxed);
        self.music_intensity
            .store(intensity.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.music_paused.store(paused, Ordering::Relaxed);
    }

    /// Update continuous spatial battlefield ambience levels (`0.0..=1.0`).
    pub fn set_ambience(&self, combat_rumble: f32, base_hum: f32) {
        self.ambient_rumble
            .store(combat_rumble.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.ambient_base_hum
            .store(base_hum.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn is_available(&self) -> bool {
        self.tx.is_some()
    }

    pub fn toggle_mute(&self) {
        let prev = self.muted.load(Ordering::Relaxed);
        self.muted.store(!prev, Ordering::Relaxed);
        if prev && self.volume() <= 0.001 {
            self.master_volume.store(0.75f32.to_bits(), Ordering::Relaxed);
        }
    }

    /// Play a non-spatial UI sound effect.
    pub fn play_ui(&mut self, kind: SfxKind, gain: f32) {
        self.play_throttled(kind, gain, 0.0, 45);
    }

    /// Play a crisp faction-flavored tactical order confirmation tone.
    pub fn play_order_confirm(&mut self, faction: Faction) {
        let sfx = match faction {
            Faction::Uef => SfxKind::OrderConfirmUef,
            Faction::Cybran => SfxKind::OrderConfirmCybran,
            Faction::Aeon => SfxKind::OrderConfirmAeon,
            Faction::Seraphim => SfxKind::OrderConfirmSeraphim,
        };
        self.play_throttled(sfx, 0.34, 0.0, 50);
    }

    /// Play a 3D world sound effect attenuated by distance from camera & panned in stereo.
    pub fn play_spatial(
        &mut self,
        kind: SfxKind,
        world_pos: Vec3,
        cam_focus: Vec2,
        cam_distance: f32,
        base_gain: f32,
    ) {
        let dx = world_pos.x - cam_focus.x;
        let dz = world_pos.z - cam_focus.y;
        let dist = (dx * dx + dz * dz + (cam_distance * 0.55).powi(2)).sqrt();
        let max_hear = match kind {
            SfxKind::AcuNuke | SfxKind::StrategicNukeBlast => 9_500.0,
            SfxKind::MavorBoom => 7_500.0,
            SfxKind::SmdIntercept | SfxKind::BeamPhason | SfxKind::BeamMicrowave | SfxKind::LightningCrackle => 3_600.0,
            _ => 2_400.0,
        };
        if dist > max_hear {
            return;
        }
        let atten = (1.0 - dist / max_hear).powi(2);
        let gain = base_gain * atten;
        if gain < 0.025 {
            return;
        }
        let pan = (dx / (cam_distance * 0.75).max(160.0)).clamp(-0.85, 0.85);
        let min_gap_ms = match kind {
            SfxKind::Plasma
            | SfxKind::CybranPulse
            | SfxKind::AeonPulse
            | SfxKind::SeraphimBolter => 45,
            SfxKind::Shell
            | SfxKind::CybranHeavyLaser
            | SfxKind::AeonOblivion
            | SfxKind::SeraphimHeavy => 55,
            SfxKind::FlakPop => 60,
            SfxKind::Artillery
            | SfxKind::CybranArtillery
            | SfxKind::AeonArtillery
            | SfxKind::SeraphimArtillery
            | SfxKind::MissileWhoosh => 90,
            SfxKind::MavorBoom => 350,
            SfxKind::BeamMicrowave | SfxKind::BeamPhason | SfxKind::LightningCrackle => 190,
            SfxKind::ExplosionSmall => 45,
            SfxKind::ExplosionBig => 70,
            SfxKind::AcuNuke | SfxKind::SmdIntercept => 250,
            _ => 50,
        };
        self.play_throttled(kind, gain, pan, min_gap_ms);
    }

    fn play_throttled(&mut self, kind: SfxKind, gain: f32, pan: f32, min_gap_ms: u128) {
        let Some(tx) = &self.tx else {
            return;
        };
        let now = Instant::now();
        let idx = kind as usize;
        if let Some(prev) = self.last_trigger[idx] {
            if now.duration_since(prev).as_millis() < min_gap_ms {
                return;
            }
        }
        self.last_trigger[idx] = Some(now);
        let _ = tx.send(PlayRequest { kind, gain, pan });
    }
}

/// Deterministic tiny noise generator for procedural explosion synthesis.
struct NoiseRng(u32);
impl NoiseRng {
    fn next_f32(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let v = ((self.0 >> 8) as f32) / (16_777_216.0);
        v * 2.0 - 1.0
    }
}

fn build_sfx_bank() -> Vec<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let mut rng = NoiseRng(0x51C0_BEEF);

    // 0: Plasma (Mech Marine crisp downward sci-fi pulse)
    let plasma = (0..(sr * 0.085) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let env = (-t * 42.0).exp();
            let freq = 920.0 * (-t * 20.0).exp() + 240.0;
            ((std::f32::consts::TAU * freq * t).sin() + 0.3 * rng.next_f32()) * env * 0.42
        })
        .collect();

    // 1: Shell (Striker / PD punchy gauss cannon crack + low body)
    let mut lp = 0.0f32;
    let shell = (0..(sr * 0.16) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.78 + n * 0.22;
            let thump = (std::f32::consts::TAU * (155.0 * (-t * 14.0).exp() + 48.0) * t).sin();
            let env = (-t * 20.0).exp();
            (thump * 0.65 + lp * 0.75) * env * 0.62
        })
        .collect();

    // 2: Artillery (Lobo deep resonant hollow mortar THOOMP)
    lp = 0.0;
    let artillery = (0..(sr * 0.34) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.88 + n * 0.12;
            let boom = (std::f32::consts::TAU * (115.0 * (-t * 9.0).exp() + 36.0) * t).sin();
            let env = (1.0 - (-t * 140.0).exp()) * (-t * 8.5).exp();
            (boom * 0.8 + lp * 0.55) * env * 0.78
        })
        .collect();

    // 3: ACU Heavy Plasma Cannon
    lp = 0.0;
    let acu_blast = (0..(sr * 0.26) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.82 + n * 0.18;
            let tone = (std::f32::consts::TAU * (280.0 * (-t * 12.0).exp() + 58.0) * t).sin();
            let env = (-t * 11.0).exp();
            (tone * 0.7 + lp * 0.5) * env * 0.72
        })
        .collect();

    // 4: Explosion Small (impact crunch)
    lp = 0.0;
    let exp_small = (0..(sr * 0.22) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.84 + n * 0.16;
            let env = (-t * 15.0).exp();
            lp * env * 0.85
        })
        .collect();

    // 5: Explosion Big (artillery / unit death boom)
    lp = 0.0;
    let exp_big = (0..(sr * 0.48) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.91 + n * 0.09;
            let sub = (std::f32::consts::TAU * (72.0 * (-t * 5.0).exp() + 28.0) * t).sin();
            let env = (-t * 6.5).exp();
            (lp * 1.15 + sub * 0.65) * env * 0.82
        })
        .collect();

    // 6: Massive ACU Nuclear Detonation (2.0s rolling sub-bass shockwave!)
    lp = 0.0;
    let acu_nuke = (0..(sr * 2.1) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.95 + n * 0.05;
            let sub = (std::f32::consts::TAU * (56.0 * (-t * 1.8).exp() + 24.0) * t).sin();
            let crack = n * (-t * 18.0).exp() * 0.5;
            let env = (1.0 - (-t * 60.0).exp()) * (-t * 1.65).exp();
            (lp * 1.4 + sub * 0.85 + crack) * env * 0.95
        })
        .collect();

    // 7: Crisp Tactical UI Click / Order Confirm
    let ui_click = (0..(sr * 0.045) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let env = (-t * 75.0).exp();
            (std::f32::consts::TAU * 840.0 * t).sin() * env * 0.28
        })
        .collect();

    // 8: UEF Construction Complete Chime (clean rising dual-tone)
    let build_complete = (0..(sr * 0.24) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let f = if t < 0.095 { 520.0 } else { 780.0 };
            let local_t = if t < 0.095 { t } else { t - 0.095 };
            let env = (-local_t * 16.0).exp();
            (std::f32::consts::TAU * f * t).sin() * env * 0.30
        })
        .collect();

    // 9: Apocalyptic Strategic Nuclear Detonation (4.2s supersonic double-crack + seismic sub-bass thunder!)
    lp = 0.0;
    let mut lp2 = 0.0f32;
    let strategic_nuke_blast = (0..(sr * 4.2) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.965 + n * 0.035;
            lp2 = lp2 * 0.988 + lp * 0.012;
            // Blinding supersonic pressure crack + secondary reflection crack at 0.22s
            let crack1 = n * (-t * 14.0).exp() * 0.85;
            let crack2 = if t > 0.20 {
                n * (-(t - 0.20) * 9.0).exp() * 0.55
            } else {
                0.0
            };
            // Deep seismic sub-bass drop 48 Hz -> 18 Hz
            let sub = (std::f32::consts::TAU * (32.0 * (-t * 1.1).exp() + 18.0) * t).sin();
            let env = (1.0 - (-t * 80.0).exp()) * (-t * 0.72).exp();
            (lp2 * 2.2 + lp * 1.1 + sub * 1.05 + crack1 + crack2) * env * 1.15
        })
        .collect();

    // 10: Unmistakable Strategic Nuclear Launch Warning Siren (3 urgent rising klaxon wails, 2.2s)
    let mut siren_phase = 0.0f32;
    let nuke_launch_siren: Vec<f32> = (0..(sr * 2.25) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let cycle = (t % 0.75) / 0.75;
            // Fast urgent climb 380 Hz -> 820 Hz, hold briefly, then drop
            let sweep = if cycle < 0.55 {
                cycle / 0.55
            } else {
                1.0 - (cycle - 0.55) / 0.45 * 0.7
            };
            let freq = 380.0 + sweep * 440.0;
            siren_phase += std::f32::consts::TAU * freq / sr;
            let brass = siren_phase.sin() * 0.65
                + (siren_phase * 2.0).sin() * 0.28
                + (siren_phase * 3.0).sin() * 0.14;
            let pulse_env = if cycle < 0.88 {
                (1.0 - (-cycle * 28.0).exp()) * ((0.88 - cycle) / 0.12).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let global_env = ((2.25 - t) * 4.0).clamp(0.0, 1.0);
            brass * pulse_env * global_env * 0.48
        })
        .collect();

    // 11: Mavor / Scathis Colossal Siege Artillery Cannon Thunder-Boom (1.35s)
    lp = 0.0;
    let mut lp_m = 0.0f32;
    let mavor_boom: Vec<f32> = (0..(sr * 1.35) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.94 + n * 0.06;
            lp_m = lp_m * 0.985 + lp * 0.015;
            let snap = n * (-t * 28.0).exp() * 0.75;
            let metallic = (std::f32::consts::TAU * 210.0 * t).sin() * (-t * 22.0).exp() * 0.35;
            let cannon = (std::f32::consts::TAU * (92.0 * (-t * 3.5).exp() + 26.0) * t).sin();
            let env = (1.0 - (-t * 180.0).exp()) * (-t * 2.4).exp();
            (cannon * 0.95 + lp * 1.05 + lp_m * 1.5 + snap + metallic) * env * 0.92
        })
        .collect();

    // 12: Cybran Monkeylord Continuous Heavy Microwave Laser Hum (0.28s smooth window)
    lp = 0.0;
    let beam_microwave: Vec<f32> = (0..(sr * 0.28) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.65 + n * 0.35;
            let win = (t / 0.04).min(1.0) * ((0.28 - t) / 0.06).clamp(0.0, 1.0);
            let f1 = (std::f32::consts::TAU * 118.0 * t).sin();
            let f2 = (std::f32::consts::TAU * 236.0 * t).sin() * 0.55;
            let buzz = (std::f32::consts::TAU * 59.0 * t).sin() * 0.45;
            let grit = (f1 + f2 + buzz).clamp(-0.85, 0.85);
            (grit * 0.52 + lp * 0.24) * win * 0.50
        })
        .collect();

    // 13: Aeon Galactic Colossus / CZAR Crystalline Phason Laser Resonance (0.30s)
    let beam_phason: Vec<f32> = (0..(sr * 0.30) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let win = (t / 0.04).min(1.0) * ((0.30 - t) / 0.06).clamp(0.0, 1.0);
            let mod_lfo = 1.0 + 0.012 * (std::f32::consts::TAU * 18.0 * t).sin();
            let c1 = (std::f32::consts::TAU * 196.0 * mod_lfo * t).sin() * 0.50;
            let c2 = (std::f32::consts::TAU * 294.0 * mod_lfo * t).sin() * 0.36;
            let c3 = (std::f32::consts::TAU * 588.0 * t).sin() * 0.18;
            let sub = (std::f32::consts::TAU * 98.0 * t).sin() * 0.40;
            (c1 + c2 + c3 + sub) * win * 0.44
        })
        .collect();

    // 14: Seraphim Ythotha Energy Storm High-Voltage Lightning Crackle (0.32s)
    let mut hp_prev = 0.0f32;
    let lightning_crackle: Vec<f32> = (0..(sr * 0.32) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            let hp = n - hp_prev * 0.88;
            hp_prev = n;
            // Jagged arc bursts modulated by fast erratic spikes
            let arc_gate = if (std::f32::consts::TAU * 42.0 * t).sin() > -0.15 {
                1.0
            } else {
                0.25
            };
            let zap = (std::f32::consts::TAU * (980.0 - t * 1400.0).max(220.0) * t).sin() * 0.32;
            let env = (1.0 - (-t * 160.0).exp()) * (-t * 6.5).exp();
            (hp * arc_gate * 0.85 + zap) * env * 0.56
        })
        .collect();

    // 15: Crisp Percussive AA Flak Burst Pop (0.11s)
    lp = 0.0;
    let flak_pop: Vec<f32> = (0..(sr * 0.11) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.62 + n * 0.38;
            let punch = (std::f32::consts::TAU * (240.0 * (-t * 28.0).exp() + 75.0) * t).sin();
            let env = (-t * 32.0).exp();
            (punch * 0.55 + lp * 0.70) * env * 0.52
        })
        .collect();

    // 16: TML / SAM / Silo Rocket Ignition Whoosh (0.38s)
    lp = 0.0;
    let missile_whoosh: Vec<f32> = (0..(sr * 0.38) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.72 + n * 0.28;
            let hiss = n - lp * 0.5;
            let env = (1.0 - (-t * 36.0).exp()) * (-t * 5.2).exp();
            let roar = (std::f32::consts::TAU * (130.0 + t * 160.0) * t).sin() * 0.25;
            (hiss * 0.62 + lp * 0.55 + roar) * env * 0.58
        })
        .collect();

    // 17: Tactical Warning Double-Ping (Base / ACU Under Attack, 0.26s)
    let alert_attack: Vec<f32> = (0..(sr * 0.26) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let (freq, lt) = if t < 0.12 {
                (740.0, t)
            } else {
                (555.0, t - 0.12)
            };
            let env = (1.0 - (-lt * 160.0).exp()) * (-lt * 22.0).exp();
            ((std::f32::consts::TAU * freq * t).sin() * 0.78
                + (std::f32::consts::TAU * freq * 2.0 * t).sin() * 0.22)
                * env
                * 0.34
        })
        .collect();

    // 18: Experimental Unit Completed Brass War-Horn Chord (0.72s)
    let alert_experimental: Vec<f32> = (0..(sr * 0.72) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let env = (1.0 - (-t * 16.0).exp()) * (-t * 2.6).exp();
            let h1 = (std::f32::consts::TAU * 146.8 * t).sin() * 0.55;
            let h2 = (std::f32::consts::TAU * 220.0 * t).sin() * 0.42;
            let h3 = (std::f32::consts::TAU * 293.6 * t).sin() * 0.30;
            let h4 = (std::f32::consts::TAU * 440.0 * t).sin() * 0.14;
            (h1 + h2 + h3 + h4) * env * 0.46
        })
        .collect();

    // 19: Strategic Missile Defense (SMD) Interceptor Zap + High-Altitude Pop (0.32s)
    lp = 0.0;
    let smd_intercept: Vec<f32> = (0..(sr * 0.32) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.80 + n * 0.20;
            let sweep = (std::f32::consts::TAU * (420.0 + t * 1800.0) * t).sin()
                * (-t * 14.0).exp()
                * 0.55;
            let pop = if t > 0.14 {
                lp * (-(t - 0.14) * 16.0).exp() * 0.75
            } else {
                0.0
            };
            (sweep + pop) * 0.60
        })
        .collect();

    // 20: Distant Rolling Storm Cloud-to-Ground Thunderclap & Canyon Rumble (2.7s)
    lp = 0.0;
    let mut lp_th = 0.0f32;
    let storm_thunder: Vec<f32> = (0..(sr * 2.7) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.962 + n * 0.038;
            lp_th = lp_th * 0.988 + lp * 0.012;
            let swell = 0.65 + 0.35 * (std::f32::consts::TAU * 2.1 * t).sin();
            let crack = n * (-t * 16.0).exp() * 0.35;
            let sub = (std::f32::consts::TAU * (38.0 * (-t * 0.8).exp() + 20.0) * t).sin() * 0.55;
            let env = (1.0 - (-t * 18.0).exp()) * (-t * 0.95).exp();
            (lp_th * 1.9 * swell + lp * 0.65 + sub + crack) * env * 0.72
        })
        .collect();

    // 21: Cybran Light Pulse Laser (snappy crimson FM saw-chirp for Mantis/Hunter/Interceptor)
    let cybran_pulse: Vec<f32> = (0..(sr * 0.095) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let env = (1.0 - (-t * 280.0).exp()) * (-t * 36.0).exp();
            let f = 1480.0 * (-t * 26.0).exp() + 260.0;
            let ph = std::f32::consts::TAU * f * t;
            let saw = (ph.sin() + 0.45 * (ph * 2.0).sin() + 0.22 * (ph * 3.0).sin()).clamp(-0.9, 0.9);
            (saw * 0.72 + rng.next_f32() * 0.14) * env * 0.44
        })
        .collect();

    // 22: Cybran Heavy Particle Laser (growling dual-oscillator crimson bolt for Rhino/Brick/Ships)
    lp = 0.0;
    let cybran_heavy_laser: Vec<f32> = (0..(sr * 0.19) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.74 + n * 0.26;
            let env = (1.0 - (-t * 220.0).exp()) * (-t * 17.5).exp();
            let f = 640.0 * (-t * 16.0).exp() + 108.0;
            let fm = (std::f32::consts::TAU * 68.0 * t).sin() * 1.4;
            let carrier = (std::f32::consts::TAU * f * t + fm).sin();
            let sub = (std::f32::consts::TAU * (f * 0.5) * t).sin() * 0.5;
            ((carrier * 0.75 + sub).clamp(-0.95, 0.95) * 0.78 + lp * 0.32) * env * 0.62
        })
        .collect();

    // 23: Cybran EMP / Proton Artillery (electric metallic crack + sizzling discharge)
    lp = 0.0;
    let cybran_artillery: Vec<f32> = (0..(sr * 0.36) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.84 + n * 0.16;
            let env = (1.0 - (-t * 160.0).exp()) * (-t * 8.2).exp();
            let drop = (std::f32::consts::TAU * (310.0 * (-t * 11.0).exp() + 52.0) * t).sin();
            let ring = (std::f32::consts::TAU * 430.0 * t).sin() * (-t * 18.0).exp() * 0.34;
            let sizzle = (n - lp) * (-t * 10.0).exp() * 0.38;
            (drop * 0.72 + lp * 0.48 + ring + sizzle) * env * 0.76
        })
        .collect();

    // 24: Aeon Light Cryo-Plasma Pulse (crystalline harmonic shimmer for Aurora/Flare/Interceptor)
    let aeon_pulse: Vec<f32> = (0..(sr * 0.115) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let env = (1.0 - (-t * 210.0).exp()) * (-t * 28.0).exp();
            let f = 1120.0 * (-t * 11.0).exp() + 440.0;
            let h1 = (std::f32::consts::TAU * f * t).sin() * 0.62;
            let h2 = (std::f32::consts::TAU * (f * 1.5) * t).sin() * 0.36;
            let h3 = (std::f32::consts::TAU * (f * 2.0) * t).sin() * 0.16;
            (h1 + h2 + h3) * env * 0.42
        })
        .collect();

    // 25: Aeon Heavy Oblivion Cannon (ethereal resonant harmonic hum-thump for Obsidian/Harbinger/Ships)
    let aeon_oblivion: Vec<f32> = (0..(sr * 0.24) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let env = (1.0 - (-t * 140.0).exp()) * (-t * 12.5).exp();
            let f = 270.0 * (-t * 9.5).exp() + 92.0;
            let c1 = (std::f32::consts::TAU * f * t).sin() * 0.62;
            let c2 = (std::f32::consts::TAU * (f * 1.498) * t).sin() * 0.38;
            let chime = (std::f32::consts::TAU * 660.0 * t).sin() * (-t * 24.0).exp() * 0.28;
            (c1 + c2 + chime) * env * 0.66
        })
        .collect();

    // 26: Aeon Quantum Artillery (deep harmonic bell-whoomp mortar for Fervor/Miasma/Emissary)
    let aeon_artillery: Vec<f32> = (0..(sr * 0.40) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let env = (1.0 - (-t * 110.0).exp()) * (-t * 7.0).exp();
            let f = 180.0 * (-t * 7.5).exp() + 58.0;
            let body = (std::f32::consts::TAU * f * t).sin() * 0.72;
            let fifth = (std::f32::consts::TAU * (f * 1.5) * t).sin() * 0.36;
            let shimmer = (std::f32::consts::TAU * 520.0 * t).sin() * (-t * 12.0).exp() * 0.26;
            (body + fifth + shimmer) * env * 0.74
        })
        .collect();

    // 27: Seraphim Tau/Thau Bolter (alien dual-band golden resonant burst for Thaam/Selen/Ia-atha)
    let seraphim_bolter: Vec<f32> = (0..(sr * 0.11) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let env = (1.0 - (-t * 240.0).exp()) * (-t * 30.0).exp();
            let vib = 1.0 + 0.045 * (std::f32::consts::TAU * 54.0 * t).sin();
            let f = (780.0 * (-t * 15.0).exp() + 310.0) * vib;
            let a = (std::f32::consts::TAU * f * t).sin() * 0.65;
            let b = (std::f32::consts::TAU * (f * 1.334) * t).sin() * 0.38;
            (a + b) * env * 0.46
        })
        .collect();

    // 28: Seraphim Heavy Ohwalli / Thau Cannon (deep chanting golden bass-harmonic energy blast)
    lp = 0.0;
    let seraphim_heavy: Vec<f32> = (0..(sr * 0.24) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.85 + n * 0.15;
            let env = (1.0 - (-t * 160.0).exp()) * (-t * 12.0).exp();
            let vib = 1.0 + 0.03 * (std::f32::consts::TAU * 36.0 * t).sin();
            let f = (220.0 * (-t * 8.5).exp() + 74.0) * vib;
            let c1 = (std::f32::consts::TAU * f * t).sin() * 0.68;
            let c2 = (std::f32::consts::TAU * (f * 1.334) * t).sin() * 0.35;
            let c3 = (std::f32::consts::TAU * (f * 2.668) * t).sin() * 0.16;
            (c1 + c2 + c3 + lp * 0.28) * env * 0.68
        })
        .collect();

    // 29: Seraphim Zthuee / Suthanus Artillery (alien sub-harmonic resonant thrum + crystalline tail)
    lp = 0.0;
    let seraphim_artillery: Vec<f32> = (0..(sr * 0.42) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = rng.next_f32();
            lp = lp * 0.90 + n * 0.10;
            let env = (1.0 - (-t * 120.0).exp()) * (-t * 6.8).exp();
            let f = 148.0 * (-t * 6.5).exp() + 46.0;
            let sub = (std::f32::consts::TAU * f * t).sin() * 0.78;
            let choir = (std::f32::consts::TAU * (f * 2.0) * t).sin() * 0.30
                + (std::f32::consts::TAU * (f * 2.668) * t).sin() * 0.18;
            (sub + choir + lp * 0.38) * env * 0.78
        })
        .collect();

    // 30: Cybran Construction Complete (edgy descending-rising synth-tech double chirp)
    let build_complete_cybran: Vec<f32> = (0..(sr * 0.24) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let (f, lt) = if t < 0.09 { (440.0, t) } else { (660.0, t - 0.09) };
            let env = (-lt * 20.0).exp();
            let ph = std::f32::consts::TAU * f * t;
            (ph.sin() * 0.65 + (ph * 2.0).sin() * 0.28) * env * 0.30
        })
        .collect();

    // 31: Aeon Construction Complete (ethereal luminous fifth bell chime)
    let build_complete_aeon: Vec<f32> = (0..(sr * 0.32) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let env = (1.0 - (-t * 90.0).exp()) * (-t * 9.5).exp();
            let c1 = (std::f32::consts::TAU * 523.25 * t).sin() * 0.55;
            let c2 = (std::f32::consts::TAU * 783.99 * t).sin() * 0.42;
            let c3 = (std::f32::consts::TAU * 1046.5 * t).sin() * 0.18;
            (c1 + c2 + c3) * env * 0.28
        })
        .collect();

    // 32: Seraphim Construction Complete (mystical resonant alien rising triad)
    let build_complete_seraphim: Vec<f32> = (0..(sr * 0.34) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let (f, lt) = if t < 0.11 {
                (392.0, t)
            } else if t < 0.21 {
                (523.25, t - 0.11)
            } else {
                (659.25, t - 0.21)
            };
            let env = (1.0 - (-lt * 120.0).exp()) * (-lt * 12.0).exp();
            ((std::f32::consts::TAU * f * t).sin() * 0.68
                + (std::f32::consts::TAU * (f * 1.5) * t).sin() * 0.26)
                * env
                * 0.28
        })
        .collect();

    // 33: UEF Tactical Order Confirm (crisp military dual-pip)
    let order_confirm_uef: Vec<f32> = (0..(sr * 0.075) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let (f, lt) = if t < 0.032 { (680.0, t) } else { (920.0, t - 0.032) };
            let env = (-lt * 55.0).exp();
            (std::f32::consts::TAU * f * t).sin() * env * 0.28
        })
        .collect();

    // 34: Cybran Tactical Order Confirm (tight cyber-synth downward-upward chirp)
    let order_confirm_cybran: Vec<f32> = (0..(sr * 0.08) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let f = 520.0 + 460.0 * (t / 0.08);
            let env = (1.0 - (-t * 220.0).exp()) * (-t * 42.0).exp();
            let ph = std::f32::consts::TAU * f * t;
            (ph.sin() * 0.65 + (ph * 2.0).sin() * 0.28) * env * 0.26
        })
        .collect();

    // 35: Aeon Tactical Order Confirm (soft crystalline harmonic ping)
    let order_confirm_aeon: Vec<f32> = (0..(sr * 0.11) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let env = (1.0 - (-t * 180.0).exp()) * (-t * 26.0).exp();
            ((std::f32::consts::TAU * 880.0 * t).sin() * 0.62
                + (std::f32::consts::TAU * 1320.0 * t).sin() * 0.34)
                * env
                * 0.24
        })
        .collect();

    // 36: Seraphim Tactical Order Confirm (warm alien resonant two-note chime)
    let order_confirm_seraphim: Vec<f32> = (0..(sr * 0.11) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let (f, lt) = if t < 0.048 { (587.33, t) } else { (783.99, t - 0.048) };
            let env = (1.0 - (-lt * 160.0).exp()) * (-lt * 28.0).exp();
            ((std::f32::consts::TAU * f * t).sin() * 0.68
                + (std::f32::consts::TAU * (f * 1.5) * t).sin() * 0.26)
                * env
                * 0.25
        })
        .collect();

    // 37: Survival Wave Brass War-Horn (deep resonant dramatic fifth swell, 0.85s)
    let wave_horn: Vec<f32> = (0..(sr * 0.85) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let env = (1.0 - (-t * 14.0).exp()) * (-t * 2.4).exp();
            let b1 = (std::f32::consts::TAU * 98.0 * t).sin() * 0.56;
            let b2 = (std::f32::consts::TAU * 146.83 * t).sin() * 0.36;
            let b3 = (std::f32::consts::TAU * 196.0 * t).sin() * 0.22;
            let grit = (std::f32::consts::TAU * 293.66 * t).sin() * 0.14;
            (b1 + b2 + b3 + grit) * env * 0.72
        })
        .collect();

    // 38: Crisp UI Setting Toggle Switch Tick (0.045s)
    let ui_toggle: Vec<f32> = (0..(sr * 0.045) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let env = (1.0 - (-t * 320.0).exp()) * (-t * 85.0).exp();
            let f = 1080.0 - 380.0 * (t / 0.045);
            (std::f32::consts::TAU * f * t).sin() * env * 0.26
        })
        .collect();

    vec![
        plasma,
        shell,
        artillery,
        acu_blast,
        exp_small,
        exp_big,
        acu_nuke,
        ui_click,
        build_complete,
        strategic_nuke_blast,
        nuke_launch_siren,
        mavor_boom,
        beam_microwave,
        beam_phason,
        lightning_crackle,
        flak_pop,
        missile_whoosh,
        alert_attack,
        alert_experimental,
        smd_intercept,
        storm_thunder,
        cybran_pulse,
        cybran_heavy_laser,
        cybran_artillery,
        aeon_pulse,
        aeon_oblivion,
        aeon_artillery,
        seraphim_bolter,
        seraphim_heavy,
        seraphim_artillery,
        build_complete_cybran,
        build_complete_aeon,
        build_complete_seraphim,
        order_confirm_uef,
        order_confirm_cybran,
        order_confirm_aeon,
        order_confirm_seraphim,
        wave_horn,
        ui_toggle,
    ]
}
