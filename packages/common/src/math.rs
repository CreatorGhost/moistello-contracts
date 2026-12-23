use soroban_sdk::contracterror;

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MathError {
    Overflow = 1,
    Underflow = 2,
    DivisionByZero = 3,
}
// ── Primitive checked arithmetic ─────────────────────────────────────────────

pub fn safe_add(a: i128, b: i128) -> Result<i128, MathError> {
    a.checked_add(b).ok_or(MathError::Overflow)
}

pub fn safe_sub(a: i128, b: i128) -> Result<i128, MathError> {
    a.checked_sub(b).ok_or(MathError::Underflow)
}

pub fn safe_mul(a: i128, b: i128) -> Result<i128, MathError> {
    a.checked_mul(b).ok_or(MathError::Overflow)
}

pub fn safe_div(a: i128, b: i128) -> Result<i128, MathError> {
    if b == 0 {
        return Err(MathError::DivisionByZero);
    }
    a.checked_div(b).ok_or(MathError::Overflow)
}

pub fn calculate_percentage(amount: i128, bps: i128) -> Result<i128, MathError> {
    if bps < 0 || bps > 10_000 {
        return Err(MathError::Overflow);
    }
    safe_div(safe_mul(amount, bps)?, 10_000)
}

pub fn apply_fee(amount: i128, fee_bps: i128) -> Result<(i128, i128), MathError> {
    let fee = calculate_percentage(amount, fee_bps)?;
    Ok((safe_sub(amount, fee)?, fee))
}
pub fn calculate_penalty(amount: i128, penalty_bps: i128) -> Result<i128, MathError> {
    calculate_percentage(amount, penalty_bps)
}

// ── Fixed-point arithmetic: 7 decimal places ─────────────────────────────────

/// The fixed-point scalar: 10^7.  All financial values are stored and
/// manipulated as integer multiples of this constant so that 1.0 is
/// represented as 10_000_000, matching Stellar's standard 7-decimal
/// precision for stroops-equivalent amounts.
pub const SCALAR: i128 = 10_000_000;

/// Adds two fixed-point values.
///
/// Both `a` and `b` must already be in fixed-point representation
/// (i.e. scaled by `SCALAR`).  Returns `MathError::Overflow` if the result
/// would overflow `i128`.
pub fn fp_add(a: i128, b: i128) -> Result<i128, MathError> {
    a.checked_add(b).ok_or(MathError::Overflow)
}

/// Subtracts `b` from `a` in fixed-point.
///
/// Returns `MathError::Underflow` if the result would underflow `i128`.
pub fn fp_sub(a: i128, b: i128) -> Result<i128, MathError> {
    a.checked_sub(b).ok_or(MathError::Underflow)
}

/// Computes `a * b / d` with a 256-bit intermediate product, truncating
/// toward zero (same rounding as `i128::checked_div`).
///
/// The fast path stays in `i128`; only when `a * b` does not fit is the
/// product widened, so large operands whose *result* fits no longer fail.
///
/// # Errors
/// * [`MathError::DivisionByZero`] when `d == 0`.
/// * [`MathError::Overflow`] when the final quotient does not fit in `i128`.
///   The value is never wrapped or clamped.
pub fn mul_div(a: i128, b: i128, d: i128) -> Result<i128, MathError> {
    if d == 0 {
        return Err(MathError::DivisionByZero);
    }
    if let Some(p) = a.checked_mul(b) {
        return p.checked_div(d).ok_or(MathError::Overflow);
    }
    let negative = (a < 0) ^ (b < 0) ^ (d < 0);
    let (hi, lo) = wide_mul(a.unsigned_abs(), b.unsigned_abs());
    let q = wide_div(hi, lo, d.unsigned_abs()).ok_or(MathError::Overflow)?;
    if negative {
        if q > i128::MAX as u128 + 1 {
            return Err(MathError::Overflow);
        }
        Ok((q as i128).wrapping_neg())
    } else {
        i128::try_from(q).map_err(|_| MathError::Overflow)
    }
}

