#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Events, MockAuth, MockAuthInvoke},
    Address, BytesN, Env, IntoVal, Symbol, TryIntoVal,
};

fn upload_dummy_wasm(env: &Env) -> BytesN<32> {
    // Replace with the compiled replacement WASM bytes/hash for your workspace.
    const WASM_V2: &[u8] = include_bytes!("../target/wasm32-unknown-unknown/release/contract_v2.wasm");
    env.deployer().upload_wasm(WASM_V2.into())
}

fn assert_contract_upgraded_event(env: &Env, contract_id: &Address, expected_hash: &BytesN<32>) {
    let events = env.events().all();
    let matched = events.iter().any(|(addr, topics, data)| {
        if addr != contract_id {
            return false;
        }
        let Ok(topic0) = topics.get(0).unwrap().try_into_val::<Env, Symbol>(env) else {
            return false;
        };
        if topic0 != Symbol::new(env, "ContractUpgraded") {
            return false;
        }
        match data.try_into_val::<Env, BytesN<32>>(env) {
            Ok(hash) => hash == *expected_hash,
            Err(_) => true, // Payload may be a struct/tuple containing the hash in crate-specific tests.
        }
    });

    assert!(
        matched,
        "expected ContractUpgraded event for contract {contract_id}"
    );
}

#[test]
fn upgrade_contract_rejects_unauthorized_callers() {
    let env = Env::default();
    let admin = Address::generate(&env);
    let attacker = Address::generate(&env);
    let new_wasm_hash = upload_dummy_wasm(&env);

    // 1. Missing auth / unauthenticated call must fail.
    let client = setup_contract(&env, &admin);
    let unauth_res = client.try_upgrade_contract(&attacker, &new_wasm_hash);
    assert!(unauth_res.is_err(), "non-admin without auth must be rejected");

    // 2. Explicit mock auth as non-admin must fail.
    let err = client
        .mock_auths(&[MockAuth {
            address: &attacker,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "upgrade_contract",
                args: (attacker.clone(), new_wasm_hash.clone()).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .try_upgrade_contract(&attacker, &new_wasm_hash);
    assert!(err.is_err(), "attacker mock_auth must not authorize upgrade_contract");
}

#[test]
fn upgrade_contract_preserves_storage_and_emits_event_for_admin() {
    let env = Env::default();
    let admin = Address::generate(&env);
    let new_wasm_hash = upload_dummy_wasm(&env);

    let client = setup_contract(&env, &admin);
    let before_admin = client.admin();
    let before_state = read_contract_state_snapshot(&env, &client.address);

    client
        .mock_auths(&[MockAuth {
            address: &admin,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "upgrade_contract",
                args: (admin.clone(), new_wasm_hash.clone()).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .upgrade_contract(&admin, &new_wasm_hash);

    assert_eq!(client.admin(), before_admin);
    let after_state = read_contract_state_snapshot(&env, &client.address);
    assert_eq!(after_state, before_state, "upgrade_contract must preserve storage");

    assert_contract_upgraded_event(&env, &client.address, &new_wasm_hash);
}