//! Treasury contract — all public handler functions follow the **uniform
//! Soroban-native `&Env`-based API pattern**: every function takes `env: &Env`
//! as its first parameter and returns `Result<_, TreasuryError>` (or a plain
//! value for pure reads).  There are no `ExecCtx`, `QueryCtx`, or
//! `MessageInfo` parameters; those belong to CosmWasm and must never appear
//! here.  All mutation functions perform access-control checks first, before
//! touching storage.

use soroban_sdk::{symbol_short, token, Address, Env, Vec};

use crate::types::*;
use common::pause;
use common::ttl;

/// Maximum number of deposit or withdrawal entries retained in persistent history vectors.
pub const MAX_HISTORY_ENTRIES: u32 = 100;

fn load_admin(env: &Env) -> Result<Address, TreasuryError> {
    env.storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(TreasuryError::NotInitialized)
}

fn require_admin(env: &Env, admin: &Address) -> Result<(), TreasuryError> {
    let stored = load_admin(env)?;
    if admin != &stored {
        return Err(TreasuryError::Unauthorized);
    }
    admin.require_auth();
    Ok(())
}

fn token_client<'a>(env: &'a Env) -> Result<token::Client<'a>, TreasuryError> {
    let token_addr: Address = env
        .storage()
        .instance()
        .get(&DataKey::Token)
        .ok_or(TreasuryError::NotInitialized)?;
    Ok(token::Client::new(env, &token_addr))
}

fn read_balance(env: &Env) -> i128 {
    env.storage().instance().get(&DataKey::Balance).unwrap_or(0)
}

fn debit_balance(
    env: &Env,
    amount: i128,
    underflow_err: TreasuryError,
) -> Result<i128, TreasuryError> {
    let current = read_balance(env);
    if current < amount {
        return Err(underflow_err);
    }
    let updated = current.checked_sub(amount).ok_or(underflow_err)?;
    env.storage().instance().set(&DataKey::Balance, &updated);
    Ok(updated)
}

/// Initializes the treasury contract with an admin and token address.
pub fn init(env: &Env, admin: &Address, token: &Address) -> Result<(), TreasuryError> {
    admin.require_auth();
    if env.storage().instance().has(&DataKey::Admin) {
        return Err(TreasuryError::AlreadyInitialized);
    }
    env.storage().instance().set(&DataKey::Admin, admin);
    env.storage().instance().set(&DataKey::Token, token);
    env.storage().instance().set(&DataKey::Balance, &0i128);
    env.storage()
        .persistent()
        .set(&DataKey::Deposits, &Vec::<Deposit>::new(env));
    ttl::extend_persistent(env, &DataKey::Deposits);
    env.storage()
        .persistent()
        .set(&DataKey::Withdrawals, &Vec::<Withdrawal>::new(env));
    ttl::extend_persistent(env, &DataKey::Withdrawals);
    ttl::extend_instance(env);
    Ok(())
}

/// Deposits fees from a circle into the treasury.
pub fn deposit(
    env: &Env,
    from: &Address,
    amount: i128,
    circle_id: &Address,
) -> Result<(), TreasuryError> {
    pause::when_not_paused(env).map_err(|_| TreasuryError::ContractPaused)?;
    if from != circle_id {
        return Err(TreasuryError::Unauthorized);
    }
    from.require_auth();

    if amount <= 0 {
        return Err(TreasuryError::InvalidAmount);
    }

    let client = token_client(env)?;
    let current_bal = read_balance(env);
    let next_bal = current_bal
        .checked_add(amount)
        .ok_or(TreasuryError::InvalidAmount)?;

    let treasury = env.current_contract_address();
    client.transfer(from, &treasury, &amount);

    env.storage().instance().set(&DataKey::Balance, &next_bal);

    let mut deps: Vec<Deposit> = env
        .storage()
        .persistent()
        .get(&DataKey::Deposits)
        .unwrap_or_else(|| Vec::new(env));
    while deps.len() >= MAX_HISTORY_ENTRIES {
        deps.pop_front();
    }
    deps.push_back(Deposit {
        from: from.clone(),
        amount,
        circle_id: circle_id.clone(),
        timestamp: env.ledger().timestamp(),
    });
    env.storage().persistent().set(&DataKey::Deposits, &deps);
    ttl::extend_persistent(env, &DataKey::Deposits);
    ttl::extend_instance(env);

    env.events().publish(
        (treasury, symbol_short!("deposit")),
        FeeDeposited {
            from: from.clone(),
            amount,
            circle_id: circle_id.clone(),
        },
    );
    Ok(())
}