/// Full 128x128 -> 256-bit unsigned product as `(hi, lo)`.
fn wide_mul(a: u128, b: u128) -> (u128, u128) {
    const MASK: u128 = u64::MAX as u128;
    let (a_hi, a_lo) = (a >> 64, a & MASK);
    let (b_hi, b_lo) = (b >> 64, b & MASK);
    let ll = a_lo * b_lo;
    let lh = a_lo * b_hi;
    let hl = a_hi * b_lo;
    let hh = a_hi * b_hi;
    let mid = (ll >> 64) + (lh & MASK) + (hl & MASK);
    let lo = (ll & MASK) | (mid << 64);
    let hi = hh + (lh >> 64) + (hl >> 64) + (mid >> 64);
    (hi, lo)
}

/// Divides the 256-bit value `(hi, lo)` by `d`, returning
/// `(quotient, remainder)`; `None` if `d == 0` or the quotient does not fit
/// in `u128` (i.e. `hi >= d`).
fn wide_div_rem(hi: u128, lo: u128, d: u128) -> Option<(u128, u128)> {
    if d == 0 || hi >= d {
        return None;
    }
    let mut rem = hi;
    let mut q: u128 = 0;
    for i in (0..128).rev() {
        let carry = rem >> 127;
        rem = (rem << 1) | ((lo >> i) & 1);
        q <<= 1;
        if carry == 1 || rem >= d {
            rem = rem.wrapping_sub(d);
            q |= 1;
        }
    }
    Some((q, rem))
}

fn wide_div(hi: u128, lo: u128, d: u128) -> Option<u128> {
    wide_div_rem(hi, lo, d).map(|(q, _)| q)
}

/// `floor(a * b / d)` for unsigned values with a 256-bit intermediate.
/// `None` when `d == 0` or the quotient does not fit in `u128`; never wraps.
pub fn mul_div_floor(a: u128, b: u128, d: u128) -> Option<u128> {
    let (hi, lo) = wide_mul(a, b);
    wide_div_rem(hi, lo, d).map(|(q, _)| q)
}

/// `ceil(a * b / d)` for unsigned values with a 256-bit intermediate.
/// `None` when `d == 0` or the rounded-up quotient does not fit in `u128`.
pub fn mul_div_ceil(a: u128, b: u128, d: u128) -> Option<u128> {
    let (hi, lo) = wide_mul(a, b);
    let (q, rem) = wide_div_rem(hi, lo, d)?;
    if rem == 0 {
        Some(q)
    } else {
        q.checked_add(1)
    }
}

/// Multiplies two fixed-point values and re-scales by `SCALAR`.
///
/// Computed as `a * b / SCALAR` with a 256-bit intermediate (see
/// [`mul_div`]), so the product of two large values succeeds whenever the
/// re-scaled result fits in `i128`.  Returns `MathError::Overflow` (never a
/// wrapped or clamped value) when the result itself does not fit.
pub fn fp_mul(a: i128, b: i128) -> Result<i128, MathError> {
    mul_div(a, b, SCALAR)
}

/// Divides `a` by `b` in fixed-point.
///
/// Pre-scales `a` by `SCALAR` before dividing so that the quotient is
/// expressed in the same fixed-point domain.  Returns
/// `MathError::DivisionByZero` when `b == 0` and `MathError::Overflow` if the
/// quotient does not fit in `i128` (the pre-scaled numerator is widened, so
/// it alone no longer causes a spurious overflow).
pub fn fp_div(a: i128, b: i128) -> Result<i128, MathError> {
    mul_div(a, SCALAR, b)
}

// ── Shares / proportional distribution ───────────────────────────────────────

/// Converts a member's individual shares into a proportional token amount from
/// a pool.
///
/// # Arguments
/// * `member_shares` – the number of shares attributed to the member (must be ≥ 0)
/// * `total_shares`  – the total shares outstanding across all members
/// * `pool_amount`   – the total token amount to be distributed
///
/// # Errors
/// Returns [`MathError::DivisionByZero`] when `total_shares` is zero (pool has
/// no share-holders), preventing a panic inside the contract host.
/// Returns [`MathError::Overflow`] / [`MathError::Underflow`] on arithmetic
/// overflow / underflow in intermediate computations.
pub fn convert_shares(
    member_shares: i128,
    total_shares: i128,
    pool_amount: i128,
) -> Result<i128, MathError> {
    // Guard: total_shares == 0 would cause a division-by-zero panic on-chain.
    // This can happen when a vault or pool loses all members due to a rounding
    // edge case.  Returning a typed error lets the caller handle this gracefully
    // instead of trapping the entire host execution.
    if total_shares == 0 {
        return Err(MathError::DivisionByZero);
    }
    // member_payout = (member_shares * pool_amount) / total_shares
    // Multiplication is performed first to preserve precision; overflow is
    // checked explicitly via safe_mul.
    let numerator = safe_mul(member_shares, pool_amount)?;
    safe_div(numerator, total_shares)
}

