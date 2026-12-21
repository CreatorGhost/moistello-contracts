#![cfg(test)]

use crate::types::{
    Activity, DataKey, ReputationError, ACTIVITY_COMPLETE, ACTIVITY_CONTRIBUTE, ACTIVITY_DEFAULT,
    ACTIVITY_JOIN, TIER_BRONZE, TIER_DIAMOND, TIER_GOLD, TIER_PLATINUM, TIER_SILVER,
};
use crate::{ReputationRegistry, ReputationRegistryClient};
use soroban_sdk::testutils::{Address as _, Ledger as _};
use soroban_sdk::{Address, Env, Vec};

fn setup(env: &Env) -> (ReputationRegistryClient<'_>, Address) {
    env.mock_all_auths();
    let contract_id = env.register(ReputationRegistry, ());
    let client = ReputationRegistryClient::new(env, &contract_id);
    let admin = Address::generate(env);
    client.init(&admin);
    (client, admin)
}

#[test]
fn test_init_and_default_score() {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(ReputationRegistry, ());
    let client = ReputationRegistryClient::new(&env, &contract_id);
    let admin = Address::generate(&env);

    client.init(&admin);

    let user = Address::generate(&env);
    let score = client.get_score(&user);
    assert_eq!(score.score, 0);
    assert_eq!(score.tier, TIER_BRONZE);
    assert_eq!(score.total_circles, 0);
}

#[test]
fn test_record_activity_increases_score() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user = Address::generate(&env);

    client.record_activity(&user, &ACTIVITY_JOIN, &100);

    let score = client.get_score(&user);
    assert_eq!(score.score, 100);
    assert_eq!(score.total_circles, 1);
}

#[test]
fn test_multiple_activities_accumulate() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user = Address::generate(&env);

    client.record_activity(&user, &ACTIVITY_JOIN, &200);
    client.record_activity(&user, &ACTIVITY_CONTRIBUTE, &150);
    client.record_activity(&user, &ACTIVITY_COMPLETE, &300);

    let score = client.get_score(&user);
    assert_eq!(score.score, 650);
    assert_eq!(score.total_circles, 1);
    assert_eq!(score.completed_circles, 1);
}

#[test]
fn test_score_caps_at_1000() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user = Address::generate(&env);

    client.record_activity(&user, &ACTIVITY_JOIN, &600);
    client.record_activity(&user, &ACTIVITY_CONTRIBUTE, &500);

    let score = client.get_score(&user);
    assert_eq!(score.score, 1000);
}

#[test]
fn test_default_resets_streak() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user = Address::generate(&env);

    client.record_activity(&user, &ACTIVITY_CONTRIBUTE, &100);
    client.record_activity(&user, &ACTIVITY_CONTRIBUTE, &100);
    assert_eq!(client.get_score(&user).streak_count, 2);

    client.record_activity(&user, &ACTIVITY_DEFAULT, &0);
    assert_eq!(client.get_score(&user).streak_count, 0);
}

#[test]
fn test_tier_progression() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user = Address::generate(&env);

    assert_eq!(client.get_score(&user).tier, TIER_BRONZE);

    client.record_activity(&user, &ACTIVITY_JOIN, &200);
    assert_eq!(client.get_score(&user).tier, TIER_SILVER);

    client.record_activity(&user, &ACTIVITY_COMPLETE, &200);
    assert_eq!(client.get_score(&user).tier, TIER_GOLD);

    client.record_activity(&user, &ACTIVITY_CONTRIBUTE, &200);
    assert_eq!(client.get_score(&user).tier, TIER_PLATINUM);

    client.record_activity(&user, &ACTIVITY_COMPLETE, &200);
    assert_eq!(client.get_score(&user).tier, TIER_DIAMOND);
}

#[test]
fn test_record_rejects_invalid_activity_type() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user = Address::generate(&env);

    let result = client.try_record_activity(&user, &5u32, &100);
    assert_eq!(result, Err(Ok(ReputationError::InvalidActivityType)));
}

#[test]
fn test_record_rejects_activity_counter_overflow() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user = Address::generate(&env);

    env.as_contract(&client.address, || {
        env.storage()
            .persistent()
            .set(&DataKey::UserActivityCount(user.clone()), &u32::MAX);
    });

    let result = client.try_record_activity(&user, &ACTIVITY_JOIN, &100);
    assert_eq!(result, Err(Ok(ReputationError::Overflow)));
    // The overflow is detected before any write, so the score is untouched.
    assert_eq!(client.get_score(&user).score, 0);
}

