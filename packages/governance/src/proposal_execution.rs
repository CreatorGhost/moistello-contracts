use soroban_sdk::{Env, Symbol};

pub struct ProposalExecutor;

impl ProposalExecutor {
    const QUORUM_THRESHOLD: i128 = 100_000; // Minimum votes needed

    pub fn get_proposal_votes(env: &Env, proposal_id: u32) -> i128 {
        env.storage()
            .persistent()
            .get(&Symbol::new(env, &format!("proposal_votes_{}", proposal_id)))
            .unwrap_or(0)
    }

    pub fn get_proposal_expiry(env: &Env, proposal_id: u32) -> u64 {
        env.storage()
            .persistent()
            .get(&Symbol::new(env, &format!("proposal_expiry_{}", proposal_id)))
            .unwrap_or(0)
    }

    pub fn has_executed(env: &Env, proposal_id: u32) -> bool {
        env.storage()
            .persistent()
            .get(&Symbol::new(env, &format!("executed_{}", proposal_id)))
            .unwrap_or(false)
    }

    pub fn execute_proposal(env: &Env, proposal_id: u32) -> Result<(), &'static str> {
        // Check if already executed
        if Self::has_executed(env, proposal_id) {
            return Err("Proposal already executed");
        }

        // Check expiry
        let expiry = Self::get_proposal_expiry(env, proposal_id);
        if expiry > 0 && env.ledger().timestamp() > expiry {
            return Err("Proposal expired");
        }

        // Check quorum
        let votes = Self::get_proposal_votes(env, proposal_id);
        if votes < Self::QUORUM_THRESHOLD {
            return Err("Quorum not reached");
        }

        // Mark as executed
        env.storage()
            .persistent()
            .set(&Symbol::new(env, &format!("executed_{}", proposal_id)), &true);

        Ok(())
    }

    pub fn assert_execution_once(env: &Env, proposal_id: u32) -> Result<(), &'static str> {
        if Self::has_executed(env, proposal_id) {
            Err("Proposal already executed")
        } else {
            Ok(())
        }
    }
}