/// Withdraws funds from the treasury to a recipient address.
pub fn withdraw(
    env: &Env,
    admin: &Address,
    to: &Address,
    amount: i128,
) -> Result<(), TreasuryError> {
    pause::when_not_paused(env).map_err(|_| TreasuryError::ContractPaused)?;
    require_admin(env, admin)?;
    let _guard =
        common::reentrancy::ReentrancyGuard::new(env).map_err(|_| TreasuryError::Unauthorized)?;

    if amount <= 0 {
        return Err(TreasuryError::InvalidAmount);
    }

    let client = token_client(env)?;
    let current_bal = read_balance(env);
    if current_bal < amount {
        return Err(TreasuryError::InsufficientBalance);
    }

    let treasury = env.current_contract_address();
    client.transfer(&treasury, to, &amount);
    debit_balance(env, amount, TreasuryError::InsufficientBalance)?;

    let mut wds: Vec<Withdrawal> = env
        .storage()
        .persistent()
        .get(&DataKey::Withdrawals)
        .unwrap_or_else(|| Vec::new(env));
    while wds.len() >= MAX_HISTORY_ENTRIES {
        wds.pop_front();
    }
    wds.push_back(Withdrawal {
        admin: admin.clone(),
        to: to.clone(),
        amount,
        timestamp: env.ledger().timestamp(),
    });
    env.storage().persistent().set(&DataKey::Withdrawals, &wds);
    ttl::extend_persistent(env, &DataKey::Withdrawals);
    ttl::extend_instance(env);

    env.events().publish(
        (treasury, symbol_short!("withdraw")),
        FundsWithdrawn {
            to: to.clone(),
            amount,
        },
    );
    Ok(())
}

/// Returns the current balance of the treasury.
pub fn get_balance(env: &Env) -> i128 {
    read_balance(env)
}

/// Returns all deposit records.
pub fn get_deposits(env: &Env) -> Vec<Deposit> {
    env.storage()
        .persistent()
        .get(&DataKey::Deposits)
        .unwrap_or_else(|| Vec::new(env))
}

/// Rescues tokens that were sent to the treasury by mistake.
pub fn rescue_tokens(
    env: &Env,
    admin: &Address,
    to: &Address,
    token: &Address,
    amount: i128,
) -> Result<(), TreasuryError> {
    require_admin(env, admin)?;
    let _guard =
        common::reentrancy::ReentrancyGuard::new(env).map_err(|_| TreasuryError::Unauthorized)?;

    if !pause::is_paused(env) {
        return Err(TreasuryError::ContractNotPaused);
    }
    if amount <= 0 {
        return Err(TreasuryError::InvalidAmount);
    }

    let treasury_token: Address = env
        .storage()
        .instance()
        .get(&DataKey::Token)
        .ok_or(TreasuryError::NotInitialized)?;
    let is_treasury_token = treasury_token == *token;
    if is_treasury_token && read_balance(env) < amount {
        return Err(TreasuryError::InsufficientBalance);
    }

    let treasury = env.current_contract_address();
    let rescue_client = token::Client::new(env, token);
    rescue_client.transfer(&treasury, to, &amount);

    if is_treasury_token {
        debit_balance(env, amount, TreasuryError::InsufficientBalance)?;
    }

    env.events().publish(
        (treasury, symbol_short!("rescue")),
        TokensRescued {
            to: to.clone(),
            token: token.clone(),
            amount,
        },
    );
    Ok(())
}

/// Pauses the treasury, preventing deposits and withdrawals.
pub fn pause(env: &Env, a: &Address) -> Result<(), TreasuryError> {
    let stored_admin = load_admin(env)?;
    common::access::require_self_or_admin(env, a, &stored_admin)
        .map_err(|_| TreasuryError::Unauthorized)?;
    pause::pause(env, a).map_err(|_| TreasuryError::ContractPaused)
}

