use sim_core::Faction;
use std::f32::consts::TAU;

/// High-level musical state driven by the live match & lobby.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum MusicMood {
    Lobby = 0,
    Match = 1,
    Victory = 2,
    Defeat = 3,
}

impl MusicMood {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Match,
            2 => Self::Victory,
            3 => Self::Defeat,
            _ => Self::Lobby,
        }
    }
}

/// Human-readable intensity band label for HUD / Pause Menu telemetry.
pub fn music_intensity_label(mood: MusicMood, intensity: f32) -> &'static str {
    match mood {
        MusicMood::Lobby => "Lobby",
        MusicMood::Victory => "Victory",
        MusicMood::Defeat => "Defeat",
        MusicMood::Match => {
            if intensity >= 0.72 {
                "Climax"
            } else if intensity >= 0.44 {
                "Battle"
            } else if intensity >= 0.20 {
                "Skirmish"
            } else {
                "Calm"
            }
        }
    }
}

/// Convert MIDI note number (e.g. `69` = A4 = 440 Hz) to frequency in Hz.
#[inline]
fn midi_to_hz(midi: f32) -> f32 {
    440.0 * 2.0f32.powf((midi - 69.0) / 12.0)
}

#[derive(Copy, Clone)]
struct FactionScore {
    bpm: f32,
    /// 4-bar chord progression (4 MIDI notes per chord: root bass, fifth, mid, color).
    chords: [[f32; 4]; 4],
    /// Bright Victory resolution chord.
    victory_chord: [f32; 4],
    /// Solemn Defeat resolution chord.
    defeat_chord: [f32; 4],
    /// 8-step melodic arpeggio intervals (semitones above chord root + octave).
    arp_offsets: [f32; 8],
    /// 8-step heroic lead motif (MIDI note numbers; `0.0` = rest).
    lead_notes: [f32; 8],
    /// Timbral brightness/color controls (0..1).
    pad_warmth: f32,
    drum_punch: f32,
}

fn score_for_faction(faction: Faction) -> FactionScore {
    match faction {
        // UEF — Heroic D Minor orchestral brass, warm strings & timpani war drums (108 BPM).
        Faction::Uef => FactionScore {
            bpm: 108.0,
            chords: [
                [38.0, 50.0, 57.0, 62.0], // Dm (D2, D3, A3, D4)
                [34.0, 46.0, 53.0, 62.0], // Bb (Bb1, Bb2, F3, D4)
                [31.0, 43.0, 50.0, 58.0], // Gm (G1, G2, D3, Bb3)
                [33.0, 45.0, 52.0, 61.0], // A  (A1, A2, E3, C#4)
            ],
            victory_chord: [38.0, 50.0, 57.0, 66.0], // D major (F#4)
            defeat_chord: [38.0, 45.0, 50.0, 53.0],  // Low Dm
            arp_offsets: [12.0, 19.0, 24.0, 19.0, 15.0, 19.0, 24.0, 26.0],
            lead_notes: [62.0, 65.0, 69.0, 67.0, 65.0, 62.0, 64.0, 61.0],
            pad_warmth: 0.42,
            drum_punch: 1.0,
        },
        // Cybran — Dark C Phrygian brooding cyber-synth bass & tight industrial percussion (118 BPM).
        Faction::Cybran => FactionScore {
            bpm: 118.0,
            chords: [
                [36.0, 48.0, 55.0, 63.0], // Cm  (C2, C3, G3, Eb4)
                [37.0, 49.0, 56.0, 61.0], // Db  (Db2, Db3, Ab3, Db4)
                [34.0, 46.0, 53.0, 61.0], // Bbm (Bb1, Bb2, F3, Db4)
                [31.0, 43.0, 50.0, 55.0], // G5  (G1, G2, D3, G3)
            ],
            victory_chord: [36.0, 48.0, 55.0, 64.0], // C major
            defeat_chord: [36.0, 43.0, 48.0, 49.0],  // Dark Phrygian C/Db
            arp_offsets: [12.0, 13.0, 19.0, 24.0, 19.0, 15.0, 13.0, 19.0],
            lead_notes: [60.0, 61.0, 67.0, 63.0, 60.0, 58.0, 61.0, 55.0],
            pad_warmth: 0.58,
            drum_punch: 1.15,
        },
        // Aeon — Radiant F Lydian ethereal choir, shimmering harp bells & deep temple gongs (96 BPM).
        Faction::Aeon => FactionScore {
            bpm: 96.0,
            chords: [
                [41.0, 53.0, 60.0, 65.0], // Fmaj (F2, F3, C4, F4)
                [43.0, 55.0, 62.0, 67.0], // G    (G2, G3, D4, G4)
                [40.0, 52.0, 59.0, 64.0], // Em   (E2, E3, B3, E4)
                [38.0, 50.0, 57.0, 64.0], // Dm9  (D2, D3, A3, E4)
            ],
            victory_chord: [41.0, 53.0, 60.0, 69.0], // Bright Fmaj
            defeat_chord: [38.0, 45.0, 50.0, 53.0],  // Quiet Dm
            arp_offsets: [12.0, 19.0, 24.0, 28.0, 30.0, 28.0, 24.0, 19.0],
            lead_notes: [65.0, 69.0, 71.0, 72.0, 69.0, 67.0, 64.0, 62.0],
            pad_warmth: 0.34,
            drum_punch: 0.80,
        },
        // Seraphim — Mystical E Harmonic Minor alien bronze choir & resonant chimes (104 BPM).
        Faction::Seraphim => FactionScore {
            bpm: 104.0,
            chords: [
                [40.0, 52.0, 59.0, 64.0], // Em   (E2, E3, B3, E4)
                [36.0, 48.0, 55.0, 64.0], // Cmaj (C2, C3, G3, E4)
                [33.0, 45.0, 52.0, 60.0], // Am   (A1, A2, E3, C4)
                [35.0, 47.0, 54.0, 63.0], // B7   (B1, B2, F#3, D#4)
            ],
            victory_chord: [40.0, 52.0, 59.0, 68.0], // E major
            defeat_chord: [40.0, 47.0, 52.0, 55.0],  // Low Em
            arp_offsets: [12.0, 19.0, 23.0, 24.0, 27.0, 24.0, 19.0, 15.0],
            lead_notes: [64.0, 67.0, 71.0, 72.0, 71.0, 67.0, 66.0, 63.0],
            pad_warmth: 0.48,
            drum_punch: 0.96,
        },
    }
}

