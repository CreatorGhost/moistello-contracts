//! Reward-accrual overflow regression tests (#938).
//!
//! Long or very large positions must either produce the exact pro-rata value
//! or a typed `StakingError`, never a silently clamped or wrapped number.

use crate::contract::{pro_rata, weighted_duration};
use crate::types::StakingError;
use crate::{Staking, StakingClient};
use soroban_sdk::testutils::{Address as _, Ledger as _};
use soroban_sdk::token::StellarAssetClient;
use soroban_sdk::{Address, Env};

// ── pro_rata (time-weighted principal) ───────────────────────────────────────

#[test]
fn pro_rata_happy_path() {
    assert_eq!(pro_rata(1_000, 25, 100), Ok(250));
    assert_eq!(pro_rata(1_000, 100, 100), Ok(1_000));
    assert_eq!(pro_rata(1_000, 0, 100), Ok(0));
    assert_eq!(pro_rata(7, 1, 3), Ok(2)); // floor
}

#[test]
fn pro_rata_is_exact_for_max_amount_and_max_duration() {
    // amount * elapsed is ~2^191 here; the old saturating_mul clamped it to
    // u128::MAX and then `as i128` wrapped the result to a negative number.
    let span = u64::MAX;
    assert_eq!(pro_rata(i128::MAX, span, span), Ok(i128::MAX));
    let even_span = 1u64 << 40;
    assert_eq!(pro_rata(i128::MAX, even_span / 2, even_span), Ok(i128::MAX / 2));
    assert_eq!(pro_rata(i128::MAX, 1, span), Ok(i128::MAX / span as i128));
}

#[test]
fn pro_rata_failure_cases_are_typed_errors() {
    assert_eq!(pro_rata(-1, 1, 10), Err(StakingError::InvalidAmount));
    assert_eq!(pro_rata(10, 1, 0), Err(StakingError::InvalidAmount));
    // elapsed > span can push the result past i128::MAX.
    assert_eq!(pro_rata(i128::MAX, 2, 1), Err(StakingError::Overflow));
}

// ── weighted_duration (top-up effective start) ───────────────────────────────

#[test]
fn weighted_duration_happy_path() {
    assert_eq!(weighted_duration(100, 1_000, 200), Ok(500));
    assert_eq!(weighted_duration(100, 1_000, 100), Ok(1_000));
    assert_eq!(weighted_duration(100, 0, 200), Ok(0));
    assert_eq!(weighted_duration(100, 1_000, 0), Ok(0));
}

#[test]
fn weighted_duration_boundary_fits() {
    // Largest i64 position held for a century still fits in u128 math.
    let century = 100 * 365 * 24 * 3_600u64;
    let amount = i64::MAX as i128;
    assert_eq!(weighted_duration(amount, century, amount * 2), Ok(century / 2));
}

#[test]
fn weighted_duration_overflow_is_typed_error_not_clamped() {
    // Old code: saturating_mul -> u128::MAX, / new_amount, then `as u64`
    // truncated, silently producing a wrong effective_start_time.
    assert_eq!(weighted_duration(i128::MAX, u64::MAX, i128::MAX), Err(StakingError::Overflow));
    assert_eq!(weighted_duration(-5, 10, 10), Err(StakingError::InvalidAmount));
}

// ── contract level ───────────────────────────────────────────────────────────

fn setup_large() -> (Env, StakingClient<'static>, Address, i128) {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let user = Address::generate(&env);
    let token_admin = Address::generate(&env);
    let token = env
        .register_stellar_asset_contract_v2(token_admin.clone())
        .address();
    // Largest balance a Stellar asset contract allows.
    let big = i64::MAX as i128;
    StellarAssetClient::new(&env, &token).mint(&user, &big);
    let id = env.register(Staking, ());
    let client = StakingClient::new(&env, &id);
    client.init(&admin, &token);
    (env, client, user, big)
}

#[test]
fn large_long_position_accrues_exactly() {
    let (env, client, user, big) = setup_large();
    env.ledger().set_timestamp(1_000);
    let stake_amount = big / 2;
    client.stake(&user, &stake_amount, &1);
    let pos = client.get_stake(&user).unwrap();
    let span = pos.unlock_time - pos.start_time;

    env.ledger().set_timestamp(pos.start_time + span / 2);
    let expected = pro_rata(stake_amount, span / 2, span).unwrap();
    assert_eq!(client.get_time_weighted_amount(&user), expected);
    assert!(expected > 0 && expected <= stake_amount);

    // Top up the rest; effective start keeps the accrued weight exactly.
    let top = big - stake_amount;
    client.top_up(&user, &top);
    let after = client.get_stake(&user).unwrap();
    let kept = weighted_duration(stake_amount, span / 2, big).unwrap();
    assert_eq!(after.start_time, pos.start_time + span / 2 - kept);
    assert_eq!(after.amount, big);
    assert!(client.get_time_weighted_amount(&user) > 0);
}
