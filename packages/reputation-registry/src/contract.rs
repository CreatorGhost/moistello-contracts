use crate::types::*;
use common::{pause, ttl};
use soroban_sdk::{symbol_short, Address, Env, Vec};

const ACTIVITY_PAGE_SIZE: u32 = 50;

/// Initializes the reputation registry with an administrator address.
///
/// # Authorization
/// Requires `admin.require_auth()`. May only be called once.
///
/// # Arguments
/// * `admin` — registry administrator address.
///
/// # Storage
/// Writes instance key `DataKey::Admin` and extends instance TTL.
///
/// # Events
/// None.
///
/// # Errors
/// * [`ReputationError::AlreadyInitialized`] if the registry is already initialized.
pub fn init(env: &Env, admin: &Address) -> Result<(), ReputationError> {
    admin.require_auth();
    if env.storage().instance().has(&DataKey::Admin) {
        return Err(ReputationError::AlreadyInitialized);
    }
    env.storage().instance().set(&DataKey::Admin, admin);
    ttl::extend_instance(env);
    Ok(())
}

/// Records a reputation activity for `user`, updates their [`MoiScore`] and tier,
/// and appends the entry to their paginated activity history.
///
/// The score is saturating-added and clamped to a maximum of `1000`.
/// Tiers are assigned as: Bronze (`0..=199`), Silver (`200..=399`),
/// Gold (`400..=599`), Platinum (`600..=799`), and Diamond (`800..=1000`).
///
/// # Authorization
/// Requires `user.require_auth()`. Rejected while paused.
/// Note (Issue #221): relies on callers invoking from trusted circle contracts
/// for data integrity.
///
/// # Arguments
/// * `user` — address whose reputation record is updated.
/// * `t` — activity type constant (`ACTIVITY_JOIN = 0`, `ACTIVITY_CONTRIBUTE = 1`,
///   `ACTIVITY_COMPLETE = 2`, `ACTIVITY_DEFAULT = 3`, `ACTIVITY_PAYOUT_RECEIVED = 4`).
/// * `impact` — score points (`0..=1000`) to add to the user's score.
///
/// # Storage
/// Extends instance TTL; reads and writes persistent keys `DataKey::Score(user)`,
/// `DataKey::UserActivityCount(user)`, and `DataKey::UserActivityPage(user, page_index)`,
/// extending their TTLs.
///
/// # Events
/// * Always emits `(contract_address, "activity")` with [`ActivityRecorded`].
/// * Emits `(contract_address, "score_up")` with [`ScoreUpdated`] when the score changes.
///
/// # Errors
/// * [`ReputationError::ContractPaused`] if the contract is paused.
/// * [`ReputationError::InvalidActivityType`] if `t > ACTIVITY_PAYOUT_RECEIVED`.
/// * [`ReputationError::InvalidScoreImpact`] if `impact > 1000`.
/// * [`ReputationError::Overflow`] if the activity counter or a circle/streak
///   counter would overflow `u32`.
pub fn record(env: &Env, user: &Address, t: u32, impact: u32) -> Result<(), ReputationError> {
    pause::when_not_paused(env).map_err(|_| ReputationError::ContractPaused)?;
    // Trust Model (Issue #221): This function relies entirely on cross-contract calls from
    // trusted circle contracts for data integrity. user.require_auth() prevents arbitrary
    // invocation, but does not prevent inflation if called by an unverified circle contract.
    user.require_auth();
    if t > ACTIVITY_PAYOUT_RECEIVED {
        return Err(ReputationError::InvalidActivityType);
    }
    if impact > 1000 {
        return Err(ReputationError::InvalidScoreImpact);
    }
    ttl::extend_instance(env);
    // Checked before any write so an overflowing counter leaves state untouched.
    let total_acts: u32 = env
        .storage()
        .persistent()
        .get(&DataKey::UserActivityCount(user.clone()))
        .unwrap_or(0);
    let next_total_acts = total_acts.checked_add(1).ok_or(ReputationError::Overflow)?;
    let now = env.ledger().timestamp();
    let mut score = env
        .storage()
        .persistent()
        .get(&DataKey::Score(user.clone()))
        .unwrap_or_else(|| MoiScore {
            user: user.clone(),
            score: 0,
            tier: TIER_BRONZE,
            total_circles: 0,
            completed_circles: 0,
            defaulted_circles: 0,
            streak_count: 0,
            last_activity_at: now,
            updated_at: now,
        });
    let old = score.score;
    let ns = score.score.saturating_add(impact);
    score.score = if ns > 1000 { 1000 } else { ns };
    match t {
        ACTIVITY_JOIN => {
            score.total_circles = score
                .total_circles
                .checked_add(1)
                .ok_or(ReputationError::Overflow)?;
        }
        ACTIVITY_CONTRIBUTE => {
            score.streak_count = score
                .streak_count
                .checked_add(1)
                .ok_or(ReputationError::Overflow)?;
        }
        ACTIVITY_COMPLETE => {
            score.completed_circles = score
                .completed_circles
                .checked_add(1)
                .ok_or(ReputationError::Overflow)?;
        }
        ACTIVITY_DEFAULT => {
            score.defaulted_circles = score
                .defaulted_circles
                .checked_add(1)
                .ok_or(ReputationError::Overflow)?;
            score.streak_count = 0;
        }
        _ => {}
    }
    score.tier = if score.score >= 800 {
        TIER_DIAMOND
    } else if score.score >= 600 {
        TIER_PLATINUM
    } else if score.score >= 400 {
        TIER_GOLD
    } else if score.score >= 200 {
        TIER_SILVER
    } else {
        TIER_BRONZE
    };
    score.last_activity_at = now;
    score.updated_at = now;
    let score_key = DataKey::Score(user.clone());
    env.storage().persistent().set(&score_key, &score);
    ttl::extend_persistent(env, &score_key);

    // Paginated activity storage per user (fixes #245)
    let page_index = total_acts / ACTIVITY_PAGE_SIZE;
    let page_key = DataKey::UserActivityPage(user.clone(), page_index);
    let mut acts: Vec<Activity> = env
        .storage()
        .persistent()
        .get(&page_key)
        .unwrap_or_else(|| Vec::new(env));
    acts.push_back(Activity {
        user: user.clone(),
        activity_type: t,
        score_impact: impact,
        timestamp: now,
    });
    env.storage().persistent().set(&page_key, &acts);
    ttl::extend_persistent(env, &page_key);
    let count_key = DataKey::UserActivityCount(user.clone());
    env.storage().persistent().set(&count_key, &next_total_acts);
    ttl::extend_persistent(env, &count_key);

    env.events().publish(
        (env.current_contract_address(), symbol_short!("activity")),
        ActivityRecorded {
            user: user.clone(),
            activity_type: t,
            score_impact: impact,
            new_score: score.score,
        },
    );
    if old != score.score {
        env.events().publish(
            (env.current_contract_address(), symbol_short!("score_up")),
            ScoreUpdated {
                user: user.clone(),
                old_score: old,
                new_score: score.score,
                tier: score.tier,
            },
        );
    }
    Ok(())
}

