#![cfg_attr(not(test), no_std)]
mod contract;
pub mod scoring;
pub mod storage;
#[cfg(test)]
mod arithmetic_tests;
#[cfg(test)]
mod test;
mod types;
use soroban_sdk::{contract, contractimpl, Address, Env};

/// # Reputation Registry Contract
///
/// On-chain reputation system (MoiScore) for Moistello circle members.
/// Tracks payment history, circle completions, defaults, and applies inactivity decay.
///
/// ## Example: Initialize the registry
///
/// ```no_run
/// use soroban_sdk::{Address, Env, String};
/// use reputation_registry::ReputationRegistryClient;
///
/// let env = Env::default();
/// let admin = Address::from_string(&soroban_sdk::String::from_str(&env, "GAADMIN..."));
/// let registry_id = Address::from_string(&soroban_sdk::String::from_str(&env, "GAREGISTRY..."));
///
/// let client = ReputationRegistryClient::new(&env, &registry_id);
/// client.init(&admin);
/// ```
///
/// ## Example: Record on-time payment activity
///
/// ```no_run
/// use soroban_sdk::{Address, Env, String};
/// use reputation_registry::ReputationRegistryClient;
///
/// let env = Env::default();
/// let registry_id = Address::from_string(&soroban_sdk::String::from_str(&env, "GAREGISTRY..."));
/// let member = Address::from_string(&soroban_sdk::String::from_str(&env, "GAMEMBER..."));
/// let circle_id = Address::from_string(&soroban_sdk::String::from_str(&env, "GACIRCLE..."));
/// let amount = 100_0000000i128;
/// let round = 1u32;
///
/// let client = ReputationRegistryClient::new(&env, &registry_id);
/// let new_score = client.record_on_time_payment(&member, &circle_id, &amount, &round);
/// ```
///
/// ## Example: Record circle completion
///
/// ```no_run
/// use soroban_sdk::{Address, Env, String};
/// use reputation_registry::ReputationRegistryClient;
///
/// let env = Env::default();
/// let registry_id = Address::from_string(&soroban_sdk::String::from_str(&env, "GAREGISTRY..."));
/// let member = Address::from_string(&soroban_sdk::String::from_str(&env, "GAMEMBER..."));
///
/// let client = ReputationRegistryClient::new(&env, &registry_id);
/// let new_score = client.record_circle_completion(&member);
/// ```
///
/// ## Example: Record default
///
/// ```no_run
/// use soroban_sdk::{Address, Env, String};
/// use reputation_registry::ReputationRegistryClient;
///
/// let env = Env::default();
/// let registry_id = Address::from_string(&soroban_sdk::String::from_str(&env, "GAREGISTRY..."));
/// let member = Address::from_string(&soroban_sdk::String::from_str(&env, "GAMEMBER..."));
///
/// let client = ReputationRegistryClient::new(&env, &registry_id);
/// let new_score = client.record_default(&member);
/// ```
///
/// ## Example: Get member's MoiScore
///
/// ```no_run
/// use soroban_sdk::{Address, Env, String};
/// use reputation_registry::ReputationRegistryClient;
///
/// let env = Env::default();
/// let registry_id = Address::from_string(&soroban_sdk::String::from_str(&env, "GAREGISTRY..."));
/// let member = Address::from_string(&soroban_sdk::String::from_str(&env, "GAMEMBER..."));
///
/// let client = ReputationRegistryClient::new(&env, &registry_id);
/// let score = client.get_moi_score(&member);
/// ```
///
/// ## Example: Get member's tier
///
/// ```no_run
/// use soroban_sdk::{Address, Env, String};
/// use reputation_registry::ReputationRegistryClient;
///
/// let env = Env::default();
/// let registry_id = Address::from_string(&soroban_sdk::String::from_str(&env, "GAREGISTRY..."));
/// let member = Address::from_string(&soroban_sdk::String::from_str(&env, "GAMEMBER..."));
///
/// let client = ReputationRegistryClient::new(&env, &registry_id);
/// let tier = client.get_moi_tier(&member);
/// ```
///
/// ## Example: Apply inactivity decay
///
/// ```no_run
/// use soroban_sdk::{Address, Env, String};
/// use reputation_registry::ReputationRegistryClient;
///
/// let env = Env::default();
/// let registry_id = Address::from_string(&soroban_sdk::String::from_str(&env, "GAREGISTRY..."));
/// let member = Address::from_string(&soroban_sdk::String::from_str(&env, "GAMEMBER..."));
/// let days_inactive = 30u64;
///
/// let client = ReputationRegistryClient::new(&env, &registry_id);
/// let new_score = client.apply_inactivity_decay(&member, &days_inactive);
/// ```
#[contract]
pub struct ReputationRegistry;
#[contractimpl]
impl ReputationRegistry {
    /// Initializes the reputation registry with an `admin` address.
    ///
    /// Requires `admin` authorization. Writes admin configuration to instance storage.
    /// Fails with `ReputationError::AlreadyInitialized` if already initialized.
    pub fn init(env: Env, admin: Address) -> Result<(), types::ReputationError> {
        contract::init(&env, &admin)
    }

