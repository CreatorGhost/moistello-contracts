#![cfg(test)]

use soroban_sdk::{
    contract, contractclient, contracterror, contractimpl,
    testutils::{Address as _, Events, MockAuth, MockAuthInvoke},
    Address, Env, IntoVal, Symbol, TryIntoVal, Val, Vec as SorobanVec,
};

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum MockTokenError {
    InsufficientBalance = 1,
    Unauthorized = 2,
    ForcedFalse = 3,
}

#[contract]
pub struct MockToken;

#[contractimpl]
impl MockToken {
    pub fn mint(env: Env, to: Address, amount: i128) {
        let key = (Symbol::new(&env, "bal"), to);
        let prev: i128 = env.storage().persistent().get(&key).unwrap_or(0);
        env.storage().persistent().set(&key, &(prev + amount));
    }

    pub fn balance(env: Env, addr: Address) -> i128 {
        let key = (Symbol::new(&env, "bal"), addr);
        env.storage().persistent().get(&key).unwrap_or(0)
    }

    pub fn set_mode(env: Env, mode: u32) {
        // 0 = normal, 1 = return false without panic, 2 = reject unauthorized
        env.storage().persistent().set(&Symbol::new(&env, "mode"), &mode);
    }

    pub fn transfer(env: Env, from: Address, to: Address, amount: i128) -> Result<bool, MockTokenError> {
        from.require_auth();

        let mode: u32 = env
            .storage()
            .persistent()
            .get(&Symbol::new(&env, "mode"))
            .unwrap_or(0);

        if mode == 2 {
            return Err(MockTokenError::Unauthorized);
        }

        let from_key = (Symbol::new(&env, "bal"), from.clone());
        let to_key = (Symbol::new(&env, "bal"), to.clone());
        let from_bal: i128 = env.storage().persistent().get(&from_key).unwrap_or(0);

        if from_bal < amount {
            return Err(MockTokenError::InsufficientBalance);
        }

        if mode == 1 {
            // Simulates a non-reverting token that returns false after or before checks.
            return Ok(false);
        }

        let to_bal: i128 = env.storage().persistent().get(&to_key).unwrap_or(0);
        env.storage().persistent().set(&from_key, &(from_bal - amount));
        env.storage().persistent().set(&to_key, &(to_bal + amount));

        env.events().publish(
            (Symbol::new(&env, "transfer"), from, to),
            amount,
        );

        Ok(true)
    }
}

#[contractclient(name = "MockTokenClient")]
pub trait MockTokenTrait {
    fn mint(env: Env, to: Address, amount: i128);
    fn balance(env: Env, addr: Address) -> i128;
    fn set_mode(env: Env, mode: u32);
    fn transfer(env: Env, from: Address, to: Address, amount: i128) -> Result<bool, MockTokenError>;
}

fn token_events(env: &Env, token_id: &Address) -> std::vec::Vec<(SorobanVec<Val>, Val)> {
    env.events()
        .all()
        .iter()
        .filter(|(addr, _, _)| addr == token_id)
        .map(|(_, topics, data)| (topics, data))
        .collect()
}

#[test]
fn transfer_helper_rejects_insufficient_balance_without_state_mutation() {
    let env = Env::default();
    let token_id = env.register(MockToken, ());
    let token = MockTokenClient::new(&env, &token_id);

    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    token.mint(&sender, &500);

    let res = env.as_contract(&token_id, || {
        // Replace with your centralized helper:
        // common::safe_transfer(&env, &token_id, &sender, &recipient, 1_000)
        let client = MockTokenClient::new(&env, &token_id);
        let auth = MockAuth {
            address: &sender,
            invoke: &MockAuthInvoke {
                contract: &token_id,
                fn_name: "transfer",
                args: (sender.clone(), recipient.clone(), 1_000_i128).into_val(&env),
                sub_invokes: &[],
            },
        };
        let ok = client.mock_auths(&[auth]).transfer(&sender, &recipient, &1_000)?;
        if !ok {
            return Err(MockTokenError::ForcedFalse);
        }
        Ok(())
    });

    assert!(res.is_err(), "insufficient balance must fail");
    assert_eq!(token.balance(&sender), 500);
    assert_eq!(token.balance(&recipient), 0);
    assert!(token_events(&env, &token_id).is_empty());
}

#[test]
fn transfer_helper_rejects_unauthorized_transfer_without_state_mutation() {
    let env = Env::default();
    let token_id = env.register(MockToken, ());
    let token = MockTokenClient::new(&env, &token_id);

    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    token.mint(&sender, &1_000);
    token.set_mode(&2);

    // Calling without mock_auths fails auth/authorization checks.
    let res = token.try_transfer(&sender, &recipient, &250);
    assert!(res.is_err(), "unauthorized transfer must fail");

    assert_eq!(token.balance(&sender), 1_000);
    assert_eq!(token.balance(&recipient), 0);
    assert!(token_events(&env, &token_id).is_empty());
}

#[test]
fn transfer_helper_treats_false_return_as_failure_with_no_state_change() {
    let env = Env::default();
    let token_id = env.register(MockToken, ());
    let token = MockTokenClient::new(&env, &token_id);

    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    token.mint(&sender, &1_000);
    token.set_mode(&1);

    let outcome = env.as_contract(&token_id, || {
        let client = MockTokenClient::new(&env, &token_id);
        let auth = MockAuth {
            address: &sender,
            invoke: &MockAuthInvoke {
                contract: &token_id,
                fn_name: "transfer",
                args: (sender.clone(), recipient.clone(), 400_i128).into_val(&env),
                sub_invokes: &[],
            },
        };
        let returned = client
            .mock_auths(&[auth])
            .transfer(&sender, &recipient, &400)
            .map_err(|_| MockTokenError::Unauthorized)?;
        if !returned {
            return Err(MockTokenError::ForcedFalse);
        }
        Ok(())
    });

    assert_eq!(outcome, Err(MockTokenError::ForcedFalse));
    assert_eq!(token.balance(&sender), 1_000);
    assert_eq!(token.balance(&recipient), 0);
    assert!(token_events(&env, &token_id).is_empty());
}

#[test]
fn transfer_helper_success_updates_balances_and_emits_event() {
    let env = Env::default();
    let token_id = env.register(MockToken, ());
    let token = MockTokenClient::new(&env, &token_id);

    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let amount: i128 = 600;
    token.mint(&sender, &1_000);

    let auth = MockAuth {
        address: &sender,
        invoke: &MockAuthInvoke {
            contract: &token_id,
            fn_name: "transfer",
            args: (sender.clone(), recipient.clone(), amount).into_val(&env),
            sub_invokes: &[],
        },
    };
    let returned = token
        .mock_auths(&[auth])
        .transfer(&sender, &recipient, &amount)
        .expect("transfer should succeed");
    assert!(returned);

    assert_eq!(token.balance(&sender), 400);
    assert_eq!(token.balance(&recipient), 600);

    let events = token_events(&env, &token_id);
    let (topics, data) = events.last().expect("expected transfer event");
    let topic0: Symbol = topics.get(0).unwrap().try_into_val(&env).unwrap();
    let ev_amount: i128 = data.try_into_val(&env).unwrap();

    assert_eq!(topic0, Symbol::new(&env, "transfer"));
    assert_eq!(ev_amount, amount);
}