/// Compact deterministic noise generator for warm shakers, snares & timpani transients.
struct MusicRng(u32);
impl MusicRng {
    #[inline]
    fn next_f32(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let v = ((self.0 >> 8) as f32) / 16_777_216.0;
        v * 2.0 - 1.0
    }
}

/// Real-time sample-by-sample stereo procedural adaptive soundtrack synthesizer.
///
/// Runs inside the dedicated audio mixer thread with zero heap allocations after creation.
pub struct AdaptiveMusicSynth {
    sample_rate: f32,
    rng: MusicRng,

    // Smoothed musical parameters (avoid abrupt jumps or clicks!)
    intensity: f32,
    gain_smooth: f32,

    // Transport & sequencer clock (16th-note grid)
    step_samples: f32,
    step_accum: f32,
    step_idx: u64,

    // Pad oscillator phases (4 chord voices, L/R detuned stereo pair each)
    pad_phase_l: [f32; 4],
    pad_phase_r: [f32; 4],
    pad_freq: [f32; 4],
    pad_lp_l: f32,
    pad_lp_r: f32,
    chorus_phase: f32,

    // Atmospheric arpeggio / chime voice
    arp_phase: f32,
    arp_freq: f32,
    arp_env: f32,
    arp_pan: f32,

    // Driving bass ostinato voice
    bass_phase: f32,
    bass_freq: f32,
    bass_env: f32,
    bass_lp: f32,

    // Heroic brass / choir counter-melody lead voice
    lead_phase: f32,
    lead_freq: f32,
    lead_env: f32,
    lead_lp: f32,

    // War drums / cinematic percussion envelopes
    kick_phase: f32,
    kick_env: f32,
    kick_pitch: f32,
    snare_env: f32,
    snare_lp: f32,
    hat_env: f32,
    hat_hp_prev: f32,

    // Subtle 2-tap cross-feedback stereo hall diffusion (79 ms L / 113 ms R @ 44.1 kHz)
    reverb_l: Vec<f32>,
    reverb_r: Vec<f32>,
    reverb_idx_l: usize,
    reverb_idx_r: usize,
    reverb_lp_l: f32,
    reverb_lp_r: f32,
}

