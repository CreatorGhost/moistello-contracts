use soroban_sdk::{Address, Env, Vec};

pub struct DelegationManager;

impl DelegationManager {
    const MAX_DELEGATION_DEPTH: usize = 100;

    pub fn get_delegated_to(env: &Env, voter: &Address) -> Option<Address> {
        env.storage()
            .persistent()
            .get(&soroban_sdk::Symbol::new(env, &format!("delegated_to_{}", voter)))
    }

    pub fn set_delegation(
        env: &Env,
        voter: &Address,
        delegated_to: &Address,
    ) -> Result<(), &'static str> {
        // Check for cycles before allowing delegation
        Self::detect_cycle(env, voter, delegated_to)?;

        env.storage()
            .persistent()
            .set(
                &soroban_sdk::Symbol::new(env, &format!("delegated_to_{}", voter)),
                delegated_to,
            );

        Ok(())
    }

    fn detect_cycle(
        env: &Env,
        from: &Address,
        to: &Address,
    ) -> Result<(), &'static str> {
        let mut current = to.clone();
        let mut depth = 0;

        loop {
            if &current == from {
                return Err("Delegation cycle detected");
            }

            if depth > Self::MAX_DELEGATION_DEPTH {
                return Err("Delegation chain too long");
            }

            if let Some(next) = Self::get_delegated_to(env, &current) {
                current = next;
                depth += 1;
            } else {
                break;
            }
        }

        Ok(())
    }

    pub fn resolve_delegation_chain(env: &Env, voter: &Address) -> Result<Address, &'static str> {
        let mut current = voter.clone();
        let mut depth = 0;

        loop {
            if let Some(next) = Self::get_delegated_to(env, &current) {
                current = next;
                depth += 1;

                if depth > Self::MAX_DELEGATION_DEPTH {
                    return Err("Delegation chain too long");
                }
            } else {
                return Ok(current);
            }
        }
    }
}
