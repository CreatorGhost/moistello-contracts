#![cfg(test)]
//! Unstake lockup and cooldown enforcement (issue #937).
//!
//! * `unstake` is rejected until `unlock_time` (inclusive boundary) and moves
//!   the whole position; there is no partial unstake path.
//! * `claim` is rejected until `claimable_time` = unstake time + 14 days.
//! * Each position keeps its own clock: one user's unlock does not unlock
//!   another's, and re-staking while an earlier unstake is unclaimed no
//!   longer overwrites (and strands) the earlier unbonding amount.

use crate::types::{StakingError, StakingPeriod, UNBONDING_PERIOD_SECONDS};
use crate::{Staking, StakingClient};
use soroban_sdk::testutils::{Address as _, Ledger as _};
use soroban_sdk::token::{StellarAssetClient, TokenClient};
use soroban_sdk::{Address, Env};

const AMOUNT: i128 = 100_0000000;

struct Ctx<'a> {
    env: Env,
    client: StakingClient<'a>,
    token: TokenClient<'a>,
    minter: StellarAssetClient<'a>,
}

fn setup<'a>() -> Ctx<'a> {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000_000);
    let admin = Address::generate(&env);
    let token_id = env
        .register_stellar_asset_contract_v2(Address::generate(&env))
        .address();
    let client = StakingClient::new(&env, &env.register(Staking, ()));
    client.init(&admin, &token_id);
    let token = TokenClient::new(&env, &token_id);
    let minter = StellarAssetClient::new(&env, &token_id);
    Ctx {
        env,
        client,
        token,
        minter,
    }
}

fn staker(ctx: &Ctx) -> Address {
    let user = Address::generate(&ctx.env);
    ctx.minter.mint(&user, &(AMOUNT * 10));
    user
}

fn set_time(ctx: &Ctx, t: u64) {
    ctx.env.ledger().set_timestamp(t);
}

#[test]
fn unstake_one_second_before_unlock_is_rejected_and_stake_is_kept() {
    let ctx = setup();
    let user = staker(&ctx);
    ctx.client.stake(&user, &AMOUNT, &1);
    let unlock = ctx.client.get_stake(&user).unwrap().unlock_time;
    assert_eq!(unlock, 1_000_000 + StakingPeriod::OneMonth.as_seconds());

    assert_eq!(ctx.client.try_unstake(&user), Err(Ok(StakingError::StakeNotUnlocked)));
    set_time(&ctx, unlock - 1);
    assert_eq!(ctx.client.try_unstake(&user), Err(Ok(StakingError::StakeNotUnlocked)));

    assert_eq!(ctx.client.get_stake(&user).unwrap().amount, AMOUNT);
    assert!(ctx.client.get_unbonding(&user).is_none());
    assert_eq!(ctx.client.get_total_staked(), AMOUNT);
}

#[test]
fn unstake_at_exact_unlock_moves_full_amount_into_unbonding() {
    let ctx = setup();
    let user = staker(&ctx);
    ctx.client.stake(&user, &AMOUNT, &3);
    let unlock = ctx.client.get_stake(&user).unwrap().unlock_time;

    set_time(&ctx, unlock);
    ctx.client.unstake(&user);

    assert!(ctx.client.get_stake(&user).is_none());
    let ub = ctx.client.get_unbonding(&user).unwrap();
    assert_eq!(ub.amount, AMOUNT);
    assert_eq!(ub.unbonding_start_time, unlock);
    assert_eq!(ub.claimable_time, unlock + UNBONDING_PERIOD_SECONDS);
    assert_eq!(ctx.client.get_total_staked(), 0);
    assert_eq!(ctx.client.get_voting_power(&user), 0);

    // Whole position moved, so a second unstake has nothing left.
    assert_eq!(ctx.client.try_unstake(&user), Err(Ok(StakingError::NoActiveStake)));
}

#[test]
fn claim_is_rejected_until_cooldown_boundary_then_pays_out_once() {
    let ctx = setup();
    let user = staker(&ctx);
    let before = ctx.token.balance(&user);
    ctx.client.stake(&user, &AMOUNT, &1);
    let unlock = ctx.client.get_stake(&user).unwrap().unlock_time;
    set_time(&ctx, unlock);
    ctx.client.unstake(&user);
    let claimable = unlock + UNBONDING_PERIOD_SECONDS;

    assert_eq!(ctx.client.try_claim(&user), Err(Ok(StakingError::UnbondingNotComplete)));
    set_time(&ctx, claimable - 1);
    assert_eq!(ctx.client.try_claim(&user), Err(Ok(StakingError::UnbondingNotComplete)));
    assert_eq!(ctx.token.balance(&user), before - AMOUNT);

    set_time(&ctx, claimable);
    ctx.client.claim(&user);
    assert_eq!(ctx.token.balance(&user), before);
    assert!(ctx.client.get_unbonding(&user).is_none());
    assert_eq!(ctx.client.try_claim(&user), Err(Ok(StakingError::NoUnbondingPosition)));
}

