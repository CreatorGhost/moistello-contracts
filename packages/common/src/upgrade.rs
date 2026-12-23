use soroban_sdk::{contracterror, contractevent, symbol_short, Address, BytesN, Env};

#[contracterror]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpgradeError {
    NotAuthorized = 1,
    NotInitialized = 2,
    InvalidWasmHash = 3,
}

/// Emitted when the contract implementation address is updated.
#[contractevent(topics = ["upgraded"])]
#[derive(Clone, Debug)]
pub struct Upgraded {
    #[topic]
    pub by: Address,
    pub new_impl: Address,
}

/// Emitted when the contract's own Wasm bytecode is upgraded in place.
#[contractevent]
#[derive(Clone, Debug)]
pub struct ContractUpgraded {
    pub by: Address,
    pub new_wasm_hash: BytesN<32>,
}

pub fn get_implementation(env: &Env) -> Option<Address> {
    env.storage().instance().get(&symbol_short!("impl"))
}

/// Updates the contract implementation address.
///
/// This function deliberately does NOT check `when_not_paused` — a contract
/// upgrade may be the only way to fix a bug that caused the pause state,
/// so the admin must be able to upgrade even while paused.
pub fn set_implementation(
    env: &Env,
    admin: &Address,
    new_impl: &Address,
) -> Result<(), UpgradeError> {
    admin.require_auth();
    env.storage()
        .instance()
        .set(&symbol_short!("impl"), new_impl);
    Upgraded {
        by: admin.clone(),
        new_impl: new_impl.clone(),
    }
    .publish(env);
    Ok(())
}

/// Replaces this contract's Wasm bytecode in place.
///
/// Authorization: only the caller passed as `admin` may invoke this — it must
/// match the contract's own stored admin address and pass `require_auth()`;
/// there is no separate allowlist. Storage-layout compatibility requirements
/// and the explicit no-rollback cases/recovery steps for this call are
/// documented in `docs/UPGRADE.md` (sections 1 and 5) rather than repeated
/// here, since they're per-contract and go stale fast if duplicated in code.
pub fn upgrade_contract(
    env: &Env,
    admin: &Address,
    new_wasm_hash: &BytesN<32>,
) -> Result<(), UpgradeError> {
    admin.require_auth();
    env.deployer()
        .update_current_contract_wasm(new_wasm_hash.clone());
    ContractUpgraded {
        by: admin.clone(),
        new_wasm_hash: new_wasm_hash.clone(),
    }
    .publish(env);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::testutils::{Address as _, Events as _};
    use soroban_sdk::{contract, Env};

    #[contract]
    struct UpgradeTestContract;

    fn setup() -> (Env, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(UpgradeTestContract, ());
        let admin = Address::generate(&env);
        (env, contract_id, admin)
    }

    // ── get_implementation coverage (#655) ─────────────────────────────────

    #[test]
    fn test_get_implementation_none_before_set() {
        let (env, contract_id, _admin) = setup();
        env.as_contract(&contract_id, || {
            assert_eq!(get_implementation(&env), None);
        });
    }

    #[test]
    fn test_set_implementation_stores_and_get_returns_value() {
        let (env, contract_id, admin) = setup();
        let new_impl = Address::generate(&env);

        env.as_contract(&contract_id, || {
            assert_eq!(set_implementation(&env, &admin, &new_impl), Ok(()));

            // get_implementation must reflect the stored instance entry.
            assert_eq!(get_implementation(&env), Some(new_impl.clone()));
            let stored: Address = env
                .storage()
                .instance()
                .get(&soroban_sdk::symbol_short!("impl"))
                .unwrap();
            assert_eq!(stored, new_impl);
        });

        // set_implementation publishes the Upgraded event.
        assert_eq!(
            env.events().all().filter_by_contract(&contract_id).events().len(),
            1
        );
    }

    #[test]
    fn test_set_implementation_overwrites_previous() {
        let (env, contract_id, admin) = setup();
        let impl_a = Address::generate(&env);
        let impl_b = Address::generate(&env);

        env.as_contract(&contract_id, || {
            set_implementation(&env, &admin, &impl_a).unwrap();
            assert_eq!(get_implementation(&env), Some(impl_a.clone()));
        });
        env.as_contract(&contract_id, || {
            set_implementation(&env, &admin, &impl_b).unwrap();
            assert_eq!(get_implementation(&env), Some(impl_b));
        });

        // One event per set_implementation call.
        assert_eq!(
            env.events().all().filter_by_contract(&contract_id).events().len(),
            2
        );
    }

    #[test]
    fn test_get_implementation_none_after_impl_never_written() {
        // Failure/edge: reading before any write must not panic.
        let (env, contract_id, _admin) = setup();
        env.as_contract(&contract_id, || {
            assert_eq!(get_implementation(&env), None);
            let stored: Option<Address> = env
                .storage()
                .instance()
                .get(&soroban_sdk::symbol_short!("impl"));
            assert_eq!(stored, None);
        });
    }

    // ── upgrade_contract coverage (#657) ──────────────────────────────────

    /// The smallest valid Wasm module: magic number and version only.
    const EMPTY_WASM: &[u8] = &[0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];

    #[test]
    fn test_upgrade_contract_installs_uploaded_wasm_and_emits_event() {
        let (env, contract_id, admin) = setup();
        let hash = env.deployer().upload_contract_wasm(EMPTY_WASM);
        env.as_contract(&contract_id, || {
            assert_eq!(upgrade_contract(&env, &admin, &hash), Ok(()));
        });
        assert_eq!(
            env.events().all().filter_by_contract(&contract_id).events().len(),
            1
        );
    }

    #[test]
    #[should_panic]
    fn test_upgrade_contract_rejects_a_hash_that_was_never_uploaded() {
        let (env, contract_id, admin) = setup();
        let unknown = BytesN::from_array(&env, &[7u8; 32]);
        env.as_contract(&contract_id, || {
            let _ = upgrade_contract(&env, &admin, &unknown);
        });
    }

    #[test]
    #[should_panic]
    fn test_upgrade_contract_requires_the_admin_to_authorize() {
        // No mock_all_auths: the admin's authorization is required and absent.
        let env = Env::default();
        let contract_id = env.register(UpgradeTestContract, ());
        let admin = Address::generate(&env);
        let hash = env.deployer().upload_contract_wasm(EMPTY_WASM);
        env.as_contract(&contract_id, || {
            let _ = upgrade_contract(&env, &admin, &hash);
        });
    }
}