    /// Records a scored reputation activity for `user`.
    ///
    /// Requires authorized caller and an unpaused contract. Updates `user`'s score and
    /// appends an `Activity` entry in persistent storage. Fails if paused or unauthorized.
    pub fn record_activity(
        env: Env,
        user: Address,
        activity_type: u32,
        score_impact: u32,
    ) -> Result<(), types::ReputationError> {
        contract::record(&env, &user, activity_type, score_impact)
    }

    /// Returns the stored `MoiScore` record for `user`.
    ///
    /// Read-only; no authorization required. Fails with `ReputationError::ContractPaused` if paused
    /// or `ReputationError::NotFound` if the user has no recorded score.
    pub fn get_score(env: Env, user: Address) -> Result<types::MoiScore, types::ReputationError> {
        contract::get_score(&env, &user)
    }

    /// Returns a paginated slice of reputation activity records for `user`.
    ///
    /// Read-only; no authorization required. `page` is 0-indexed and `page_size` bounds the page length.
    pub fn get_history(
        env: Env,
        user: Address,
        page: u32,
        page_size: u32,
    ) -> Result<soroban_sdk::Vec<types::Activity>, types::ReputationError> {
        contract::get_history(&env, &user, page, page_size)
    }

    /// Pauses reputation registry operations.
    ///
    /// Requires admin authorization. Sets the pause flag in instance storage and emits `Paused`.
    pub fn pause_registry(env: Env, admin: Address) -> Result<(), types::ReputationError> {
        contract::pause(&env, &admin)
    }

    /// Unpauses reputation registry operations.
    ///
    /// Requires admin authorization. Clears the pause flag in instance storage and emits `Unpaused`.
    pub fn unpause_registry(env: Env, admin: Address) -> Result<(), types::ReputationError> {
        contract::unpause(&env, &admin)
    }

    /// Calculates the required collateral percentage (in basis points / percent units) for `member`.
    ///
    /// Read-only; derives collateral requirement from `member`'s current MoiScore.
    pub fn calc_collateral(env: Env, member: Address) -> u32 {
        scoring::calculate_collateral(&env, &member)
    }

    /// Calculates the maximum allowed circle member count for `member` based on their MoiScore.
    ///
    /// Read-only; no authorization required.
    pub fn calc_max_size(env: Env, member: Address) -> u32 {
        scoring::max_circle_size(&env, &member)
    }

    /// Calculates the maximum permitted contribution amount (in token base units) for `member`.
    ///
    /// Read-only; no authorization required.
    pub fn calc_max_contrib(env: Env, member: Address) -> i128 {
        scoring::max_contribution(&env, &member)
    }

    // ── #53: enhanced on-chain scoring (tier-aware, streak/volume-aware) ──

