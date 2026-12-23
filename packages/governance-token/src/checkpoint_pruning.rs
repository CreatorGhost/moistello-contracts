use soroban_sdk::{Env, Vec};

pub struct CheckpointManager;

impl CheckpointManager {
    const MAX_CHECKPOINTS: usize = 100;
    const PROPOSAL_WINDOW_LEDGERS: u32 = 50_000;

    pub fn prune_obsolete_checkpoints(env: &Env, current_ledger: u32) -> usize {
        let mut pruned = 0;
        let cutoff_ledger = current_ledger.saturating_sub(Self::PROPOSAL_WINDOW_LEDGERS);

        // Get all checkpoints and prune old ones
        let checkpoint_key = soroban_sdk::Symbol::new(env, "checkpoints");
        if let Some(mut checkpoints) = env
            .storage()
            .persistent()
            .get::<_, Vec<(u32, i128)>>(&checkpoint_key)
        {
            let original_len = checkpoints.len();
            let mut keep = Vec::new(env);

            for checkpoint in checkpoints.iter() {
                if checkpoint.0 >= cutoff_ledger {
                    keep.push_back(checkpoint);
                }
            }

            pruned = original_len - keep.len();
            if pruned > 0 {
                env.storage().persistent().set(&checkpoint_key, &keep);
            }
        }

        pruned
    }

    pub fn add_checkpoint(env: &Env, ledger: u32, balance: i128) {
        let checkpoint_key = soroban_sdk::Symbol::new(env, "checkpoints");
        let mut checkpoints = env
            .storage()
            .persistent()
            .get::<_, Vec<(u32, i128)>>(&checkpoint_key)
            .unwrap_or_else(|| Vec::new(env));

        checkpoints.push_back((ledger, balance));

        // Prune if exceeding limit
        if checkpoints.len() > Self::MAX_CHECKPOINTS {
            checkpoints.remove(0);
        }

        env.storage().persistent().set(&checkpoint_key, &checkpoints);
    }

    pub fn get_checkpoint_at_ledger(env: &Env, ledger: u32) -> Option<i128> {
        let checkpoint_key = soroban_sdk::Symbol::new(env, "checkpoints");
        let checkpoints = env
            .storage()
            .persistent()
            .get::<_, Vec<(u32, i128)>>(&checkpoint_key)?;

        // Binary search or linear scan for closest checkpoint <= ledger
        for checkpoint in checkpoints.iter().rev() {
            if checkpoint.0 <= ledger {
                return Some(checkpoint.1);
            }
        }

        None
    }

    pub fn storage_size(env: &Env) -> usize {
        let checkpoint_key = soroban_sdk::Symbol::new(env, "checkpoints");
        env.storage()
            .persistent()
            .get::<_, Vec<(u32, i128)>>(&checkpoint_key)
            .map(|v| v.len())
            .unwrap_or(0)
    }
}