// Issue #220: filed against a version of this contract that stored scores
// under a single shared `DataKey::Scores` key, so every user's `record()`
// overwrote the same slot. That's already been fixed here — the key is
// `DataKey::Score(Address)`, one persistent entry per user — confirmed by
// reading both this function and `record()` above, which write/read the
// same per-user key. No behavior change in this PR.
/// Returns the stored [`MoiScore`] for user `u`, or a default zeroed Bronze record
/// if the user has no recorded activity yet.
///
/// # Authorization
/// Read-only; no caller auth required. Rejected while paused.
///
/// # Arguments
/// * `u` — user address whose score record is queried.
///
/// # Storage
/// Extends instance TTL; reads persistent key `DataKey::Score(u)` and extends its TTL.
///
/// # Events
/// None.
///
/// # Errors
/// * [`ReputationError::ContractPaused`] if the contract is paused.
pub fn get_score(env: &Env, u: &Address) -> Result<MoiScore, ReputationError> {
    pause::when_not_paused(env).map_err(|_| ReputationError::ContractPaused)?;
    ttl::extend_instance(env);
    let score_key = DataKey::Score(u.clone());
    let stored: Option<MoiScore> = env.storage().persistent().get(&score_key);
    ttl::extend_persistent(env, &score_key);
    Ok(stored.unwrap_or_else(|| MoiScore {
        user: u.clone(),
        score: 0,
        tier: TIER_BRONZE,
        total_circles: 0,
        completed_circles: 0,
        defaulted_circles: 0,
        streak_count: 0,
        last_activity_at: 0,
        updated_at: 0,
    }))
}

