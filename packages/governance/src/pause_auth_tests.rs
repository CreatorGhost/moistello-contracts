#![cfg(test)]
//! Role checks on the governance emergency pause (issue #931).
//!
//! `pause` and `unpause` must only succeed for the admin stored at `init`:
//! any other caller gets `GovernanceError::Unauthorized` and the pause flag
//! does not move. The stored admin must also sign the call itself
//! (`require_auth`), so a matching address alone is not enough.

use crate::types::{GovernanceConfig, GovernanceError};
use crate::{Governance, GovernanceClient};
use soroban_sdk::testutils::{Address as _, AuthorizedFunction};
use soroban_sdk::{Address, Env, IntoVal, Symbol};

fn config() -> GovernanceConfig {
    GovernanceConfig {
        proposal_deposit: 100i128,
        voting_period_seconds: 604800u64,
        timelock_seconds: 86400u64,
        quorum_votes: 1u32,
        pass_threshold_bps: 5000u32,
        min_proposal_deposit: 100i128,
    }
}

fn setup(env: &Env) -> (GovernanceClient<'_>, Address) {
    let admin = Address::generate(env);
    let contract_id = env.register(Governance, ());
    let client = GovernanceClient::new(env, &contract_id);
    env.mock_all_auths();
    client.init(&admin, &config());
    (client, admin)
}

/// `queue_config_update` is guarded by the pause flag, so it tells us whether
/// the contract is live without needing a dedicated getter.
fn is_live(client: &GovernanceClient<'_>, admin: &Address) -> bool {
    let live = client.try_queue_config_update(admin, &config()).is_ok();
    if live {
        client.cancel_config_update(admin);
    }
    live
}

#[test]
fn non_admin_pause_is_rejected_with_unauthorized_and_leaves_contract_live() {
    let env = Env::default();
    let (client, admin) = setup(&env);
    let outsider = Address::generate(&env);

    assert_eq!(client.try_pause(&outsider), Err(Ok(GovernanceError::Unauthorized)));
    assert!(is_live(&client, &admin));
}

#[test]
fn non_admin_unpause_is_rejected_and_contract_stays_paused() {
    let env = Env::default();
    let (client, admin) = setup(&env);
    let outsider = Address::generate(&env);

    client.pause(&admin);
    assert_eq!(client.try_unpause(&outsider), Err(Ok(GovernanceError::Unauthorized)));
    assert!(!is_live(&client, &admin));

    client.unpause(&admin);
    assert!(is_live(&client, &admin));
}

#[test]
fn contract_address_itself_is_not_treated_as_admin() {
    let env = Env::default();
    let (client, admin) = setup(&env);
    let self_address = client.address.clone();

    assert_eq!(client.try_pause(&self_address), Err(Ok(GovernanceError::Unauthorized)));
    client.pause(&admin);
    assert_eq!(client.try_unpause(&self_address), Err(Ok(GovernanceError::Unauthorized)));
    assert!(!is_live(&client, &admin));
}

#[test]
fn pause_and_unpause_before_init_return_not_initialized() {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(Governance, ());
    let client = GovernanceClient::new(&env, &contract_id);
    let caller = Address::generate(&env);

    assert_eq!(client.try_pause(&caller), Err(Ok(GovernanceError::NotInitialized)));
    assert_eq!(client.try_unpause(&caller), Err(Ok(GovernanceError::NotInitialized)));
}

#[test]
fn admin_pause_and_unpause_require_the_admins_own_signature() {
    let env = Env::default();
    let (client, admin) = setup(&env);

    client.pause(&admin);
    let auths = env.auths();
    assert_eq!(auths.len(), 1);
    let (signer, invocation) = &auths[0];
    assert_eq!(signer, &admin);
    assert_eq!(
        invocation.function,
        AuthorizedFunction::Contract((
            client.address.clone(),
            Symbol::new(&env, "pause"),
            (admin.clone(),).into_val(&env),
        ))
    );

    client.unpause(&admin);
    let auths = env.auths();
    assert_eq!(auths.len(), 1);
    let (signer, invocation) = &auths[0];
    assert_eq!(signer, &admin);
    assert_eq!(
        invocation.function,
        AuthorizedFunction::Contract((
            client.address.clone(),
            Symbol::new(&env, "unpause"),
            (admin.clone(),).into_val(&env),
        ))
    );
}

#[test]
fn rejected_callers_record_no_authorization() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let outsider = Address::generate(&env);

    let _ = client.try_pause(&outsider);
    assert!(env.auths().is_empty());
}

#[test]
fn admin_pause_and_unpause_are_idempotent() {
    let env = Env::default();
    let (client, admin) = setup(&env);

    client.pause(&admin);
    client.pause(&admin);
    assert!(!is_live(&client, &admin));

    client.unpause(&admin);
    client.unpause(&admin);
    assert!(is_live(&client, &admin));
}
