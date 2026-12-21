#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Events, MockAuth, MockAuthInvoke},
    Address, BytesN, Env, IntoVal, Symbol, TryIntoVal,
};

fn factory_event_count(env: &Env, factory_id: &Address) -> usize {
    env.events()
        .all()
        .iter()
        .filter(|(addr, _, _)| addr == factory_id)
        .count()
}

#[test]
fn duplicate_canonical_circle_deployment_is_rejected_and_preserves_state() {
    let env = Env::default();
    let admin = Address::generate(&env);
    let creator = Address::generate(&env);
    let wasm_hash = BytesN::from_array(&env, &[7u8; 32]);
    let slug = Symbol::new(&env, "alpha-circle");

    let client = setup_factory(&env, &admin, &wasm_hash);

    let auth = MockAuth {
        address: &creator,
        invoke: &MockAuthInvoke {
            contract: &client.address,
            fn_name: "deploy_circle",
            args: (creator.clone(), slug.clone()).into_val(&env),
            sub_invokes: &[],
        },
    };

    // First deployment succeeds.
    let first_circle_id = client
        .mock_auths(&[auth.clone()])
        .deploy_circle(&creator, &slug);

    let count_after_first = client.circle_count();
    let snapshot_before_dup = read_factory_snapshot(&env, &client.address);
    let events_before_dup = factory_event_count(&env, &client.address);

    // Second deployment with identical canonical config must fail.
    let dup_result = client
        .mock_auths(&[auth])
        .try_deploy_circle(&creator, &slug);

    assert!(
        dup_result.is_err(),
        "duplicate canonical deployment must be rejected"
    );

    // Factory state and circle registry must remain unchanged.
    assert_eq!(client.circle_count(), count_after_first);
    assert_eq!(
        client.get_circle_by_key(&creator, &slug),
        Some(first_circle_id),
        "canonical circle mapping must still point to the original deployment"
    );
    assert_eq!(
        read_factory_snapshot(&env, &client.address),
        snapshot_before_dup,
        "factory storage must not mutate after rejected duplicate deployment"
    );
    assert_eq!(
        factory_event_count(&env, &client.address),
        events_before_dup,
        "rejected duplicate deployment must not emit another event"
    );
}

#[test]
fn duplicate_deployment_after_failed_attempt_still_maps_original_circle() {
    let env = Env::default();
    let admin = Address::generate(&env);
    let creator = Address::generate(&env);
    let wasm_hash = BytesN::from_array(&env, &[7u8; 32]);
    let slug = Symbol::new(&env, "beta-circle");

    let client = setup_factory(&env, &admin, &wasm_hash);

    let first_id = client
        .mock_auths(&[MockAuth {
            address: &creator,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "deploy_circle",
                args: (creator.clone(), slug.clone()).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .deploy_circle(&creator, &slug);

    let err = client
        .mock_auths(&[MockAuth {
            address: &creator,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "deploy_circle",
                args: (creator.clone(), slug.clone()).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .try_deploy_circle(&creator, &slug);

    assert!(err.is_err());
    let decoded_err: Result<u32, _> = err.unwrap_err().try_into_val(&env);
    assert!(decoded_err.is_ok(), "expected contract error code on duplicate");

    assert_eq!(client.get_circle_by_key(&creator, &slug), Some(first_id));
}