// ── Integer square root ──────────────────────────────────────────────────────

/// Integer square root: the largest `x` such that `x * x <= n`.
///
/// Used by the quadratic-voting weight in the circle contract (issue #330):
/// a member's influence grows with the square root of their voting power, so a
/// 100x power advantage only buys 10x the influence. The implementation is
/// Newton's method carried out entirely in `u128`; the invariant
/// `y <= ceil(sqrt(n))` means no intermediate value is ever squared, so the
/// function cannot overflow and always terminates in O(log log n) iterations.
///
/// Returns `0` for `0` and `1` for `1`.
pub fn isqrt(n: u128) -> u128 {
    if n < 2 {
        return n;
    }
    let mut x: u128 = n;
    // Initial guess: ceil(n / 2). Written without `n + 1` so it cannot overflow
    // for `n == u128::MAX`, and small enough that `n == 2` still converges to 1
    // (the naive `n / 2 + 1` guess stops one step short there).
    let mut y: u128 = (n >> 1) + (n & 1);
    while y < x {
        x = y;
        y = (x + n / x) >> 1;
    }
    x
}

// ── Unit tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod isqrt_tests {
    use super::*;

    #[test]
    fn isqrt_small_values() {
        assert_eq!(isqrt(0), 0);
        assert_eq!(isqrt(1), 1);
        assert_eq!(isqrt(2), 1);
        assert_eq!(isqrt(3), 1);
        assert_eq!(isqrt(4), 2);
        assert_eq!(isqrt(8), 2);
        assert_eq!(isqrt(9), 3);
        assert_eq!(isqrt(10), 3);
        assert_eq!(isqrt(15), 3);
        assert_eq!(isqrt(16), 4);
    }

    #[test]
    fn isqrt_is_floor_of_square_root() {
        for k in 0u128..1000 {
            let root = isqrt(k * k);
            assert_eq!(root, k);
            // (k+1)^2 - 1 still floors to k
            assert_eq!(isqrt(k * k + 2 * k), k);
        }
    }

    #[test]
    fn isqrt_perfect_square_plus_one_rounds_down() {
        let k = 1_000_000u128;
        assert_eq!(isqrt(k * k), k);
        assert_eq!(isqrt(k * k + 1), k);
    }

    #[test]
    fn isqrt_boundary_values() {
        assert_eq!(isqrt(u128::MAX), (1u128 << 64) - 1);
        assert_eq!(isqrt(1u128 << 126), 1u128 << 63);
    }

    #[test]
    fn isqrt_quadratic_voting_example() {
        // 100x voting power buys 10x weight — the core quadratic-voting claim.
        assert_eq!(isqrt(100), 10);
        assert_eq!(isqrt(10_000), 100);
        assert_eq!(isqrt(1_000_000), 1_000);
    }
}

#[cfg(test)]
mod fp_tests {
    use super::*;

    // ── fp_add ────────────────────────────────────────────────────────────────

    #[test]
    fn fp_add_happy_path() {
        // 1.5000000 + 2.5000000 = 4.0000000
        assert_eq!(fp_add(15_000_000, 25_000_000), Ok(40_000_000));
    }

    #[test]
    fn fp_add_zero_identity() {
        assert_eq!(fp_add(0, 0), Ok(0));
        assert_eq!(fp_add(SCALAR, 0), Ok(SCALAR));
        assert_eq!(fp_add(0, SCALAR), Ok(SCALAR));
    }

    #[test]
    fn fp_add_negative_values() {
        // (-1.0) + 3.0 = 2.0
        assert_eq!(fp_add(-SCALAR, 3 * SCALAR), Ok(2 * SCALAR));
    }

    #[test]
    fn fp_add_overflow_returns_error() {
        assert_eq!(fp_add(i128::MAX, 1), Err(MathError::Overflow));
    }

    #[test]
    fn fp_add_max_negative_overflow() {
        assert_eq!(fp_add(i128::MIN, -1), Err(MathError::Overflow));
    }

    // ── fp_sub ────────────────────────────────────────────────────────────────