/// Returns a paginated slice of recorded [`Activity`] entries for `user`.
///
/// # Authorization
/// Read-only; no caller auth required. Rejected while paused.
///
/// # Arguments
/// * `user` — user address whose history is queried.
/// * `page` — zero-based page index (`u32`).
/// * `page_size` — maximum number of activities to return; `0` returns an empty list.
///
/// # Storage
/// Extends instance TTL; reads persistent key `DataKey::UserActivityCount(user)` and
/// the required `DataKey::UserActivityPage(user, page_index)` entries, extending
/// their TTLs.
///
/// # Events
/// None.
///
/// # Errors
/// * [`ReputationError::ContractPaused`] if the contract is paused.
pub fn get_history(
    env: &Env,
    user: &Address,
    page: u32,
    page_size: u32,
) -> Result<Vec<Activity>, ReputationError> {
    pause::when_not_paused(env).map_err(|_| ReputationError::ContractPaused)?;
    let mut out = Vec::new(env);
    if page_size == 0 {
        return Ok(out);
    }
    ttl::extend_instance(env);
    let count_key = DataKey::UserActivityCount(user.clone());
    let total: u32 = env.storage().persistent().get(&count_key).unwrap_or(0);
    ttl::extend_persistent(env, &count_key);
    let start = page.saturating_mul(page_size);
    if start >= total {
        return Ok(out);
    }
    let end = start.saturating_add(page_size).min(total);
    let mut current_page_idx = u32::MAX;
    let mut current_page_vec: Option<Vec<Activity>> = None;
    for idx in start..end {
        let p_idx = idx / ACTIVITY_PAGE_SIZE;
        let offset = idx % ACTIVITY_PAGE_SIZE;
        if p_idx != current_page_idx {
            current_page_idx = p_idx;
            let page_key = DataKey::UserActivityPage(user.clone(), p_idx);
            current_page_vec = env.storage().persistent().get(&page_key);
            ttl::extend_persistent(env, &page_key);
        }
        if let Some(ref p_vec) = current_page_vec {
            if let Some(act) = p_vec.get(offset) {
                out.push_back(act);
            }
        }
    }
    Ok(out)
}

/// Pauses all registry operations guarded by `when_not_paused` (emergency stop).
///
/// # Authorization
/// Caller `a` must match the stored admin; delegates auth verification and state
/// update to `common::pause::pause`.
///
/// # Arguments
/// * `a` — registry administrator address.
///
/// # Storage
/// Reads instance key `DataKey::Admin`, extends instance TTL, and updates the
/// pause flag via `common::pause::pause`.
///
/// # Events
/// Emits the pause event from `common::pause::pause`.
///
/// # Errors
/// * [`ReputationError::NotInitialized`] if the registry has not been initialized.
/// * [`ReputationError::Unauthorized`] if `a` does not match the stored admin.
/// * [`ReputationError::ContractPaused`] if `common::pause::pause` returns an error.
pub fn pause(env: &Env, a: &Address) -> Result<(), ReputationError> {
    let s: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(ReputationError::NotInitialized)?;
    if a != &s {
        return Err(ReputationError::Unauthorized);
    }
    ttl::extend_instance(env);
    pause::pause(env, a).map_err(|_| ReputationError::ContractPaused)
}

/// Resumes registry operations after a pause.
///
/// # Authorization
/// Caller `a` must match the stored admin; delegates auth verification and state
/// update to `common::pause::unpause`.
///
/// # Arguments
/// * `a` — registry administrator address.
///
/// # Storage
/// Reads instance key `DataKey::Admin`, extends instance TTL, and updates the
/// pause flag via `common::pause::unpause`.
///
/// # Events
/// Emits the unpause event from `common::pause::unpause`.
///
/// # Errors
/// * [`ReputationError::NotInitialized`] if the registry has not been initialized.
/// * [`ReputationError::Unauthorized`] if `a` does not match the stored admin.
/// * [`ReputationError::ContractPaused`] if `common::pause::unpause` returns an error.
pub fn unpause(env: &Env, a: &Address) -> Result<(), ReputationError> {
    let s: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(ReputationError::NotInitialized)?;
    if a != &s {
        return Err(ReputationError::Unauthorized);
    }
    ttl::extend_instance(env);
    pause::unpause(env, a).map_err(|_| ReputationError::ContractPaused)
}