impl AdaptiveMusicSynth {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate as f32;
        let delay_l = ((sr * 0.079) as usize).max(64);
        let delay_r = ((sr * 0.113) as usize).max(64);
        let init_score = score_for_faction(Faction::Uef);
        let init_freqs = [
            midi_to_hz(init_score.chords[0][0]),
            midi_to_hz(init_score.chords[0][1]),
            midi_to_hz(init_score.chords[0][2]),
            midi_to_hz(init_score.chords[0][3]),
        ];
        Self {
            sample_rate: sr,
            rng: MusicRng(0xA11A_C0DE),
            intensity: 0.12,
            gain_smooth: 0.0,
            step_samples: sr * 60.0 / (init_score.bpm * 4.0),
            step_accum: 0.0,
            step_idx: 0,
            pad_phase_l: [0.0; 4],
            pad_phase_r: [0.25, 0.5, 0.75, 0.15],
            pad_freq: init_freqs,
            pad_lp_l: 0.0,
            pad_lp_r: 0.0,
            chorus_phase: 0.0,
            arp_phase: 0.0,
            arp_freq: 440.0,
            arp_env: 0.0,
            arp_pan: 0.0,
            bass_phase: 0.0,
            bass_freq: init_freqs[0],
            bass_env: 0.0,
            bass_lp: 0.0,
            lead_phase: 0.0,
            lead_freq: 440.0,
            lead_env: 0.0,
            lead_lp: 0.0,
            kick_phase: 0.0,
            kick_env: 0.0,
            kick_pitch: 0.0,
            snare_env: 0.0,
            snare_lp: 0.0,
            hat_env: 0.0,
            hat_hp_prev: 0.0,
            reverb_l: vec![0.0; delay_l],
            reverb_r: vec![0.0; delay_r],
            reverb_idx_l: 0,
            reverb_idx_r: 0,
            reverb_lp_l: 0.0,
            reverb_lp_r: 0.0,
        }
    }

    /// Synthesize one stereo frame `(left, right)` in roughly `[-0.6, +0.6]` range.
    #[inline]
    pub fn next_frame(
        &mut self,
        faction: Faction,
        mood: MusicMood,
        target_intensity: f32,
        target_gain: f32,
    ) -> (f32, f32) {
        // Smooth volume fade-in/out (~120 ms) to guarantee zero clicks on toggle or pause.
        self.gain_smooth += (target_gain - self.gain_smooth) * 0.0006;
        if self.gain_smooth < 0.0005 && target_gain < 0.0005 {
            return (0.0, 0.0);
        }

        let score = score_for_faction(faction);
        let eff_target = match mood {
            MusicMood::Lobby => 0.16,
            MusicMood::Victory => 0.34,
            MusicMood::Defeat => 0.04,
            MusicMood::Match => target_intensity.clamp(0.0, 1.0),
        };
        // Fast attack into battle (~2.0s), slow graceful cooldown after battle (~5.5s).
        let slew = if eff_target > self.intensity {
            0.000018
        } else {
            0.000006
        };
        self.intensity += (eff_target - self.intensity) * slew;

        // Tempo gently speeds up slightly (+6%) at peak combat climax!
        let live_bpm = score.bpm * (1.0 + self.intensity * 0.06);
        self.step_samples = self.sample_rate * 60.0 / (live_bpm * 4.0);

        // Advance 16th-note sequencer grid.
        self.step_accum += 1.0;
        let chord_idx = ((self.step_idx / 32) % 4) as usize; // 2 bars per chord
        let chord_midi = match mood {
            MusicMood::Victory => score.victory_chord,
            MusicMood::Defeat => score.defeat_chord,
            MusicMood::Lobby | MusicMood::Match => score.chords[chord_idx],
        };

        if self.step_accum >= self.step_samples {
            self.step_accum -= self.step_samples;
            self.trigger_step(&score, mood, chord_midi);
            self.step_idx = self.step_idx.wrapping_add(1);
        }

        let inv_sr = 1.0 / self.sample_rate;

        // Smooth glide chord frequencies so chord & faction changes feel silky orchestral.
        for v in 0..4 {
            let tgt_hz = midi_to_hz(chord_midi[v]);
            self.pad_freq[v] += (tgt_hz - self.pad_freq[v]) * 0.0018;
        }

        // Slow stereo breathing LFO for lush ensemble motion.
        self.chorus_phase = (self.chorus_phase + 0.18 * inv_sr).fract();
        let breath = 0.88 + 0.12 * (TAU * self.chorus_phase).sin();

        // ---- LAYER 1: Warm Stereo Chord Pad Bed (always present) ----
        let mut pad_l = 0.0f32;
        let mut pad_r = 0.0f32;
        const PANS: [f32; 4] = [-0.20, 0.20, -0.55, 0.55];
        const WEIGHTS: [f32; 4] = [0.42, 0.30, 0.24, 0.22];
        for v in 0..4 {
            let f_l = self.pad_freq[v] * 0.9972;
            let f_r = self.pad_freq[v] * 1.0028;
            self.pad_phase_l[v] = (self.pad_phase_l[v] + f_l * inv_sr).fract();
            self.pad_phase_r[v] = (self.pad_phase_r[v] + f_r * inv_sr).fract();

            let ph_l = TAU * self.pad_phase_l[v];
            let ph_r = TAU * self.pad_phase_r[v];
            // Band-limited warm string/brass harmonic blend (no harsh aliasing!).
            let h2 = 0.32 + score.pad_warmth * 0.24 + self.intensity * 0.18;
            let h3 = 0.12 + self.intensity * 0.16;
            let s_l = ph_l.sin() + h2 * (ph_l * 2.0).sin() + h3 * (ph_l * 3.0).sin();
            let s_r = ph_r.sin() + h2 * (ph_r * 2.0).sin() + h3 * (ph_r * 3.0).sin();

            let w = WEIGHTS[v];
            let p = PANS[v];
            let gl = 0.5 * (1.0 - p);
            let gr = 0.5 * (1.0 + p);
            pad_l += (s_l * gl + s_r * (1.0 - gl) * 0.35) * w;
            pad_r += (s_r * gr + s_l * (1.0 - gr) * 0.35) * w;
        }
        // Smooth low-pass filter opens up gracefully as battle intensifies.
        let pad_cutoff = (0.045 + self.intensity * 0.14 + score.pad_warmth * 0.03).clamp(0.03, 0.26);
        self.pad_lp_l += (pad_l - self.pad_lp_l) * pad_cutoff;
        self.pad_lp_r += (pad_r - self.pad_lp_r) * pad_cutoff;
        let mut mix_l = self.pad_lp_l * 0.28 * breath;
        let mut mix_r = self.pad_lp_r * 0.28 * breath;

        // ---- LAYER 2: Atmospheric Arpeggio / Bell Motif ----
        let arp_layer = if mood == MusicMood::Defeat {
            0.18
        } else {
            ((self.intensity + 0.15) * 0.95).clamp(0.18, 0.85)
        };
        if self.arp_env > 0.0005 {
            self.arp_phase = (self.arp_phase + self.arp_freq * inv_sr).fract();
            let ph = TAU * self.arp_phase;
            let bell = match faction {
                Faction::Aeon => ph.sin() * 0.62 + (ph * 2.0).sin() * 0.26 + (ph * 3.0).sin() * 0.14,
                Faction::Seraphim => ph.sin() * 0.60 + (ph * 1.5).sin() * 0.28 + (ph * 2.5).sin() * 0.12,
                Faction::Cybran => (ph.sin() + 0.38 * (ph * 2.0).sin() + 0.18 * (ph * 3.0).sin()) * 0.82,
                Faction::Uef => ph.sin() * 0.72 + (ph * 2.0).sin() * 0.24,
            };
            let s = bell * self.arp_env * arp_layer * 0.18;
            mix_l += s * (0.5 - self.arp_pan * 0.42);
            mix_r += s * (0.5 + self.arp_pan * 0.42);
            self.arp_env *= 0.99982;
        }

        // ---- LAYER 3: Driving Bass Ostinato (fades in smoothly above intensity 0.20) ----
        let bass_layer = ((self.intensity - 0.18) / 0.32).clamp(0.0, 1.0);
        if bass_layer > 0.001 && self.bass_env > 0.0005 {
            self.bass_phase = (self.bass_phase + self.bass_freq * inv_sr).fract();
            let ph = TAU * self.bass_phase;
            let raw = ph.sin() * 0.72 + (ph * 2.0).sin() * 0.34 + (ph * 3.0).sin() * 0.14;
            let b_cut = 0.08 + self.bass_env * 0.14;
            self.bass_lp += (raw - self.bass_lp) * b_cut;
            let s = self.bass_lp * self.bass_env * bass_layer * 0.32;
            mix_l += s;
            mix_r += s;
            self.bass_env *= 0.99968;
        }

        // ---- LAYER 4: Cinematic War Drums / Percussion (fades in above intensity 0.40) ----
        let drum_layer = ((self.intensity - 0.38) / 0.30).clamp(0.0, 1.0) * score.drum_punch;
        if drum_layer > 0.001 {
            // Deep timpani / taiko / sub-kick
            if self.kick_env > 0.0005 {
                let k_freq = 44.0 + self.kick_pitch * 95.0;
                self.kick_phase = (self.kick_phase + k_freq * inv_sr).fract();
                let k = (TAU * self.kick_phase).sin() * self.kick_env * drum_layer * 0.44;
                mix_l += k;
                mix_r += k;
                self.kick_pitch *= 0.9982;
                self.kick_env *= 0.99945;
            }
            // Filtered war-tom / industrial snare
            if self.snare_env > 0.0005 {
                let n = self.rng.next_f32();
                self.snare_lp += (n - self.snare_lp) * 0.28;
                let sn = self.snare_lp * self.snare_env * drum_layer * 0.24;
                mix_l += sn * 0.92;
                mix_r += sn * 1.08;
                self.snare_env *= 0.99915;
            }
            // Crisp subtle 16th-note pulse shaker / hi-hat
            if self.hat_env > 0.0005 {
                let n = self.rng.next_f32();
                let hp = n - self.hat_hp_prev * 0.85;
                self.hat_hp_prev = n;
                let h = hp * self.hat_env * drum_layer * 0.07;
                mix_l += h * 1.1;
                mix_r += h * 0.9;
                self.hat_env *= 0.9978;
            }
        }

        // ---- LAYER 5: Heroic Brass / Choir Climax Lead (fades in above intensity 0.66) ----
        let lead_layer = ((self.intensity - 0.64) / 0.28).clamp(0.0, 1.0);
        if lead_layer > 0.001 && self.lead_env > 0.0005 {
            self.lead_phase = (self.lead_phase + self.lead_freq * inv_sr).fract();
            let ph = TAU * self.lead_phase;
            let vibrato = 1.0 + 0.0035 * (TAU * 5.2 * (self.step_idx as f32 * 0.1 + self.step_accum * inv_sr)).sin();
            let raw = (ph * vibrato).sin() * 0.62
                + (ph * 2.0).sin() * 0.34
                + (ph * 3.0).sin() * 0.18
                + (ph * 4.0).sin() * 0.08;
            self.lead_lp += (raw - self.lead_lp) * 0.14;
            let s = self.lead_lp * self.lead_env * lead_layer * 0.24;
            mix_l += s * 0.94;
            mix_r += s * 1.06;
            self.lead_env *= 0.99990;
        }

        // ---- Subtle Stereo Hall Diffusion / Reverb ----
        let wet_l = self.reverb_l[self.reverb_idx_l];
        let wet_r = self.reverb_r[self.reverb_idx_r];
        self.reverb_lp_l += (wet_l - self.reverb_lp_l) * 0.35;
        self.reverb_lp_r += (wet_r - self.reverb_lp_r) * 0.35;
        // Cross-feed L<->R gently for wide lush orchestral ambience!
        self.reverb_l[self.reverb_idx_l] = mix_l + self.reverb_lp_r * 0.36;
        self.reverb_r[self.reverb_idx_r] = mix_r + self.reverb_lp_l * 0.36;
        self.reverb_idx_l = (self.reverb_idx_l + 1) % self.reverb_l.len();
        self.reverb_idx_r = (self.reverb_idx_r + 1) % self.reverb_r.len();

        let out_l = (mix_l * 0.80 + self.reverb_lp_l * 0.30) * self.gain_smooth;
        let out_r = (mix_r * 0.80 + self.reverb_lp_r * 0.30) * self.gain_smooth;
        (out_l, out_r)
    }

    #[inline]
    fn trigger_step(&mut self, score: &FactionScore, mood: MusicMood, chord_midi: [f32; 4]) {
        let step16 = (self.step_idx % 16) as usize;
        let bar_beat = (self.step_idx / 4) as usize;

        // Atmospheric Arpeggio / Motif (sparser in Lobby/Calm, flowing 8th notes in Battle!)
        let arp_fire = match mood {
            MusicMood::Defeat => step16 == 0 && (self.step_idx % 32 == 0),
            MusicMood::Lobby => step16 == 0 || step16 == 6 || step16 == 12,
            MusicMood::Victory => step16 % 4 == 0,
            MusicMood::Match => {
                if self.intensity > 0.35 {
                    step16 % 2 == 0
                } else {
                    step16 == 0 || step16 == 4 || step16 == 10
                }
            }
        };
        if arp_fire {
            let idx = ((self.step_idx / 2) % 8) as usize;
            let root = chord_midi[0];
            let note = if mood == MusicMood::Victory {
                chord_midi[idx % 4] + 12.0
            } else {
                root + score.arp_offsets[idx]
            };
            self.arp_freq = midi_to_hz(note);
            self.arp_env = if mood == MusicMood::Lobby { 0.55 } else { 0.85 };
            self.arp_pan = if idx % 2 == 0 { -0.52 } else { 0.52 };
        }

        // Driving 8th-note Bass Ostinato (classic SupCom low-string / synth pulse!)
        if mood == MusicMood::Match && step16 % 2 == 0 {
            let accent = if step16 % 4 == 0 { 1.0 } else { 0.68 };
            let octave_jump = if step16 == 14 && self.intensity > 0.55 {
                12.0
            } else {
                0.0
            };
            self.bass_freq = midi_to_hz(chord_midi[0] + octave_jump);
            self.bass_env = accent;
        }

        // Cinematic War Drums (kick/timpani on 0, 6, 8, 14; war snare on 4, 12; shakers on 16ths)
        if mood == MusicMood::Match {
            if step16 == 0 || step16 == 8 || (self.intensity > 0.60 && (step16 == 6 || step16 == 14)) {
                self.kick_env = if step16 == 0 { 1.0 } else { 0.78 };
                self.kick_pitch = 1.0;
            }
            if step16 == 4 || step16 == 12 || (self.intensity > 0.78 && step16 == 15) {
                self.snare_env = if step16 == 15 { 0.55 } else { 0.90 };
            }
            if step16 % 2 == 1 || (self.intensity > 0.68 && step16 % 2 == 0) {
                self.hat_env = if step16 % 4 == 2 { 0.75 } else { 0.42 };
            }
        }

        // Heroic Climax Brass / Choir Counter-Melody (half-note / dotted phrases!)
        if (mood == MusicMood::Match || mood == MusicMood::Victory) && step16 % 8 == 0 {
            let l_idx = (bar_beat / 2) % 8;
            let midi = if mood == MusicMood::Victory {
                chord_midi[3] + 12.0
            } else {
                score.lead_notes[l_idx]
            };
            if midi > 1.0 {
                self.lead_freq = midi_to_hz(midi);
                self.lead_env = 0.95;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_music_synthesizes_clean_bounded_stereo_across_factions_and_intensities() {
        for faction in Faction::ALL {
            let mut synth = AdaptiveMusicSynth::new(44_100);
            let mut peak = 0.0f32;
            let mut energy = 0.0f32;
            for (mood, intensity) in [
                (MusicMood::Lobby, 0.16),
                (MusicMood::Match, 0.25),
                (MusicMood::Match, 0.85),
                (MusicMood::Victory, 0.34),
            ] {
                for _ in 0..8_820 {
                    let (l, r) = synth.next_frame(faction, mood, intensity, 0.50);
                    assert!(l.is_finite() && r.is_finite(), "NaN/Inf in {:?} music", faction);
                    assert!(
                        l.abs() < 2.0 && r.abs() < 2.0,
                        "Unbounded sample in {:?}: ({}, {})",
                        faction,
                        l,
                        r
                    );
                    peak = peak.max(l.abs()).max(r.abs());
                    energy += l * l + r * r;
                }
            }
            assert!(
                peak > 0.02 && energy > 1.0,
                "Music synth produced silence for {:?}",
                faction
            );
        }
    }
}
