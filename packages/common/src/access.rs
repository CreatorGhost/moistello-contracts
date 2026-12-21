use soroban_sdk::{contracterror, Address, Env};

#[contracterror]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccessError {
    NotInitialized = 1,
    Unauthorized = 2,
}

pub fn require_self_or_admin(
    env: &Env,
    addr: &Address,
    stored_admin: &Address,
) -> Result<(), AccessError> {
    let caller = env.current_contract_address();
    if &caller == addr {
        return Ok(());
    }
    if addr == stored_admin {
        Ok(())
    } else {
        Err(AccessError::Unauthorized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::testutils::Address as _;
    use soroban_sdk::{contract, Env};

    #[contract]
    struct AccessTestContract;

    #[test]
    fn test_require_self_or_admin_allows_contract_self() {
        let env = Env::default();
        let contract_id = env.register(AccessTestContract, ());
        let admin = Address::generate(&env);

        env.as_contract(&contract_id, || {
            assert_eq!(require_self_or_admin(&env, &contract_id, &admin), Ok(()));
        });
    }

    #[test]
    fn test_require_self_or_admin_allows_stored_admin() {
        let env = Env::default();
        let contract_id = env.register(AccessTestContract, ());
        let admin = Address::generate(&env);

        env.as_contract(&contract_id, || {
            assert_eq!(require_self_or_admin(&env, &admin, &admin), Ok(()));
        });
    }

    #[test]
    fn test_require_self_or_admin_rejects_unauthorized_address() {
        let env = Env::default();
        let contract_id = env.register(AccessTestContract, ());
        let admin = Address::generate(&env);
        let stranger = Address::generate(&env);

        env.as_contract(&contract_id, || {
            assert_eq!(
                require_self_or_admin(&env, &stranger, &admin),
                Err(AccessError::Unauthorized)
            );
        });
    }
}