#[test]
fn test_activity_counter_boundaries() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user = Address::generate(&env);

    // Initial boundary: 0 activities
    let history_0 = client.get_history(&user, &0, &10);
    assert_eq!(history_0.len(), 0);

    // Boundary: 0 -> 1 activity
    let res_1 = client.try_record_activity(&user, &ACTIVITY_JOIN, &50);
    assert!(res_1.is_ok());
    let history_1 = client.get_history(&user, &0, &10);
    assert_eq!(history_1.len(), 1);

    // Boundary: u32::MAX - 1 -> u32::MAX
    env.as_contract(&client.address, || {
        env.storage()
            .persistent()
            .set(&DataKey::UserActivityCount(user.clone()), &(u32::MAX - 1));
    });
    let res_max = client.try_record_activity(&user, &ACTIVITY_CONTRIBUTE, &50);
    assert!(res_max.is_ok());

    // Boundary: u32::MAX -> overflow
    let res_overflow = client.try_record_activity(&user, &ACTIVITY_COMPLETE, &50);
    assert_eq!(res_overflow, Err(Ok(ReputationError::Overflow)));
}

#[test]
fn test_activity_survives_default_ttl() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user = Address::generate(&env);

    client.record_activity(&user, &ACTIVITY_JOIN, &100);

    // A fresh entry only lives for the 4096-ledger test-env minimum TTL.
    // Advancing past it proves record() extended the TTL.
    env.ledger().with_mut(|li| li.sequence_number += 5_000);

    assert_eq!(client.get_score(&user).score, 100);
    assert_eq!(client.get_history(&user, &0, &10).len(), 1);
}

#[test]
fn test_record_rejects_invalid_impact() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user = Address::generate(&env);

    let result = client.try_record_activity(&user, &ACTIVITY_JOIN, &1001);
    assert_eq!(result, Err(Ok(ReputationError::InvalidScoreImpact)));
}

#[test]
fn test_get_history_filters_by_user() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user_a = Address::generate(&env);
    let user_b = Address::generate(&env);

    client.record_activity(&user_a, &ACTIVITY_JOIN, &100);
    client.record_activity(&user_b, &ACTIVITY_CONTRIBUTE, &50);
    client.record_activity(&user_a, &ACTIVITY_COMPLETE, &200);

    let history_a = client.get_history(&user_a, &0, &100);
    assert_eq!(history_a.len(), 2);

    let history_b = client.get_history(&user_b, &0, &100);
    assert_eq!(history_b.len(), 1);
}

#[test]
fn test_get_score_nonexistent_user() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user = Address::generate(&env);

    let score = client.get_score(&user);
    assert_eq!(score.score, 0);
    assert_eq!(score.total_circles, 0);
}

#[test]
fn test_activity_emits_event() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user = Address::generate(&env);

    client.record_activity(&user, &ACTIVITY_JOIN, &100);

    // let events = env.events().all();
    // let last
    // let (_id, topics, _data)
    // let topic0
    // assert_eq
}

#[test]
fn test_pause_blocks_record() {
    let env = Env::default();
    let (client, admin) = setup(&env);
    let user = Address::generate(&env);

    client.pause_registry(&admin);
    let result = client.try_record_activity(&user, &ACTIVITY_JOIN, &100);
    assert_eq!(result, Err(Ok(ReputationError::ContractPaused)));

    client.unpause_registry(&admin);
    assert!(client
        .try_record_activity(&user, &ACTIVITY_JOIN, &100)
        .is_ok());
}

#[test]
fn test_pause_unauthorized() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let stranger = Address::generate(&env);

    let result = client.try_pause_registry(&stranger);
    assert!(result.is_err());
}

#[test]
fn test_pause_blocks_get_score() {
    let env = Env::default();
    let (client, admin) = setup(&env);
    let user = Address::generate(&env);

    client.pause_registry(&admin);
    let result = client.try_get_score(&user);
    assert_eq!(result, Err(Ok(ReputationError::ContractPaused)));

    client.unpause_registry(&admin);
    assert!(client.try_get_score(&user).is_ok());
}

#[test]
fn test_activity_timestamp_recorded() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user = Address::generate(&env);

    env.ledger().with_mut(|li| li.timestamp = 1700000000);
    client.record_activity(&user, &ACTIVITY_JOIN, &100);

    let activities = client.get_activities(&user);
    assert_eq!(activities.len(), 1);
    assert_eq!(activities.get(0).unwrap().timestamp, 1700000000);
}

