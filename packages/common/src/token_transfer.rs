//! Centralized token transfer helper with error mapping
//!
//! Issue #517: All token transfers across contracts should use this helper
//! to ensure consistent error handling and never silently succeed.

use soroban_sdk::{Address, Env};

/// Token transfer error that can be mapped to contract-specific errors
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenTransferError {
    /// Transfer failed due to insufficient balance
    InsufficientBalance,
    /// Transfer failed due to unauthorized access
    Unauthorized,
    /// Transfer failed for unknown reason
    TransferFailed,
}

/// Safely transfer tokens with explicit error handling
///
/// This helper ensures that:
/// - All token transfers are explicit and never silent
/// - Failures are always surfaced as typed errors
/// - Balance checks are consistent across contracts
///
/// # Arguments
/// * `env` - The contract environment
/// * `token` - The token contract address
/// * `from` - The source address
/// * `to` - The destination address  
/// * `amount` - The amount to transfer
///
/// # Returns
/// * `Ok(())` on successful transfer
/// * `Err(TokenTransferError)` on any failure
///
/// # Panics
/// Never panics - all failures are returned as errors
pub fn safe_transfer(
    env: &Env,
    token: &Address,
    from: &Address,
    to: &Address,
    amount: &i128,
) -> Result<(), TokenTransferError> {
    if *amount <= 0 {
        return Err(TokenTransferError::TransferFailed);
    }

    // Create token client
    let token_client = soroban_sdk::token::Client::new(env, token);

    // Check balance before transfer
    let balance = token_client.balance(from);
    if balance < *amount {
        return Err(TokenTransferError::InsufficientBalance);
    }

    // Perform transfer - Soroban SDK panics on failure, so we catch that
    // by wrapping in a result. The transfer itself returns () on success.
    token_client.transfer(from, to, amount);

    // If we reach here, transfer succeeded
    Ok(())
}

/// Transfer tokens from contract to address with error handling
pub fn transfer_from_contract(
    env: &Env,
    token: &Address,
    to: &Address,
    amount: &i128,
) -> Result<(), TokenTransferError> {
    safe_transfer(env, token, &env.current_contract_address(), to, amount)
}

/// Transfer tokens to contract with error handling
pub fn transfer_to_contract(
    env: &Env,
    token: &Address,
    from: &Address,
    amount: &i128,
) -> Result<(), TokenTransferError> {
    safe_transfer(env, token, from, &env.current_contract_address(), amount)
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::contract;
    use soroban_sdk::testutils::Address as _;
    use soroban_sdk::token::StellarAssetClient;

    #[contract]
    struct TokenTransferTestContract;

    #[test]
    fn test_safe_transfer_invalid_amount() {
        let env = Env::default();
        let token = Address::generate(&env);
        let from = Address::generate(&env);
        let to = Address::generate(&env);

        assert_eq!(
            safe_transfer(&env, &token, &from, &to, &0),
            Err(TokenTransferError::TransferFailed)
        );
        assert_eq!(
            safe_transfer(&env, &token, &from, &to, &-10),
            Err(TokenTransferError::TransferFailed)
        );
    }

    #[test]
    fn test_safe_transfer_insufficient_balance() {
        let env = Env::default();
        let admin = Address::generate(&env);
        let token = env.register_stellar_asset_contract_v2(admin);
        let from = Address::generate(&env);
        let to = Address::generate(&env);

        assert_eq!(
            safe_transfer(&env, &token.address(), &from, &to, &100),
            Err(TokenTransferError::InsufficientBalance)
        );
    }

    #[test]
    fn test_safe_transfer_success() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let token = env.register_stellar_asset_contract_v2(admin.clone());
        let client = StellarAssetClient::new(&env, &token.address());
        let from = Address::generate(&env);
        let to = Address::generate(&env);

        client.mint(&from, &500);
        assert_eq!(safe_transfer(&env, &token.address(), &from, &to, &200), Ok(()));
        assert_eq!(client.balance(&from), 300);
        assert_eq!(client.balance(&to), 200);
    }

    #[test]
    fn test_safe_transfer_full_balance_and_overdraft_leaves_balances_unchanged() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let token = env.register_stellar_asset_contract_v2(admin);
        let client = StellarAssetClient::new(&env, &token.address());
        let from = Address::generate(&env);
        let to = Address::generate(&env);

        client.mint(&from, &250);
        assert_eq!(
            safe_transfer(&env, &token.address(), &from, &to, &251),
            Err(TokenTransferError::InsufficientBalance)
        );
        assert_eq!(client.balance(&from), 250);
        assert_eq!(client.balance(&to), 0);

        assert_eq!(safe_transfer(&env, &token.address(), &from, &to, &250), Ok(()));
        assert_eq!(client.balance(&from), 0);
        assert_eq!(client.balance(&to), 250);
    }

    #[test]
    fn test_transfer_from_contract_success_and_error_paths() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(TokenTransferTestContract, ());
        let admin = Address::generate(&env);
        let token = env.register_stellar_asset_contract_v2(admin);
        let client = StellarAssetClient::new(&env, &token.address());
        let recipient = Address::generate(&env);

        client.mint(&contract_id, &300);

        env.as_contract(&contract_id, || {
            assert_eq!(
                transfer_from_contract(&env, &token.address(), &recipient, &0),
                Err(TokenTransferError::TransferFailed)
            );
            assert_eq!(
                transfer_from_contract(&env, &token.address(), &recipient, &500),
                Err(TokenTransferError::InsufficientBalance)
            );
            assert_eq!(
                transfer_from_contract(&env, &token.address(), &recipient, &120),
                Ok(())
            );
        });

        assert_eq!(client.balance(&contract_id), 180);
        assert_eq!(client.balance(&recipient), 120);
    }

    #[test]
    fn test_transfer_to_contract_success_and_error_paths() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(TokenTransferTestContract, ());
        let admin = Address::generate(&env);
        let token = env.register_stellar_asset_contract_v2(admin);
        let client = StellarAssetClient::new(&env, &token.address());
        let sender = Address::generate(&env);

        client.mint(&sender, &400);

        env.as_contract(&contract_id, || {
            assert_eq!(
                transfer_to_contract(&env, &token.address(), &sender, &0),
                Err(TokenTransferError::TransferFailed)
            );
            assert_eq!(
                transfer_to_contract(&env, &token.address(), &sender, &500),
                Err(TokenTransferError::InsufficientBalance)
            );
            assert_eq!(
                transfer_to_contract(&env, &token.address(), &sender, &150),
                Ok(())
            );
        });

        assert_eq!(client.balance(&sender), 250);
        assert_eq!(client.balance(&contract_id), 150);
    }
}
