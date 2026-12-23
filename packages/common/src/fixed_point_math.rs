use soroban_sdk::Env;

pub struct FixedPointMath;

impl FixedPointMath {
    const SCALE: i128 = 1_000_000; // 6 decimal places
    const MAX_VALUE: i128 = i128::MAX / Self::SCALE;

    pub fn multiply(a: i128, b: i128) -> Result<i128, &'static str> {
        // Check bounds
        if a.abs() > Self::MAX_VALUE || b.abs() > Self::MAX_VALUE {
            return Err("Value exceeds maximum fixed-point range");
        }

        // Check for overflow during multiplication
        let result = a
            .checked_mul(b)
            .ok_or("Multiplication overflow")?
            .checked_div(Self::SCALE)
            .ok_or("Division overflow")?;

        Ok(result)
    }

    pub fn divide(numerator: i128, denominator: i128) -> Result<i128, &'static str> {
        if denominator == 0 {
            return Err("Division by zero");
        }

        // Check bounds
        if numerator.abs() > Self::MAX_VALUE {
            return Err("Numerator exceeds maximum fixed-point range");
        }

        let result = numerator
            .checked_mul(Self::SCALE)
            .ok_or("Multiplication overflow")?
            .checked_div(denominator)
            .ok_or("Division overflow")?;

        Ok(result)
    }

    pub fn apply_fee_rate(amount: i128, fee_rate_bps: u32) -> Result<i128, &'static str> {
        let fee_rate = (fee_rate_bps as i128) / 10_000; // Convert basis points
        Self::multiply(amount, fee_rate)
    }

    pub fn clamp_to_i128_range(value: i128) -> i128 {
        if value > Self::MAX_VALUE {
            Self::MAX_VALUE
        } else if value < -Self::MAX_VALUE {
            -Self::MAX_VALUE
        } else {
            value
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_multiply_boundaries() {
        // Edge case: maximum safe values
        let _ = FixedPointMath::multiply(1_000_000, 1_000_000);

        // Edge case: zero
        assert_eq!(FixedPointMath::multiply(0, 999_999).unwrap(), 0);

        // Edge case: negative values
        let _ = FixedPointMath::multiply(-100, 100);
    }

    #[test]
    fn test_divide_by_zero() {
        assert!(FixedPointMath::divide(100, 0).is_err());
    }

    #[test]
    fn test_fee_calculation() {
        let _ = FixedPointMath::apply_fee_rate(1_000_000, 50); // 0.5% fee
    }
}
