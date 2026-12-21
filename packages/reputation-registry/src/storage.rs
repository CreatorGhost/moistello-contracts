use crate::types::*;
use common::ttl;
use soroban_sdk::{Address, Env, Vec};

/// Get a member's raw MoiScore value
pub fn get_score(env: &Env, member: &Address) -> u32 {
    let key = DataKey::MemberScore(member.clone());
    let score = env.storage().persistent().get(&key).unwrap_or(0u32);
    ttl::extend_persistent(env, &key);
    score
}

/// Set a member's raw MoiScore value
pub fn set_score(env: &Env, member: &Address, score: u32) {
    let key = DataKey::MemberScore(member.clone());
    env.storage().persistent().set(&key, &score);
    ttl::extend_persistent(env, &key);
}

/// Get the current streak count for a member in a circle
pub fn get_streak(env: &Env, member: &Address, circle_id: &Address) -> u32 {
    let key = DataKey::Streak(member.clone(), circle_id.clone());
    let streak = env.storage().persistent().get(&key).unwrap_or(0u32);
    ttl::extend_persistent(env, &key);
    streak
}

/// Increment the streak count
pub fn increment_streak(env: &Env, member: &Address, circle_id: &Address) {
    let current = get_streak(env, member, circle_id);
    let key = DataKey::Streak(member.clone(), circle_id.clone());
    env.storage()
        .persistent()
        .set(&key, &current.saturating_add(1));
    ttl::extend_persistent(env, &key);
}

/// Get number of completed circles
pub fn get_completions(env: &Env, member: &Address) -> u32 {
    let key = DataKey::Completions(member.clone());
    let completions = env.storage().persistent().get(&key).unwrap_or(0u32);
    ttl::extend_persistent(env, &key);
    completions
}

/// Increment completions
pub fn increment_completions(env: &Env, member: &Address) {
    let current = get_completions(env, member);
    let key = DataKey::Completions(member.clone());
    env.storage()
        .persistent()
        .set(&key, &current.saturating_add(1));
    ttl::extend_persistent(env, &key);
}

/// Get number of defaults
pub fn get_defaults(env: &Env, member: &Address) -> u32 {
    let key = DataKey::Defaults(member.clone());
    let defaults = env.storage().persistent().get(&key).unwrap_or(0u32);
    ttl::extend_persistent(env, &key);
    defaults
}

/// Increment defaults
pub fn increment_defaults(env: &Env, member: &Address) {
    let current = get_defaults(env, member);
    let key = DataKey::Defaults(member.clone());
    env.storage()
        .persistent()
        .set(&key, &current.saturating_add(1));
    ttl::extend_persistent(env, &key);
}

/// Returns the current ledger timestamp from the Soroban environment.
///
/// Centralizes `env.ledger().timestamp()` behind a single audit point.
/// Stellar ledger timestamps are monotonic and determined by validator
/// consensus per close window (~5s); small drift within validator consensus
/// bounds is expected and tolerated since activity records are informational.
#[inline]
pub fn get_ledger_timestamp(env: &Env) -> u64 {
    env.ledger().timestamp()
}

/// Add an activity record
pub fn add_activity(env: &Env, member: &Address, activity_type: u32, impact: u32) {
    let key = DataKey::MemberLog(member.clone());
    let mut activities: Vec<Activity> = env
        .storage()
        .persistent()
        .get(&key)
        .unwrap_or_else(|| Vec::new(env));
    activities.push_back(Activity {
        user: member.clone(),
        activity_type,
        score_impact: impact,
        timestamp: get_ledger_timestamp(env),
    });
    env.storage().persistent().set(&key, &activities);
    ttl::extend_persistent(env, &key);
}

/// Returns the last recorded round number for `member` in `circle_id`.
///
/// Defaults to `0` if no round has been recorded for the `(member, circle_id)` pair.
///
/// # Authorization
/// Internal storage helper; callers are responsible for authorization checks.
///
/// # Arguments
/// * `member` — member address whose round cursor is queried.
/// * `circle_id` — circle contract address scoping the round number.
///
/// # Storage
/// Reads persistent key `DataKey::LastRound(member, circle_id)` and extends its TTL.
///
/// # Events
/// None.
pub fn get_last_round(env: &Env, member: &Address, circle_id: &Address) -> u32 {
    let key = DataKey::LastRound(member.clone(), circle_id.clone());
    let round = env.storage().persistent().get(&key).unwrap_or(0u32);
    ttl::extend_persistent(env, &key);
    round
}

/// Sets the last recorded round number for `member` in `circle_id`.
///
/// # Authorization
/// Internal storage helper; callers are responsible for authorization checks.
///
/// # Arguments
/// * `member` — member address whose round cursor is updated.
/// * `circle_id` — circle contract address scoping the round number.
/// * `round` — round number (`u32`) to store.
///
/// # Storage
/// Writes persistent key `DataKey::LastRound(member, circle_id)` and extends its TTL.
///
/// # Events
/// None.
pub fn set_last_round(env: &Env, member: &Address, circle_id: &Address, round: u32) {
    let key = DataKey::LastRound(member.clone(), circle_id.clone());
    env.storage().persistent().set(&key, &round);
    ttl::extend_persistent(env, &key);
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::testutils::Address as _;
    use soroban_sdk::Env;

    #[test]
    fn test_last_round_storage() {
        let env = Env::default();
        let member = Address::generate(&env);
        let circle_id = Address::generate(&env);
        assert_eq!(get_last_round(&env, &member, &circle_id), 0);
        set_last_round(&env, &member, &circle_id, 5);
        assert_eq!(get_last_round(&env, &member, &circle_id), 5);
    }
}

/// Issue #332: cumulative time-weighted contribution points earned by a member.
///
/// This is the running total of the time-scaled award granted by
/// [`crate::scoring::record_weighted_payment`]; it lets an indexer (or a test)
/// assert that early contributions are worth strictly more than late ones
/// without replaying the whole activity history.
pub fn get_time_weighted_points(env: &Env, member: &Address) -> u64 {
    env.storage().persistent().get(&DataKey::TimeWeightedPoints(member.clone()))
        .unwrap_or(0u64)
}

/// Adds `points` to the member's cumulative time-weighted contribution points.
pub fn add_time_weighted_points(env: &Env, member: &Address, points: u64) {
    let current = get_time_weighted_points(env, member);
    env.storage().persistent().set(
        &DataKey::TimeWeightedPoints(member.clone()),
        &current.saturating_add(points),
    );
}
