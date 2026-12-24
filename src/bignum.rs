//! Unboxed 16-byte stack `BigNum` primitive `(mantissa: f64, exponent: i64)`.
//!
//! Representation invariant:
//! - Either `mantissa == 0.0 && exponent == 0`, OR
//! - `1.0 <= mantissa.abs() < 10.0` and `mantissa.is_finite()`.
//!
//! Hot-path normalization avoids `libm::log10` and `libm::powi` completely:
//! common `[0.1, 100.0)` multipliers resolve via branch + single multiply, and
//! arbitrary magnitudes use IEEE-754 biased-exponent bit extraction with a
//! 9-entry binary-squaring power-of-10 table.

use core::fmt;

/// Lookup table for `10^-d` (`d = 0..=16`) used in `BigNum::add` without `powi`.
pub const POW10_NEG: [f64; 17] = [
    1e0, 1e-1, 1e-2, 1e-3, 1e-4, 1e-5, 1e-6, 1e-7, 1e-8, 1e-9, 1e-10, 1e-11, 1e-12, 1e-13,
    1e-14, 1e-15, 1e-16,
];

/// Binary-squaring table `[10^1, 10^2, 10^4, ..., 10^256]` (72 bytes, zero libm calls).
const POW10_SQ: [f64; 9] = [1e1, 1e2, 1e4, 1e8, 1e16, 1e32, 1e64, 1e128, 1e256];

/// Computes `10^exp` for `0 <= exp <= 308` using binary exponentiation.
#[inline(always)]
pub fn pow10_pos_u32(mut exp: u32) -> f64 {
    let mut acc = 1.0;
    let mut idx = 0usize;
    while exp != 0 && idx < POW10_SQ.len() {
        if (exp & 1) != 0 {
            acc *= POW10_SQ[idx];
        }
        exp >>= 1;
        idx += 1;
    }
    acc
}

/// Unboxed 16-byte base-10 floating-point value for incremental games.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct BigNum {
    pub mantissa: f64,
    pub exponent: i64,
}

const _: [(); 16] = [(); core::mem::size_of::<BigNum>()];

/// Error returned when a numeric literal cannot be represented as a `BigNum`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BigNumParseError {
    Empty,
    InvalidSyntax,
    MissingExponentDigits,
    ExponentOverflow,
}

impl fmt::Display for BigNumParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("empty numeric literal"),
            Self::InvalidSyntax => f.write_str("invalid numeric literal syntax"),
            Self::MissingExponentDigits => f.write_str("missing digits in scientific exponent"),
            Self::ExponentOverflow => f.write_str("exponent exceeds signed 64-bit range"),
        }
    }
}

impl BigNum {
    pub const ZERO: Self = Self {
        mantissa: 0.0,
        exponent: 0,
    };

    pub const ONE: Self = Self {
        mantissa: 1.0,
        exponent: 0,
    };

    #[inline(always)]
    pub fn from_f64(val: f64) -> Self {
        Self::normalized(val, 0).unwrap_or(Self::ZERO)
    }

    #[inline(always)]
    pub fn to_f64(self) -> f64 {
        if self.mantissa == 0.0 {
            return 0.0;
        }
        if self.exponent > 308 {
            return if self.mantissa.is_sign_negative() { f64::NEG_INFINITY } else { f64::INFINITY };
        }
        if self.exponent < -324 {
            return 0.0;
        }
        self.mantissa * 10.0_f64.powi(self.exponent as i32)
    }

