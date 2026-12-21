
// src/oracle.rs

//! Oracle integration for the Circle contract.
//!
//! The Circle contract reads a `yield_rate` (in basis points) from a
//! configurable oracle contract before each round resolves.
//!
//! Resolution strategy:
//! 1. If no primary oracle is configured, return zero yield.
//! 2. Attempt to retrieve the yield rate from the primary oracle.
//! 3. If the primary oracle fails, attempt the configured fallback.
//! 4. If the fallback succeeds, emit `OracleFallbackUsed`.
//! 5. If both oracle calls fail, return `CircleError::OracleUnavailable`.
//!
//! Storage keys:
//! - `DataKey::OracleContract`: Primary oracle address.
//! - `DataKey::FallbackOracle`: Fallback oracle address.
//!
//! IMPORTANT:
//! Authorization must be enforced by the contract entry points
//! that call the setter and clearer functions in this module.

use soroban_sdk::{symbol_short, Address, Env, Error, IntoVal};

use crate::types::{CircleError, DataKey, OracleFallbackUsed};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Oracle contract function name.
///
/// The oracle must expose:
/// `yield_rate(round: u32) -> i128`
const ORACLE_YIELD_FUNCTION: soroban_sdk::Symbol = symbol_short!("yld_rate");

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Attempts to retrieve a yield rate from an oracle contract.
///
/// Returns `Err(())` if:
/// - The oracle contract cannot be invoked.
/// - The oracle function does not exist.
/// - The oracle returns a contract error.
/// - The invocation fails.
///
/// Using `try_invoke_contract` prevents an oracle invocation failure from
/// immediately aborting the Circle contract execution.
fn call_oracle(
    env: &Env,
    oracle: &Address,
    round: u32,
) -> Result<i128, ()> {
    let args = (round,).into_val(env);

    env.try_invoke_contract::<i128, Error>(
        oracle,
        &ORACLE_YIELD_FUNCTION,
        args,
    )
    .map_err(|_| ())?
    .map_err(|_| ())
}

/// Loads the primary oracle address from instance storage.
fn load_primary_oracle(env: &Env) -> Option<Address> {
    env.storage()
        .instance()
        .get(&DataKey::OracleContract)
}

/// Loads the fallback oracle address from instance storage.
fn load_fallback_oracle(env: &Env) -> Option<Address> {
    env.storage()
        .instance()
        .get(&DataKey::FallbackOracle)
}

