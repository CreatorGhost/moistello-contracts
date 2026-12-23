//! 6-decimal fixed-point helpers.
//!
//! Every operation is checked and returns a typed [`MathError`] instead of
//! wrapping, clamping or panicking:
//! * [`MathError::Overflow`] when the result does not fit in `i128`;
//! * [`MathError::DivisionByZero`] for a zero divisor.
//!
//! Products and quotients use a 256-bit intermediate (see
//! [`crate::math::mul_div`]), so large operands succeed whenever the result
//! itself fits.

use crate::math::{mul_div, MathError};

pub struct FixedPointMath;

impl FixedPointMath {
    pub const SCALE: i128 = 1_000_000; // 6 decimal places
    pub const MAX_VALUE: i128 = i128::MAX / Self::SCALE;

    /// `a * b / SCALE`, truncated toward zero.
    pub fn multiply(a: i128, b: i128) -> Result<i128, MathError> {
        mul_div(a, b, Self::SCALE)
    }

    /// `numerator * SCALE / denominator`, truncated toward zero.
    pub fn divide(numerator: i128, denominator: i128) -> Result<i128, MathError> {
        mul_div(numerator, Self::SCALE, denominator)
    }

    /// Fee on `amount` (a fixed-point value) at `fee_rate_bps` basis points.
    ///
    /// Multiplies before dividing; the previous `bps / 10_000` integer
    /// division made every rate below 100% a zero fee.
    pub fn apply_fee_rate(amount: i128, fee_rate_bps: u32) -> Result<i128, MathError> {
        mul_div(amount, fee_rate_bps as i128, 10_000)
    }

    pub fn clamp_to_i128_range(value: i128) -> i128 {
        value.clamp(-Self::MAX_VALUE, Self::MAX_VALUE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: i128 = FixedPointMath::SCALE;

    #[test]
    fn multiply_happy_path_and_signs() {
        assert_eq!(FixedPointMath::multiply(2 * ONE, 3 * ONE), Ok(6 * ONE));
        assert_eq!(FixedPointMath::multiply(0, 999_999), Ok(0));
        assert_eq!(FixedPointMath::multiply(-100 * ONE, ONE / 2), Ok(-50 * ONE));
        assert_eq!(FixedPointMath::multiply(-ONE, -ONE), Ok(ONE));
    }

    #[test]
    fn multiply_large_operands_whose_result_fits() {
        // a * b overflows i128, a * b / SCALE does not.
        let a = i128::MAX / 2;
        assert_eq!(FixedPointMath::multiply(a, 2 * ONE), Ok(a * 2));
        assert_eq!(FixedPointMath::multiply(i128::MAX, ONE), Ok(i128::MAX));
        assert_eq!(FixedPointMath::multiply(i128::MIN, ONE), Ok(i128::MIN));
    }

    #[test]
    fn multiply_overflow_is_typed_error_not_wrap_or_panic() {
        assert_eq!(FixedPointMath::multiply(i128::MAX, 2 * ONE), Err(MathError::Overflow));
        assert_eq!(FixedPointMath::multiply(i128::MIN, 2 * ONE), Err(MathError::Overflow));
        // abs() of i128::MIN used to panic in the old bound check.
        assert_eq!(FixedPointMath::multiply(i128::MIN, -ONE), Err(MathError::Overflow));
        assert_eq!(FixedPointMath::multiply(i128::MAX, i128::MAX), Err(MathError::Overflow));
    }

    #[test]
    fn divide_happy_path_and_errors() {
        assert_eq!(FixedPointMath::divide(ONE, 4 * ONE), Ok(ONE / 4));
        assert_eq!(FixedPointMath::divide(-6 * ONE, 3 * ONE), Ok(-2 * ONE));
        assert_eq!(FixedPointMath::divide(100, 0), Err(MathError::DivisionByZero));
        assert_eq!(FixedPointMath::divide(i128::MAX, ONE), Ok(i128::MAX));
        assert_eq!(FixedPointMath::divide(i128::MAX, 1), Err(MathError::Overflow));
        assert_eq!(FixedPointMath::divide(i128::MIN, -ONE), Err(MathError::Overflow));
    }

    #[test]
    fn fee_rate_is_not_truncated_to_zero() {
        assert_eq!(FixedPointMath::apply_fee_rate(1_000_000 * ONE, 50), Ok(5_000 * ONE));
        assert_eq!(FixedPointMath::apply_fee_rate(ONE, 10_000), Ok(ONE));
        assert_eq!(FixedPointMath::apply_fee_rate(ONE, 0), Ok(0));
        assert_eq!(FixedPointMath::apply_fee_rate(i128::MAX, u32::MAX), Err(MathError::Overflow));
    }

    #[test]
    fn clamp_bounds() {
        let m = FixedPointMath::MAX_VALUE;
        assert_eq!(FixedPointMath::clamp_to_i128_range(i128::MAX), m);
        assert_eq!(FixedPointMath::clamp_to_i128_range(i128::MIN), -m);
        assert_eq!(FixedPointMath::clamp_to_i128_range(5), 5);
    }
}
