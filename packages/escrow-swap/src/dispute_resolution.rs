use soroban_sdk::{Address, Env, Symbol};

pub struct DisputeResolver;

impl DisputeResolver {
    pub fn get_arbiter(env: &Env, swap_id: u32) -> Option<Address> {
        env.storage()
            .persistent()
            .get(&Symbol::new(env, &format!("arbiter_{}", swap_id)))
    }

    pub fn set_arbiter(env: &Env, swap_id: u32, arbiter: &Address) {
        env.storage()
            .persistent()
            .set(
                &Symbol::new(env, &format!("arbiter_{}", swap_id)),
                arbiter,
            );
    }

    pub fn is_swap_active(env: &Env, swap_id: u32) -> bool {
        env.storage()
            .persistent()
            .get(&Symbol::new(env, &format!("active_{}", swap_id)))
            .unwrap_or(false)
    }

    pub fn get_dispute_status(env: &Env, swap_id: u32) -> bool {
        env.storage()
            .persistent()
            .get(&Symbol::new(env, &format!("disputed_{}", swap_id)))
            .unwrap_or(false)
    }

    pub fn resolve_dispute(
        env: &Env,
        swap_id: u32,
        resolver: &Address,
        settlement: &str,
    ) -> Result<(), &'static str> {
        // Check if swap is active
        if !Self::is_swap_active(env, swap_id) {
            return Err("Swap is not active");
        }

        // Check if dispute exists
        if !Self::get_dispute_status(env, swap_id) {
            return Err("No active dispute");
        }

        // Get configured arbiter
        let arbiter = Self::get_arbiter(env, swap_id)
            .ok_or("No arbiter configured")?;

        // Verify resolver is the arbiter
        resolver.require_auth();
        if resolver != &arbiter {
            return Err("Unauthorized: only arbiter can resolve disputes");
        }

        // Record resolution
        env.storage()
            .persistent()
            .set(
                &Symbol::new(env, &format!("resolution_{}", swap_id)),
                settlement,
            );

        // Mark dispute as resolved
        env.storage()
            .persistent()
            .set(
                &Symbol::new(env, &format!("disputed_{}", swap_id)),
                &false,
            );

        Ok(())
    }
}
