#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Ledger, MockAuth, MockAuthInvoke},
    Address, Env, IntoVal,
};

fn set_ledger_seq(env: &Env, seq: u32) {
    env.ledger().set(soroban_sdk::ledger::LedgerInfo {
        sequence_number: seq,
        ..env.ledger().get()
    });
}

#[test]
fn dutch_auction_price_at_start_mid_and_end_ledgers() {
    let env = Env::default();
    let seller = Address::generate(&env);
    let start_ledger: u32 = 1_000;
    let duration: u32 = 100;
    let start_price: i128 = 10_000;
    let floor_price: i128 = 2_000;

    set_ledger_seq(&env, start_ledger);
    let (client, auction_id) = setup_dutch_auction(
        &env,
        &seller,
        start_price,
        floor_price,
        start_ledger,
        duration,
    );

    // Start ledger -> exact start_price
    assert_eq!(client.auction_price(&auction_id), start_price);

    // Midpoint ledger -> exact linear midpoint (10_000 - 4_000 = 6_000)
    set_ledger_seq(&env, start_ledger + 50);
    assert_eq!(client.auction_price(&auction_id), 6_000);

    // End ledger -> exact floor_price
    set_ledger_seq(&env, start_ledger + duration);
    assert_eq!(client.auction_price(&auction_id), floor_price);
}

#[test]
fn dutch_auction_clamps_to_floor_and_handles_remainder_decay() {
    let env = Env::default();
    let seller = Address::generate(&env);
    let start_ledger: u32 = 500;
    let duration: u32 = 30;
    let start_price: i128 = 1_005;
    let floor_price: i128 = 100; // span = 905, 905 / 30 = 30 remainder 5

    set_ledger_seq(&env, start_ledger);
    let (client, auction_id) = setup_dutch_auction(
        &env,
        &seller,
        start_price,
        floor_price,
        start_ledger,
        duration,
    );

    for offset in 0..=duration {
        set_ledger_seq(&env, start_ledger + offset);
        let expected = floor_price.max(
            start_price - ((start_price - floor_price) * i128::from(offset)) / i128::from(duration),
        );
        let actual = client.auction_price(&auction_id);
        assert!(actual >= floor_price, "price undercut floor at offset {offset}");
        assert_eq!(actual, expected, "decay mismatch at offset {offset}");
    }

    // Past end ledger must stay clamped at floor_price, never underflow or decay further.
    set_ledger_seq(&env, start_ledger + duration + 10_000);
    assert_eq!(client.auction_price(&auction_id), floor_price);
}

#[test]
fn purchase_at_each_checkpoint_charges_current_decayed_price() {
    let checkpoints: [(u32, i128); 3] = [
        (0, 10_000),   // start
        (50, 6_000),   // mid
        (100, 2_000),  // end / floor
    ];

    for (offset, expected_price) in checkpoints {
        let env = Env::default();
        let seller = Address::generate(&env);
        let buyer = Address::generate(&env);
        let start_ledger: u32 = 2_000;
        let duration: u32 = 100;

        set_ledger_seq(&env, start_ledger);
        let (client, auction_id) = setup_dutch_auction(
            &env,
            &seller,
            10_000,
            2_000,
            start_ledger,
            duration,
        );
        mint_payment_balance(&env, &buyer, 50_000);

        set_ledger_seq(&env, start_ledger + offset);
        let quoted = client.auction_price(&auction_id);
        assert_eq!(quoted, expected_price);

        let charged = client
            .mock_auths(&[MockAuth {
                address: &buyer,
                invoke: &MockAuthInvoke {
                    contract: &client.address,
                    fn_name: "buy_auction",
                    args: (buyer.clone(), auction_id).into_val(&env),
                    sub_invokes: &[],
                },
            }])
            .buy_auction(&buyer, &auction_id);

        assert_eq!(charged, expected_price);
        assert_eq!(payment_balance(&env, &buyer), 50_000 - expected_price);
        assert_eq!(payment_balance(&env, &seller), expected_price);
    }
}