    #[test]
    fn fp_sub_happy_path() {
        // 5.0000000 - 3.0000000 = 2.0000000
        assert_eq!(fp_sub(5 * SCALAR, 3 * SCALAR), Ok(2 * SCALAR));
    }

    #[test]
    fn fp_sub_zero_identity() {
        assert_eq!(fp_sub(SCALAR, 0), Ok(SCALAR));
        assert_eq!(fp_sub(0, 0), Ok(0));
    }

    #[test]
    fn fp_sub_result_zero() {
        assert_eq!(fp_sub(SCALAR, SCALAR), Ok(0));
    }

    #[test]
    fn fp_sub_underflow_returns_error() {
        assert_eq!(fp_sub(i128::MIN, 1), Err(MathError::Underflow));
    }

    #[test]
    fn fp_sub_negative_result_allowed() {
        // 1.0 - 3.0 = -2.0 (valid in i128)
        assert_eq!(fp_sub(SCALAR, 3 * SCALAR), Ok(-2 * SCALAR));
    }

    // ── fp_mul ────────────────────────────────────────────────────────────────

    #[test]
    fn fp_mul_happy_path() {
        // 2.0 * 3.0 = 6.0
        assert_eq!(fp_mul(2 * SCALAR, 3 * SCALAR), Ok(6 * SCALAR));
    }

    #[test]
    fn fp_mul_fractional() {
        // 1.5 * 2.0 = 3.0  (15_000_000 * 20_000_000 / SCALAR)
        assert_eq!(fp_mul(15_000_000, 20_000_000), Ok(30_000_000));
    }

    #[test]
    fn fp_mul_by_zero() {
        assert_eq!(fp_mul(SCALAR, 0), Ok(0));
        assert_eq!(fp_mul(0, SCALAR), Ok(0));
    }

    #[test]
    fn fp_mul_by_one_identity() {
        // x * 1.0 = x
        assert_eq!(fp_mul(12_345_678, SCALAR), Ok(12_345_678));
    }

    #[test]
    fn fp_mul_overflow_returns_error() {
        // Both operands near i128::MAX will overflow the intermediate product.
        assert_eq!(fp_mul(i128::MAX, i128::MAX), Err(MathError::Overflow));
    }

    #[test]
    fn fp_mul_large_but_within_bounds() {
        // 1_000.0 * 1_000.0 = 1_000_000.0
        let a = 1_000 * SCALAR;
        let b = 1_000 * SCALAR;
        assert_eq!(fp_mul(a, b), Ok(1_000_000 * SCALAR));
    }

    // ── fp_div ────────────────────────────────────────────────────────────────

    #[test]
    fn fp_div_happy_path() {
        // 6.0 / 2.0 = 3.0
        assert_eq!(fp_div(6 * SCALAR, 2 * SCALAR), Ok(3 * SCALAR));
    }

    #[test]
    fn fp_div_fractional_result() {
        // 1.0 / 4.0 = 0.25  → 2_500_000 in fixed-point
        assert_eq!(fp_div(SCALAR, 4 * SCALAR), Ok(2_500_000));
    }

    #[test]
    fn fp_div_by_one_identity() {
        // x / 1.0 = x
        assert_eq!(fp_div(7 * SCALAR, SCALAR), Ok(7 * SCALAR));
    }

    #[test]
    fn fp_div_by_zero_returns_error() {
        assert_eq!(fp_div(SCALAR, 0), Err(MathError::DivisionByZero));
        assert_eq!(fp_div(0, 0), Err(MathError::DivisionByZero));
    }

    #[test]
    fn fp_div_zero_numerator() {
        assert_eq!(fp_div(0, SCALAR), Ok(0));
    }

    #[test]
    fn fp_div_overflow_on_prescale() {
        // The pre-scaled numerator is widened, so MAX / 1.0 is exact (#923)...
        assert_eq!(fp_div(i128::MAX, SCALAR), Ok(i128::MAX));
        // ...while a quotient that does not fit is still a typed error.
        assert_eq!(fp_div(i128::MAX, 1), Err(MathError::Overflow));
    }

    #[test]
    fn fp_div_negative_dividend() {
        // -6.0 / 2.0 = -3.0
        assert_eq!(fp_div(-6 * SCALAR, 2 * SCALAR), Ok(-3 * SCALAR));
    }

    // ── precision round-trip ──────────────────────────────────────────────────

