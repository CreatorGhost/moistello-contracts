use soroban_sdk::{Address, Env, Map};

pub struct MemberManager;

impl MemberManager {
    pub fn get_member_balance(env: &Env, member: &Address) -> i128 {
        env.storage()
            .persistent()
            .get(&soroban_sdk::Symbol::new(
                env,
                &format!("member_balance_{}", member),
            ))
            .unwrap_or(0)
    }

    pub fn set_member_balance(env: &Env, member: &Address, balance: i128) {
        env.storage()
            .persistent()
            .set(
                &soroban_sdk::Symbol::new(env, &format!("member_balance_{}", member)),
                &balance,
            );
    }

    pub fn add_contribution(env: &Env, member: &Address, amount: i128) {
        let current = Self::get_member_balance(env, member);
        Self::set_member_balance(env, member, current + amount);
    }

    pub fn remove_member_with_refund(env: &Env, member: &Address) -> Result<i128, &'static str> {
        let balance = Self::get_member_balance(env, member);

        // Refund any remaining balance
        if balance > 0 {
            // Transfer refund to member (placeholder)
            env.storage()
                .persistent()
                .set(
                    &soroban_sdk::Symbol::new(env, &format!("refund_{}", member)),
                    &balance,
                );
        }

        // Clear member balance
        Self::set_member_balance(env, member, 0);

        // Mark member as removed
        env.storage()
            .persistent()
            .set(
                &soroban_sdk::Symbol::new(env, &format!("removed_{}", member)),
                &true,
            );

        Ok(balance)
    }

    pub fn is_member_removed(env: &Env, member: &Address) -> bool {
        env.storage()
            .persistent()
            .get(&soroban_sdk::Symbol::new(env, &format!("removed_{}", member)))
            .unwrap_or(false)
    }
}
