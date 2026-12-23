use serde::{Deserialize, Serialize};
use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

/// Q48.16 deterministic fixed-point scalar (1.0 == 65_536).
///
/// Uses `i64` storage with `i128` intermediates on multiplication and division so
/// simulation physics are bit-identical across CPU architectures and compiler builds.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(transparent)]
pub struct Fx(pub i64);

impl Fx {
    pub const FRAC_BITS: u32 = 16;
    pub const ONE_RAW: i64 = 1 << Self::FRAC_BITS;

    pub const ZERO: Self = Self(0);
    pub const ONE: Self = Self(Self::ONE_RAW);
    pub const HALF: Self = Self(Self::ONE_RAW >> 1);
    pub const NEG_ONE: Self = Self(-Self::ONE_RAW);

    #[inline]
    pub const fn from_raw(raw: i64) -> Self {
        Self(raw)
    }

    #[inline]
    pub const fn from_int(v: i64) -> Self {
        Self(v << Self::FRAC_BITS)
    }

    /// Construct from a rational fraction `num / den`.
    #[inline]
    pub const fn from_ratio(num: i64, den: i64) -> Self {
        Self((((num as i128) << Self::FRAC_BITS) / (den as i128)) as i64)
    }

    /// Convert from `f32` at UI/map-loading boundaries only (avoid in deterministic sim loops).
    #[inline]
    pub fn from_f32(v: f32) -> Self {
        Self((v as f64 * Self::ONE_RAW as f64).round() as i64)
    }

    #[inline]
    pub fn to_f32(self) -> f32 {
        (self.0 as f64 / Self::ONE_RAW as f64) as f32
    }

    #[inline]
    pub const fn floor_int(self) -> i64 {
        self.0 >> Self::FRAC_BITS
    }

    #[inline]
    pub const fn abs(self) -> Self {
        Self(self.0.abs())
    }

    #[inline]
    pub const fn clamp(self, min: Self, max: Self) -> Self {
        if self.0 < min.0 {
            min
        } else if self.0 > max.0 {
            max
        } else {
            self
        }
    }

    #[inline]
    pub fn sqrt(self) -> Self {
        if self.0 <= 0 {
            return Self::ZERO;
        }
        let scaled = (self.0 as u128) << Self::FRAC_BITS;
        Self(scaled.isqrt() as i64)
    }
}

impl Add for Fx {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self(self.0 + rhs.0)
    }
}

impl AddAssign for Fx {
    #[inline]
    fn add_assign(&mut self, rhs: Self) {
        self.0 += rhs.0;
    }
}

impl Sub for Fx {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self(self.0 - rhs.0)
    }
}

impl SubAssign for Fx {
    #[inline]
    fn sub_assign(&mut self, rhs: Self) {
        self.0 -= rhs.0;
    }
}

impl Neg for Fx {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self(-self.0)
    }
}

impl Mul for Fx {
    type Output = Self;
    #[inline]
    fn mul(self, rhs: Self) -> Self {
        Self(((self.0 as i128 * rhs.0 as i128) >> Self::FRAC_BITS) as i64)
    }
}

impl Div for Fx {
    type Output = Self;
    #[inline]
    fn div(self, rhs: Self) -> Self {
        debug_assert!(rhs.0 != 0, "Fx division by zero");
        Self((((self.0 as i128) << Self::FRAC_BITS) / (rhs.0 as i128)) as i64)
    }
}

/// Deterministic 2D ground-plane vector (meters in X/Z world coordinates).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Vec2Fx {
    pub x: Fx,
    pub z: Fx,
}

impl Vec2Fx {
    pub const ZERO: Self = Self {
        x: Fx::ZERO,
        z: Fx::ZERO,
    };

    #[inline]
    pub const fn new(x: Fx, z: Fx) -> Self {
        Self { x, z }
    }

    #[inline]
    pub const fn from_ints(x: i64, z: i64) -> Self {
        Self {
            x: Fx::from_int(x),
            z: Fx::from_int(z),
        }
    }

    #[inline]
    pub fn from_f32(x: f32, z: f32) -> Self {
        Self {
            x: Fx::from_f32(x),
            z: Fx::from_f32(z),
        }
    }

    /// Raw squared magnitude in `(raw_units)^2` for overflow-free distance comparisons.
    #[inline]
    pub const fn length_sq_raw(self) -> u128 {
        let x = self.x.0 as i128;
        let z = self.z.0 as i128;
        (x * x + z * z) as u128
    }

    /// Exact deterministic Euclidean length without intermediate overflow.
    #[inline]
    pub fn length(self) -> Fx {
        Fx(self.length_sq_raw().isqrt() as i64)
    }

    /// Normalize vector to unit length, or `ZERO` if length is zero.
    #[inline]
    pub fn normalize_or_zero(self) -> Self {
        let len = self.length();
        if len.0 == 0 {
            Self::ZERO
        } else {
            Self {
                x: self.x / len,
                z: self.z / len,
            }
        }
    }

    #[inline]
    pub fn scale(self, s: Fx) -> Self {
        Self {
            x: self.x * s,
            z: self.z * s,
        }
    }

    #[inline]
    pub fn clamp_length(self, max_len: Fx) -> Self {
        let len = self.length();
        if len > max_len && len.0 > 0 {
            Self {
                x: (self.x * max_len) / len,
                z: (self.z * max_len) / len,
            }
        } else {
            self
        }
    }
}

impl Add for Vec2Fx {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self {
            x: self.x + rhs.x,
            z: self.z + rhs.z,
        }
    }
}

impl AddAssign for Vec2Fx {
    #[inline]
    fn add_assign(&mut self, rhs: Self) {
        self.x += rhs.x;
        self.z += rhs.z;
    }
}

impl Sub for Vec2Fx {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self {
            x: self.x - rhs.x,
            z: self.z - rhs.z,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_fixed_math() {
        let a = Fx::from_int(3);
        let b = Fx::from_int(4);
        assert_eq!(a * b, Fx::from_int(12));
        assert_eq!(Fx::from_int(10) / Fx::from_int(4), Fx::from_ratio(5, 2));
        assert_eq!(Fx::from_int(25).sqrt(), Fx::from_int(5));

        let v = Vec2Fx::new(a, b);
        assert_eq!(v.length(), Fx::from_int(5));
        let n = v.normalize_or_zero();
        assert!((n.x.to_f32() - 0.6).abs() < 1e-4);
        assert!((n.z.to_f32() - 0.8).abs() < 1e-4);
    }
}