    #[test]
    fn fp_mul_then_div_round_trips() {
        // (a * b) / b == a when no rounding loss occurs.
        let a = 5 * SCALAR;
        let b = 4 * SCALAR;
        let product = fp_mul(a, b).expect("fp_mul should succeed"); // 20.0
        let result = fp_div(product, b).expect("fp_div should succeed"); // 20.0 / 4.0 = 5.0
        assert_eq!(result, a);
    }

    #[test]
    fn fp_add_sub_inverse() {
        let a = 123_456_789_i128;
        let b = 987_654_321_i128;
        let sum = fp_add(a, b).expect("fp_add should succeed");
        let back = fp_sub(sum, b).expect("fp_sub should succeed");
        assert_eq!(back, a);
    }

    // ── SCALAR constant ───────────────────────────────────────────────────────

    #[test]
    fn scalar_is_ten_million() {
        assert_eq!(SCALAR, 10_000_000);
    }

    #[test]
    fn scalar_represents_one() {
        // Multiplying two "1.0" values must yield "1.0".
        assert_eq!(fp_mul(SCALAR, SCALAR), Ok(SCALAR));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Exact (hi, lo) 256-bit product of two u128 values for overflow-free reference checks.
    fn mul_u128_wide(a: u128, b: u128) -> (u128, u128) {
        let mask = u64::MAX as u128;
        let a_lo = a & mask;
        let a_hi = a >> 64;
        let b_lo = b & mask;
        let b_hi = b >> 64;

        let p0 = a_lo * b_lo;
        let p1 = a_lo * b_hi;
        let p2 = a_hi * b_lo;
        let p3 = a_hi * b_hi;

        let mid = (p0 >> 64) + (p1 & mask) + (p2 & mask);
        let lo = (p0 & mask) | ((mid & mask) << 64);
        let hi = p3 + (p1 >> 64) + (p2 >> 64) + (mid >> 64);
        (hi, lo)
    }

    fn u64_boundary_strategy() -> impl Strategy<Value = u64> {
        prop_oneof![
            Just(0u64),
            Just(1u64),
            Just(2u64),
            Just(u64::MAX - 1),
            Just(u64::MAX),
            any::<u64>(),
        ]
    }

    fn u128_boundary_strategy() -> impl Strategy<Value = u128> {
        prop_oneof![
            Just(0u128),
            Just(1u128),
            Just(2u128),
            Just(u64::MAX as u128),
            Just((u64::MAX as u128) + 1),
            Just(u128::MAX - 1),
            Just(u128::MAX),
            any::<u128>(),
        ]
    }

    #[test]
    fn deterministic_boundaries_never_panic() {
        let cases: &[(u128, u128, u128)] = &[
            (0, 0, 0),
            (0, u128::MAX, 1),
            (u128::MAX, 1, 1),
            (u128::MAX, 1, u128::MAX),
            (u128::MAX, u128::MAX, u128::MAX),
            (u128::MAX, u128::MAX, 1),
            (u128::MAX, 2, 2),
            (u64::MAX as u128, u64::MAX as u128, 1),
            (u64::MAX as u128, u64::MAX as u128, u64::MAX as u128),
            ((u64::MAX as u128) + 1, (u64::MAX as u128) + 1, 2),
        ];

        for &(a, b, denom) in cases {
            let floor_res = mul_div_floor(a, b, denom);
            let ceil_res = mul_div_ceil(a, b, denom);

            if denom == 0 {
                assert!(floor_res.is_none(), "denom=0 must not succeed for floor");
                assert!(ceil_res.is_none(), "denom=0 must not succeed for ceil");
                continue;
            }

            // Whenever product fits in u128, result must be exact and floor <= ceil <= floor + 1.
            let (hi, lo) = mul_u128_wide(a, b);
            if hi == 0 {
                let expected_floor = lo / denom;
                let expected_ceil = if lo % denom == 0 {
                    expected_floor
                } else {
                    expected_floor + 1
                };
                assert_eq!(floor_res, Some(expected_floor), "a={a} b={b} d={denom}");
                assert_eq!(ceil_res, Some(expected_ceil), "a={a} b={b} d={denom}");
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2048))]

        #[test]
        fn fuzz_u64_mul_div_exact_and_no_panic(
            a in u64_boundary_strategy(),
            b in u64_boundary_strategy(),
            denom in u64_boundary_strategy(),
        ) {
            let a128 = a as u128;
            let b128 = b as u128;
            let d128 = denom as u128;

            let floor_res = mul_div_floor(a128, b128, d128);
            let ceil_res = mul_div_ceil(a128, b128, d128);

            if denom == 0 {
                prop_assert!(floor_res.is_none());
                prop_assert!(ceil_res.is_none());
            } else {
                let product = a128 * b128; // cannot overflow u128 for u64 inputs
                let expected_floor = product / d128;
                let expected_ceil = if product % d128 == 0 {
                    expected_floor
                } else {
                    expected_floor + 1
                };

                prop_assert_eq!(floor_res, Some(expected_floor));
                prop_assert_eq!(ceil_res, Some(expected_ceil));
            }
        }

        #[test]
        fn fuzz_u128_mul_div_boundaries_and_overflow_safety(
            a in u128_boundary_strategy(),
            b in u128_boundary_strategy(),
            denom in u128_boundary_strategy(),
        ) {
            let floor_res = mul_div_floor(a, b, denom);
            let ceil_res = mul_div_ceil(a, b, denom);

            if denom == 0 {
                prop_assert!(floor_res.is_none());
                prop_assert!(ceil_res.is_none());
                return Ok(());
            }

            let (hi, lo) = mul_u128_wide(a, b);
            if hi == 0 {
                let expected_floor = lo / denom;
                let expected_ceil = if lo % denom == 0 {
                    expected_floor
                } else {
                    expected_floor + 1
                };
                prop_assert_eq!(floor_res, Some(expected_floor));
                prop_assert_eq!(ceil_res, Some(expected_ceil));
            } else if hi >= denom {
                // True quotient is >= 2^128, so it cannot fit in u128.
                prop_assert!(floor_res.is_none());
                prop_assert!(ceil_res.is_none());
            } else if let (Some(f), Some(c)) = (floor_res, ceil_res) {
                // If the helper supports intermediate > u128, floor and ceil must stay ordered.
                prop_assert!(f <= c);
                prop_assert!(c - f <= 1);
            }
        }
    }