/// Emits an event indicating that the fallback oracle was used.
fn emit_fallback_event(
    env: &Env,
    round: u32,
    primary_oracle: Address,
    fallback_oracle: Address,
) {
    env.events().publish(
        (
            env.current_contract_address(),
            symbol_short!("orc_fall"),
        ),
        OracleFallbackUsed {
            round,
            primary_oracle,
            fallback_oracle,
        },
    );
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Resolves the yield rate for a given round.
///
/// Resolution order:
///
/// 1. No primary oracle configured:
///    Returns `Ok(0)`.
///
/// 2. Primary oracle succeeds:
///    Returns the primary oracle's yield rate.
///
/// 3. Primary oracle fails and fallback succeeds:
///    Emits `OracleFallbackUsed` and returns the fallback yield rate.
///
/// 4. Primary and fallback both fail, or no fallback is configured:
///    Returns `Err(CircleError::OracleUnavailable)`.
///
/// # Arguments
///
/// - `env`: Soroban execution environment.
/// - `round`: Current Circle round.
///
/// # Returns
///
/// The yield rate in basis points, or an oracle availability error.
pub fn get_yield_rate(
    env: &Env,
    round: u32,
) -> Result<i128, CircleError> {
    // No primary oracle means the Circle proceeds with zero yield.
    let primary_oracle = match load_primary_oracle(env) {
        Some(address) => address,
        None => return Ok(0),
    };

    // ---------------------------------------------------------
    // 1. Attempt primary oracle
    // ---------------------------------------------------------

    if let Ok(rate) = call_oracle(env, &primary_oracle, round) {
        return Ok(rate);
    }

    // ---------------------------------------------------------
    // 2. Primary failed: attempt fallback oracle
    // ---------------------------------------------------------

    let fallback_oracle = match load_fallback_oracle(env) {
        Some(address) => address,
        None => {
            return Err(CircleError::OracleUnavailable);
        }
    };

    // Avoid making the same failed contract call twice.
    if fallback_oracle == primary_oracle {
        return Err(CircleError::OracleUnavailable);
    }

    match call_oracle(env, &fallback_oracle, round) {
        Ok(rate) => {
            emit_fallback_event(
                env,
                round,
                primary_oracle,
                fallback_oracle,
            );

            Ok(rate)
        }

        Err(_) => Err(CircleError::OracleUnavailable),
    }
}

// ---------------------------------------------------------------------------
// Oracle Configuration
// ---------------------------------------------------------------------------

/// Configures the primary oracle.
///
/// IMPORTANT:
/// This function does not perform authorization itself.
/// The calling contract entry point must enforce administrator
/// authorization before calling it.
pub fn set_primary_oracle(
    env: &Env,
    oracle: &Address,
) {
    env.storage()
        .instance()
        .set(&DataKey::OracleContract, oracle);
}

/// Configures the fallback oracle.
///
/// IMPORTANT:
/// This function does not perform authorization itself.
/// The calling contract entry point must enforce administrator
/// authorization before calling it.
pub fn set_fallback_oracle(
    env: &Env,
    oracle: &Address,
) {
    env.storage()
        .instance()
        .set(&DataKey::FallbackOracle, oracle);
}

/// Removes the configured primary oracle.
///
/// The calling contract entry point must enforce administrator
/// authorization before calling this function.
pub fn clear_primary_oracle(env: &Env) {
    env.storage()
        .instance()
        .remove(&DataKey::OracleContract);
}

/// Removes the configured fallback oracle.
///
/// The calling contract entry point must enforce administrator
/// authorization before calling this function.
pub fn clear_fallback_oracle(env: &Env) {
    env.storage()
        .instance()
        .remove(&DataKey::FallbackOracle);
}

// ---------------------------------------------------------------------------
// Oracle Configuration Getters
// ---------------------------------------------------------------------------

/// Retrieves the currently configured primary oracle.
pub fn get_primary_oracle(env: &Env) -> Option<Address> {
    load_primary_oracle(env)
}

/// Retrieves the currently configured fallback oracle.
pub fn get_fallback_oracle(env: &Env) -> Option<Address> {
    load_fallback_oracle(env)
}

/// Returns whether a primary oracle has been configured.
pub fn has_primary_oracle(env: &Env) -> bool {
    env.storage()
        .instance()
        .has(&DataKey::OracleContract)
}

/// Returns whether a fallback oracle has been configured.
pub fn has_fallback_oracle(env: &Env) -> bool {
    env.storage()
        .instance()
        .has(&DataKey::FallbackOracle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::testutils::Address as _;
    use soroban_sdk::{contract, contractimpl, Env};

    #[contract]
    struct TestContract;

    #[contractimpl]
    impl TestContract {
        pub fn ping(_env: Env) -> u32 {
            1
        }
    }

    #[test]
    fn test_set_and_get_primary_oracle() {
        let env = Env::default();
        let contract = env.register(TestContract, ());
        let oracle = Address::generate(&env);
        assert_eq!(env.as_contract(&contract, || get_primary_oracle(&env)), None);
        env.as_contract(&contract, || set_primary_oracle(&env, &oracle));
        assert_eq!(
            env.as_contract(&contract, || get_primary_oracle(&env)),
            Some(oracle)
        );
    }

    #[test]
    fn test_set_and_get_fallback_oracle() {
        let env = Env::default();
        let contract = env.register(TestContract, ());
        let fallback = Address::generate(&env);
        assert_eq!(env.as_contract(&contract, || get_fallback_oracle(&env)), None);
        env.as_contract(&contract, || set_fallback_oracle(&env, &fallback));
        assert_eq!(
            env.as_contract(&contract, || get_fallback_oracle(&env)),
            Some(fallback)
        );
    }

    #[test]
    fn test_get_yield_rate_without_oracle_returns_zero() {
        let env = Env::default();
        let contract = env.register(TestContract, ());
        assert_eq!(env.as_contract(&contract, || get_yield_rate(&env, 0)), Ok(0));
    }
}

#[cfg(test)]
mod get_yield_rate_tests {
    use super::*;
    use soroban_sdk::testutils::Events as _;
    use soroban_sdk::{contract, contracterror, contractimpl, panic_with_error};

    // -----------------------------------------------------------------------
    // Test doubles
    // -----------------------------------------------------------------------

    /// Stand-in for the Circle contract: provides the contract context
    /// (instance storage + current contract address) `get_yield_rate` needs.
    #[contract]
    pub struct HostContract;

    #[contractimpl]
    impl HostContract {
        pub fn ping(_env: Env) -> u32 {
            1
        }
    }

    /// Oracle that returns a fixed rate configured at construction.
    #[contract]
    pub struct FixedRateOracle;

    #[contractimpl]
    impl FixedRateOracle {
        pub fn __constructor(env: Env, rate: i128) {
            env.storage().instance().set(&symbol_short!("rate"), &rate);
        }

        pub fn yld_rate(env: Env, _round: u32) -> i128 {
            env.storage()
                .instance()
                .get(&symbol_short!("rate"))
                .unwrap_or(0)
        }
    }

    /// Oracle that echoes the requested round back as the rate, proving the
    /// round argument is forwarded unchanged.
    #[contract]
    pub struct RoundEchoOracle;

    #[contractimpl]
    impl RoundEchoOracle {
        pub fn yld_rate(_env: Env, round: u32) -> i128 {
            round as i128
        }
    }

    #[contracterror]
    #[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
    #[repr(u32)]
    pub enum MockOracleError {
        Down = 1,
    }

    /// Oracle whose `yld_rate` always fails with a contract error.
    #[contract]
    pub struct FailingOracle;

    #[contractimpl]
    impl FailingOracle {
        pub fn yld_rate(env: Env, _round: u32) -> i128 {
            panic_with_error!(&env, MockOracleError::Down)
        }
    }

    /// Contract that does not expose `yld_rate` at all.
    #[contract]
    pub struct NoYieldFnOracle;

    #[contractimpl]
    impl NoYieldFnOracle {
        pub fn ping(_env: Env) -> u32 {
            1
        }
    }

    // -----------------------------------------------------------------------
    // Helpers
    // -----------------------------------------------------------------------

    fn setup() -> (Env, Address) {
        let env = Env::default();
        let host = env.register(HostContract, ());
        (env, host)
    }

    fn fixed_oracle(env: &Env, rate: i128) -> Address {
        env.register(FixedRateOracle, (rate,))
    }

    fn failing_oracle(env: &Env) -> Address {
        env.register(FailingOracle, ())
    }

    fn fallback_events(env: &Env, host: &Address) -> usize {
        env.events().all().filter_by_contract(host).events().len()
    }

    // -----------------------------------------------------------------------
    // Happy paths
    // -----------------------------------------------------------------------

    #[test]
    fn test_get_yield_rate_no_primary_returns_zero() {
        let (env, host) = setup();
        let result = env.as_contract(&host, || get_yield_rate(&env, 1));
        assert_eq!(result, Ok(0));
        assert_eq!(fallback_events(&env, &host), 0);
    }

    #[test]
    fn test_get_yield_rate_primary_success_returns_primary_rate() {
        let (env, host) = setup();
        let primary = fixed_oracle(&env, 450);
        let result = env.as_contract(&host, || {
            set_primary_oracle(&env, &primary);
            get_yield_rate(&env, 3)
        });
        assert_eq!(result, Ok(450));
        assert_eq!(fallback_events(&env, &host), 0);
    }

    #[test]
    fn test_get_yield_rate_forwards_round_to_oracle() {
        let (env, host) = setup();
        let primary = env.register(RoundEchoOracle, ());
        let rates = env.as_contract(&host, || {
            set_primary_oracle(&env, &primary);
            (
                get_yield_rate(&env, 0),
                get_yield_rate(&env, 7),
                get_yield_rate(&env, u32::MAX),
            )
        });
        assert_eq!(rates.0, Ok(0));
        assert_eq!(rates.1, Ok(7));
        assert_eq!(rates.2, Ok(u32::MAX as i128));
    }

    #[test]
    fn test_get_yield_rate_primary_preferred_over_fallback() {
        let (env, host) = setup();
        let primary = fixed_oracle(&env, 100);
        let fallback = fixed_oracle(&env, 900);
        let result = env.as_contract(&host, || {
            set_primary_oracle(&env, &primary);
            set_fallback_oracle(&env, &fallback);
            get_yield_rate(&env, 1)
        });
        assert_eq!(result, Ok(100));
        assert_eq!(fallback_events(&env, &host), 0);
    }

    #[test]
    fn test_get_yield_rate_uses_fallback_when_primary_fails() {
        let (env, host) = setup();
        let primary = failing_oracle(&env);
        let fallback = fixed_oracle(&env, 275);
        let result = env.as_contract(&host, || {
            set_primary_oracle(&env, &primary);
            set_fallback_oracle(&env, &fallback);
            get_yield_rate(&env, 2)
        });
        assert_eq!(result, Ok(275));
        assert_eq!(fallback_events(&env, &host), 1);
    }

    #[test]
    fn test_get_yield_rate_uses_fallback_when_primary_lacks_function() {
        let (env, host) = setup();
        let primary = env.register(NoYieldFnOracle, ());
        let fallback = fixed_oracle(&env, 125);
        let result = env.as_contract(&host, || {
            set_primary_oracle(&env, &primary);
            set_fallback_oracle(&env, &fallback);
            get_yield_rate(&env, 4)
        });
        assert_eq!(result, Ok(125));
        assert_eq!(fallback_events(&env, &host), 1);
    }

    // -----------------------------------------------------------------------
    // Edge cases
    // -----------------------------------------------------------------------

    #[test]
    fn test_get_yield_rate_passes_through_zero_negative_and_extreme_rates() {
        let (env, host) = setup();
        for rate in [0_i128, -1, -10_000, i128::MIN, i128::MAX] {
            let primary = fixed_oracle(&env, rate);
            let result = env.as_contract(&host, || {
                set_primary_oracle(&env, &primary);
                get_yield_rate(&env, 1)
            });
            assert_eq!(result, Ok(rate));
        }
    }

    #[test]
    fn test_get_yield_rate_returns_zero_after_primary_cleared() {
        let (env, host) = setup();
        let primary = fixed_oracle(&env, 600);
        let (before, after) = env.as_contract(&host, || {
            set_primary_oracle(&env, &primary);
            let before = get_yield_rate(&env, 1);
            clear_primary_oracle(&env);
            (before, get_yield_rate(&env, 1))
        });
        assert_eq!(before, Ok(600));
        assert_eq!(after, Ok(0));
    }

    #[test]
    fn test_get_yield_rate_fallback_alone_is_ignored() {
        // A fallback without a primary must not be consulted: zero yield.
        let (env, host) = setup();
        let fallback = fixed_oracle(&env, 800);
        let result = env.as_contract(&host, || {
            set_fallback_oracle(&env, &fallback);
            get_yield_rate(&env, 1)
        });
        assert_eq!(result, Ok(0));
        assert_eq!(fallback_events(&env, &host), 0);
    }

    // -----------------------------------------------------------------------
    // Failure modes
    // -----------------------------------------------------------------------

    #[test]
    fn test_get_yield_rate_primary_fails_without_fallback() {
        let (env, host) = setup();
        let primary = failing_oracle(&env);
        let result = env.as_contract(&host, || {
            set_primary_oracle(&env, &primary);
            get_yield_rate(&env, 1)
        });
        assert_eq!(result, Err(CircleError::OracleUnavailable));
        assert_eq!(fallback_events(&env, &host), 0);
    }

    #[test]
    fn test_get_yield_rate_primary_and_fallback_both_fail() {
        let (env, host) = setup();
        let primary = failing_oracle(&env);
        let fallback = env.register(NoYieldFnOracle, ());
        let result = env.as_contract(&host, || {
            set_primary_oracle(&env, &primary);
            set_fallback_oracle(&env, &fallback);
            get_yield_rate(&env, 1)
        });
        assert_eq!(result, Err(CircleError::OracleUnavailable));
        assert_eq!(fallback_events(&env, &host), 0);
    }

    #[test]
    fn test_get_yield_rate_fallback_equal_to_failing_primary_is_not_retried() {
        let (env, host) = setup();
        let primary = failing_oracle(&env);
        let result = env.as_contract(&host, || {
            set_primary_oracle(&env, &primary);
            set_fallback_oracle(&env, &primary);
            get_yield_rate(&env, 1)
        });
        assert_eq!(result, Err(CircleError::OracleUnavailable));
        assert_eq!(fallback_events(&env, &host), 0);
    }

    #[test]
    fn test_get_yield_rate_fallback_recovers_after_failure_cleared() {
        let (env, host) = setup();
        let primary = failing_oracle(&env);
        let fallback = fixed_oracle(&env, 50);
        let (without, with) = env.as_contract(&host, || {
            set_primary_oracle(&env, &primary);
            let without = get_yield_rate(&env, 1);
            set_fallback_oracle(&env, &fallback);
            (without, get_yield_rate(&env, 1))
        });
        assert_eq!(without, Err(CircleError::OracleUnavailable));
        assert_eq!(with, Ok(50));
    }
}
