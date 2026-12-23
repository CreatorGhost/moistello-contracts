use soroban_sdk::{Address, Env};

pub struct TreasuryManager;

impl TreasuryManager {
    const FEE_RATE_BPS: u32 = 50; // 0.5%

    pub fn collect_payout_fee(env: &Env, amount: i128) -> i128 {
        (amount * Self::FEE_RATE_BPS as i128) / 10_000
    }

    pub fn get_total_fees_collected(env: &Env) -> i128 {
        env.storage()
            .persistent()
            .get(&soroban_sdk::Symbol::new(env, "total_fees"))
            .unwrap_or(0)
    }

    pub fn add_fee_collected(env: &Env, fee: i128) {
        let current = Self::get_total_fees_collected(env);
        env.storage()
            .persistent()
            .set(
                &soroban_sdk::Symbol::new(env, "total_fees"),
                &(current + fee),
            );
    }

    pub fn get_liabilities(env: &Env) -> i128 {
        env.storage()
            .persistent()
            .get(&soroban_sdk::Symbol::new(env, "liabilities"))
            .unwrap_or(0)
    }

    pub fn add_liability(env: &Env, amount: i128) {
        let current = Self::get_liabilities(env);
        env.storage()
            .persistent()
            .set(
                &soroban_sdk::Symbol::new(env, "liabilities"),
                &(current + amount),
            );
    }

    pub fn get_spendable_balance(env: &Env) -> i128 {
        let total = env.storage()
            .persistent()
            .get(&soroban_sdk::Symbol::new(env, "total_balance"))
            .unwrap_or(0);
        let liabilities = Self::get_liabilities(env);
        total - liabilities
    }

    pub fn withdraw_as_admin(env: &Env, admin: Address, amount: i128) -> Result<(), &'static str> {
        admin.require_auth();

        let spendable = Self::get_spendable_balance(env);
        if amount > spendable {
            return Err("Insufficient spendable balance");
        }

        // Deduct from balance
        let current = env.storage()
            .persistent()
            .get(&soroban_sdk::Symbol::new(env, "total_balance"))
            .unwrap_or(0);
        
        env.storage()
            .persistent()
            .set(
                &soroban_sdk::Symbol::new(env, "total_balance"),
                &(current - amount),
            );

        Ok(())
    }

    pub fn assert_liability_invariant(env: &Env) -> bool {
        let total = env.storage()
            .persistent()
            .get(&soroban_sdk::Symbol::new(env, "total_balance"))
            .unwrap_or(0);
        let liabilities = Self::get_liabilities(env);
        total >= liabilities
    }
}