    /// Returns the numeric MoiScore (`u32`) for `member` from persistent storage.
    ///
    /// Read-only; returns the default starting score if `member` has no prior record.
    pub fn get_moi_score(env: Env, member: Address) -> u32 {
        crate::storage::get_score(&env, &member)
    }
    /// Issue #332: the same award as `record_on_time_payment`, scaled by the
    /// contribution's time weight in basis points (0..=10_000). A caller that
    /// passes 10_000 gets the legacy flat award; anything lower is prorated.
    pub fn record_weighted_contribution(env:Env,member:Address,circle_id:Address,amount:i128,round:u32,time_weight_bps:u32)->Result<u32,types::ReputationError>{
        common::pause::when_not_paused(&env).map_err(|_|types::ReputationError::ContractPaused)?;
        member.require_auth();
        Ok(scoring::record_weighted_payment(&env,&member,&circle_id,amount,round,time_weight_bps))
    }
    /// Issue #332: cumulative time-weighted contribution points earned by a member.
    pub fn get_time_weighted_points(env:Env,member:Address)->u64{crate::storage::get_time_weighted_points(&env,&member)}
    pub fn record_circle_completion(env:Env,member:Address)->Result<u32,types::ReputationError>{
        common::pause::when_not_paused(&env).map_err(|_|types::ReputationError::ContractPaused)?;
        member.require_auth();
        Ok(scoring::record_circle_completion(&env,&member))
    }

    /// Records an on-time contribution payment for `member` in `circle_id` and returns the updated score.
    ///
    /// Requires `member` authorization and an unpaused contract. `amount` is in token base units
    /// and `round` is the 1-based circle round index. Updates score, streak, and volume in persistent
    /// storage. Fails with `ReputationError::ContractPaused` when paused.
    pub fn record_on_time_payment(
        env: Env,
        member: Address,
        circle_id: Address,
        amount: i128,
        round: u32,
    ) -> Result<u32, types::ReputationError> {
        common::pause::when_not_paused(&env).map_err(|_| types::ReputationError::ContractPaused)?;
        member.require_auth();
        Ok(scoring::record_on_time_payment(&env, &member, &circle_id, amount, round))
    }

    /// Records a completed savings circle for `member` and returns the updated MoiScore.
    ///
    /// Requires `member` authorization and an unpaused contract. Updates persistent score and
    /// completion counters. Fails with `ReputationError::ContractPaused` when paused.
    pub fn record_circle_completion(
        env: Env,
        member: Address,
    ) -> Result<u32, types::ReputationError> {
        common::pause::when_not_paused(&env).map_err(|_| types::ReputationError::ContractPaused)?;
        member.require_auth();
        Ok(scoring::record_circle_completion(&env, &member))
    }

    /// Records a payment default for `member`, applying score penalty and resetting streak.
    ///
    /// Requires `member` authorization and an unpaused contract. Updates persistent storage and
    /// returns the penalized MoiScore. Fails with `ReputationError::ContractPaused` when paused.
    pub fn record_default(env: Env, member: Address) -> Result<u32, types::ReputationError> {
        common::pause::when_not_paused(&env).map_err(|_| types::ReputationError::ContractPaused)?;
        member.require_auth();
        Ok(scoring::record_default(&env, &member))
    }

    /// Applies inactivity score decay to `member` for `days_inactive` elapsed days.
    ///
    /// Requires `member` authorization and an unpaused contract. Updates `member`'s score in
    /// persistent storage and returns the decayed score. Fails with `ReputationError::ContractPaused`
    /// when paused.
    pub fn apply_inactivity_decay(
        env: Env,
        member: Address,
        days_inactive: u64,
    ) -> Result<u32, types::ReputationError> {
        common::pause::when_not_paused(&env).map_err(|_| types::ReputationError::ContractPaused)?;
        member.require_auth();
        Ok(scoring::apply_inactivity_decay(&env, &member, days_inactive))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_smoke_compile() {
        assert!(true);
    }
    #[test]
    fn test_types_compile() {
        assert!(true);
    }
}