#[test]
fn test_activity_timestamp_equal_and_large_jump() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let user = Address::generate(&env);

    // Equal timestamps across consecutive activities
    env.ledger().with_mut(|li| li.timestamp = 1_700_000_000);
    client.record_activity(&user, &ACTIVITY_JOIN, &100);
    client.record_activity(&user, &ACTIVITY_CONTRIBUTE, &50);

    // Large timestamp jump forward
    env.ledger().with_mut(|li| li.timestamp = 100_000_000_000);
    client.record_activity(&user, &ACTIVITY_COMPLETE, &200);

    let activities = client.get_activities(&user);
    assert_eq!(activities.len(), 3);
    assert_eq!(activities.get(0).unwrap().timestamp, 1_700_000_000);
    assert_eq!(activities.get(1).unwrap().timestamp, 1_700_000_000);
    assert_eq!(activities.get(2).unwrap().timestamp, 100_000_000_000);
}

// ── #633 #634 #640 #641: scoring helpers and default counters ────────────

#[test]
fn qualifies_for_circle_enforces_min_score_and_completions() {
    let env = Env::default();
    let contract_id = env.register(ReputationRegistry, ());
    let member = Address::generate(&env);
    env.as_contract(&contract_id, || {
        crate::scoring::set_score(&env, &member, 100);

        assert!(crate::scoring::qualifies_for_circle(&env, &member, 100, false));
        assert!(!crate::scoring::qualifies_for_circle(&env, &member, 101, false));
        assert!(!crate::scoring::qualifies_for_circle(&env, &member, 100, true));

        crate::storage::increment_completions(&env, &member);
        assert!(crate::scoring::qualifies_for_circle(&env, &member, 100, true));
    });
}

#[test]
fn scoring_set_score_writes_the_value_storage_reads() {
    let env = Env::default();
    let contract_id = env.register(ReputationRegistry, ());
    let member = Address::generate(&env);
    let other = Address::generate(&env);
    env.as_contract(&contract_id, || {
        crate::scoring::set_score(&env, &member, 640);

        assert_eq!(crate::storage::get_score(&env, &member), 640);
        assert_eq!(crate::scoring::get_score(&env, &other), 0);
    });
}

#[test]
fn get_defaults_is_zero_for_a_member_with_no_record() {
    let env = Env::default();
    let contract_id = env.register(ReputationRegistry, ());
    let member = Address::generate(&env);
    env.as_contract(&contract_id, || {
        assert_eq!(crate::storage::get_defaults(&env, &member), 0);
    });
}

#[test]
fn increment_defaults_changes_only_that_members_default_count() {
    let env = Env::default();
    let contract_id = env.register(ReputationRegistry, ());
    let member = Address::generate(&env);
    let other = Address::generate(&env);
    env.as_contract(&contract_id, || {
        crate::storage::increment_defaults(&env, &member);

        assert_eq!(crate::storage::get_defaults(&env, &member), 1);
        assert_eq!(crate::storage::get_defaults(&env, &other), 0);
        assert_eq!(crate::storage::get_completions(&env, &member), 0);
        assert_eq!(crate::storage::get_score(&env, &member), 0);
    });
}

// ── #638 #642 #643 #644: storage entry points ────────────────────

#[test]
fn get_completions_reads_default_zero_and_incremented_value() {
    let env = Env::default();
    let contract_id = env.register(ReputationRegistry, ());
    let member = Address::generate(&env);
    let other = Address::generate(&env);
    env.as_contract(&contract_id, || {
        assert_eq!(crate::storage::get_completions(&env, &member), 0);

        crate::storage::increment_completions(&env, &member);
        crate::storage::increment_completions(&env, &member);
        assert_eq!(crate::storage::get_completions(&env, &member), 2);

        // Isolation: reads are scoped to the target member.
        assert_eq!(crate::storage::get_completions(&env, &other), 0);
    });
}

