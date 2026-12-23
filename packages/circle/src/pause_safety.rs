use soroban_sdk::Env;

pub struct PauseManager;

impl PauseManager {
    pub fn is_paused(env: &Env) -> bool {
        env.storage()
            .instance()
            .get(&soroban_sdk::Symbol::new(env, "is_paused"))
            .unwrap_or(false)
    }

    pub fn set_paused(env: &Env, paused: bool) {
        env.storage()
            .instance()
            .set(&soroban_sdk::Symbol::new(env, "is_paused"), &paused);
    }

    pub fn is_payout_active(env: &Env) -> bool {
        env.storage()
            .instance()
            .get(&soroban_sdk::Symbol::new(env, "payout_active"))
            .unwrap_or(false)
    }

    pub fn set_payout_active(env: &Env, active: bool) {
        env.storage()
            .instance()
            .set(&soroban_sdk::Symbol::new(env, "payout_active"), &active);
    }

    pub fn pause_circle(env: &Env) -> Result<(), &'static str> {
        if Self::is_payout_active(env) {
            return Err("Cannot pause during active payout");
        }
        Self::set_paused(env, true);
        Ok(())
    }

    pub fn unpause_circle(env: &Env) -> Result<(), &'static str> {
        if Self::is_payout_active(env) {
            return Err("Cannot unpause during active payout");
        }
        Self::set_paused(env, false);
        Ok(())
    }

    pub fn execute_payout_atomically<F>(env: &Env, mut payout_fn: F) -> Result<(), &'static str>
    where
        F: FnMut() -> Result<(), &'static str>,
    {
        if Self::is_paused(env) {
            return Err("Circle is paused");
        }

        Self::set_payout_active(env, true);
        let result = payout_fn();
        Self::set_payout_active(env, false);

        result
    }
}