/// Unpauses the treasury, allowing deposits and withdrawals to resume.
pub fn unpause(env: &Env, a: &Address) -> Result<(), TreasuryError> {
    let stored_admin = load_admin(env)?;
    common::access::require_self_or_admin(env, a, &stored_admin)
        .map_err(|_| TreasuryError::Unauthorized)?;
    pause::unpause(env, a).map_err(|_| TreasuryError::ContractPaused)
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::testutils::{Address as _, Ledger as _};
    use soroban_sdk::{contract, token::StellarAssetClient, Env};

    #[contract]
    struct TreasuryTestContract;

    struct Fixture {
        env: Env,
        treasury: Address,
        admin: Address,
        token: Address,
        sac: StellarAssetClient<'static>,
    }

    fn setup() -> Fixture {
        let env = Env::default();
        env.mock_all_auths();
        let treasury = env.register(TreasuryTestContract, ());
        let admin = Address::generate(&env);
        let token_admin = Address::generate(&env);
        let token = env.register_stellar_asset_contract_v2(token_admin).address();
        let sac = StellarAssetClient::new(&env, &token);
        env.as_contract(&treasury, || init(&env, &admin, &token))
            .expect("init must succeed on a fresh treasury");
        Fixture { env, treasury, admin, token, sac }
    }

    fn funded_circle(fx: &Fixture, amount: i128) -> Address {
        let circle = Address::generate(&fx.env);
        fx.sac.mint(&circle, &amount);
        circle
    }

    fn token_balance(fx: &Fixture, who: &Address) -> i128 {
        token::Client::new(&fx.env, &fx.token).balance(who)
    }

    #[test]
    fn init_twice_is_rejected() {
        let fx = setup();
        let r = fx.env.as_contract(&fx.treasury, || init(&fx.env, &fx.admin, &fx.token));
        assert_eq!(r, Err(TreasuryError::AlreadyInitialized));
    }

    #[test]
    fn get_balance_and_deposits_start_empty() {
        let fx = setup();
        fx.env.as_contract(&fx.treasury, || {
            assert_eq!(get_balance(&fx.env), 0);
            assert_eq!(get_deposits(&fx.env).len(), 0);
        });
    }

    #[test]
    fn deposit_moves_tokens_and_records_the_deposit() {
        let fx = setup();
        let circle = funded_circle(&fx, 500);
        fx.env.as_contract(&fx.treasury, || {
            deposit(&fx.env, &circle, 200, &circle).expect("deposit from its own circle");
        });
        fx.env.as_contract(&fx.treasury, || {
            assert_eq!(get_balance(&fx.env), 200);
            assert_eq!(get_deposits(&fx.env).len(), 1);
        });
        assert_eq!(token_balance(&fx, &fx.treasury), 200);
    }

    #[test]
    fn deposit_from_another_address_is_unauthorized() {
        let fx = setup();
        let circle = funded_circle(&fx, 500);
        let stranger = Address::generate(&fx.env);
        let r = fx.env.as_contract(&fx.treasury, || deposit(&fx.env, &stranger, 10, &circle));
        assert_eq!(r, Err(TreasuryError::Unauthorized));
    }

    #[test]
    fn deposit_zero_is_invalid() {
        let fx = setup();
        let circle = funded_circle(&fx, 500);
        let r = fx.env.as_contract(&fx.treasury, || deposit(&fx.env, &circle, 0, &circle));
        assert_eq!(r, Err(TreasuryError::InvalidAmount));
    }

    #[test]
    fn deposit_while_paused_is_rejected() {
        let fx = setup();
        let circle = funded_circle(&fx, 500);
        fx.env.as_contract(&fx.treasury, || pause(&fx.env, &fx.admin).expect("admin pauses"));
        let r = fx.env.as_contract(&fx.treasury, || deposit(&fx.env, &circle, 10, &circle));
        assert_eq!(r, Err(TreasuryError::ContractPaused));
    }

    #[test]
    fn withdraw_sends_tokens_and_debits_the_balance() {
        let fx = setup();
        let circle = funded_circle(&fx, 500);
        let recipient = Address::generate(&fx.env);
        fx.env.as_contract(&fx.treasury, || deposit(&fx.env, &circle, 200, &circle).expect("deposit"));
        fx.env.as_contract(&fx.treasury, || {
            withdraw(&fx.env, &fx.admin, &recipient, 50).expect("admin withdraws");
        });
        fx.env.as_contract(&fx.treasury, || assert_eq!(get_balance(&fx.env), 150));
        assert_eq!(token_balance(&fx, &recipient), 50);
    }

    #[test]
    fn withdraw_by_non_admin_is_unauthorized() {
        let fx = setup();
        let stranger = Address::generate(&fx.env);
        let recipient = Address::generate(&fx.env);
        let r = fx.env.as_contract(&fx.treasury, || withdraw(&fx.env, &stranger, &recipient, 1));
        assert_eq!(r, Err(TreasuryError::Unauthorized));
    }

    #[test]
    fn withdraw_more_than_balance_is_insufficient() {
        let fx = setup();
        let recipient = Address::generate(&fx.env);
        let r = fx.env.as_contract(&fx.treasury, || withdraw(&fx.env, &fx.admin, &recipient, 1));
        assert_eq!(r, Err(TreasuryError::InsufficientBalance));
    }

    #[test]
    fn withdraw_zero_is_invalid() {
        let fx = setup();
        let recipient = Address::generate(&fx.env);
        let r = fx.env.as_contract(&fx.treasury, || withdraw(&fx.env, &fx.admin, &recipient, 0));
        assert_eq!(r, Err(TreasuryError::InvalidAmount));
    }

    #[test]
    fn rescue_requires_the_contract_to_be_paused() {
        let fx = setup();
        let recipient = Address::generate(&fx.env);
        let r = fx.env.as_contract(&fx.treasury, || {
            rescue_tokens(&fx.env, &fx.admin, &recipient, &fx.token, 1)
        });
        assert_eq!(r, Err(TreasuryError::ContractNotPaused));
    }

    #[test]
    fn rescue_of_the_treasury_token_debits_the_balance_while_paused() {
        let fx = setup();
        let circle = funded_circle(&fx, 500);
        let recipient = Address::generate(&fx.env);
        fx.env.as_contract(&fx.treasury, || deposit(&fx.env, &circle, 100, &circle).expect("deposit"));
        fx.env.as_contract(&fx.treasury, || pause(&fx.env, &fx.admin).expect("pause"));
        fx.env.as_contract(&fx.treasury, || {
            rescue_tokens(&fx.env, &fx.admin, &recipient, &fx.token, 40).expect("rescue while paused");
        });
        fx.env.as_contract(&fx.treasury, || assert_eq!(get_balance(&fx.env), 60));
        assert_eq!(token_balance(&fx, &recipient), 40);
    }

    #[test]
    fn pause_by_stranger_is_unauthorized_and_admin_can_unpause() {
        let fx = setup();
        let stranger = Address::generate(&fx.env);
        let r = fx.env.as_contract(&fx.treasury, || pause(&fx.env, &stranger));
        assert_eq!(r, Err(TreasuryError::Unauthorized));

        fx.env.as_contract(&fx.treasury, || pause(&fx.env, &fx.admin).expect("admin pauses"));
        fx.env.as_contract(&fx.treasury, || unpause(&fx.env, &fx.admin).expect("admin unpauses"));
        let circle = funded_circle(&fx, 10);
        fx.env.as_contract(&fx.treasury, || {
            deposit(&fx.env, &circle, 10, &circle).expect("deposits work again after unpause");
        });
    }

    #[test]
    fn deposits_persist_after_ledger_advance_via_ttl_extension() {
        let fx = setup();
        let circle = funded_circle(&fx, 500);
        fx.env.as_contract(&fx.treasury, || {
            deposit(&fx.env, &circle, 150, &circle).expect("deposit must succeed");
        });

        // Advance past default short TTL while staying within the extended persistent TTL window.
        fx.env.ledger().with_mut(|li| {
            li.sequence_number += ttl::LEDGERS_PER_DAY * 10;
        });

        fx.env.as_contract(&fx.treasury, || {
            let deposits = get_deposits(&fx.env);
            assert_eq!(deposits.len(), 1);
            assert_eq!(deposits.get(0).unwrap().amount, 150);
        });
    }

    #[test]
    fn deposit_history_is_bounded() {
        let fx = setup();
        let total_entries = MAX_HISTORY_ENTRIES + 5;
        let circle = funded_circle(&fx, i128::from(total_entries) * 10);

        for _ in 0..total_entries {
            fx.env.as_contract(&fx.treasury, || {
                deposit(&fx.env, &circle, 10, &circle).expect("bounded deposit succeeds");
            });
        }

        fx.env.as_contract(&fx.treasury, || {
            let deposits = get_deposits(&fx.env);
            assert_eq!(deposits.len(), MAX_HISTORY_ENTRIES);
            assert_eq!(get_balance(&fx.env), i128::from(total_entries) * 10);
        });
    }
}
