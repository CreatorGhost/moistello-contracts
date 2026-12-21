#![cfg(test)]
//! Coverage for the contribution window, payout scheduling query, streak
//! update and config hash helpers (issues #624, #625, #626, #628).

use crate::contract::{compute_circle_config_hash, contribution_window_closed};
use crate::types::Circle as CircleState;
use crate::types::*;
use crate::{Circle, CircleArgs, CircleClient};
use soroban_sdk::testutils::{Address as _, Ledger as _};
use soroban_sdk::{Address, Env, String};

fn setup(env: &Env) -> (CircleClient<'_>, Address, Address, Address) {
    env.mock_all_auths_allowing_non_root_auth();
    let token_admin = Address::generate(env);
    let token = env.register_stellar_asset_contract_v2(token_admin).address();
    let cfg = CircleConfig {
        organizer: Address::generate(env),
        token: token.clone(),
        name: String::from_str(env, "Query Helper Circle"),
        contribution_amount: 100_i128,
        max_members: 2,
        payout_type: PAYOUT_FIXED,
        total_rounds: 2,
        contribution_deadline_seconds: 60,
        min_moi_score: 0,
        collateral_amount: 0,
        penalty_bps: 500,
        grace_period_seconds: 0,
        max_strikes: 3,
        slug: String::from_str(env, "query-helpers"),
        max_withdrawal_per_tx: 0,
        daily_withdrawal_limit: 0,
        min_duration_seconds: 0,
    };
    let admin = cfg.organizer.clone();
    let factory = Address::generate(env);
    let id = env.register(Circle, CircleArgs::__constructor(&admin, &factory, &cfg));
    (CircleClient::new(env, &id), admin, token, id)
}

fn stored_circle(env: &Env, id: &Address) -> CircleState {
    env.as_contract(id, || env.storage().instance().get(&DataKey::Circle).unwrap())
}

#[test]
fn contribution_window_closes_only_after_deadline_and_grace() {
    let env = Env::default();
    let (_client, _admin, _token, id) = setup(&env);
    let mut circle = stored_circle(&env, &id);
    circle.started_at = 100;

    env.ledger().set_timestamp(160);
    assert!(!contribution_window_closed(&env, &circle));
    env.ledger().set_timestamp(161);
    assert!(contribution_window_closed(&env, &circle));

    circle.grace_period_seconds = 30;
    env.ledger().set_timestamp(190);
    assert!(!contribution_window_closed(&env, &circle));
    env.ledger().set_timestamp(191);
    assert!(contribution_window_closed(&env, &circle));

    circle.contribution_deadline_seconds = 0;
    assert!(!contribution_window_closed(&env, &circle));
}

#[test]
fn payout_is_reported_scheduled_only_after_scheduling_an_active_round() {
    let env = Env::default();
    let (client, admin, _token, _id) = setup(&env);

    // the circle is still pending, so scheduling is refused
    assert!(client.try_schedule_payout(&admin, &0).is_err());
    assert!(!client.is_payout_scheduled(&0));

    client.join(&Address::generate(&env));
    client.join(&Address::generate(&env));
    client.schedule_payout(&admin, &0);

    assert!(client.is_payout_scheduled(&0));
    assert!(!client.is_payout_scheduled(&1));
}

#[test]
fn repeating_or_replaying_a_round_does_not_advance_the_streak() {
    let env = Env::default();
    let (client, _admin, _token, _id) = setup(&env);
    let member = Address::generate(&env);
    let other = Address::generate(&env);

    client.update_streak(&member, &3);
    client.update_streak(&member, &4);
    client.update_streak(&member, &4);
    client.update_streak(&member, &1);
    client.update_streak(&other, &4);

    let s = client.get_member_streak(&member);
    assert_eq!((s.current_streak, s.longest_streak, s.last_round), (2, 2, 4));
    assert_eq!(client.get_member_streak(&other).current_streak, 1);
}

#[test]
fn config_hash_tracks_configuration_but_not_progress() {
    let env = Env::default();
    let (_client, _admin, _token, id) = setup(&env);
    let circle = stored_circle(&env, &id);
    let hash = compute_circle_config_hash(&env, &circle);
    assert_eq!(hash, compute_circle_config_hash(&env, &circle));

    let mut progressed = circle.clone();
    progressed.current_round = 1;
    progressed.total_payouts = 200;
    assert_eq!(hash, compute_circle_config_hash(&env, &progressed));

    let mut changed = circle;
    changed.contribution_amount = 101;
    assert_ne!(hash, compute_circle_config_hash(&env, &changed));
}
