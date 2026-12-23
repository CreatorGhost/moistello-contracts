use soroban_sdk::{Bytes, Env};

pub struct SaltTracker;

impl SaltTracker {
    pub fn compute_canonical_salt(env: &Env, config_hash: Bytes) -> Bytes {
        // Compute deterministic salt from config
        soroban_sdk::crypto::SHA256.digest(env, &config_hash)
    }

    pub fn has_deployed_with_salt(env: &Env, salt: &Bytes) -> bool {
        env.storage()
            .persistent()
            .has(&soroban_sdk::Symbol::new(env, &format!("salt_{:?}", salt)))
    }

    pub fn mark_salt_deployed(env: &Env, salt: &Bytes) -> Result<(), &'static str> {
        if Self::has_deployed_with_salt(env, salt) {
            return Err("Salt already used for deployment");
        }

        env.storage()
            .persistent()
            .set(
                &soroban_sdk::Symbol::new(env, &format!("salt_{:?}", salt)),
                &true,
            );

        Ok(())
    }

    pub fn reject_duplicate_deployment(
        env: &Env,
        config_hash: Bytes,
    ) -> Result<(), &'static str> {
        let salt = Self::compute_canonical_salt(env, config_hash);
        Self::mark_salt_deployed(env, &salt)
    }
}