#[test]
fn claim_without_unstake_is_rejected() {
    let ctx = setup();
    let user = staker(&ctx);
    ctx.client.stake(&user, &AMOUNT, &1);
    set_time(&ctx, u64::MAX / 2);
    assert_eq!(ctx.client.try_claim(&user), Err(Ok(StakingError::NoUnbondingPosition)));
}

#[test]
fn lockup_is_tracked_per_position() {
    let ctx = setup();
    let early = staker(&ctx);
    let late = staker(&ctx);
    ctx.client.stake(&early, &AMOUNT, &1);
    set_time(&ctx, 1_000_000 + 10 * 86_400);
    ctx.client.stake(&late, &AMOUNT, &1);

    let early_unlock = ctx.client.get_stake(&early).unwrap().unlock_time;
    let late_unlock = ctx.client.get_stake(&late).unwrap().unlock_time;
    assert!(late_unlock > early_unlock);

    set_time(&ctx, early_unlock);
    ctx.client.unstake(&early);
    assert_eq!(ctx.client.try_unstake(&late), Err(Ok(StakingError::StakeNotUnlocked)));

    set_time(&ctx, late_unlock);
    ctx.client.unstake(&late);
    assert_eq!(
        ctx.client.get_unbonding(&early).unwrap().claimable_time,
        early_unlock + UNBONDING_PERIOD_SECONDS
    );
    assert_eq!(
        ctx.client.get_unbonding(&late).unwrap().claimable_time,
        late_unlock + UNBONDING_PERIOD_SECONDS
    );
}

#[test]
fn restake_and_unstake_while_unbonding_keeps_earlier_amount_and_later_cooldown() {
    let ctx = setup();
    let user = staker(&ctx);
    let before = ctx.token.balance(&user);

    // First position: unstake but do not claim.
    ctx.client.stake(&user, &AMOUNT, &1);
    let unlock1 = ctx.client.get_stake(&user).unwrap().unlock_time;
    set_time(&ctx, unlock1);
    ctx.client.unstake(&user);
    let first_claimable = unlock1 + UNBONDING_PERIOD_SECONDS;

    // Second position while the first is still unbonding.
    ctx.client.stake(&user, &(AMOUNT * 2), &1);
    let unlock2 = ctx.client.get_stake(&user).unwrap().unlock_time;
    set_time(&ctx, unlock2);
    ctx.client.unstake(&user);

    // Before the fix the second unstake overwrote the first position and the
    // first AMOUNT was stranded in the contract.
    let ub = ctx.client.get_unbonding(&user).unwrap();
    assert_eq!(ub.amount, AMOUNT * 3);
    assert_eq!(ub.unbonding_start_time, unlock1);
    assert_eq!(ub.claimable_time, unlock2 + UNBONDING_PERIOD_SECONDS);
    assert!(ub.claimable_time > first_claimable);

    set_time(&ctx, unlock2 + UNBONDING_PERIOD_SECONDS - 1);
    assert_eq!(ctx.client.try_claim(&user), Err(Ok(StakingError::UnbondingNotComplete)));
    set_time(&ctx, unlock2 + UNBONDING_PERIOD_SECONDS);
    ctx.client.claim(&user);
    assert_eq!(ctx.token.balance(&user), before);
}

#[test]
fn paused_contract_blocks_unstake_and_claim_regardless_of_cooldown() {
    let ctx = setup();
    let user = staker(&ctx);
    let admin = Address::generate(&ctx.env);
    // Re-init is not possible, so use a fresh contract with a known admin.
    let token_id = ctx.token.address.clone();
    let client = StakingClient::new(&ctx.env, &ctx.env.register(Staking, ()));
    client.init(&admin, &token_id);

    client.stake(&user, &AMOUNT, &1);
    let unlock = client.get_stake(&user).unwrap().unlock_time;
    set_time(&ctx, unlock);
    client.pause(&admin);
    assert_eq!(client.try_unstake(&user), Err(Ok(StakingError::ContractPaused)));
    client.unpause(&admin);
    client.unstake(&user);

    set_time(&ctx, unlock + UNBONDING_PERIOD_SECONDS);
    client.pause(&admin);
    assert_eq!(client.try_claim(&user), Err(Ok(StakingError::ContractPaused)));
    client.unpause(&admin);
    client.claim(&user);
}