    // ── mul_div / wide fixed-point (#923) ───────────────────────────────────

    #[test]
    fn mul_div_matches_narrow_path() {
        assert_eq!(mul_div(6, 7, 3), Ok(14));
        assert_eq!(mul_div(-7, 3, 2), Ok(-10)); // truncates toward zero
        assert_eq!(mul_div(7, -3, -2), Ok(10));
        assert_eq!(mul_div(1, 1, 0), Err(MathError::DivisionByZero));
    }

    #[test]
    fn fp_mul_large_operands_whose_result_fits() {
        let big = i128::MAX / 3;
        assert_eq!(fp_mul(big, 2 * SCALAR), Ok(big * 2));
        assert_eq!(fp_mul(i128::MAX, SCALAR), Ok(i128::MAX));
        assert_eq!(fp_mul(i128::MIN, SCALAR), Ok(i128::MIN));
        assert_eq!(fp_mul(-big, 2 * SCALAR), Ok(-big * 2));
    }

    #[test]
    fn fp_mul_result_overflow_is_typed_error() {
        assert_eq!(fp_mul(i128::MAX, 2 * SCALAR), Err(MathError::Overflow));
        assert_eq!(fp_mul(i128::MIN, -SCALAR), Err(MathError::Overflow));
        assert_eq!(fp_mul(i128::MIN, i128::MIN), Err(MathError::Overflow));
    }

    #[test]
    fn fp_div_large_numerator_whose_result_fits() {
        // a * SCALAR overflows i128, the quotient does not.
        assert_eq!(fp_div(i128::MAX, SCALAR), Ok(i128::MAX));
        assert_eq!(fp_div(i128::MAX / 2, 4 * SCALAR), Ok(i128::MAX / 8));
        assert_eq!(fp_div(i128::MAX, 1), Err(MathError::Overflow));
        assert_eq!(fp_div(1, 0), Err(MathError::DivisionByZero));
    }

    #[test]
    fn wide_mul_div_round_trip() {
        let (hi, lo) = wide_mul(u128::MAX, u128::MAX);
        assert_eq!(wide_div(hi, lo, u128::MAX), Some(u128::MAX));
        assert_eq!(wide_div(hi, lo, u128::MAX - 1), None);
        let (hi, lo) = wide_mul(1 << 100, 1 << 100);
        assert_eq!(wide_div(hi, lo, 1 << 90), Some(1 << 110));
    }
}