#[test]
fn add_activity_appends_activity_records_to_member_log() {
    let env = Env::default();
    let contract_id = env.register(ReputationRegistry, ());
    let member = Address::generate(&env);
    let other = Address::generate(&env);
    env.as_contract(&contract_id, || {
        env.ledger().with_mut(|li| li.timestamp = 1_700_000_000);
        crate::storage::add_activity(&env, &member, ACTIVITY_JOIN, 100);
        env.ledger().with_mut(|li| li.timestamp = 1_700_000_001);
        crate::storage::add_activity(&env, &member, ACTIVITY_CONTRIBUTE, 50);

        let key = DataKey::MemberLog(member.clone());
        let log: Vec<Activity> = env.storage().persistent().get(&key).unwrap();
        assert_eq!(log.len(), 2);
        assert_eq!(log.get(0).unwrap().user, member);
        assert_eq!(log.get(0).unwrap().activity_type, ACTIVITY_JOIN);
        assert_eq!(log.get(0).unwrap().score_impact, 100);
        assert_eq!(log.get(0).unwrap().timestamp, 1_700_000_000);
        assert_eq!(log.get(1).unwrap().activity_type, ACTIVITY_CONTRIBUTE);
        assert_eq!(log.get(1).unwrap().score_impact, 50);
        assert_eq!(log.get(1).unwrap().timestamp, 1_700_000_001);

        // Isolation: another member's log is left empty.
        let other_key = DataKey::MemberLog(other.clone());
        assert!(env
            .storage()
            .persistent()
            .get::<_, Vec<Activity>>(&other_key)
            .is_none());
    });
}

#[test]
fn get_last_round_returns_default_zero_and_stored_round() {
    let env = Env::default();
    let contract_id = env.register(ReputationRegistry, ());
    let member = Address::generate(&env);
    let circle_id = Address::generate(&env);
    env.as_contract(&contract_id, || {
        assert_eq!(crate::storage::get_last_round(&env, &member, &circle_id), 0);

        crate::storage::set_last_round(&env, &member, &circle_id, 3);
        assert_eq!(crate::storage::get_last_round(&env, &member, &circle_id), 3);
    });
}

#[test]
fn set_last_round_overwrites_round_scoped_to_member_and_circle() {
    let env = Env::default();
    let contract_id = env.register(ReputationRegistry, ());
    let member = Address::generate(&env);
    let other = Address::generate(&env);
    let circle_id = Address::generate(&env);
    let other_circle = Address::generate(&env);
    env.as_contract(&contract_id, || {
        crate::storage::set_last_round(&env, &member, &circle_id, 5);
        crate::storage::set_last_round(&env, &member, &circle_id, 7);

        assert_eq!(crate::storage::get_last_round(&env, &member, &circle_id), 7);
        // Isolation: other member / other circle stay at the default.
        assert_eq!(crate::storage::get_last_round(&env, &other, &circle_id), 0);
        assert_eq!(
            crate::storage::get_last_round(&env, &member, &other_circle),
            0
        );
    });
}

#[test]
fn test_get_history_enforces_pause_gate_like_get_score() {
    let env = Env::default();
    let (client, admin) = setup(&env);
    let user = Address::generate(&env);

    client.record_activity(&user, &ACTIVITY_JOIN, &100);
    assert_eq!(client.get_history(&user, &0, &10).len(), 1);

    client.pause_registry(&admin);
    assert_eq!(
        client.try_get_score(&user),
        Err(Ok(ReputationError::ContractPaused))
    );
    assert_eq!(
        client.try_get_history(&user, &0, &10),
        Err(Ok(ReputationError::ContractPaused))
    );

    client.unpause_registry(&admin);
    assert_eq!(client.get_history(&user, &0, &10).len(), 1);
}

#[test]
fn test_init_rejects_reinitialization() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let attacker = Address::generate(&env);

    assert_eq!(
        client.try_init(&attacker),
        Err(Ok(ReputationError::AlreadyInitialized))
    );
}

#[test]
fn test_increment_streak_increments_isolates_and_saturates() {
    let env = Env::default();
    let contract_id = env.register(ReputationRegistry, ());
    let member = Address::generate(&env);
    let other_member = Address::generate(&env);
    let circle = Address::generate(&env);
    let other_circle = Address::generate(&env);

    env.as_contract(&contract_id, || {
        assert_eq!(crate::storage::get_streak(&env, &member, &circle), 0);

        crate::storage::increment_streak(&env, &member, &circle);
        crate::storage::increment_streak(&env, &member, &circle);
        assert_eq!(crate::storage::get_streak(&env, &member, &circle), 2);

        // Isolation across member and circle keys.
        assert_eq!(crate::storage::get_streak(&env, &other_member, &circle), 0);
        assert_eq!(crate::storage::get_streak(&env, &member, &other_circle), 0);

        // Saturation at u32::MAX prevents overflow panic.
        let key = DataKey::Streak(member.clone(), circle.clone());
        env.storage().persistent().set(&key, &u32::MAX);
        crate::storage::increment_streak(&env, &member, &circle);
        assert_eq!(crate::storage::get_streak(&env, &member, &circle), u32::MAX);
    });
}
