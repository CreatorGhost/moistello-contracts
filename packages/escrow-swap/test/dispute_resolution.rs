#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, MockAuth, MockAuthInvoke},
    Address, Env, IntoVal, Symbol,
};

#[test]
fn dispute_resolved_for_buyer_releases_funds_and_blocks_replay() {
    let env = Env::default();
    let arbiter = Address::generate(&env);
    let buyer = Address::generate(&env);
    let seller = Address::generate(&env);
    let amount: i128 = 10_000;
    let collateral: i128 = 2_000;

    let (client, swap_id) = setup_funded_escrow_swap(
        &env,
        &arbiter,
        &buyer,
        &seller,
        amount,
        collateral,
    );

    // Buyer opens dispute while swap is locked.
    client
        .mock_auths(&[MockAuth {
            address: &buyer,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "open_dispute",
                args: (buyer.clone(), swap_id).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .open_dispute(&buyer, &swap_id);

    // Arbiter resolves in favor of buyer.
    client
        .mock_auths(&[MockAuth {
            address: &arbiter,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "resolve_dispute",
                args: (arbiter.clone(), swap_id, Symbol::new(&env, "buyer")).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .resolve_dispute(&arbiter, &swap_id, &Symbol::new(&env, "buyer"));

    assert_eq!(token_balance(&env, &buyer), amount + collateral);
    assert_eq!(token_balance(&env, &seller), 0);
    assert_eq!(token_balance(&env, &client.address), 0);

    // Re-resolving a finalized dispute must be rejected.
    let replay = client
        .mock_auths(&[MockAuth {
            address: &arbiter,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "resolve_dispute",
                args: (arbiter.clone(), swap_id, Symbol::new(&env, "seller")).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .try_resolve_dispute(&arbiter, &swap_id, &Symbol::new(&env, "seller"));

    assert!(replay.is_err(), "resolved dispute must not allow replay");
    assert_eq!(token_balance(&env, &buyer), amount + collateral);
    assert_eq!(token_balance(&env, &seller), 0);
}

#[test]
fn dispute_resolved_for_seller_releases_funds_to_seller() {
    let env = Env::default();
    let arbiter = Address::generate(&env);
    let buyer = Address::generate(&env);
    let seller = Address::generate(&env);
    let amount: i128 = 5_000;
    let collateral: i128 = 1_000;

    let (client, swap_id) = setup_funded_escrow_swap(
        &env,
        &arbiter,
        &buyer,
        &seller,
        amount,
        collateral,
    );

    client
        .mock_auths(&[MockAuth {
            address: &seller,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "open_dispute",
                args: (seller.clone(), swap_id).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .open_dispute(&seller, &swap_id);

    client
        .mock_auths(&[MockAuth {
            address: &arbiter,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "resolve_dispute",
                args: (arbiter.clone(), swap_id, Symbol::new(&env, "seller")).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .resolve_dispute(&arbiter, &swap_id, &Symbol::new(&env, "seller"));

    assert_eq!(token_balance(&env, &seller), amount + collateral);
    assert_eq!(token_balance(&env, &buyer), 0);
    assert_eq!(token_balance(&env, &client.address), 0);
}

#[test]
fn unauthorized_open_and_non_arbiter_resolution_are_rejected() {
    let env = Env::default();
    let arbiter = Address::generate(&env);
    let buyer = Address::generate(&env);
    let seller = Address::generate(&env);
    let outsider = Address::generate(&env);

    let (client, swap_id) =
        setup_funded_escrow_swap(&env, &arbiter, &buyer, &seller, 8_000, 1_500);

    // Outsider cannot open a dispute.
    let bad_open = client
        .mock_auths(&[MockAuth {
            address: &outsider,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "open_dispute",
                args: (outsider.clone(), swap_id).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .try_open_dispute(&outsider, &swap_id);
    assert!(bad_open.is_err());

    // Resolving an undisputed swap must fail.
    let premature_resolve = client
        .mock_auths(&[MockAuth {
            address: &arbiter,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "resolve_dispute",
                args: (arbiter.clone(), swap_id, Symbol::new(&env, "buyer")).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .try_resolve_dispute(&arbiter, &swap_id, &Symbol::new(&env, "buyer"));
    assert!(premature_resolve.is_err());

    // Open legitimately, then reject buyer attempting to self-resolve.
    client
        .mock_auths(&[MockAuth {
            address: &buyer,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "open_dispute",
                args: (buyer.clone(), swap_id).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .open_dispute(&buyer, &swap_id);

    let self_resolve = client
        .mock_auths(&[MockAuth {
            address: &buyer,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "resolve_dispute",
                args: (buyer.clone(), swap_id, Symbol::new(&env, "buyer")).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .try_resolve_dispute(&buyer, &swap_id, &Symbol::new(&env, "buyer"));
    assert!(self_resolve.is_err());

    // Escrow balances remain untouched after all rejected attempts.
    assert_eq!(token_balance(&env, &client.address), 9_500);
}