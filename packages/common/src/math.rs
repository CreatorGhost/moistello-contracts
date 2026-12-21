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

/// Multiplies two fixed-point values and re-scales by `SCALAR`.
///
/// The intermediate product `a * b` is first computed exactly in `i128`; the
/// result is then divided by `SCALAR` to keep the output in the same
/// fixed-point domain.  Returns `MathError::Overflow` if the intermediate
/// product overflows `i128`.
pub fn fp_mul(a: i128, b: i128) -> Result<i128, MathError> {
    let product = a.checked_mul(b).ok_or(MathError::Overflow)?;
    product.checked_div(SCALAR).ok_or(MathError::Overflow)
}

/// Divides `a` by `b` in fixed-point.
///
/// Pre-scales `a` by `SCALAR` before dividing so that the quotient is
/// expressed in the same fixed-point domain.  Returns
/// `MathError::DivisionByZero` when `b == 0` and `MathError::Overflow` if the
/// pre-scaled numerator overflows `i128`.
pub fn fp_div(a: i128, b: i128) -> Result<i128, MathError> {
    if b == 0 {
        return Err(MathError::DivisionByZero);
    }
    let scaled = a.checked_mul(SCALAR).ok_or(MathError::Overflow)?;
    scaled.checked_div(b).ok_or(MathError::Overflow)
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
        // Scaling i128::MAX by SCALAR would overflow the numerator.
        assert_eq!(fp_div(i128::MAX, SCALAR), Err(MathError::Overflow));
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

/// Property tests for the fixed-point helpers (`fp_add`, `fp_sub`, `fp_mul`,
/// `fp_div`).
///
/// Every result is checked against an exact 256-bit reference, so a helper
/// that wraps, truncates the wrong way, or panics near the `i128` limits
/// fails here. The specification being enforced:
///
/// * `fp_mul(a, b)` is `Ok((a * b) / SCALAR)` (truncated toward zero) when the
///   exact product `a * b` fits in `i128`, and `Err(Overflow)` otherwise.
/// * `fp_div(a, b)` is `Err(DivisionByZero)` for `b == 0` (whatever `a` is),
///   `Ok((a * SCALAR) / b)` (truncated toward zero) when `a * SCALAR` fits in
///   `i128`, and `Err(Overflow)` otherwise.
/// * `fp_add` / `fp_sub` return the exact sum / difference or a typed error,
///   never a wrapped value.
#[cfg(test)]
mod fp_fuzz_tests {
    // The crate is `no_std`; proptest's macros need `std::vec!`.
    extern crate std;
    use std::vec;

    use super::*;
    use proptest::prelude::*;

    /// Exact (hi, lo) 256-bit product of two u128 values.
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

    /// Exact product of two i128 values, or `None` if it does not fit in
    /// `i128`. Computed through the 256-bit magnitude, independent of
    /// `checked_mul`.
    fn exact_mul_i128(a: i128, b: i128) -> Option<i128> {
        let negative = (a < 0) != (b < 0);
        let (hi, lo) = mul_u128_wide(a.unsigned_abs(), b.unsigned_abs());
        if hi != 0 {
            return None;
        }
        if negative {
            // |i128::MIN| == 2^127 is the largest negative magnitude.
            if lo > 1u128 << 127 {
                None
            } else {
                Some((lo as i128).wrapping_neg())
            }
        } else if lo > i128::MAX as u128 {
            None
        } else {
            Some(lo as i128)
        }
    }

    fn expected_fp_mul(a: i128, b: i128) -> Result<i128, MathError> {
        exact_mul_i128(a, b)
            .map(|p| p / SCALAR)
            .ok_or(MathError::Overflow)
    }

    fn expected_fp_div(a: i128, b: i128) -> Result<i128, MathError> {
        if b == 0 {
            return Err(MathError::DivisionByZero);
        }
        let scaled = exact_mul_i128(a, SCALAR).ok_or(MathError::Overflow)?;
        // `scaled` is a multiple of 10^7 and so can never be i128::MIN; the
        // MIN / -1 case is unreachable, but keep the reference total anyway.
        scaled.checked_div(b).ok_or(MathError::Overflow)
    }

    /// `true` when `v` has the sign the exact result must have (or is 0).
    fn sign_is_consistent(v: i128, a: i128, b: i128) -> bool {
        v == 0 || ((v < 0) == ((a < 0) != (b < 0)))
    }

    /// Largest magnitude that can be pre-scaled by `SCALAR` in `fp_div`.
    const MAX_DIVIDEND: i128 = i128::MAX / SCALAR;
    /// Largest magnitude whose square still fits in `i128` (floor(sqrt(i128::MAX))).
    const SQRT_MAX: i128 = 13_043_817_825_332_782_212;

    fn i128_boundary_strategy() -> impl Strategy<Value = i128> {
        prop_oneof![
            Just(0i128),
            Just(1i128),
            Just(-1i128),
            Just(2i128),
            Just(-2i128),
            Just(SCALAR),
            Just(-SCALAR),
            Just(SCALAR - 1),
            Just(SCALAR + 1),
            Just(MAX_DIVIDEND),
            Just(MAX_DIVIDEND + 1),
            Just(-MAX_DIVIDEND),
            Just(-MAX_DIVIDEND - 1),
            Just(SQRT_MAX),
            Just(SQRT_MAX + 1),
            Just(-SQRT_MAX),
            Just(-SQRT_MAX - 1),
            Just(i64::MAX as i128),
            Just(i64::MIN as i128),
            Just(i128::MAX),
            Just(i128::MAX - 1),
            Just(i128::MIN),
            Just(i128::MIN + 1),
            // Realistic token amounts: up to 10^15 whole units at 7 decimals.
            -10_000_000_000_000_000_000_000i128..=10_000_000_000_000_000_000_000i128,
            any::<i128>(),
        ]
    }

    #[test]
    fn sqrt_max_constant_is_exact() {
        assert!(SQRT_MAX.checked_mul(SQRT_MAX).is_some());
        assert!((SQRT_MAX + 1).checked_mul(SQRT_MAX + 1).is_none());
    }

    #[test]
    fn reference_product_matches_known_boundaries() {
        assert_eq!(exact_mul_i128(i128::MIN, 1), Some(i128::MIN));
        assert_eq!(exact_mul_i128(i128::MIN, -1), None);
        assert_eq!(exact_mul_i128(i128::MAX, -1), Some(-i128::MAX));
        assert_eq!(exact_mul_i128(i128::MAX, 2), None);
        assert_eq!(exact_mul_i128(1i128 << 63, -(1i128 << 64)), Some(i128::MIN));
        assert_eq!(exact_mul_i128(1i128 << 63, 1i128 << 64), None);
    }

    #[test]
    fn fp_mul_rejects_products_just_past_i128() {
        // The product fits exactly at the boundary and overflows one step past it.
        assert_eq!(fp_mul(SQRT_MAX, SQRT_MAX), Ok(SQRT_MAX * SQRT_MAX / SCALAR));
        assert_eq!(fp_mul(SQRT_MAX + 1, SQRT_MAX + 1), Err(MathError::Overflow));
        assert_eq!(fp_mul(i128::MIN, 1), Ok(i128::MIN / SCALAR));
        assert_eq!(fp_mul(i128::MIN, -1), Err(MathError::Overflow));
    }

    #[test]
    fn fp_mul_truncates_toward_zero() {
        // 0.0000001 * 0.5 = 0.00000005 -> truncated to 0 for both signs.
        assert_eq!(fp_mul(1, SCALAR / 2), Ok(0));
        assert_eq!(fp_mul(-1, SCALAR / 2), Ok(0));
        // -1.5 * 0.0000001 = -0.00000015 -> -0.0000001 (toward zero, not -0.0000002).
        assert_eq!(fp_mul(-15_000_000, 1), Ok(-1));
    }

    #[test]
    fn fp_div_prescale_limit() {
        assert_eq!(fp_div(MAX_DIVIDEND, SCALAR), Ok(MAX_DIVIDEND));
        assert_eq!(fp_div(MAX_DIVIDEND + 1, SCALAR), Err(MathError::Overflow));
        assert_eq!(fp_div(-MAX_DIVIDEND, SCALAR), Ok(-MAX_DIVIDEND));
        assert_eq!(fp_div(-MAX_DIVIDEND - 1, SCALAR), Err(MathError::Overflow));
        assert_eq!(fp_div(i128::MIN, -1), Err(MathError::Overflow));
    }

    #[test]
    fn fp_div_by_zero_beats_overflow() {
        for a in [0, 1, -1, SCALAR, MAX_DIVIDEND + 1, i128::MAX, i128::MIN] {
            assert_eq!(fp_div(a, 0), Err(MathError::DivisionByZero), "a={a}");
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(4096))]

        #[test]
        fn fuzz_fp_mul_matches_exact_reference(
            a in i128_boundary_strategy(),
            b in i128_boundary_strategy(),
        ) {
            let got = fp_mul(a, b);
            prop_assert_eq!(got, expected_fp_mul(a, b), "a={} b={}", a, b);
            if let Ok(v) = got {
                prop_assert!(sign_is_consistent(v, a, b), "wrapped sign: a={} b={} v={}", a, b, v);
                // Multiplication is commutative.
                prop_assert_eq!(fp_mul(b, a), Ok(v));
            }
        }

        #[test]
        fn fuzz_fp_div_matches_exact_reference(
            a in i128_boundary_strategy(),
            b in i128_boundary_strategy(),
        ) {
            let got = fp_div(a, b);
            prop_assert_eq!(got, expected_fp_div(a, b), "a={} b={}", a, b);
            if let Ok(q) = got {
                prop_assert!(sign_is_consistent(q, a, b), "wrapped sign: a={} b={} q={}", a, b, q);
                // Division identity: q * b + r == a * SCALAR, |r| < |b|, and r
                // has the dividend's sign (truncation toward zero).
                let scaled = a * SCALAR; // fits: fp_div returned Ok
                let qb = q.checked_mul(b);
                prop_assert!(qb.is_some(), "q*b overflowed: a={} b={} q={}", a, b, q);
                let r = scaled - qb.unwrap();
                prop_assert!(r.unsigned_abs() < b.unsigned_abs());
                prop_assert!(r == 0 || ((r < 0) == (scaled < 0)));
            }
        }

        #[test]
        fn fuzz_fp_div_by_zero_is_always_rejected(a in i128_boundary_strategy()) {
            prop_assert_eq!(fp_div(a, 0), Err(MathError::DivisionByZero));
        }

        #[test]
        fn fuzz_fp_add_sub_never_wrap(
            a in i128_boundary_strategy(),
            b in i128_boundary_strategy(),
        ) {
            match fp_add(a, b) {
                Ok(sum) => {
                    prop_assert_eq!(Some(sum), a.checked_add(b));
                    prop_assert_eq!(fp_sub(sum, b), Ok(a));
                }
                Err(e) => {
                    prop_assert_eq!(e, MathError::Overflow);
                    prop_assert!(a.checked_add(b).is_none());
                }
            }
            match fp_sub(a, b) {
                Ok(diff) => {
                    prop_assert_eq!(Some(diff), a.checked_sub(b));
                    prop_assert_eq!(fp_add(diff, b), Ok(a));
                }
                Err(e) => {
                    prop_assert_eq!(e, MathError::Underflow);
                    prop_assert!(a.checked_sub(b).is_none());
                }
            }
        }

        #[test]
        fn fuzz_fp_mul_by_one_and_div_by_one_are_identity(
            a in -MAX_DIVIDEND..=MAX_DIVIDEND,
        ) {
            prop_assert_eq!(fp_mul(a, SCALAR), Ok(a));
            prop_assert_eq!(fp_div(a, SCALAR), Ok(a));
        }
    }
}