    /// Creates a normalized `BigNum` without calling `libm::log10` or `libm::powi`.
    #[inline(always)]
    pub fn normalized(mut mantissa: f64, mut exponent: i64) -> Result<Self, BigNumParseError> {
        if mantissa == 0.0 || !mantissa.is_finite() {
            return if mantissa == 0.0 {
                Ok(Self::ZERO)
            } else {
                Err(BigNumParseError::ExponentOverflow)
            };
        }

        let abs = mantissa.abs();
        // Fast path: already normalized `[1.0, 10.0)`.
        if (1.0..10.0).contains(&abs) {
            return Ok(Self { mantissa, exponent });
        }
        // Hot-path multipliers `[10.0, 100.0)` and `[0.1, 1.0)`.
        if (10.0..100.0).contains(&abs) {
            mantissa *= 0.1;
            exponent = exponent
                .checked_add(1)
                .ok_or(BigNumParseError::ExponentOverflow)?;
            if mantissa.abs() >= 10.0 {
                mantissa *= 0.1;
                exponent = exponent
                    .checked_add(1)
                    .ok_or(BigNumParseError::ExponentOverflow)?;
            }
            return Ok(Self { mantissa, exponent });
        }
        if (0.1..1.0).contains(&abs) {
            mantissa *= 10.0;
            exponent = exponent
                .checked_sub(1)
                .ok_or(BigNumParseError::ExponentOverflow)?;
            if mantissa.abs() < 1.0 {
                mantissa *= 10.0;
                exponent = exponent
                    .checked_sub(1)
                    .ok_or(BigNumParseError::ExponentOverflow)?;
            }
            return Ok(Self { mantissa, exponent });
        }

        // Pre-scale IEEE-754 subnormals (`< f64::MIN_POSITIVE`) into normal range.
        if abs < f64::MIN_POSITIVE {
            mantissa *= 1e100;
            exponent = exponent
                .checked_sub(100)
                .ok_or(BigNumParseError::ExponentOverflow)?;
        }

        // Bit-level exponent extraction: est ≈ floor(exp2 * log10(2)) via integer shift.
        let biased = ((mantissa.abs().to_bits() >> 52) & 0x7ff) as i32;
        let exp2 = (biased - 1023) as i64;
        let est = (exp2 * 1_262_611) >> 22;

        if est > 0 {
            let mut rem = est as u32;
            if rem > 308 {
                mantissa /= pow10_pos_u32(154);
                rem -= 154;
            }
            mantissa /= pow10_pos_u32(rem);
        } else if est < 0 {
            let mut rem = (-est) as u32;
            if rem > 308 {
                mantissa *= pow10_pos_u32(154);
                rem -= 154;
            }
            mantissa *= pow10_pos_u32(rem);
        }
        exponent = exponent
            .checked_add(est)
            .ok_or(BigNumParseError::ExponentOverflow)?;

        // At most 1-2 correction steps because the fixed-point log10(2) estimate is within ±1.
        while mantissa.abs() >= 10.0 {
            mantissa *= 0.1;
            exponent = exponent
                .checked_add(1)
                .ok_or(BigNumParseError::ExponentOverflow)?;
        }
        while mantissa.abs() < 1.0 {
            mantissa *= 10.0;
            exponent = exponent
                .checked_sub(1)
                .ok_or(BigNumParseError::ExponentOverflow)?;
        }

        Ok(Self { mantissa, exponent })
    }

    /// Parses an unsigned decimal / scientific literal slice into a normalized `BigNum`
    /// with zero heap allocations. Underscore separators (`1_000_000`) are permitted.
    pub fn parse_bytes(bytes: &[u8]) -> Result<Self, BigNumParseError> {
        if bytes.is_empty() {
            return Err(BigNumParseError::Empty);
        }

        // Accumulate up to 17 significant decimal digits in an integer (fits in u64 with headroom).
        const MAX_SIG_DIGITS: u32 = 17;

        let mut i = 0usize;
        let mut saw_digit = false;
        let mut saw_dot = false;
        let mut sig: u64 = 0;
        let mut sig_digits: u32 = 0;
        let mut lead_exp: i64 = 0;
        let mut int_digits_before_first_nonzero = false;
        let mut seen_nonzero = false;
        let mut frac_leading_zeros: i64 = 0;

        while i < bytes.len() {
            let b = bytes[i];
            match b {
                b'_' => {
                    i += 1;
                }
                b'.' => {
                    if saw_dot {
                        return Err(BigNumParseError::InvalidSyntax);
                    }
                    saw_dot = true;
                    i += 1;
                }
                b'0'..=b'9' => {
                    saw_digit = true;
                    let d = (b - b'0') as u64;
                    if !seen_nonzero {
                        if d == 0 {
                            if saw_dot {
                                frac_leading_zeros = frac_leading_zeros
                                    .checked_add(1)
                                    .ok_or(BigNumParseError::ExponentOverflow)?;
                            }
                        } else {
                            seen_nonzero = true;
                            sig = d;
                            sig_digits = 1;
                            if saw_dot {
                                lead_exp = -frac_leading_zeros - 1;
                            } else {
                                int_digits_before_first_nonzero = true;
                                lead_exp = 0;
                            }
                        }
                    } else {
                        if int_digits_before_first_nonzero && !saw_dot {
                            lead_exp = lead_exp
                                .checked_add(1)
                                .ok_or(BigNumParseError::ExponentOverflow)?;
                        }
                        if sig_digits < MAX_SIG_DIGITS {
                            sig = sig * 10 + d;
                            sig_digits += 1;
                        } else if sig_digits == MAX_SIG_DIGITS {
                            if d >= 5 {
                                sig += 1;
                                if sig == 100_000_000_000_000_000 {
                                    sig /= 10;
                                    lead_exp = lead_exp
                                        .checked_add(1)
                                        .ok_or(BigNumParseError::ExponentOverflow)?;
                                }
                            }
                            sig_digits += 1;
                        }
                    }
                    i += 1;
                }
                b'e' | b'E' => {
                    i += 1;
                    break;
                }
                _ => return Err(BigNumParseError::InvalidSyntax),
            }
        }

        if !saw_digit {
            return Err(BigNumParseError::InvalidSyntax);
        }

        let mut explicit_exp: i64 = 0;
        if i > 0 && (bytes[i - 1] == b'e' || bytes[i - 1] == b'E') {
            let mut neg = false;
            if i < bytes.len() {
                if bytes[i] == b'-' {
                    neg = true;
                    i += 1;
                } else if bytes[i] == b'+' {
                    i += 1;
                }
            }

            let mut exp_digits = 0usize;
            while i < bytes.len() {
                let b = bytes[i];
                match b {
                    b'_' => i += 1,
                    b'0'..=b'9' => {
                        exp_digits += 1;
                        let d = (b - b'0') as i64;
                        if neg {
                            explicit_exp = explicit_exp
                                .checked_mul(10)
                                .and_then(|v| v.checked_sub(d))
                                .ok_or(BigNumParseError::ExponentOverflow)?;
                        } else {
                            explicit_exp = explicit_exp
                                .checked_mul(10)
                                .and_then(|v| v.checked_add(d))
                                .ok_or(BigNumParseError::ExponentOverflow)?;
                        }
                        i += 1;
                    }
                    _ => return Err(BigNumParseError::InvalidSyntax),
                }
            }

            if exp_digits == 0 {
                return Err(BigNumParseError::MissingExponentDigits);
            }
        }

        if !seen_nonzero {
            return Ok(Self::ZERO);
        }

        let stored_digits = sig_digits.min(MAX_SIG_DIGITS);
        let scale_pow = (stored_digits - 1) as usize;
        let mantissa = (sig as f64) * POW10_NEG[scale_pow];
        let total_exp = lead_exp
            .checked_add(explicit_exp)
            .ok_or(BigNumParseError::ExponentOverflow)?;

        Self::normalized(mantissa, total_exp)
    }

