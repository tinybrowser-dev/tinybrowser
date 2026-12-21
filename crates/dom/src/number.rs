// https://tc39.es/ecma262/#sec-ecmascript-language-types-number-type
// https://tc39.es/ecma262/#sec-number.max_safe_integer

const EXACT_LIMIT: i128 = 1 << 53;
const FRACTION_BITS: u64 = (1 << 52) - 1;
const EXPONENT_BIAS: i64 = 1075;

#[must_use]
pub fn integer_to_f64(value: i128) -> Option<f64> {
    if value.abs() > EXACT_LIMIT {
        return None;
    }
    let high = i32::try_from(value >> 32).ok()?;
    let low = u32::try_from(value & 0xffff_ffff).ok()?;
    Some(f64::from(high) * 4_294_967_296.0 + f64::from(low))
}

#[must_use]
pub fn f64_to_integer(value: f64) -> Option<i128> {
    if !value.is_finite() || value.fract() != 0.0 || value.abs() > 9_007_199_254_740_992.0 {
        return None;
    }
    let bits = value.to_bits();
    let biased = i64::try_from((bits >> 52) & 0x7ff).ok()?;
    if biased == 0 {
        return Some(0);
    }
    let mantissa = i128::from((bits & FRACTION_BITS) | (1 << 52));
    let shift = biased - EXPONENT_BIAS;
    let magnitude = if shift >= 0 {
        mantissa << shift
    } else {
        mantissa >> shift.unsigned_abs()
    };
    Some(if value.is_sign_negative() {
        -magnitude
    } else {
        magnitude
    })
}

#[must_use]
pub fn saturating_u32(value: f64) -> u32 {
    if value.is_nan() {
        return 0;
    }
    let clamped = value.round().clamp(0.0, f64::from(u32::MAX));
    f64_to_integer(clamped)
        .and_then(|integer| u32::try_from(integer).ok())
        .unwrap_or(0)
}

// https://webidl.spec.whatwg.org/#js-float
#[expect(
    clippy::cast_possible_truncation,
    reason = "narrowing f64 to f32 rounds to nearest, ties to even, which is the WebIDL float conversion"
)]
#[must_use]
pub fn f64_to_f32(value: f64) -> f32 {
    value as f32
}

#[cfg(test)]
mod tests {
    use super::{f64_to_integer, integer_to_f64, saturating_u32};

    #[test]
    fn integers_cross_to_f64_exactly_inside_the_safe_range() {
        for value in [0_i128, 1, -1, 86_400_000, 1 << 40, -(1 << 53), 1 << 53] {
            let float = integer_to_f64(value).expect("in range");
            assert_eq!(f64_to_integer(float), Some(value), "{value}");
        }
        assert_eq!(integer_to_f64((1 << 53) + 1), None);
        assert_eq!(integer_to_f64(-(1 << 53) - 1), None);
    }

    #[test]
    fn only_integral_finite_f64_values_become_integers() {
        assert_eq!(f64_to_integer(-0.0), Some(0));
        assert_eq!(f64_to_integer(12_345.0), Some(12_345));
        assert_eq!(f64_to_integer(-7.0), Some(-7));
        assert_eq!(f64_to_integer(0.5), None);
        assert_eq!(f64_to_integer(f64::NAN), None);
        assert_eq!(f64_to_integer(f64::INFINITY), None);
        assert_eq!(f64_to_integer(9_007_199_254_740_994.0), None);
    }

    #[test]
    fn device_pixels_round_and_saturate() {
        assert_eq!(saturating_u32(1599.5), 1600);
        assert_eq!(saturating_u32(-3.0), 0);
        assert_eq!(saturating_u32(f64::NAN), 0);
        assert_eq!(saturating_u32(1e12), u32::MAX);
    }
}
