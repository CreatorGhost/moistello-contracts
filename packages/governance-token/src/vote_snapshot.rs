use soroban_sdk::{Address, Env};

pub struct VoteSnapshot;

impl VoteSnapshot {
    pub fn get_voting_power_at_ledger(
        env: &Env,
        voter: &Address,
        ledger: u32,
    ) -> Result<i128, &'static str> {
        let checkpoint_key = soroban_sdk::Symbol::new(
            env,
            &format!("checkpoint_{}_{}", voter, ledger),
        );

        // Look up historical checkpoint
        env.storage()
            .persistent()
            .get(&checkpoint_key)
            .ok_or("No snapshot found for ledger")
    }

    pub fn create_snapshot(
        env: &Env,
        voter: &Address,
        current_ledger: u32,
        power: i128,
    ) -> Result<(), &'static str> {
        let checkpoint_key = soroban_sdk::Symbol::new(
            env,
            &format!("checkpoint_{}_{}", voter, current_ledger),
        );

        env.storage().persistent().set(&checkpoint_key, &power);
        Ok(())
    }

    pub fn get_current_voting_power(env: &Env, voter: &Address) -> i128 {
        env.storage()
            .persistent()
            .get(&soroban_sdk::Symbol::new(env, &format!("current_power_{}", voter)))
            .unwrap_or(0)
    }

    pub fn assert_snapshot_reflects_past_state(
        env: &Env,
        voter: &Address,
        ledger: u32,
    ) -> Result<bool, &'static str> {
        let snapshot_power = Self::get_voting_power_at_ledger(env, voter, ledger)?;
        let current_power = Self::get_current_voting_power(env, voter);

        // Snapshots should not reflect current state
        Ok(snapshot_power != current_power || snapshot_power == 0)
    }
}