    #[inline]
    pub fn parse_str(s: &str) -> Result<Self, BigNumParseError> {
        Self::parse_bytes(s.as_bytes())
    }

    /// Applies diminishing-returns power softcap when `self > start`:
    /// `start * (self / start) ^ power` via exponent scaling with zero heap allocation.
    #[inline(always)]
    pub fn softcap(self, start: Self, power: Self) -> Self {
        if self.mantissa <= 0.0 || start.mantissa <= 0.0 {
            return self;
        }
        let gt = if self.exponent != start.exponent {
            self.exponent > start.exponent
        } else {
            self.mantissa > start.mantissa
        };
        if !gt {
            return self;
        }
        let p = if power.exponent >= 0 && power.exponent <= 16 {
            power.mantissa * pow10_pos_u32(power.exponent as u32)
        } else if power.exponent < 0 && power.exponent >= -16 {
            power.mantissa * POW10_NEG[(-power.exponent) as usize]
        } else {
            0.0
        };
        let log_self = self.mantissa.log10() + self.exponent as f64;
        let log_start = start.mantissa.log10() + start.exponent as f64;
        let log_res = log_start + (log_self - log_start) * p;
        let exp = log_res.floor();
        let frac = log_res - exp;
        Self::normalized(10_f64.powf(frac), exp as i64).unwrap_or(self)
    }

    /// Formats this `BigNum` into a caller-owned 32-byte stack buffer with zero heap allocation.
    pub fn format_stack<'a>(&self, mode: Notation, buf: &'a mut [u8; 32]) -> &'a str {
        let mut w = StackBuf { buf, len: 0 };
        if self.mantissa == 0.0 || !self.mantissa.is_finite() {
            let _ = w.write_str("0");
            let n = w.len;
            return core::str::from_utf8(&buf[..n]).unwrap_or("0");
        }
        let neg = self.mantissa < 0.0;
        let abs_m = self.mantissa.abs();
        let e = self.exponent;

        if neg {
            let _ = w.write_str("-");
        }

        // Small readable values in [0.001, 1000) except Logarithmic mode when >= 1.
        if mode != Notation::Logarithmic && (-2..3).contains(&e) {
            let val = if e >= 0 {
                abs_m * pow10_pos_u32(e as u32)
            } else {
                abs_m * POW10_NEG[(-e) as usize]
            };
            if val >= 100.0 {
                let _ = write!(w, "{val:.0}");
            } else if (val - val.round()).abs() < 1e-6 {
                let _ = write!(w, "{:.0}", val.round());
            } else {
                let _ = write!(w, "{val:.2}");
            }
            let n = w.len;
            return core::str::from_utf8(&buf[..n]).unwrap_or("0");
        }

        match mode {
            Notation::Scientific => {
                let _ = write!(w, "{abs_m:.2}e{e}");
            }
            Notation::Engineering => {
                let rem = e.rem_euclid(3);
                let eng_e = e - rem;
                let eng_m = abs_m * pow10_pos_u32(rem as u32);
                if eng_m >= 100.0 {
                    let _ = write!(w, "{eng_m:.1}e{eng_e}");
                } else {
                    let _ = write!(w, "{eng_m:.2}e{eng_e}");
                }
            }
            Notation::Logarithmic => {
                let log10_v = abs_m.log10() + e as f64;
                if log10_v < 0.0 && e > -3 {
                    let val = abs_m * POW10_NEG[(-e) as usize];
                    let _ = write!(w, "{val:.2}");
                } else {
                    let _ = write!(w, "e{log10_v:.2}");
                }
            }
            Notation::Standard => {
                if e < 3 {
                    let val = if e >= 0 {
                        abs_m * pow10_pos_u32(e as u32)
                    } else {
                        abs_m * POW10_NEG[(-e) as usize]
                    };
                    let _ = write!(w, "{val:.2}");
                } else if e < 3003 {
                    let rem = e.rem_euclid(3);
                    let group = (e / 3) as usize; // 1 => K, 2 => M, ..., 10 => Dc
                    let scaled = abs_m * pow10_pos_u32(rem as u32);
                    let _ = write!(w, "{scaled:.2}");
                    const NAMED: [&str; 10] =
                        ["K", "M", "B", "T", "Qa", "Qi", "Sx", "Sp", "Oc", "No"];
                    if group >= 1 && group <= NAMED.len() {
                        let _ = w.write_str(NAMED[group - 1]);
                    } else if group == 11 {
                        let _ = w.write_str("Dc");
                    } else {
                        // Algorithmic two-letter suffix AA..ZZ covering groups 12..=687 (up to 1e3003).
                        let idx = group.saturating_sub(12);
                        if idx < 26 * 26 {
                            let c1 = b'A' + ((idx / 26) as u8);
                            let c2 = b'A' + ((idx % 26) as u8);
                            let pair = [c1, c2];
                            let _ = w.write_str(core::str::from_utf8(&pair).unwrap_or("??"));
                        } else {
                            // Beyond ZZ, fall back to Scientific inside the same stack buffer.
                            let idx3 = idx - 26 * 26;
                            if idx3 < 26 * 26 * 26 {
                                let c1 = b'A' + ((idx3 / (26 * 26)) as u8);
                                let c2 = b'A' + (((idx3 / 26) % 26) as u8);
                                let c3 = b'A' + ((idx3 % 26) as u8);
                                let triple = [c1, c2, c3];
                                let _ = w.write_str(core::str::from_utf8(&triple).unwrap_or("???"));
                            } else {
                                w.len = 0;
                                if neg {
                                    let _ = w.write_str("-");
                                }
                                let _ = write!(w, "{abs_m:.2}e{e}");
                            }
                        }
                    }
                } else {
                    let _ = write!(w, "{abs_m:.2}e{e}");
                }
            }
        }
        let n = w.len;
        core::str::from_utf8(&buf[..n]).unwrap_or("0")
    }
}

use core::fmt::Write as _;

/// Number display notation for zero-allocation stack formatting.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Notation {
    #[default]
    Standard,
    Scientific,
    Engineering,
    Logarithmic,
}

struct StackBuf<'a> {
    buf: &'a mut [u8; 32],
    len: usize,
}

impl<'a> fmt::Write for StackBuf<'a> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let bytes = s.as_bytes();
        let avail = self.buf.len().saturating_sub(self.len);
        let n = bytes.len().min(avail);
        self.buf[self.len..self.len + n].copy_from_slice(&bytes[..n]);
        self.len += n;
        Ok(())
    }
}

impl fmt::Display for BigNum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.mantissa == 0.0 {
            return f.write_str("0");
        }
        if (-3..=6).contains(&self.exponent) {
            let val = if self.exponent >= 0 {
                self.mantissa * pow10_pos_u32(self.exponent as u32)
            } else {
                self.mantissa * POW10_NEG[(-self.exponent) as usize]
            };
            if val.fract() == 0.0 {
                write!(f, "{}", val as i64)
            } else {
                write!(f, "{val}")
            }
        } else {
            write!(f, "{}e{}", self.mantissa, self.exponent)
        }
    }
}
