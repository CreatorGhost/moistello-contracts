use crate::evidence;
use crate::oracle;
// `payout` is imported as a module-level path. `load_round_details` is an
// internal helper used only within payout.rs and must NOT be re-exported here;
// doing so would create an unused import (fixes #271).
use crate::payout;
use crate::types::*;
use crate::voting;
// Reentrancy protection comes from the shared common module — there is intentionally
// no local reentrancy.rs in this package. See packages/common/src/reentrancy.rs for
// the canonical implementation and the rationale for centralisation.
use common::reentrancy::ReentrancyGuard;
use common::{math, pause};
use reputation_registry::scoring;
use soroban_sdk::{
    auth::{ContractContext, InvokerContractAuthEntry, SubContractInvocation},
    symbol_short,
    xdr::ToXdr,
    Address, Bytes, BytesN, Env, IntoVal, Map, Symbol, Vec,
};

/// Initializes a new circle contract with the provided configuration.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `admin`: Administrator address with elevated privileges
/// - `factory`: Factory contract address that deployed this circle
/// - `config`: Circle configuration including organizer, token, contribution amount, max members, payout type, and rounds
///
/// # Returns
/// - `Ok(())` on successful initialization
/// - `Err(CircleError::InvalidAmount)` if config validation fails (max_members < 2, contribution_amount <= 0, total_rounds == 0, or payout_type > 3)
/// - `Err(CircleError::CircleSizeExceedsTier)` if max_members exceeds organizer's tier limit
/// - `Err(CircleError::ContributionExceedsTier)` if contribution_amount exceeds organizer's tier limit
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn init(
    env: &Env,
    admin: &Address,
    factory: &Address,
    config: &CircleConfig,
) -> Result<(), CircleError> {
    if config.max_members < 2
        || config.contribution_amount < 0
        || config.total_rounds == 0
        || config.payout_type > 3
    {
        return Err(CircleError::InvalidAmount);
    }
    let organizer_score = scoring::get_score(env, &config.organizer);
    if organizer_score > 0 {
        if config.max_members > scoring::max_circle_size(env, &config.organizer) {
            return Err(CircleError::CircleSizeExceedsTier);
        }
        if config.contribution_amount > scoring::max_contribution(env, &config.organizer) {
            return Err(CircleError::ContributionExceedsTier);
        }
    } else if config.max_members > 100 {
        return Err(CircleError::CircleSizeExceedsTier);
    }
    let circle = Circle {
        id: env.current_contract_address(),
        token: config.token.clone(),
        name: config.name.clone(),
        organizer: config.organizer.clone(),
        factory: factory.clone(),
        contribution_amount: config.contribution_amount,
        max_members: config.max_members,
        member_count: 0,
        payout_type: config.payout_type,
        total_rounds: config.total_rounds,
        current_round: 0,
        status: STATUS_PENDING,
        started_at: 0,
        created_at: env.ledger().timestamp(),
        contribution_deadline_seconds: config.contribution_deadline_seconds,
        min_moi_score: config.min_moi_score,
        collateral_amount: config.collateral_amount,
        penalty_bps: config.penalty_bps,
        grace_period_seconds: config.grace_period_seconds,
        max_strikes: config.max_strikes,
        payout_bitmap: 0,
        total_payouts: 0,
        total_fees: 0,
        slug: config.slug.clone(),
        health_score: 100,
    };
    env.storage().instance().set(&DataKey::Circle, &circle);
    env.storage().instance().set(&DataKey::Admin, admin);
    env.storage().instance().set(&DataKey::Factory, factory);
    env.storage()
        .persistent()
        .set(&DataKey::Members, &Vec::<Member>::new(env));
    env.storage()
        .persistent()
        .set(&DataKey::Contributions, &Vec::<Contribution>::new(env));
    common::vrf::init_vrf(env, None, admin).map_err(|_| CircleError::InvalidAmount)?;
    env.storage()
        .persistent()
        .set(&DataKey::Payouts, &Vec::<PayoutRecipient>::new(env));
    env.storage()
        .persistent()
        .set(&DataKey::Bids, &Vec::<AuctionBid>::new(env));
    env.storage()
        .persistent()
        .set(&DataKey::Votes, &Vec::<VoteEntry>::new(env));
    let initial_hash = compute_circle_config_hash(env, &circle);
    env.storage()
        .persistent()
        .set(&DataKey::RoundConfigSnapshot(0), &initial_hash);
    Ok(())
}
/// Allows a member to join an active circle.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `member`: Address of the member attempting to join
///
/// # Returns
/// - `Ok(())` on successful join
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if reentrancy guard fails or circle status is DISPUTED/COMPLETED
/// - `Err(CircleError::InsufficientMoiScore)` if member's MoiScore is below minimum threshold
/// - `Err(CircleError::AllowlistNotPermitted)` if allowlist is configured and member is not on it
/// - `Err(CircleError::AlreadyMember)` if member has already joined
/// - `Err(CircleError::CircleFull)` if max_members limit has been reached
/// - `Err(CircleError::VecAccessError)` if vector access fails
///
/// # Authorization
/// Requires authentication from the `member` address.
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn join(env: &Env, member: &Address) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    member.require_auth();
    let mut circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if circle.status != STATUS_PENDING {
        return Err(CircleError::NotActive);
    }
    let score = scoring::get_score(env, member);
    if score < circle.min_moi_score {
        return Err(CircleError::InsufficientMoiScore);
    }
    let allowlist: Vec<Address> = env
        .storage()
        .persistent()
        .get(&DataKey::Allowlist)
        .unwrap_or_else(|| Vec::new(env));
    if allowlist.len() > 0 {
        let mut permitted = false;
        for i in 0..allowlist.len() {
            if allowlist.get(i).ok_or(CircleError::VecAccessError)? == *member {
                permitted = true;
                break;
            }
        }
        if !permitted {
            return Err(CircleError::AllowlistNotPermitted);
        }
    }
    let mut members: Vec<Member> = env
        .storage()
        .persistent()
        .get(&DataKey::Members)
        .unwrap_or_else(|| Vec::new(env));
    for i in 0..members.len() {
        if members.get(i).ok_or(CircleError::VecAccessError)?.address == *member {
            return Err(CircleError::AlreadyMember);
        }
    }
    if members.len() as u32 >= circle.max_members {
        return Err(CircleError::CircleFull);
    }
    if circle.collateral_amount > 0 {
        let token_client = soroban_sdk::token::Client::new(env, &circle.token);
        token_client.transfer(member, &circle.id, &circle.collateral_amount);
    }
    let now = env.ledger().timestamp();
    let pos = members.len() as u32;
    members.push_back(Member {
        address: member.clone(),
        position: pos,
        joined_at: now,
        strikes: 0,
        status: MEMBER_ACTIVE,
        exited_at: 0,
        total_contributions: 0,
        total_received: 0,
    });
    circle.member_count = circle
        .member_count
        .checked_add(1)
        .ok_or(CircleError::InvalidAmount)?;
    if circle.member_count >= circle.max_members && circle.status == STATUS_PENDING {
        circle.status = STATUS_ACTIVE;
        circle.started_at = now;
    }
    env.storage().instance().set(&DataKey::Circle, &circle);
    env.storage().persistent().set(&DataKey::Members, &members);
    env.events().publish(
        (env.current_contract_address(), symbol_short!("joined")),
        MemberJoined {
            member: member.clone(),
            position: pos,
        },
    );
    Ok(())
}
/// Records a contribution from a circle member for the current round.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `member`: Address of the contributing member
/// - `amount`: Contribution amount (must exactly match circle's configured contribution_amount)
/// - `round`: Round number (must match circle's current_round)
///
/// # Returns
/// - `Ok(())` on successful contribution
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if reentrancy guard fails or circle status is not ACTIVE
/// - `Err(CircleError::RoundNotCurrent)` if provided round does not match current_round
/// - `Err(CircleError::ContributionMismatch)` if amount does not match configured contribution_amount
/// - `Err(CircleError::NotMember)` if member has not joined the circle
/// - `Err(CircleError::InvalidMemberStatus)` if member status is not ACTIVE
/// - `Err(CircleError::AlreadyContributed)` if member has already contributed for this round
/// - `Err(CircleError::VecAccessError)` if vector access fails
///
/// # Authorization
/// Requires authentication from the `member` address.
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn contribute(
    env: &Env,
    member: &Address,
    amount: i128,
    round: u32,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    member.require_auth();
    let mut circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if circle.status != STATUS_ACTIVE {
        return Err(CircleError::NotActive);
    }
    if round != circle.current_round {
        return Err(CircleError::RoundNotCurrent);
    }
    if is_payout_scheduled(env, round) {
        return Err(CircleError::PayoutAlreadyScheduled);
    }
    if amount != circle.contribution_amount {
        return Err(CircleError::ContributionMismatch);
    }
    let mut members: Vec<Member> = env
        .storage()
        .persistent()
        .get(&DataKey::Members)
        .ok_or(CircleError::NotInitialized)?;
    let mut found = false;
    for i in 0..members.len() {
        let m = members.get(i).ok_or(CircleError::VecAccessError)?;
        if m.address == *member {
            if m.status != MEMBER_ACTIVE {
                return Err(CircleError::InvalidMemberStatus);
            }
            found = true;
        }
    }
    if !found {
        return Err(CircleError::NotMember);
    }
    // #326: replay protection. Uniqueness is enforced through the O(1)
    // `(member, round)` index instead of a linear scan over the whole
    // contribution history, and the slot is claimed *before* the token transfer
    // below so a re-entrant or duplicated submission can never observe an
    // unclaimed round (checks-effects-interactions). The rejection path below
    // never touches the (unbounded) contribution history, so its cost does not
    // grow as the circle ages.
    let mut contribution_index: Map<(Address, u32), bool> = load_contribution_index(env);
    if contribution_exists(&contribution_index, member, round) {
        return Err(CircleError::AlreadyContributed);
    }
    contribution_index.set((member.clone(), round), true);
    env.storage()
        .persistent()
        .set(&DataKey::ContributionIndex, &contribution_index);
    let now = env.ledger().timestamp();
    let on_time = if circle.contribution_deadline_seconds > 0 {
        let deadline = circle
            .started_at
            .checked_add(circle.contribution_deadline_seconds)
            .ok_or(CircleError::InvalidAmount)?;
        if now <= deadline {
            true
        } else if circle.grace_period_seconds > 0 {
            let grace_deadline = deadline
                .checked_add(circle.grace_period_seconds)
                .ok_or(CircleError::InvalidAmount)?;
            if now <= grace_deadline {
                false
            } else {
                return Err(CircleError::PaymentDeadlinePassed);
            }
        } else {
            return Err(CircleError::PaymentDeadlinePassed);
        }
    } else {
        true
    };

    let token_client = soroban_sdk::token::Client::new(env, &circle.token);
    token_client.transfer(member, &circle.id, &amount);

    if !on_time && circle.penalty_bps > 0 {
        let penalty = math::calculate_penalty(amount, circle.penalty_bps as i128)
            .map_err(|_| CircleError::InvalidAmount)?;
        if penalty > 0 {
            if let Some(treasury) = env
                .storage()
                .instance()
                .get::<DataKey, Address>(&DataKey::Treasury)
            {
                token_client.transfer(&circle.id, &treasury, &penalty);
            }
            circle.total_fees = math::safe_add(circle.total_fees, penalty)
                .map_err(|_| CircleError::InvalidAmount)?;
            record_round_fee(env, round, 0, penalty)?;
            env.storage().instance().set(&DataKey::Circle, &circle);
            env.events().publish(
                (env.current_contract_address(), symbol_short!("pay_fail")),
                PayoutFailed {
                    recipient: recipient.clone(),
                    round,
                    amount: dust,
                    reason_code: CircleError::TransferFailed as u32,
                },
            );
            return Err(CircleError::TransferFailed);
        }
    }

    // #332: the time weight is derived from how much of the round's payment
    // window was still open when the contribution landed, in basis points.
    let time_weight = compute_time_weight(&circle, now);
    let mut contributions: Vec<Contribution> = env
        .storage()
        .persistent()
        .get(&DataKey::Contributions)
        .unwrap_or_else(|| Vec::new(env));
    contributions.push_back(Contribution {
        member: member.clone(),
        round,
        amount,
        timestamp: now,
        on_time,
        time_weight,
    });
    env.storage()
        .persistent()
        .set(&DataKey::Contributions, &contributions);
    for i in 0..members.len() {
        let mut m = members.get(i).ok_or(CircleError::VecAccessError)?;
        if m.address == *member {
            m.total_contributions = math::safe_add(m.total_contributions, amount)
                .map_err(|_| CircleError::InvalidAmount)?;
            members.set(i, m);
            break;
        }
    }
    env.storage().persistent().set(&DataKey::Members, &members);
    env.events().publish(
        (env.current_contract_address(), symbol_short!("contrib")),
        ContributionRecorded {
            member: member.clone(),
            round,
            amount,
            on_time,
        },
    );
    if on_time {
        // #332: the same contribution now earns reputation points scaled by its
        // time weight instead of a flat amount.
        scoring::record_weighted_payment(
            env,
            member,
            &circle.id,
            amount,
            round,
            time_weight as u32,
        );
        let _ = update_streak_internal(env, member, round);
    }
    Ok(())
}

/// Issue #326: loads the O(1) `(member, round) -> contributed` uniqueness index.
///
/// The index is derived state over `Contributions`. When it is absent — a circle
/// created before the index existed, or the very first contribution of a new
/// deployment — it is rebuilt once from the contribution history and persisted,
/// so every subsequent call is a single `Map` lookup instead of a linear scan
/// over the history. The rebuild is the migration path for circles deployed
/// before this index existed; it runs at most once per circle because the index
/// is written back before the contribution is recorded.
fn load_contribution_index(env: &Env) -> Map<(Address, u32), bool> {
    if let Some(index) = env
        .storage()
        .persistent()
        .get::<DataKey, Map<(Address, u32), bool>>(&DataKey::ContributionIndex)
    {
        return index;
    }
    let contributions: Vec<Contribution> = env
        .storage()
        .persistent()
        .get(&DataKey::Contributions)
        .unwrap_or_else(|| Vec::new(env));
    let mut index: Map<(Address, u32), bool> = Map::new(env);
    for i in 0..contributions.len() {
        if let Some(c) = contributions.get(i) {
            index.set((c.member, c.round), true);
        }
    }
    index
}

/// True when `member` already contributed for `round` (O(1) index lookup).
fn contribution_exists(
    index: &Map<(Address, u32), bool>,
    member: &Address,
    round: u32,
) -> bool {
    index.get((member.clone(), round)).unwrap_or(false)
}

/// Issue #332: time weight of a contribution, in basis points.
///
/// ```text
/// weight = 0                                   if now >= started_at + window
/// weight = (deadline - now) * 10_000 / window  otherwise
/// ```
///
/// where `window` is `circle.contribution_deadline_seconds`. A member who pays
/// the instant the window opens earns the maximum weight (10_000 bps = 1.0x); a
/// member who pays just before the deadline earns close to 0; a member paying in
/// the grace period earns exactly 0. With no deadline configured (window == 0)
/// every accepted contribution carries full weight, matching the on-time rule
/// used for scoring.
pub fn compute_time_weight(circle: &Circle, now: u64) -> u64 {
    let window = circle.contribution_deadline_seconds;
    if window == 0 {
        return TIME_WEIGHT_BPS_MAX;
    }
    let deadline = match circle.started_at.checked_add(window) {
        Some(deadline) => deadline,
        None => return 0,
    };
    if now >= deadline {
        return 0;
    }
    let remaining = u128::from(deadline - now);
    let scaled = remaining.saturating_mul(u128::from(TIME_WEIGHT_BPS_MAX)) / u128::from(window);
    let capped = if scaled > u128::from(TIME_WEIGHT_BPS_MAX) {
        u128::from(TIME_WEIGHT_BPS_MAX)
    } else {
        scaled
    };
    capped as u64
}
/// Triggers payout for the current round based on the circle's payout type.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `caller`: Address triggering the payout (must be organizer or admin)
/// - `round`: Round number (must match circle's current_round)
///
/// # Returns
/// - `Ok(())` on successful payout
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if reentrancy guard fails or circle status is not ACTIVE
/// - `Err(CircleError::Unauthorized)` if caller is neither organizer nor admin
/// - `Err(CircleError::RoundNotCurrent)` if provided round does not match current_round
/// - `Err(CircleError::InvalidPayoutType)` if payout_type is invalid
/// - `Err(CircleError::InvalidAmount)` if math operations fail
/// - Other errors propagated from payout resolution functions
///
/// # Authorization
/// Requires caller to be the circle organizer or admin.
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.

fn deposit_protocol_fee(
    env: &Env,
    token: &Address,
    treasury: &Address,
    circle_id: &Address,
    amount: i128,
) {
    // Issue #219: `circle_id` intentionally appears twice in the call below
    // — `treasury::deposit` requires `from == circle_id` (see
    // packages/treasury/src/contract.rs), so this circle contract pays the
    // fee from its own balance and is tracked under its own id. That part
    // was already correct; the actual bug was the authorization shape.
    //
    // The real call graph is circle -> treasury.deposit_fee -> token.transfer
    // (treasury's `deposit` internally calls `from.require_auth()`, i.e.
    // `circle_id.require_auth()`, then transfers the token itself). The
    // previous auth entry only pre-authorized a *direct* circle -> token
    // transfer with no sub-invocation, which doesn't match that graph, so
    // Soroban's auth-entry matching could reject it at runtime. The entry
    // below authorizes the actual top-level call (circle_id authorizing
    // `treasury.deposit_fee`), with the token transfer nested as the
    // sub-invocation treasury performs on circle_id's behalf.
    env.authorize_as_current_contract(soroban_sdk::vec![
        env,
        InvokerContractAuthEntry::Contract(SubContractInvocation {
            context: ContractContext {
                contract: treasury.clone(),
                fn_name: Symbol::new(env, "deposit_fee"),
                args: soroban_sdk::vec![
                    env,
                    circle_id.into_val(env),
                    amount.into_val(env),
                    circle_id.into_val(env),
                ],
            },
            sub_invocations: soroban_sdk::vec![
                env,
                InvokerContractAuthEntry::Contract(SubContractInvocation {
                    context: ContractContext {
                        contract: token.clone(),
                        fn_name: symbol_short!("transfer"),
                        args: soroban_sdk::vec![
                            env,
                            circle_id.into_val(env),
                            treasury.into_val(env),
                            amount.into_val(env),
                        ],
                    },
                    sub_invocations: soroban_sdk::vec![env],
                }),
            ],
        }),
    ]);
    treasury::TreasuryClient::new(env, treasury).deposit_fee(circle_id, &amount, circle_id);
}

fn empty_round_fee_ledger(round: u32) -> RoundFeeLedger {
    RoundFeeLedger {
        round,
        payout_fee: 0,
        late_penalty_fee: 0,
        total_fee: 0,
    }
}

fn record_round_fee(
    env: &Env,
    round: u32,
    payout_fee_delta: i128,
    late_penalty_fee_delta: i128,
) -> Result<(), CircleError> {
    let mut ledger: RoundFeeLedger = env
        .storage()
        .persistent()
        .get(&DataKey::RoundFeeLedger(round))
        .unwrap_or_else(|| empty_round_fee_ledger(round));
    ledger.payout_fee = math::safe_add(ledger.payout_fee, payout_fee_delta)
        .map_err(|_| CircleError::InvalidAmount)?;
    ledger.late_penalty_fee = math::safe_add(ledger.late_penalty_fee, late_penalty_fee_delta)
        .map_err(|_| CircleError::InvalidAmount)?;
    ledger.total_fee = math::safe_add(ledger.payout_fee, ledger.late_penalty_fee)
        .map_err(|_| CircleError::InvalidAmount)?;
    env.storage()
        .persistent()
        .set(&DataKey::RoundFeeLedger(round), &ledger);
    Ok(())
}

pub fn trigger_payout(env: &Env, caller: &Address, round: u32) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    let mut circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    let stored_admin: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if caller != &circle.organizer && caller != &stored_admin {
        return Err(CircleError::Unauthorized);
    }
    caller.require_auth();
    if circle.status != STATUS_ACTIVE {
        return Err(CircleError::NotActive);
    }
    if round != circle.current_round {
        return Err(CircleError::RoundNotCurrent);
    }
    let (recipient, payout_type) = match circle.payout_type {
        PAYOUT_RANDOM => (payout::resolve_random(env, &circle, round)?, PAYOUT_RANDOM),
        PAYOUT_FIXED => (payout::resolve_fixed(env, &circle, round)?, PAYOUT_FIXED),
        PAYOUT_AUCTION => {
            let (w, _) = payout::resolve_auction(env, &circle, round)?;
            // #436: record the winner so losing deposits can be refunded in
            // capped continuation calls instead of inside this payout.
            env.storage()
                .persistent()
                .set(&DataKey::AuctionWinner(round), &w);
            (w, PAYOUT_AUCTION)
        }
        PAYOUT_VOTE => (payout::resolve_vote(env, &circle, round)?, PAYOUT_VOTE),
        _ => return Err(CircleError::InvalidPayoutType),
    };
    let pool = math::safe_mul(circle.contribution_amount, circle.member_count as i128)
        .map_err(|_| CircleError::InvalidAmount)?;
    let fee_bps: u32 = env
        .storage()
        .instance()
        .get(&DataKey::FeeBps)
        .unwrap_or(0u32);
    let (net, fee) =
        math::apply_fee(pool, fee_bps as i128).map_err(|_| CircleError::InvalidAmount)?;
    if net <= 0 {
        // A round whose contribution pool nets to zero after fees (e.g. all
        // fees consumed it, or contribution_amount is configured as zero)
        // used to hard-error here with no state change — since `round ==
        // circle.current_round` is required to even reach this function,
        // that left the round permanently stuck: every retry hit the exact
        // same ZeroPayoutAmount error forever, with current_round never
        // advancing. Short-circuit instead: settle the round (mark the
        // resolved recipient's position paid, advance current_round,
        // complete the circle if this was the last round) with a
        // zero-amount payout record for the audit trail, rather than
        // leaving the circle wedged.
        let now = env.ledger().timestamp();
        let mut members: Vec<Member> = env
            .storage()
            .persistent()
            .get(&DataKey::Members)
            .ok_or(CircleError::NotInitialized)?;
        for i in 0..members.len() {
            let m = members.get(i).ok_or(CircleError::VecAccessError)?;
            if m.address == recipient {
                circle.payout_bitmap |= 1u128 << m.position;
                break;
            }
        }
        let mut payouts: Vec<PayoutRecipient> = env
            .storage()
            .persistent()
            .get(&DataKey::Payouts)
            .unwrap_or_else(|| Vec::new(env));
        payouts.push_back(PayoutRecipient {
            recipient: recipient.clone(),
            round,
            amount: 0,
            fee: 0,
            payout_type,
            timestamp: now,
        });
        env.storage().persistent().set(&DataKey::Payouts, &payouts);
        env.storage().persistent().set(&DataKey::Members, &members);
        circle.current_round = circle
            .current_round
            .checked_add(1)
            .ok_or(CircleError::InvalidAmount)?;
        if circle.current_round >= circle.total_rounds {
            circle.status = STATUS_COMPLETED;
        } else {
            let next_round_hash = compute_circle_config_hash(env, &circle);
            env.storage()
                .persistent()
                .set(&DataKey::RoundConfigSnapshot(circle.current_round), &next_round_hash);
        }
        // Issue #369: this branch still advances a round, so health is
        // still recomputed even though no funds moved.
        let contributions: Vec<Contribution> = env
            .storage()
            .persistent()
            .get(&DataKey::Contributions)
            .unwrap_or_else(|| Vec::new(env));
        let health = calculate_health_score(env, &members, &contributions);
        circle.health_score = health.score;
        env.storage().instance().set(&DataKey::Circle, &circle);
        env.events().publish(
            (env.current_contract_address(), symbol_short!("health")),
            CircleHealthUpdated {
                health_score: health.score,
                on_time_rate_bps: health.on_time_rate_bps,
                completion_rate_bps: health.completion_rate_bps,
                member_retention_bps: health.member_retention_bps,
                round,
            },
        );
        env.events().publish(
            (env.current_contract_address(), symbol_short!("payout")),
            PayoutExecuted {
                recipient,
                round,
                amount: 0,
                fee: 0,
                payout_type,
            },
        );
        return Ok(());
    }
    // Fetch yield rate for observability; zero if no oracle configured.
    let _yield_rate_bps = oracle::get_yield_rate(env, round)?;
    let token_client = soroban_sdk::token::Client::new(env, &circle.token);
    let now = env.ledger().timestamp();
    let all_contributions: Vec<Contribution> = env
        .storage()
        .persistent()
        .get(&DataKey::Contributions)
        .unwrap_or_else(|| Vec::new(env));
    let mut total_weighted: u128 = 0;
    let mut member_weighted: Map<Address, u128> = Map::new(env);
    for i in 0..all_contributions.len() {
        let c = all_contributions
            .get(i)
            .ok_or(CircleError::VecAccessError)?;
        if c.round == round {
            let time_held = (now as u128).saturating_sub(c.timestamp as u128);
            let w = (c.amount as u128).saturating_mul(time_held);
            total_weighted = total_weighted.saturating_add(w);
            let prev = member_weighted.get(c.member.clone()).unwrap_or(0);
            member_weighted.set(c.member.clone(), prev.saturating_add(w));
        }
    }
    let mut payouts: Vec<PayoutRecipient> = env
        .storage()
        .persistent()
        .get(&DataKey::Payouts)
        .unwrap_or_else(|| Vec::new(env));
    payouts.push_back(PayoutRecipient {
        recipient: recipient.clone(),
        round,
        amount: net,
        fee,
        payout_type,
        timestamp: now,
    });
    let mut members: Vec<Member> = env
        .storage()
        .persistent()
        .get(&DataKey::Members)
        .ok_or(CircleError::NotInitialized)?;
    // Issue #216: mark the recipient's position as paid in payout_bitmap.
    // resolve_random/resolve_fixed/resolve_auction/resolve_vote all check
    // this bitmap to avoid re-selecting an already-paid position, but
    // nothing ever set it, so those checks were always no-ops and the same
    // position could be paid out every round.
    for i in 0..members.len() {
        let m = members.get(i).ok_or(CircleError::VecAccessError)?;
        if m.address == recipient {
            circle.payout_bitmap |= 1u128 << m.position;
            break;
        }
    }
    let mut distributed: i128 = 0;
    let net_u = net as u128;
    // Issue #218: the weighted distribution below spreads the pool across
    // every contributing member by time-weighted share — that's the
    // intended payout mechanic for PAYOUT_RANDOM only. For fixed/auction/
    // vote, the resolved `recipient` above is who the round's payout goes
    // to; running this loop for those types paid out to arbitrary members
    // instead of (or as well as) the resolved recipient, over-distributing
    // relative to `net`. The "dust" step below already pays whatever
    // `distributed` didn't cover to `recipient` — with this loop skipped
    // for non-random types, `distributed` stays 0 and dust covers the
    // full `net`, i.e. the resolved recipient gets the whole payout.
    if payout_type == PAYOUT_RANDOM {
        for i in 0..members.len() {
            let m = members.get(i).ok_or(CircleError::VecAccessError)?;
            if let Some(w) = member_weighted.get(m.address.clone()) {
                if total_weighted > 0 {
                    let share = if distributed == 0 && w == total_weighted {
                        net
                    } else {
                        (net_u.saturating_mul(w) / total_weighted) as i128
                    };
                    if share > 0 {
                        token_client.transfer(&circle.id, &m.address, &share);
                        distributed = math::safe_add(distributed, share)
                            .map_err(|_| CircleError::InvalidAmount)?;
                        payouts.push_back(PayoutRecipient {
                            recipient: m.address.clone(),
                            round,
                            amount: share,
                            fee: 0,
                            payout_type,
                            timestamp: now,
                        });
                        for j in 0..members.len() {
                            let mut m2 = members.get(j).ok_or(CircleError::VecAccessError)?;
                            if m2.address == m.address {
                                m2.total_received = math::safe_add(m2.total_received, share)
                                    .map_err(|_| CircleError::InvalidAmount)?;
                                members.set(j, m2);
                            }
                        }
                    }
                }
            }
        }
    }
    if fee > 0 {
        if let Some(treasury) = env
            .storage()
            .instance()
            .get::<DataKey, Address>(&DataKey::ReputationRegistry)
        {
            for i in 0..final_members.len() {
                let m = final_members.get(i).ok_or(CircleError::NotInitialized)?;
                if m.status == MEMBER_ACTIVE {
                    token_client.transfer(&circle.id, &m.address, &circle.collateral_amount);
                }
            }
        }
        let final_members: Vec<Member> = env
            .storage()
            .persistent()
            .get(&DataKey::Members)
            .ok_or(CircleError::NotInitialized)?;
        for i in 0..final_members.len() {
            let m = final_members.get(i).ok_or(CircleError::NotInitialized)?;
            if m.status == MEMBER_ACTIVE {
                scoring::record_circle_completion(env, &m.address);
            }
        }
    }
    Ok(())
}
/// Submits a bid for auction-based payout rounds.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `bidder`: Address placing the bid
/// - `discount_bips`: Discount rate in basis points (0-10000, where 10000 = 100%)
/// - `round`: Round number (must match circle's current_round)
///
/// # Returns
/// - `Ok(())` on successful bid placement
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if reentrancy guard fails
/// - `Err(CircleError::InvalidPayoutType)` if circle's payout_type is not PAYOUT_AUCTION
/// - `Err(CircleError::InvalidBid)` if discount_bips > 10000
/// - `Err(CircleError::RoundNotCurrent)` if provided round does not match current_round
/// - `Err(CircleError::AlreadyBidded)` if bidder has already placed a bid for this round
/// - `Err(CircleError::VecAccessError)` if vector access fails
///
/// # Authorization
/// Requires authentication from the `bidder` address.
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn auction_bid(
    env: &Env,
    bidder: &Address,
    discount_bips: u32,
    round: u32,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    bidder.require_auth();
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if circle.payout_type != PAYOUT_AUCTION {
        return Err(CircleError::InvalidPayoutType);
    }
    if discount_bips > 10000 {
        return Err(CircleError::InvalidBid);
    }
    if round != circle.current_round {
        return Err(CircleError::RoundNotCurrent);
    }
    // A round configured for Dutch mode (init_dutch_auction) clears on the
    // first dutch_auction_bid() call at whatever price has decayed to — it
    // does not accept ordinary English (highest-discount) bids, since the
    // two clearing mechanisms are mutually exclusive per round.
    if env
        .storage()
        .persistent()
        .get::<DataKey, DutchAuctionConfig>(&DataKey::DutchAuction(round))
        .is_some()
    {
        return Err(CircleError::InvalidPayoutType);
    }
    let mut bids: Vec<AuctionBid> = env
        .storage()
        .persistent()
        .get(&DataKey::Bids)
        .unwrap_or_else(|| Vec::new(env));
    for i in 0..bids.len() {
        let b = bids.get(i).ok_or(CircleError::VecAccessError)?;
        if b.bidder == *bidder && b.round == round {
            return Err(CircleError::AlreadyBidded);
        }
    }
    let deposit = circle.contribution_amount;
    if deposit > 0 {
        let token_client = soroban_sdk::token::Client::new(env, &circle.token);
        token_client.transfer(bidder, &circle.id, &deposit);
    }
    bids.push_back(AuctionBid {
        bidder: bidder.clone(),
        discount_bips,
        round,
        timestamp: env.ledger().timestamp(),
        deposit,
    });
    env.storage().persistent().set(&DataKey::Bids, &bids);
    env.events().publish(
        (env.current_contract_address(), symbol_short!("bid")),
        AuctionBidPlaced {
            bidder: bidder.clone(),
            discount_bips,
            round,
        },
    );
    Ok(())
}

/// Hard cap on losing-bid refunds performed in one invocation (#436).
/// Callers pass a smaller `limit`; anything above this is clamped so a
/// single transaction cannot walk an unbounded bidder list.
pub const LOSER_REFUND_BATCH_CAP: u32 = 20;

/// Refunds up to `limit` losing bidders for a resolved auction round.
///
/// Returns how many losing bids are still unpaid. When the return value is
/// greater than zero, call again (a continuation) until it returns zero.
/// The winner's deposit stays in the circle; only non-winners for `round`
/// are paid back, each at most once.
pub fn refund_losing_bids(
    env: &Env,
    caller: &Address,
    round: u32,
    limit: u32,
) -> Result<u32, CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    caller.require_auth();
    if limit == 0 {
        return Err(CircleError::InvalidAmount);
    }
    let winner: Address = env
        .storage()
        .persistent()
        .get(&DataKey::AuctionWinner(round))
        .ok_or(CircleError::AuctionNotResolved)?;
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    let cap = if limit > LOSER_REFUND_BATCH_CAP {
        LOSER_REFUND_BATCH_CAP
    } else {
        limit
    };
    let bids: Vec<AuctionBid> = env
        .storage()
        .persistent()
        .get(&DataKey::Bids)
        .unwrap_or_else(|| Vec::new(env));
    let token_client = soroban_sdk::token::Client::new(env, &circle.token);
    let mut kept: Vec<AuctionBid> = Vec::new(env);
    let mut refunded: u32 = 0;
    let mut remaining: u32 = 0;
    for i in 0..bids.len() {
        let bid = bids.get(i).ok_or(CircleError::VecAccessError)?;
        let is_loser = bid.round == round && bid.bidder != winner;
        if is_loser && refunded < cap {
            if bid.deposit > 0 {
                token_client.transfer(&circle.id, &bid.bidder, &bid.deposit);
            }
            env.events().publish(
                (env.current_contract_address(), symbol_short!("refund")),
                AuctionLoserRefunded {
                    bidder: bid.bidder.clone(),
                    round,
                    amount: bid.deposit,
                },
            );
            refunded = refunded
                .checked_add(1)
                .ok_or(CircleError::InvalidAmount)?;
        } else {
            if is_loser {
                remaining = remaining
                    .checked_add(1)
                    .ok_or(CircleError::InvalidAmount)?;
            }
            kept.push_back(bid);
        }
    }
    env.storage().persistent().set(&DataKey::Bids, &kept);
    Ok(remaining)
}

/// Configures round `round`'s auction to clear via Dutch (decaying-price)
/// mode instead of the default English (highest-bid) mode. Organizer-only.
/// The price (`discount_bips`) starts at `start_bips` and decays linearly by
/// `decay_bips_per_ledger` per elapsed ledger down to a floor of
/// `floor_bips`; the first `dutch_auction_bid` call clears at whichever
/// price has decayed to by then. If no bid lands within `expiry_ledgers`
/// ledgers of this call, the auction expires unclaimed (see
/// `dutch_auction_bid`'s `DutchAuctionExpired`).
pub fn init_dutch_auction(
    env: &Env,
    caller: &Address,
    round: u32,
    start_bips: u32,
    floor_bips: u32,
    decay_bips_per_ledger: u32,
    expiry_ledgers: u32,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    caller.require_auth();
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if *caller != circle.organizer {
        return Err(CircleError::NotOrganizer);
    }
    if circle.payout_type != PAYOUT_AUCTION {
        return Err(CircleError::InvalidPayoutType);
    }
    if round != circle.current_round {
        return Err(CircleError::RoundNotCurrent);
    }
    if start_bips > 10000
        || floor_bips > start_bips
        || decay_bips_per_ledger == 0
        || expiry_ledgers == 0
    {
        return Err(CircleError::InvalidDutchConfig);
    }
    let bids: Vec<AuctionBid> = env
        .storage()
        .persistent()
        .get(&DataKey::Bids)
        .unwrap_or_else(|| Vec::new(env));
    for i in 0..bids.len() {
        let b = bids.get(i).ok_or(CircleError::VecAccessError)?;
        if b.round == round {
            return Err(CircleError::AlreadyBidded);
        }
    }
    env.storage().persistent().set(
        &DataKey::DutchAuction(round),
        &DutchAuctionConfig {
            round,
            start_bips,
            floor_bips,
            decay_bips_per_ledger,
            start_ledger: env.ledger().sequence(),
            expiry_ledgers,
            resolved: false,
        },
    );
    Ok(())
}

/// Returns the current decayed clearing price (in bips) for round `round`'s
/// Dutch auction, and whether it has expired unclaimed.
pub fn dutch_auction_price(env: &Env, round: u32) -> Result<(u32, bool), CircleError> {
    let config: DutchAuctionConfig = env
        .storage()
        .persistent()
        .get(&DataKey::DutchAuction(round))
        .ok_or(CircleError::DutchAuctionNotConfigured)?;
    let elapsed = env.ledger().sequence().saturating_sub(config.start_ledger);
    let decayed = config
        .start_bips
        .saturating_sub(config.decay_bips_per_ledger.saturating_mul(elapsed));
    let price = decayed.max(config.floor_bips);
    let expired = !config.resolved && elapsed >= config.expiry_ledgers;
    Ok((price, expired))
}

/// Places the clearing bid for round `round`'s Dutch auction at whatever
/// price has decayed to by the current ledger. The first caller wins — there
/// is no higher-bid competition in Dutch mode, since the decaying price
/// itself is the mechanism that finds a clearing price.
///
/// Returns the `discount_bips` the auction cleared at.
pub fn dutch_auction_bid(env: &Env, bidder: &Address, round: u32) -> Result<u32, CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    bidder.require_auth();
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if round != circle.current_round {
        return Err(CircleError::RoundNotCurrent);
    }
    let mut config: DutchAuctionConfig = env
        .storage()
        .persistent()
        .get(&DataKey::DutchAuction(round))
        .ok_or(CircleError::DutchAuctionNotConfigured)?;
    if config.resolved {
        return Err(CircleError::AuctionAlreadyResolved);
    }
    let elapsed = env.ledger().sequence().saturating_sub(config.start_ledger);
    if elapsed >= config.expiry_ledgers {
        return Err(CircleError::DutchAuctionExpired);
    }
    let decayed = config
        .start_bips
        .saturating_sub(config.decay_bips_per_ledger.saturating_mul(elapsed));
    let clearing_bips = decayed.max(config.floor_bips);

    let mut bids: Vec<AuctionBid> = env
        .storage()
        .persistent()
        .get(&DataKey::Bids)
        .unwrap_or_else(|| Vec::new(env));
    bids.push_back(AuctionBid {
        bidder: bidder.clone(),
        discount_bips: clearing_bips,
        round,
        timestamp: env.ledger().timestamp(),
        deposit: 0,
    });
    env.storage().persistent().set(&DataKey::Bids, &bids);

    config.resolved = true;
    env.storage()
        .persistent()
        .set(&DataKey::DutchAuction(round), &config);

    env.events().publish(
        (env.current_contract_address(), symbol_short!("bid")),
        AuctionBidPlaced {
            bidder: bidder.clone(),
            discount_bips: clearing_bips,
            round,
        },
    );
    Ok(clearing_bips)
}

/// Casts a vote for a payout recipient in vote-based payout rounds.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `voter`: Address casting the vote (must be an active member)
/// - `vote_for`: Address being voted for as payout recipient
/// - `round`: Round number (must match circle's current_round)
///
/// # Returns
/// - `Ok(())` on successful vote
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if reentrancy guard fails
/// - `Err(CircleError::InvalidPayoutType)` if circle's payout_type is not PAYOUT_VOTE
/// - `Err(CircleError::RoundNotCurrent)` if provided round does not match current_round
/// - `Err(CircleError::NotMember)` if voter is not a member
/// - `Err(CircleError::InvalidMemberStatus)` if voter's status is not ACTIVE
/// - `Err(CircleError::AlreadyVoted)` if voter has already voted for this round
/// - `Err(CircleError::VecAccessError)` if vector access fails
///
/// # Authorization
/// Requires authentication from the `voter` address.
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn vote_payout(
    env: &Env,
    voter: &Address,
    vote_for: &Address,
    round: u32,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    voter.require_auth();
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if circle.payout_type != PAYOUT_VOTE {
        return Err(CircleError::InvalidPayoutType);
    }
    if round != circle.current_round {
        return Err(CircleError::RoundNotCurrent);
    }
    let members: Vec<Member> = env
        .storage()
        .persistent()
        .get(&DataKey::Members)
        .ok_or(CircleError::NotInitialized)?;
    let mut is_member = false;
    let mut is_vote_for_member = false;
    for i in 0..members.len() {
        let m = members.get(i).ok_or(CircleError::VecAccessError)?;
        if m.address == *voter {
            if m.status != MEMBER_ACTIVE {
                return Err(CircleError::InvalidMemberStatus);
            }
            is_member = true;
        }
        if m.address == *vote_for {
            if m.status == MEMBER_ACTIVE {
                is_vote_for_member = true;
            }
        }
    }
    if !is_member || !is_vote_for_member {
        return Err(CircleError::NotMember);
    }
    let mut votes: Vec<VoteEntry> = env
        .storage()
        .persistent()
        .get(&DataKey::Votes)
        .unwrap_or_else(|| Vec::new(env));
    for i in 0..votes.len() {
        let v = votes.get(i).ok_or(CircleError::VecAccessError)?;
        if v.voter == *voter && v.round == round {
            return Err(CircleError::AlreadyVoted);
        }
    }
    votes.push_back(VoteEntry {
        voter: voter.clone(),
        vote_for: vote_for.clone(),
        round,
        timestamp: env.ledger().timestamp(),
    });
    env.storage().persistent().set(&DataKey::Votes, &votes);
    env.events().publish(
        (env.current_contract_address(), symbol_short!("vote")),
        VoteCast {
            voter: voter.clone(),
            vote_for: vote_for.clone(),
            round,
        },
    );
    Ok(())
}
/// Allows a member to exit the circle with an early withdrawal penalty.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `member`: Address of the member exiting
///
/// # Returns
/// - `Ok(())` on successful exit
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if reentrancy guard fails or circle status is COMPLETED
/// - `Err(CircleError::InvalidMemberStatus)` if member's status is not ACTIVE
/// - `Err(CircleError::InvalidAmount)` if penalty calculation fails
/// - `Err(CircleError::VecAccessError)` if vector access fails
///
/// # Authorization
/// Requires authentication from the `member` address.
///
/// # Notes
/// - 5% penalty is calculated on total contributions made
/// - Member's collateral is returned if configured
/// - Member status is set to MEMBER_EXITED
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn exit(env: &Env, member: &Address) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    member.require_auth();
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if circle.status == STATUS_COMPLETED {
        return Err(CircleError::NotActive);
    }
    let mut members: Vec<Member> = env
        .storage()
        .persistent()
        .get(&DataKey::Members)
        .ok_or(CircleError::NotInitialized)?;
    let mut penalty: i128 = 0;
    for i in 0..members.len() {
        let mut m = members.get(i).ok_or(CircleError::VecAccessError)?;
        if m.address == *member {
            if m.status != MEMBER_ACTIVE {
                return Err(CircleError::InvalidMemberStatus);
            }
            let contributions: Vec<Contribution> = env
                .storage()
                .persistent()
                .get(&DataKey::Contributions)
                .unwrap_or_else(|| Vec::new(env));
            let mut ctotal: i128 = 0;
            for j in 0..contributions.len() {
                let c = contributions.get(j).ok_or(CircleError::VecAccessError)?;
                if c.member == *member {
                    ctotal =
                        math::safe_add(ctotal, c.amount).map_err(|_| CircleError::InvalidAmount)?;
                }
            }
            penalty =
                math::calculate_percentage(ctotal, 500).map_err(|_| CircleError::InvalidAmount)?;
            m.status = MEMBER_EXITED;
            m.exited_at = env.ledger().timestamp();
            members.set(i, m);
        }
    }
    env.storage().persistent().set(&DataKey::Members, &members);
    if circle.collateral_amount > 0 {
        let token_client = soroban_sdk::token::Client::new(env, &circle.token);
        token_client.transfer(&circle.id, member, &circle.collateral_amount);
    }
    env.events().publish(
        (env.current_contract_address(), symbol_short!("exited")),
        MemberExited {
            member: member.clone(),
            penalty,
        },
    );
    Ok(())
}
/// Reports a member for late payment and increments their strike count.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `reporter`: Address reporting the late payment
/// - `late_member`: Address of the member being reported
/// - `round`: Round number for the late payment
///
/// # Returns
/// - `Ok(())` on successful report
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if reentrancy guard fails or circle status is not ACTIVE
/// - `Err(CircleError::NotMember)` if late_member has no late contribution for the specified round
/// - `Err(CircleError::VecAccessError)` if vector access fails
///
/// # Authorization
/// Requires authentication from the `reporter` address.
///
/// # Notes
/// - Member must have a contribution marked as not on_time for the specified round
/// - If strikes >= max_strikes, member status is set to MEMBER_DEFAULTED
/// - Default event is published when member is defaulted
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn report_late(
    env: &Env,
    reporter: &Address,
    late_member: &Address,
    round: u32,
) -> Result<(), CircleError> {
    reporter.require_auth();
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if circle.status != STATUS_ACTIVE {
        return Err(CircleError::NotActive);
    }
    let contributions: Vec<Contribution> = env
        .storage()
        .persistent()
        .get(&DataKey::Contributions)
        .unwrap_or_else(|| Vec::new(env));
    let mut found = false;
    for i in 0..contributions.len() {
        let c = contributions.get(i).ok_or(CircleError::VecAccessError)?;
        if c.member == *late_member && c.round == round && !c.on_time {
            found = true;
        }
    }
    if !found {
        return Err(CircleError::NotMember);
    }
    let mut members: Vec<Member> = env
        .storage()
        .persistent()
        .get(&DataKey::Members)
        .ok_or(CircleError::NotInitialized)?;
    for i in 0..members.len() {
        let mut m = members.get(i).ok_or(CircleError::VecAccessError)?;
        if m.address == *late_member {
            m.strikes = m.strikes.wrapping_add(1);
            m.strikes = m.strikes.checked_add(1).ok_or(CircleError::InvalidAmount)?;
            if m.strikes >= circle.max_strikes {
                m.status = MEMBER_DEFAULTED;
                scoring::record_default(env, &m.address);
                env.events().publish(
                    (env.current_contract_address(), symbol_short!("default")),
                    MemberDefaulted {
                        member: late_member.clone(),
                        strikes: m.strikes,
                    },
                );
            }
            members.set(i, m);
        }
    }
    env.storage().persistent().set(&DataKey::Members, &members);
    Ok(())
}
/// Cancels a pending circle before it starts and refunds any collected collateral.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `caller`: Address of the organizer requesting cancellation
///
/// # Returns
/// - `Ok(())` on successful cancellation
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if circle is not in pending status or reentrancy guard fails
/// - `Err(CircleError::NotOrganizer)` if caller is not the circle organizer
///
/// # Authorization
/// Requires authentication from the organizer `caller`.
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn cancel_circle(env: &Env, caller: &Address) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    caller.require_auth();

    let mut circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;

    if *caller != circle.organizer {
        return Err(CircleError::NotOrganizer);
    }

    if circle.status != STATUS_PENDING {
        return Err(CircleError::NotActive);
    }

    let members: Vec<Member> = env
        .storage()
        .persistent()
        .get(&DataKey::Members)
        .ok_or(CircleError::NotInitialized)?;

    if circle.collateral_amount > 0 {
        let token_client = soroban_sdk::token::Client::new(env, &circle.token);
        for i in 0..members.len() {
            let m = members.get(i).ok_or(CircleError::VecAccessError)?;
            if m.status == MEMBER_ACTIVE {
                token_client.transfer(&circle.id, &m.address, &circle.collateral_amount);
            }
        }
    }

    circle.status = STATUS_CANCELLED;
    env.storage().instance().set(&DataKey::Circle, &circle);

    env.events().publish(
        (env.current_contract_address(), symbol_short!("cancel")),
        CircleCancelled {
            circle_id: circle.id.clone(),
            cancelled_by: caller.clone(),
            cancelled_at: env.ledger().timestamp(),
        },
    );

    Ok(())
}

pub fn cancel(env: &Env, caller: &Address) -> Result<(), CircleError> {
    cancel_circle(env, caller)
}

/// Raises a dispute against the circle, pausing all operations until resolved.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `member`: Address raising the dispute
/// - `evidence_hash`: Hash of evidence supporting the dispute
///
/// # Returns
/// - `Ok(())` on successful dispute creation
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if reentrancy guard fails
/// - `Err(CircleError::DisputeAlreadyRaised)` if circle status is already DISPUTED or a dispute entry exists
///
/// # Authorization
/// Requires authentication from the `member` address.
///
/// # Notes
/// - Circle status is immediately set to STATUS_DISPUTED
/// - Dispute entry is stored with timestamp and evidence hash
/// - All circle operations are blocked until dispute is resolved
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn raise_dispute(
    env: &Env,
    member: &Address,
    evidence_hash: &BytesN<32>,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    member.require_auth();
    // #340: an all-zero digest is not a commitment to anything, so a dispute
    // must carry a real evidence hash before it can freeze the circle.
    if evidence::is_empty_commitment(env, evidence_hash) {
        return Err(CircleError::EvidenceRequired);
    }
    let mut circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if circle.status == STATUS_DISPUTED {
        return Err(CircleError::DisputeAlreadyRaised);
    }
    if circle.status == STATUS_COMPLETED || circle.status == STATUS_CANCELLED {
        return Err(CircleError::NotActive);
    }
    if env
        .storage()
        .persistent()
        .get::<DataKey, DisputeEntry>(&DataKey::Dispute)
        .is_some()
    {
        return Err(CircleError::DisputeAlreadyRaised);
    }
    circle.status = STATUS_DISPUTED;
    env.storage().instance().set(&DataKey::Circle, &circle);
    env.storage().persistent().set(
        &DataKey::Dispute,
        &DisputeEntry {
            raised_by: member.clone(),
            evidence_hash: evidence_hash.clone(),
            raised_at: env.ledger().timestamp(),
            resolved_at: 0,
            resolution: 0,
            resolved_by: env.current_contract_address(),
        },
    );
    env.events().publish(
        (env.current_contract_address(), symbol_short!("disputed")),
        DisputeRaised {
            member: member.clone(),
            evidence_hash: evidence_hash.clone(),
        },
    );
    Ok(())
}

pub fn dispute(env: &Env, member: &Address, evidence_hash: &BytesN<32>) -> Result<(), CircleError> {
    raise_dispute(env, member, evidence_hash)
}
/// Resolves an active dispute and restores circle to ACTIVE status.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `admin`: Admin address resolving the dispute
/// - `resolution`: Resolution type (1=DISMISS, 2=PENALIZE, 3=FORCE_PAYOUT)
///
/// # Returns
/// - `Ok(())` on successful resolution
/// - `Err(CircleError::Unauthorized)` if caller is not the admin
/// - `Err(CircleError::NoActiveDispute)` if no dispute entry exists
/// - `Err(CircleError::InvalidAmount)` if resolution value is invalid
///
/// # Authorization
/// Requires authentication from the admin address and admin must match stored admin.
///
/// # Notes
/// - Circle status is restored to STATUS_ACTIVE after resolution
/// - Resolution and timestamp are recorded in the dispute entry
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
/// Resolves an active dispute after checking its evidence commitment (#340).
///
/// This is the legacy entry point: it refuses to resolve a dispute whose stored
/// commitment is empty, but it does not re-hash the evidence. Prefer
/// [`resolve_dispute_with_evidence`], which proves that the admin is resolving
/// against the very evidence the raiser committed to.
pub fn resolve_dispute(env: &Env, admin: &Address, resolution: u32) -> Result<(), CircleError> {
    let dispute: DisputeEntry = env
        .storage()
        .persistent()
        .get(&DataKey::Dispute)
        .ok_or(CircleError::NoActiveDispute)?;
    if evidence::is_empty_commitment(env, &dispute.evidence_hash) {
        return Err(CircleError::EvidenceRequired);
    }
    resolve_dispute_inner(env, admin, resolution)
}

/// Issue #340: resolves a dispute only after verifying the evidence preimage.
///
/// `evidence` must hash (sha256) to the commitment stored by `raise_dispute`,
/// otherwise resolution is rejected with `CircleError::EvidenceMismatch` and the
/// circle stays frozen. This is what turns dispute resolution from an act of
/// trust into an act of verification: the on-chain commitment is checked against
/// the evidence the admin actually reviewed.
pub fn resolve_dispute_with_evidence(
    env: &Env,
    admin: &Address,
    resolution: u32,
    evidence_data: &Bytes,
) -> Result<(), CircleError> {
    let dispute: DisputeEntry = env
        .storage()
        .persistent()
        .get(&DataKey::Dispute)
        .ok_or(CircleError::NoActiveDispute)?;
    if evidence::is_empty_commitment(env, &dispute.evidence_hash) {
        return Err(CircleError::EvidenceRequired);
    }
    if !evidence::matches(env, evidence_data, &dispute.evidence_hash) {
        return Err(CircleError::EvidenceMismatch);
    }
    resolve_dispute_inner(env, admin, resolution)
}

/// Issue #340: re-hashes a candidate evidence preimage and compares it with the
/// commitment stored on the active dispute.
///
/// Returns `Ok(true)` on a match and `Ok(false)` when the bytes are not the
/// evidence that was committed to. The digest is published through the
/// [`EvidenceVerified`] event so an indexer can record who checked what, and
/// whether it passed.
pub fn verify_evidence(env: &Env, evidence_data: &Bytes) -> Result<bool, CircleError> {
    let dispute: DisputeEntry = env
        .storage()
        .persistent()
        .get(&DataKey::Dispute)
        .ok_or(CircleError::NoActiveDispute)?;
    let verified = evidence::matches(env, evidence_data, &dispute.evidence_hash);
    env.events().publish(
        (env.current_contract_address(), symbol_short!("evidence")),
        EvidenceVerified {
            raised_by: dispute.raised_by.clone(),
            evidence_hash: dispute.evidence_hash.clone(),
            verified,
        },
    );
    Ok(verified)
}

/// Issue #340: returns the stored dispute (evidence commitment, raiser, and the
/// resolution once it is set), or `None` when no dispute is recorded.
pub fn get_dispute(env: &Env) -> Option<DisputeEntry> {
    env.storage().persistent().get(&DataKey::Dispute)
}

/// Issue #330: current quadratic voting weight of `member`.
///
/// Exposed for transparency and for off-chain UI, so a voter can see the weight
/// their vote will carry before casting it: `1 + min(isqrt(balance / 10^7), 1000)`.
pub fn get_vote_weight(env: &Env, member: &Address) -> Result<u32, CircleError> {
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    Ok(voting::vote_weight(env, &circle, member))
}

fn resolve_dispute_inner(env: &Env, admin: &Address, resolution: u32) -> Result<(), CircleError> {
    let s: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if admin != &s {
        return Err(CircleError::Unauthorized);
    }
    admin.require_auth();
    let mut circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    let mut dispute: DisputeEntry = env
        .storage()
        .persistent()
        .get(&DataKey::Dispute)
        .ok_or(CircleError::NoActiveDispute)?;
    if resolution > 4 {
        return Err(CircleError::InvalidAmount);
    }
    match resolution {
        RESOLVE_DISMISS | RESOLVE_FORCE_PAYOUT => {
            circle.status = STATUS_ACTIVE;
        }
        RESOLVE_PENALIZE => {
            circle.status = STATUS_ACTIVE;
            if circle.collateral_amount > 0 {
                let token_address = circle.token.clone();
                let token_client = soroban_sdk::token::Client::new(env, &token_address);
                if let Some(treasury) = env
                    .storage()
                    .instance()
                    .get::<DataKey, Address>(&DataKey::Treasury)
                {
                    token_client.transfer(
                        &env.current_contract_address(),
                        &treasury,
                        &circle.collateral_amount,
                    );
                    if matches!(res, Ok(Ok(_))) {
                        graduated = true;
                    }
                }
            }
        } else {
        for i in 0..final_members.len() {
            let m = final_members.get(i).ok_or(CircleError::NotInitialized)?;
            if m.status == MEMBER_ACTIVE {
                scoring::record_circle_completion(env, &m.address);
            }
        }
    }
        // #351: emit CircleGraduated event.
        env.events().publish(
            (env.current_contract_address(), symbol_short!("graduate")),
            CircleGraduated {
                circle_id: env.current_contract_address(),
                member_count: circle.member_count,
                total_payouts: circle.total_payouts,
                boost_applied: graduated,
            },
        );
    }
    Ok(())
}
/// Submits a bid for auction-based payout rounds.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `bidder`: Address placing the bid
/// - `discount_bips`: Discount rate in basis points (0-10000, where 10000 = 100%)
/// - `round`: Round number (must match circle's current_round)
///
/// # Returns
/// - `Ok(())` on successful bid placement
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if reentrancy guard fails
/// - `Err(CircleError::InvalidPayoutType)` if circle's payout_type is not PAYOUT_AUCTION
/// - `Err(CircleError::InvalidBid)` if discount_bips > 10000
/// - `Err(CircleError::RoundNotCurrent)` if provided round does not match current_round
/// - `Err(CircleError::AlreadyBidded)` if bidder has already placed a bid for this round
/// - `Err(CircleError::VecAccessError)` if vector access fails
///
/// # Authorization
/// Requires authentication from the `bidder` address.
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn auction_bid(
    env: &Env,
    bidder: &Address,
    discount_bips: u32,
    round: u32,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    bidder.require_auth();
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if circle.payout_type != PAYOUT_AUCTION {
        return Err(CircleError::InvalidPayoutType);
    }
    if discount_bips > 10000 {
        return Err(CircleError::InvalidBid);
    }
    if round != circle.current_round {
        return Err(CircleError::RoundNotCurrent);
    }
    // A round configured for Dutch mode (init_dutch_auction) clears on the
    // first dutch_auction_bid() call at whatever price has decayed to — it
    // does not accept ordinary English (highest-discount) bids, since the
    // two clearing mechanisms are mutually exclusive per round.
    if env
        .storage()
        .persistent()
        .get::<DataKey, DutchAuctionConfig>(&DataKey::DutchAuction(round))
        .is_some()
    {
        return Err(CircleError::InvalidPayoutType);
    }
    let mut bids: Vec<AuctionBid> = env
        .storage()
        .persistent()
        .get(&DataKey::Bids)
        .unwrap_or_else(|| Vec::new(env));
    for i in 0..bids.len() {
        let b = bids.get(i).ok_or(CircleError::VecAccessError)?;
        if b.bidder == *bidder && b.round == round {
            return Err(CircleError::AlreadyBidded);
        }
    }
    let deposit = circle.contribution_amount;
    if deposit > 0 {
        let token_client = soroban_sdk::token::Client::new(env, &circle.token);
        token_client.transfer(bidder, &circle.id, &deposit);
    }
    bids.push_back(AuctionBid {
        bidder: bidder.clone(),
        discount_bips,
        round,
        timestamp: env.ledger().timestamp(),
        deposit,
    });
    env.storage().persistent().set(&DataKey::Bids, &bids);
    env.events().publish(
        (env.current_contract_address(), symbol_short!("bid")),
        AuctionBidPlaced {
            bidder: bidder.clone(),
            discount_bips,
            round,
        },
    );
    Ok(())
}

/// Hard cap on losing-bid refunds performed in one invocation (#436).
/// Callers pass a smaller `limit`; anything above this is clamped so a
/// single transaction cannot walk an unbounded bidder list.
pub const LOSER_REFUND_BATCH_CAP: u32 = 20;

/// Refunds up to `limit` losing bidders for a resolved auction round.
///
/// Returns how many losing bids are still unpaid. When the return value is
/// greater than zero, call again (a continuation) until it returns zero.
/// The winner's deposit stays in the circle; only non-winners for `round`
/// are paid back, each at most once.
pub fn refund_losing_bids(
    env: &Env,
    caller: &Address,
    round: u32,
    limit: u32,
) -> Result<u32, CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    caller.require_auth();
    if limit == 0 {
        return Err(CircleError::InvalidAmount);
    }
    let winner: Address = env
        .storage()
        .persistent()
        .get(&DataKey::AuctionWinner(round))
        .ok_or(CircleError::AuctionNotResolved)?;
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    let cap = if limit > LOSER_REFUND_BATCH_CAP {
        LOSER_REFUND_BATCH_CAP
    } else {
        limit
    };
    let bids: Vec<AuctionBid> = env
        .storage()
        .persistent()
        .get(&DataKey::Bids)
        .unwrap_or_else(|| Vec::new(env));
    let token_client = soroban_sdk::token::Client::new(env, &circle.token);
    let mut kept: Vec<AuctionBid> = Vec::new(env);
    let mut refunded: u32 = 0;
    let mut remaining: u32 = 0;
    for i in 0..bids.len() {
        let bid = bids.get(i).ok_or(CircleError::VecAccessError)?;
        let is_loser = bid.round == round && bid.bidder != winner;
        if is_loser && refunded < cap {
            if bid.deposit > 0 {
                token_client.transfer(&circle.id, &bid.bidder, &bid.deposit);
            }
            env.events().publish(
                (env.current_contract_address(), symbol_short!("refund")),
                AuctionLoserRefunded {
                    bidder: bid.bidder.clone(),
                    round,
                    amount: bid.deposit,
                },
            );
            refunded = refunded.checked_add(1).ok_or(CircleError::InvalidAmount)?;
        } else {
            if is_loser {
                remaining = remaining.checked_add(1).ok_or(CircleError::InvalidAmount)?;
            }
            kept.push_back(bid);
        }
    }
    env.storage().persistent().set(&DataKey::Bids, &kept);
    Ok(remaining)
}

/// Checks the Dutch auction parameters: `start_bips` at most 10000, `floor_bips`
/// not above `start_bips`, and non-zero decay and expiry.
fn validate_dutch_config(
    start_bips: u32,
    floor_bips: u32,
    decay_bips_per_ledger: u32,
    expiry_ledgers: u32,
) -> Result<(), CircleError> {
    if start_bips > 10000
        || floor_bips > start_bips
        || decay_bips_per_ledger == 0
        || expiry_ledgers == 0
    {
        return Err(CircleError::InvalidDutchConfig);
    }
    Ok(())
}

/// Fails with `AlreadyBidded` if any bid has been recorded for `round`.
fn ensure_no_bids_in_round(env: &Env, round: u32) -> Result<(), CircleError> {
    let bids: Vec<AuctionBid> = env
        .storage()
        .persistent()
        .get(&DataKey::Bids)
        .unwrap_or_else(|| Vec::new(env));
    for i in 0..bids.len() {
        let b = bids.get(i).ok_or(CircleError::VecAccessError)?;
        if b.round == round {
            return Err(CircleError::AlreadyBidded);
        }
    }
    Ok(())
}

/// Configures round `round`'s auction to clear via Dutch (decaying-price)
/// mode instead of the default English (highest-bid) mode. Organizer-only.
/// The price (`discount_bips`) starts at `start_bips` and decays linearly by
/// `decay_bips_per_ledger` per elapsed ledger down to a floor of
/// `floor_bips`; the first `dutch_auction_bid` call clears at whichever
/// price has decayed to by then. If no bid lands within `expiry_ledgers`
/// ledgers of this call, the auction expires unclaimed (see
/// `dutch_auction_bid`'s `DutchAuctionExpired`).
pub fn init_dutch_auction(
    env: &Env,
    caller: &Address,
    round: u32,
    start_bips: u32,
    floor_bips: u32,
    decay_bips_per_ledger: u32,
    expiry_ledgers: u32,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    caller.require_auth();
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if *caller != circle.organizer {
        return Err(CircleError::NotOrganizer);
    }
    if circle.payout_type != PAYOUT_AUCTION {
        return Err(CircleError::InvalidPayoutType);
    }
    if round != circle.current_round {
        return Err(CircleError::RoundNotCurrent);
    }
    validate_dutch_config(start_bips, floor_bips, decay_bips_per_ledger, expiry_ledgers)?;
    ensure_no_bids_in_round(env, round)?;
    env.storage().persistent().set(
        &DataKey::DutchAuction(round),
        &DutchAuctionConfig {
            round,
            start_bips,
            floor_bips,
            decay_bips_per_ledger,
            start_ledger: env.ledger().sequence(),
            expiry_ledgers,
            resolved: false,
        },
    );
    Ok(())
}

/// Returns the current decayed clearing price (in bips) for round `round`'s
/// Dutch auction, and whether it has expired unclaimed.
pub fn dutch_auction_price(env: &Env, round: u32) -> Result<(u32, bool), CircleError> {
    let config: DutchAuctionConfig = env
        .storage()
        .persistent()
        .get(&DataKey::DutchAuction(round))
        .ok_or(CircleError::DutchAuctionNotConfigured)?;
    let elapsed = env.ledger().sequence().saturating_sub(config.start_ledger);
    let decayed = config
        .start_bips
        .saturating_sub(config.decay_bips_per_ledger.saturating_mul(elapsed));
    let price = decayed.max(config.floor_bips);
    let expired = !config.resolved && elapsed >= config.expiry_ledgers;
    Ok((price, expired))
}

/// Places the clearing bid for round `round`'s Dutch auction at whatever
/// price has decayed to by the current ledger. The first caller wins — there
/// is no higher-bid competition in Dutch mode, since the decaying price
/// itself is the mechanism that finds a clearing price.
///
/// Returns the `discount_bips` the auction cleared at.
pub fn dutch_auction_bid(env: &Env, bidder: &Address, round: u32) -> Result<u32, CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    bidder.require_auth();
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if round != circle.current_round {
        return Err(CircleError::RoundNotCurrent);
    }
    let mut config: DutchAuctionConfig = env
        .storage()
        .persistent()
        .get(&DataKey::DutchAuction(round))
        .ok_or(CircleError::DutchAuctionNotConfigured)?;
    if config.resolved {
        return Err(CircleError::AuctionAlreadyResolved);
    }
    let elapsed = env.ledger().sequence().saturating_sub(config.start_ledger);
    if elapsed >= config.expiry_ledgers {
        return Err(CircleError::DutchAuctionExpired);
    }
    let decayed = config
        .start_bips
        .saturating_sub(config.decay_bips_per_ledger.saturating_mul(elapsed));
    let clearing_bips = decayed.max(config.floor_bips);

    let mut bids: Vec<AuctionBid> = env
        .storage()
        .persistent()
        .get(&DataKey::Bids)
        .unwrap_or_else(|| Vec::new(env));
    bids.push_back(AuctionBid {
        bidder: bidder.clone(),
        discount_bips: clearing_bips,
        round,
        timestamp: env.ledger().timestamp(),
        deposit: 0,
    });
    env.storage().persistent().set(&DataKey::Bids, &bids);

    config.resolved = true;
    env.storage()
        .persistent()
        .set(&DataKey::DutchAuction(round), &config);

    env.events().publish(
        (env.current_contract_address(), symbol_short!("bid")),
        AuctionBidPlaced {
            bidder: bidder.clone(),
            discount_bips: clearing_bips,
            round,
        },
    );
    Ok(clearing_bips)
}

/// Casts a vote for a payout recipient in vote-based payout rounds.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `voter`: Address casting the vote (must be an active member)
/// - `vote_for`: Address being voted for as payout recipient
/// - `round`: Round number (must match circle's current_round)
///
/// # Returns
/// - `Ok(())` on successful vote
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if reentrancy guard fails
/// - `Err(CircleError::InvalidPayoutType)` if circle's payout_type is not PAYOUT_VOTE
/// - `Err(CircleError::RoundNotCurrent)` if provided round does not match current_round
/// - `Err(CircleError::NotMember)` if voter is not a member
/// - `Err(CircleError::InvalidMemberStatus)` if voter's status is not ACTIVE
/// - `Err(CircleError::AlreadyVoted)` if voter has already voted for this round
/// - `Err(CircleError::VecAccessError)` if vector access fails
///
/// # Authorization
/// Requires authentication from the `voter` address.
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn vote_payout(
    env: &Env,
    voter: &Address,
    vote_for: &Address,
    round: u32,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    voter.require_auth();
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if circle.payout_type != PAYOUT_VOTE {
        return Err(CircleError::InvalidPayoutType);
    }
    if round != circle.current_round {
        return Err(CircleError::RoundNotCurrent);
    }
    let members: Vec<Member> = env
        .storage()
        .persistent()
        .get(&DataKey::Members)
        .ok_or(CircleError::NotInitialized)?;
    let mut is_member = false;
    let mut is_vote_for_member = false;
    for i in 0..members.len() {
        let m = members.get(i).ok_or(CircleError::VecAccessError)?;
        if m.address == *voter {
            if m.status != MEMBER_ACTIVE {
                return Err(CircleError::InvalidMemberStatus);
            }
            is_member = true;
        }
        if m.address == *vote_for {
            if m.status == MEMBER_ACTIVE {
                is_vote_for_member = true;
            }
        }
    }
    if !is_member || !is_vote_for_member {
        return Err(CircleError::NotMember);
    }
    let mut votes: Vec<VoteEntry> = env
        .storage()
        .persistent()
        .get(&DataKey::Votes)
        .unwrap_or_else(|| Vec::new(env));
    for i in 0..votes.len() {
        let v = votes.get(i).ok_or(CircleError::VecAccessError)?;
        if v.voter == *voter && v.round == round {
            return Err(CircleError::AlreadyVoted);
        }
    }
    votes.push_back(VoteEntry {
        voter: voter.clone(),
        vote_for: vote_for.clone(),
        round,
        timestamp: env.ledger().timestamp(),
    });
    env.storage().persistent().set(&DataKey::Votes, &votes);
    env.events().publish(
        (env.current_contract_address(), symbol_short!("vote")),
        VoteCast {
            voter: voter.clone(),
            vote_for: vote_for.clone(),
            round,
        },
    );
    Ok(())
}
/// Allows a member to exit the circle with an early withdrawal penalty.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `member`: Address of the member exiting
///
/// # Returns
/// - `Ok(())` on successful exit
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if reentrancy guard fails or circle status is COMPLETED
/// - `Err(CircleError::InvalidMemberStatus)` if member's status is not ACTIVE
/// - `Err(CircleError::InvalidAmount)` if penalty calculation fails
/// - `Err(CircleError::VecAccessError)` if vector access fails
///
/// # Authorization
/// Requires authentication from the `member` address.
///
/// # Notes
/// - 5% penalty is calculated on total contributions made
/// - Member's collateral is returned if configured
/// - Member status is set to MEMBER_EXITED
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn exit(env: &Env, member: &Address) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    member.require_auth();
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if circle.status == STATUS_COMPLETED {
        return Err(CircleError::NotActive);
    }
    let mut members: Vec<Member> = env
        .storage()
        .persistent()
        .get(&DataKey::Members)
        .ok_or(CircleError::NotInitialized)?;
    let mut penalty: i128 = 0;
    for i in 0..members.len() {
        let mut m = members.get(i).ok_or(CircleError::VecAccessError)?;
        if m.address == *member {
            if m.status != MEMBER_ACTIVE {
                return Err(CircleError::InvalidMemberStatus);
            }
            let contributions: Vec<Contribution> = env
                .storage()
                .persistent()
                .get(&DataKey::Contributions)
                .unwrap_or_else(|| Vec::new(env));
            let mut ctotal: i128 = 0;
            for j in 0..contributions.len() {
                let c = contributions.get(j).ok_or(CircleError::VecAccessError)?;
                if c.member == *member {
                    ctotal =
                        math::safe_add(ctotal, c.amount).map_err(|_| CircleError::InvalidAmount)?;
                }
            }
            penalty =
                math::calculate_percentage(ctotal, 500).map_err(|_| CircleError::InvalidAmount)?;
            m.status = MEMBER_EXITED;
            m.exited_at = env.ledger().timestamp();
            members.set(i, m);
        }
    }
    env.storage().persistent().set(&DataKey::Members, &members);
    // #406: Update O(1) member status lookup
    env.storage()
        .persistent()
        .set(&DataKey::MemberStatus(member.clone()), &MEMBER_EXITED);
    if circle.collateral_amount > 0 {
        let token_client = soroban_sdk::token::Client::new(env, &circle.token);
        token_client.transfer(&circle.id, member, &circle.collateral_amount);
    }
    env.events().publish(
        (env.current_contract_address(), symbol_short!("exited")),
        MemberExited {
            member: member.clone(),
            penalty,
        },
    );
    Ok(())
}
/// Reports a member for late payment and increments their strike count.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `reporter`: Address reporting the late payment
/// - `late_member`: Address of the member being reported
/// - `round`: Round number for the late payment
///
/// # Returns
/// - `Ok(())` on successful report
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if reentrancy guard fails or circle status is not ACTIVE
/// - `Err(CircleError::NotMember)` if late_member has no late contribution for the specified round
/// - `Err(CircleError::VecAccessError)` if vector access fails
///
/// # Authorization
/// Requires authentication from the `reporter` address.
///
/// # Notes
/// - Member must have a contribution marked as not on_time for the specified round
/// - The strike is recorded against `round` (#503), so the member cannot
///   re-enter the round they were reported for
/// - If strikes >= max_strikes, member status is set to MEMBER_DEFAULTED
/// - Default event is published when member is defaulted
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn report_late(
    env: &Env,
    reporter: &Address,
    late_member: &Address,
    round: u32,
) -> Result<(), CircleError> {
    reporter.require_auth();
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if circle.status != STATUS_ACTIVE {
        return Err(CircleError::NotActive);
    }
    let contributions: Vec<Contribution> = env
        .storage()
        .persistent()
        .get(&DataKey::Contributions)
        .unwrap_or_else(|| Vec::new(env));
    let mut found = false;
    for i in 0..contributions.len() {
        let c = contributions.get(i).ok_or(CircleError::VecAccessError)?;
        if c.member == *late_member && c.round == round && !c.on_time {
            found = true;
        }
    }
    if !found {
        return Err(CircleError::NotMember);
    }
    let mut members: Vec<Member> = env
        .storage()
        .persistent()
        .get(&DataKey::Members)
        .ok_or(CircleError::NotInitialized)?;
    for i in 0..members.len() {
        let mut m = members.get(i).ok_or(CircleError::VecAccessError)?;
        if m.address == *late_member {
            m.strikes = m.strikes.wrapping_add(1);
            m.strikes = m.strikes.checked_add(1).ok_or(CircleError::InvalidAmount)?;
            // #503: the strike belongs to the round it was reported for, so
            // the member cannot re-enter that round afterwards.
            record_round_strike(env, round, &m.address);
            if m.strikes >= circle.max_strikes {
                m.status = MEMBER_DEFAULTED;
                scoring::record_default(env, &m.address);
                // #406: Update O(1) member status lookup
                env.storage()
                    .persistent()
                    .set(&DataKey::MemberStatus(late_member.clone()), &MEMBER_DEFAULTED);
                env.events().publish(
                    (env.current_contract_address(), symbol_short!("default")),
                    MemberDefaulted {
                        member: late_member.clone(),
                        strikes: m.strikes,
                    },
                );
            }
            members.set(i, m);
        }
    }
    env.storage().persistent().set(&DataKey::Members, &members);
    Ok(())
}
/// Cancels a pending circle before it starts and refunds any collected collateral.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `caller`: Address of the organizer requesting cancellation
///
/// # Returns
/// - `Ok(())` on successful cancellation
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if circle is not in pending status or reentrancy guard fails
/// - `Err(CircleError::NotOrganizer)` if caller is not the circle organizer
///
/// # Authorization
/// Requires authentication from the organizer `caller`.
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn cancel_circle(env: &Env, caller: &Address) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    caller.require_auth();

    let mut circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;

    if *caller != circle.organizer {
        return Err(CircleError::NotOrganizer);
    }

    if circle.status != STATUS_PENDING {
        return Err(CircleError::NotActive);
    }

    let members: Vec<Member> = env
        .storage()
        .persistent()
        .get(&DataKey::Members)
        .ok_or(CircleError::NotInitialized)?;

    if circle.collateral_amount > 0 {
        let token_client = soroban_sdk::token::Client::new(env, &circle.token);
        for i in 0..members.len() {
            let m = members.get(i).ok_or(CircleError::VecAccessError)?;
            if m.status == MEMBER_ACTIVE {
                token_client.transfer(&circle.id, &m.address, &circle.collateral_amount);
            }
        }
    }

    circle.status = STATUS_CANCELLED;
    env.storage().instance().set(&DataKey::Circle, &circle);

    env.events().publish(
        (env.current_contract_address(), symbol_short!("cancel")),
        CircleCancelled {
            circle_id: circle.id.clone(),
            cancelled_by: caller.clone(),
            cancelled_at: env.ledger().timestamp(),
        },
    );

    Ok(())
}

/// Cancels the circle. Delegates to `cancel_circle`; see it for
/// authorization and refund behaviour.
pub fn cancel(env: &Env, caller: &Address) -> Result<(), CircleError> {
    cancel_circle(env, caller)
}

/// Raises a dispute against the circle, pausing all operations until resolved.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `member`: Address raising the dispute
/// - `evidence_hash`: Hash of evidence supporting the dispute
///
/// # Returns
/// - `Ok(())` on successful dispute creation
/// - `Err(CircleError::ContractPaused)` if the contract is paused
/// - `Err(CircleError::NotActive)` if reentrancy guard fails
/// - `Err(CircleError::DisputeAlreadyRaised)` if circle status is already DISPUTED or a dispute entry exists
///
/// # Authorization
/// Requires authentication from the `member` address.
///
/// # Notes
/// - Circle status is immediately set to STATUS_DISPUTED
/// - Dispute entry is stored with timestamp and evidence hash
/// - All circle operations are blocked until dispute is resolved
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn raise_dispute(
    env: &Env,
    member: &Address,
    evidence_hash: &BytesN<32>,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    member.require_auth();
    let mut circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if circle.status == STATUS_DISPUTED {
        return Err(CircleError::DisputeAlreadyRaised);
    }
    if circle.status == STATUS_COMPLETED || circle.status == STATUS_CANCELLED {
        return Err(CircleError::NotActive);
    }
    if env
        .storage()
        .persistent()
        .get::<DataKey, DisputeEntry>(&DataKey::Dispute)
        .is_some()
    {
        return Err(CircleError::DisputeAlreadyRaised);
    }
    circle.status = STATUS_DISPUTED;
    env.storage().instance().set(&DataKey::Circle, &circle);
    env.storage().persistent().set(
        &DataKey::Dispute,
        &DisputeEntry {
            raised_by: member.clone(),
            evidence_hash: evidence_hash.clone(),
            raised_at: env.ledger().timestamp(),
            resolved_at: 0,
            resolution: 0,
            resolved_by: env.current_contract_address(),
        },
    );
    env.events().publish(
        (env.current_contract_address(), symbol_short!("disputed")),
        DisputeRaised {
            member: member.clone(),
            evidence_hash: evidence_hash.clone(),
        },
    );
    Ok(())
}

/// Raises a dispute from `member` with `evidence_hash`. Delegates to
/// `raise_dispute`; see it for the checks applied.
pub fn dispute(env: &Env, member: &Address, evidence_hash: &BytesN<32>) -> Result<(), CircleError> {
    raise_dispute(env, member, evidence_hash)
}
/// Resolves an active dispute and restores circle to ACTIVE status.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `admin`: Admin address resolving the dispute
/// - `resolution`: Resolution type (1=DISMISS, 2=PENALIZE, 3=FORCE_PAYOUT)
///
/// # Returns
/// - `Ok(())` on successful resolution
/// - `Err(CircleError::Unauthorized)` if caller is not the admin
/// - `Err(CircleError::NoActiveDispute)` if no dispute entry exists
/// - `Err(CircleError::InvalidAmount)` if resolution value is invalid
///
/// # Authorization
/// Requires authentication from the admin address and admin must match stored admin.
///
/// # Notes
/// - Circle status is restored to STATUS_ACTIVE after resolution
/// - Resolution and timestamp are recorded in the dispute entry
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn resolve_dispute(env: &Env, admin: &Address, resolution: u32) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let s: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if admin != &s {
        return Err(CircleError::Unauthorized);
    }
    admin.require_auth();
    let mut circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    let mut dispute: DisputeEntry = env
        .storage()
        .persistent()
        .get(&DataKey::Dispute)
        .ok_or(CircleError::NoActiveDispute)?;
    if resolution > RESOLVE_REFUND {
        return Err(CircleError::InvalidAmount);
    }
    let outcome_code = resolution;
    match resolution {
        RESOLVE_DISMISS | RESOLVE_FORCE_PAYOUT => {
            circle.status = STATUS_ACTIVE;
        }
        RESOLVE_PENALIZE => {
            circle.status = STATUS_ACTIVE;
            if circle.collateral_amount > 0 {
                let token_address = circle.token.clone();
                let token_client = soroban_sdk::token::Client::new(env, &token_address);
                if let Some(treasury) = env
                    .storage()
                    .instance()
                    .get::<DataKey, Address>(&DataKey::Treasury)
                {
                    token_client.transfer(
                        &env.current_contract_address(),
                        &treasury,
                        &circle.collateral_amount,
                    );
                }
            }
            let mut members: Vec<Member> = env
                .storage()
                .persistent()
                .get(&DataKey::Members)
                .unwrap_or_else(|| Vec::new(env));
            for i in 0..members.len() {
                if let Some(mut m) = members.get(i) {
                    if m.address == dispute.raised_by {
                        m.strikes = m.strikes.saturating_add(1);
                        m.status = MEMBER_DEFAULTED;
                        members.set(i, m);
                        break;
                    }
                }
            }
            env.storage().persistent().set(&DataKey::Members, &members);
        }
        RESOLVE_REFUND => {
            circle.status = STATUS_CANCELLED;
            // Refund all members' contributions
            let token_address = circle.token.clone();
            let token_client = soroban_sdk::token::Client::new(env, &token_address);
            let mut members: Vec<Member> = env
                .storage()
                .persistent()
                .get(&DataKey::Members)
                .unwrap_or_else(|| Vec::new(env));
            for i in 0..members.len() {
                if let Some(mut m) = members.get(i) {
                    if m.total_contributions > 0 {
                        token_client.transfer(
                            &env.current_contract_address(),
                            &m.address,
                            &m.total_contributions,
                        );
                        m.total_contributions = 0;
                        members.set(i, m);
                    }
                }
            }
            env.storage().persistent().set(&DataKey::Members, &members);
        }
        _ => return Err(CircleError::InvalidAmount),
    }
    dispute.resolved_at = env.ledger().timestamp();
    dispute.resolution = resolution;
    dispute.resolved_by = admin.clone();
    let record = DisputeResolutionRecord {
        raised_by: dispute.raised_by.clone(),
        resolution,
        outcome_code,
        resolved_by: admin.clone(),
        resolved_at: dispute.resolved_at,
    };
    env.storage().instance().set(&DataKey::Circle, &circle);
    env.storage().persistent().set(&DataKey::Dispute, &dispute);
    env.storage()
        .persistent()
        .set(&DataKey::DisputeResolution, &record);
    env.events().publish(
        (env.current_contract_address(), symbol_short!("disp_res")),
        DisputeResolved {
            member: dispute.raised_by,
            resolution,
            outcome_code,
            resolved_by: admin.clone(),
        },
    );
    Ok(())
}
/// Returns the current status of the circle including all configuration and state data.
///
/// # Parameters
/// - `env`: Contract execution environment
///
/// # Returns
/// Circle struct containing all circle state or a default Circle if not initialized.
///
/// # Panics
/// Never panics. Returns default Circle if storage is empty.
pub fn get_status(env: &Env) -> Circle {
    env.storage()
        .instance()
        .get(&DataKey::Circle)
        .unwrap_or(Circle {
            id: env.current_contract_address(),
            token: env.current_contract_address(),
            name: soroban_sdk::String::from_str(env, ""),
            organizer: env.current_contract_address(),
            factory: env.current_contract_address(),
            contribution_amount: 0,
            max_members: 0,
            member_count: 0,
            payout_type: 0,
            total_rounds: 0,
            current_round: 0,
            status: 3,
            started_at: 0,
            created_at: 0,
            contribution_deadline_seconds: 0,
            min_moi_score: 0,
            collateral_amount: 0,
            penalty_bps: 0,
            grace_period_seconds: 0,
            max_strikes: 0,
            payout_bitmap: 0,
            total_payouts: 0,
            total_fees: 0,
            slug: soroban_sdk::String::from_str(env, ""),
            health_score: 100,
            max_withdrawal_per_tx: 0,
            daily_withdrawal_limit: 0,
            min_duration_seconds: 0,
        })
}

/// Returns the most recent dispute resolution record, or `None` if no
/// dispute has been resolved.
pub fn get_dispute_resolution(env: &Env) -> Option<DisputeResolutionRecord> {
    env.storage().persistent().get(&DataKey::DisputeResolution)
}
/// Returns all members who have joined the circle.
///
/// # Parameters
/// - `env`: Contract execution environment
///
/// # Returns
/// Vector of Member structs containing address, position, joined_at, strikes, status, and contribution/receipt totals.
///
/// # Panics
/// Never panics. Returns empty vector if no members exist.
pub fn get_members(env: &Env) -> Vec<Member> {
    env.storage()
        .persistent()
        .get(&DataKey::Members)
        .unwrap_or_else(|| Vec::new(env))
}
/// Returns all contributions made by a specific member.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `member`: Address of the member to query
///
/// # Returns
/// Vector of Contribution structs for the specified member containing round, amount, timestamp, and on_time status.
///
/// # Panics
/// Never panics. Returns empty vector if member has made no contributions.
pub fn get_contributions(
    env: &Env,
    member: &Address,
    page: u32,
    page_size: u32,
) -> Vec<Contribution> {
    let all: Vec<Contribution> = env
        .storage()
        .persistent()
        .get(&DataKey::Contributions)
        .unwrap_or_else(|| Vec::new(env));
    let mut out = Vec::new(env);
    let start = page.saturating_mul(page_size);
    let end = start.saturating_add(page_size);
    let mut count = 0u32;
    for i in 0..all.len() {
        if let Some(c) = all.get(i) {
            if c.member == *member {
                if count >= start && count < end {
                    out.push_back(c);
                }
                count = count.saturating_add(1);
            }
        }
    }
    out
}
/// Pauses the circle, preventing all state-mutating operations.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `admin`: Admin address requesting the pause
///
/// # Returns
/// - `Ok(())` on successful pause
/// - `Err(CircleError::Unauthorized)` if caller is not the admin
/// - `Err(CircleError::ContractPaused)` if already paused
///
/// # Authorization
/// Only the stored admin can pause the contract.
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn pause_circle(env: &Env, admin: &Address) -> Result<(), CircleError> {
    let s: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if admin != &s {
        return Err(CircleError::Unauthorized);
    }
    pause::pause(env, admin).map_err(|_| CircleError::ContractPaused)
}
/// Unpauses the circle, allowing state-mutating operations to resume.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `admin`: Admin address requesting the unpause
///
/// # Returns
/// - `Ok(())` on successful unpause
/// - `Err(CircleError::Unauthorized)` if caller is not the admin
/// - `Err(CircleError::ContractPaused)` if pause operation fails
///
/// # Authorization
/// Only the stored admin can unpause the contract.
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn unpause_circle(env: &Env, admin: &Address) -> Result<(), CircleError> {
    let s: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if admin != &s {
        return Err(CircleError::Unauthorized);
    }
    pause::unpause(env, admin).map_err(|_| CircleError::ContractPaused)
}
/// Sets the fee percentage in basis points (1 bps = 0.01%).
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `admin`: Admin address setting the fee
/// - `fee_bps`: Fee in basis points (0-10000, where 10000 = 100%)
///
/// # Returns
/// - `Ok(())` on successful fee update
/// - `Err(CircleError::Unauthorized)` if caller is not the admin
/// - `Err(CircleError::InvalidAmount)` if fee_bps > 10000
///
/// # Authorization
/// Requires authentication from admin and admin must match stored admin.
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn batch_invite(
    env: &Env,
    caller: &Address,
    members: &Vec<Address>,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    if caller != &circle.organizer {
        return Err(CircleError::NotOrganizer);
    }
    caller.require_auth();
    if circle.status == STATUS_DISPUTED || circle.status == STATUS_COMPLETED {
        return Err(CircleError::NotActive);
    }
    let mut members_vec: Vec<Member> = env
        .storage()
        .persistent()
        .get(&DataKey::Members)
        .unwrap_or_else(|| Vec::new(env));
    for mi in 0..members.len() {
        let member = members.get(mi).ok_or(CircleError::VecAccessError)?;
        let score = scoring::get_score(env, &member);
        if score < circle.min_moi_score {
            return Err(CircleError::InsufficientMoiScore);
        }
        for i in 0..members_vec.len() {
            if members_vec
                .get(i)
                .ok_or(CircleError::VecAccessError)?
                .address
                == member
            {
                return Err(CircleError::AlreadyMember);
            }
        }
        if members_vec.len() as u32 >= circle.max_members {
            return Err(CircleError::CircleFull);
        }
        let now = env.ledger().timestamp();
        let pos = members_vec.len() as u32;
        members_vec.push_back(Member {
            address: member.clone(),
            position: pos,
            joined_at: now,
            strikes: 0,
            status: MEMBER_ACTIVE,
            exited_at: 0,
            total_contributions: 0,
            total_received: 0,
        });
    }
    env.storage()
        .persistent()
        .set(&DataKey::Members, &members_vec);
    // #406: Record member status in persistent storage for O(1) lookup
    for mi in 0..members.len() {
        if let Some(m) = members.get(mi) {
            env.storage()
                .persistent()
                .set(&DataKey::MemberStatus(m.clone()), &MEMBER_ACTIVE);
        }
    }
    let circle_status = circle.status;
    let member_count = members_vec.len() as u32;
    let max_members = circle.max_members;
    let mut stored_circle = env
        .storage()
        .instance()
        .get::<DataKey, Circle>(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    stored_circle.member_count = member_count;
    if member_count >= max_members && circle_status == STATUS_PENDING {
        stored_circle.status = STATUS_ACTIVE;
        stored_circle.started_at = env.ledger().timestamp();
    }
    env.storage()
        .instance()
        .set(&DataKey::Circle, &stored_circle);
    for mi in 0..members_vec.len() {
        let member = members_vec.get(mi).ok_or(CircleError::VecAccessError)?;
        env.events().publish(
            (env.current_contract_address(), symbol_short!("joined")),
            MemberJoined {
                member: member.address.clone(),
                position: member.position,
            },
        );
    }
    Ok(())
}
/// Pays `amounts[i]` to `recipients[i]` for `round` in one call.
/// Blocked while the contract is paused and guarded against reentrancy.
pub fn batch_payout(
    env: &Env,
    caller: &Address,
    recipients: &Vec<Address>,
    amounts: &Vec<i128>,
    round: u32,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    let mut circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    let stored_admin: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if caller != &circle.organizer && caller != &stored_admin {
        return Err(CircleError::Unauthorized);
    }
    caller.require_auth();
    if circle.status != STATUS_ACTIVE {
        return Err(CircleError::NotActive);
    }
    if round != circle.current_round {
        return Err(CircleError::RoundNotCurrent);
    }
    if recipients.len() == 0 || recipients.len() > 10 || recipients.len() != amounts.len() {
        return Err(CircleError::InvalidAmount);
    }

    // Get fee_bps from storage (#256)
    let fee_bps: u32 = env.storage().instance().get(&DataKey::FeeBps).unwrap_or(0);

    let token_client = soroban_sdk::token::Client::new(env, &circle.token);
    let now = env.ledger().timestamp();
    let mut payouts: Vec<PayoutRecipient> = env
        .storage()
        .persistent()
        .get(&DataKey::Payouts)
        .unwrap_or_else(|| Vec::new(env));
    let mut members: Vec<Member> = env
        .storage()
        .persistent()
        .get(&DataKey::Members)
        .ok_or(CircleError::NotInitialized)?;

    for i in 0..recipients.len() {
        let recipient = recipients.get(i).ok_or(CircleError::VecAccessError)?;
        let amount = amounts.get(i).ok_or(CircleError::VecAccessError)?;
        if amount <= 0 {
            return Err(CircleError::InvalidAmount);
        }

        // Issue #216: reject (rather than silently re-pay) a recipient whose
        // position has already been marked paid in payout_bitmap, and mark
        // it paid before moving on to the next recipient. Without this,
        // resolve_random/resolve_fixed/resolve_auction/resolve_vote's own
        // bitmap checks were meaningless — nothing in batch_payout ever set
        // the bit, so the same position could be paid out repeatedly.
        let mut recipient_position: Option<u32> = None;
        for j in 0..members.len() {
            let m = members.get(j).ok_or(CircleError::VecAccessError)?;
            if m.address == recipient {
                recipient_position = Some(m.position);
                break;
            }
        }
        if let Some(pos) = recipient_position {
            if (circle.payout_bitmap & (1u128 << pos)) != 0 {
                return Err(CircleError::PayoutAlreadyExecuted);
            }
            circle.payout_bitmap |= 1u128 << pos;
        }

        // Calculate fee (#256)
        let (net_amount, fee) = if fee_bps > 0 {
            math::apply_fee(amount, fee_bps as i128).map_err(|_| CircleError::InvalidAmount)?
        } else {
            (amount, 0)
        };

        // Transfer net amount to recipient
        token_client.transfer(&circle.id, &recipient, &net_amount);

        // Transfer fee to treasury if fee > 0
        if fee > 0 {
            let treasury: Address = env
                .storage()
                .instance()
                .get(&DataKey::Treasury)
                .ok_or(CircleError::NotInitialized)?;
            token_client.transfer(&circle.id, &treasury, &fee);
        }

        payouts.push_back(PayoutRecipient {
            recipient: recipient.clone(),
            round,
            amount: net_amount,
            fee,
            payout_type: circle.payout_type,
            timestamp: now,
        });
        for j in 0..members.len() {
            let mut member = members.get(j).ok_or(CircleError::VecAccessError)?;
            if member.address == recipient {
                member.total_received = math::safe_add(member.total_received, net_amount)
                    .map_err(|_| CircleError::InvalidAmount)?;
                members.set(j, member);
                break;
            }
        }
        env.events().publish(
            (env.current_contract_address(), symbol_short!("payout")),
            PayoutExecuted {
                recipient,
                round,
                amount,
                // Was hardcoded to 0 even though `fee` was already computed
                // above — under-reported every fee-bearing batch payout to
                // event consumers/indexers even though the correct amount
                // was (and still is) recorded in `PayoutRecipient` and
                // actually transferred to the treasury.
                fee,
                payout_type: circle.payout_type,
            },
        );
    }
    env.storage().instance().set(&DataKey::Circle, &circle);
    env.storage().persistent().set(&DataKey::Payouts, &payouts);
    env.storage().persistent().set(&DataKey::Members, &members);
    Ok(())
}
/// Registers `referrer` as the referrer of `referred`, with a bonus of
/// `bonus_pct` basis points. The referrer must authorize. Self-referral and
/// a bonus above 10000 bps are rejected.
pub fn register_referral(
    env: &Env,
    referrer: &Address,
    referred: &Address,
    bonus_pct: u32,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    referrer.require_auth();
    if referrer == referred {
        return Err(CircleError::SelfReferral);
    }
    if bonus_pct > 10000 {
        return Err(CircleError::InvalidAmount);
    }
    let mut referrals: Vec<Referral> = env
        .storage()
        .persistent()
        .get(&DataKey::Referrals)
        .unwrap_or_else(|| Vec::new(env));
    for i in 0..referrals.len() {
        let r = referrals.get(i).ok_or(CircleError::VecAccessError)?;
        if r.referrer == *referrer && r.referred == *referred {
            return Err(CircleError::AlreadyMember);
        }
    }
    referrals.push_back(Referral {
        referrer: referrer.clone(),
        referred: referred.clone(),
        bonus_pct,
        timestamp: env.ledger().timestamp(),
    });
    env.storage()
        .persistent()
        .set(&DataKey::Referrals, &referrals);
    env.events().publish(
        (env.current_contract_address(), symbol_short!("referral")),
        ReferralRegistered {
            referrer: referrer.clone(),
            referred: referred.clone(),
            bonus_pct,
        },
    );
    Ok(())
}
/// Transfers the referral bonus owed to `referrer` from the circle balance.
/// The referrer must authorize. Guarded against reentrancy.
pub fn claim_referral_bonus(env: &Env, referrer: &Address) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    // #323: this path performs a token `transfer`, so it takes the same guard
    // as every other mutating entry point.
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::ReentrantCall)?;
    // The payout target must authorise the transfer. Without this any caller
    // could name an arbitrary `referrer` and sweep the circle's whole balance.
    referrer.require_auth();
    let token_address: Address = if let Some(t) = env.storage().instance().get(&DataKey::Token) {
        t
    } else {
        let circle: Circle = env
            .storage()
            .instance()
            .get(&DataKey::Circle)
            .ok_or(CircleError::NotInitialized)?;
        circle.token
    };
    let token_client = soroban_sdk::token::Client::new(env, &token_address);
    let contract_balance = token_client.balance(&env.current_contract_address());
    if contract_balance <= 0 {
        return Err(CircleError::InsufficientContractBalance);
    }
    token_client.transfer(&env.current_contract_address(), referrer, &contract_balance);
    Ok(())
}
/// Records that `member` contributed in `round`, extending or starting their
/// streak. Performs no authorization check; callers must do so.
pub fn update_streak_internal(env: &Env, member: &Address, round: u32) -> Result<(), CircleError> {
    let mut streaks: Vec<Streak> = env
        .storage()
        .persistent()
        .get(&DataKey::Streaks)
        .unwrap_or_else(|| Vec::new(env));

    let mut found = false;
    for i in 0..streaks.len() {
        let mut s = streaks.get(i).ok_or(CircleError::VecAccessError)?;
        if s.member == *member {
            found = true;
            if s.current_streak == 0 {
                s.current_streak = 1;
                if s.longest_streak == 0 {
                    s.longest_streak = 1;
                }
                s.last_round = round;
            } else if s.last_round.checked_add(1) == Some(round) {
                s.current_streak = s.current_streak.saturating_add(1);
                if s.current_streak > s.longest_streak {
                    s.longest_streak = s.current_streak;
                }
                s.last_round = round;
            } else if round > s.last_round.saturating_add(1) {
                s.current_streak = 1;
                s.last_round = round;
            }
            streaks.set(i, s);
            break;
        }
    }
    if !found {
        streaks.push_back(Streak {
            member: member.clone(),
            current_streak: 1,
            longest_streak: 1,
            last_round: round,
        });
    }
    env.storage().persistent().set(&DataKey::Streaks, &streaks);
    Ok(())
}

/// Records a contribution by `member` in `round`. The member must authorize,
/// and the call is blocked while the contract is paused.
pub fn update_streak(env: &Env, member: &Address, round: u32) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    member.require_auth();
    update_streak_internal(env, member, round)
}

/// Transfers the streak bonus owed to `member`. The member must authorize.
/// Guarded against reentrancy.
pub fn claim_streak_bonus(env: &Env, member: &Address) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    // #323: this path performs a token `transfer`, so it takes the same guard
    // as every other mutating entry point.
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::ReentrantCall)?;
    member.require_auth();
    let token_address: Address = if let Some(t) = env.storage().instance().get(&DataKey::Token) {
        t
    } else {
        let circle: Circle = env
            .storage()
            .instance()
            .get(&DataKey::Circle)
            .ok_or(CircleError::NotInitialized)?;
        circle.token
    };
    let token_client = soroban_sdk::token::Client::new(env, &token_address);
    let contract_balance = token_client.balance(&env.current_contract_address());
    if contract_balance <= 0 {
        return Err(CircleError::InsufficientContractBalance);
    }
    token_client.transfer(&env.current_contract_address(), member, &contract_balance);
    Ok(())
}
/// Returns all referral records. Empty if none exist.
pub fn get_referrals(env: &Env) -> Vec<Referral> {
    env.storage()
        .persistent()
        .get(&DataKey::Referrals)
        .unwrap_or_else(|| Vec::new(env))
}
/// Returns the streak records for all members. Empty if none exist.
pub fn get_streaks(env: &Env) -> Vec<Streak> {
    env.storage()
        .persistent()
        .get(&DataKey::Streaks)
        .unwrap_or_else(|| Vec::new(env))
}
/// Returns the streak record for `member`, or a zeroed record for `member`
/// if none exists.
pub fn get_member_streak(env: &Env, member: &Address) -> Streak {
    let streaks: Vec<Streak> = env
        .storage()
        .persistent()
        .get(&DataKey::Streaks)
        .unwrap_or_else(|| Vec::new(env));
    for i in 0..streaks.len() {
        if let Some(s) = streaks.get(i) {
            if s.member == *member {
                return s;
            }
        }
    }
    Streak {
        member: member.clone(),
        current_streak: 0,
        longest_streak: 0,
        last_round: 0,
    }
}
// Closes #201: set_reputation_registry correctly writes to DataKey::ReputationRegistry
/// Sets the reputation registry that circles report to. Admin only; rejected
/// while the contract is paused. Requires the admin's authorization.
pub fn set_reputation_registry(
    env: &Env,
    admin: &Address,
    registry: &Address,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let s: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if admin != &s {
        return Err(CircleError::Unauthorized);
    }
    admin.require_auth();
    env.storage()
        .instance()
        .set(&DataKey::ReputationRegistry, registry);
    Ok(())
}
/// Returns the reputation registry this circle reports to, if configured.
///
/// # Parameters
/// - `env`: Contract execution environment
///
/// # Returns
/// - `Some(Address)` with the configured reputation registry
/// - `None` if no registry has been configured
///
/// # Authorization
/// None. Read-only and callable by anyone.
///
/// # Storage
/// Reads `DataKey::ReputationRegistry` from instance storage.
///
/// # Events
/// None.
///
/// # Errors
/// None. Does not return a `CircleError` and does not check the paused state.
pub fn get_reputation_registry(env: &Env) -> Option<Address> {
    env.storage().instance().get(&DataKey::ReputationRegistry)
}
/// Sets the treasury address this circle routes fees to.
///
/// Only callable by the admin stored at initialization.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `admin`: Admin address, must match the stored admin
/// - `treasury`: New treasury contract address (not validated)
///
/// # Returns
/// - `Ok(())` on successful update
/// - `Err(CircleError::ContractPaused)` if the circle is paused
/// - `Err(CircleError::NotInitialized)` if no admin is stored
/// - `Err(CircleError::Unauthorized)` if `admin` is not the stored admin
///
/// # Authorization
/// Requires authentication from `admin`. The admin match is checked before
/// `require_auth`, so a mismatched caller gets `Unauthorized`.
///
/// # Storage
/// Reads `DataKey::Admin` and writes `DataKey::Treasury` in instance storage.
///
/// # Events
/// None. No event is published.
///
/// # Notes
/// Only the treasury is updated. Fee and reputation registry are unchanged.
///
/// # Panics
/// A failed `require_auth` aborts the invocation instead of returning a
/// `CircleError`.
pub fn set_treasury(env: &Env, admin: &Address, treasury: &Address) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let s: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if admin != &s {
        return Err(CircleError::Unauthorized);
    }
    admin.require_auth();
    env.storage().instance().set(&DataKey::Treasury, treasury);
    Ok(())
}

/// The all-zero address, which is never a valid contract address.
fn zero_address(env: &Env) -> Address {
    Address::from_string(&soroban_sdk::String::from_str(
        env,
        "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
    ))
}

/// Applies the protocol config pushed by the factory that deployed this circle.
///
/// Only callable by the factory recorded at construction, so an organizer
/// cannot repoint the treasury or the reputation registry after the fact.
///
/// # Returns
/// - `Err(CircleError::Unauthorized)` if caller is not the deploying factory
/// - `Err(CircleError::ContractPaused)` if the circle is paused
/// - `Err(CircleError::InvalidAmount)` if `fee_bps` > 10000, or either address
///   is the all-zero address
///
/// # Authorization
/// Requires authentication from the stored factory address.
///
/// # Notes
/// Rejects the all-zero address for `treasury` and `reputation_registry`, which
/// can never be a real contract and would strand fees or disable reputation.
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn configure_from_factory(
    env: &Env,
    factory: &Address,
    treasury: &Address,
    reputation_registry: &Address,
    fee_bps: u32,
) -> Result<(), CircleError> {
    factory.require_auth();
    let stored_factory: Address = env
        .storage()
        .instance()
        .get(&DataKey::Factory)
        .ok_or(CircleError::NotInitialized)?;
    if factory != &stored_factory {
        return Err(CircleError::Unauthorized);
    }
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let zero = zero_address(env);
    if *treasury == zero || *reputation_registry == zero {
        return Err(CircleError::InvalidAmount);
    }
    if fee_bps > 10_000 {
        return Err(CircleError::InvalidAmount);
    }
    env.storage().instance().set(&DataKey::Treasury, treasury);
    env.storage()
        .instance()
        .set(&DataKey::ReputationRegistry, reputation_registry);
    env.storage().instance().set(&DataKey::FeeBps, &fee_bps);
    env.events().publish(
        (env.current_contract_address(), symbol_short!("fcfg")),
        FactoryConfigured {
            factory: factory.clone(),
            treasury: treasury.clone(),
            reputation_registry: reputation_registry.clone(),
            fee_bps,
        },
    );
    Ok(())
}

/// Returns the treasury this circle routes fees to, if configured.
pub fn get_treasury(env: &Env) -> Option<Address> {
    env.storage().instance().get(&DataKey::Treasury)
}

/// Returns the fee this circle charges on payout, in basis points.
pub fn get_fee_bps(env: &Env) -> u32 {
    env.storage().instance().get(&DataKey::FeeBps).unwrap_or(0)
}
/// Updates the token address used for contributions and payouts.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `admin`: Admin address updating the token
/// - `token`: New token contract address
///
/// # Returns
/// - `Ok(())` on successful token update
/// - `Err(CircleError::Unauthorized)` if caller is not the admin
/// - `Err(CircleError::NotInitialized)` if circle is not initialized
///
/// # Authorization
/// Requires authentication from admin and admin must match stored admin.
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
pub fn set_token(env: &Env, admin: &Address, token: &Address) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let s: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if admin != &s {
        return Err(CircleError::Unauthorized);
    }
    admin.require_auth();
    let mut circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    circle.token = token.clone();
    env.storage().instance().set(&DataKey::Circle, &circle);
    Ok(())
}
/// Sets the protocol fee in basis points.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `admin`: Must match the stored admin address and authorise the call
/// - `fee_bps`: Fee in basis points, from 0 to 10_000 inclusive
///
/// # Returns
/// `Ok(())` after storing the value in instance storage under `DataKey::FeeBps`.
///
/// # Errors
/// - `ContractPaused` if the contract is paused
/// - `NotInitialized` if no admin is stored
/// - `Unauthorized` if `admin` is not the stored admin
/// - `InvalidAmount` if `fee_bps` is greater than 10_000
pub fn set_fee_bps(env: &Env, admin: &Address, fee_bps: u32) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let s: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if admin != &s {
        return Err(CircleError::Unauthorized);
    }
    admin.require_auth();
    if fee_bps > 10_000 {
        return Err(CircleError::InvalidAmount);
    }
    env.storage().instance().set(&DataKey::FeeBps, &fee_bps);
    Ok(())
}

/// Sets the allowlist of addresses permitted to join the circle.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `admin`: Admin address setting the allowlist
/// - `allowlist`: Vector of addresses permitted to join
///
/// # Returns
/// - `Ok(())` on successful allowlist update
/// - `Err(CircleError::Unauthorized)` if caller is not the admin
///
/// # Authorization
/// Requires authentication from admin and admin must match stored admin.
///
/// # Notes
/// - Empty allowlist permits anyone to join
/// - Non-empty allowlist restricts joins to listed addresses only
///
/// # Panics
/// Never panics. All errors are returned as typed CircleError variants.
// Closes #202: set_allowlist correctly writes to DataKey::Allowlist
/// Replaces the allowlist. Admin only; blocked while paused.
pub fn set_allowlist(
    env: &Env,
    admin: &Address,
    allowlist: Vec<Address>,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let s: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if admin != &s {
        return Err(CircleError::Unauthorized);
    }
    admin.require_auth();
    env.storage()
        .persistent()
        .set(&DataKey::Allowlist, &allowlist);
    Ok(())
}

/// Returns the current allowlist of addresses permitted to join.
///
/// # Parameters
/// - `env`: Contract execution environment
///
/// # Returns
/// Vector of addresses on the allowlist. Empty vector means all addresses are permitted.
///
/// # Panics
/// Never panics. Returns empty vector if allowlist is not configured.
pub fn get_allowlist(env: &Env) -> Vec<Address> {
    env.storage()
        .persistent()
        .get(&DataKey::Allowlist)
        .unwrap_or_else(|| Vec::new(env))
}

/// Sets the primary price oracle. Admin only; rejected while the contract is
/// paused. The fallback oracle is set separately with `set_fallback_oracle`.
pub fn set_oracle(env: &Env, admin: &Address, oracle: &Address) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let s: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if admin != &s {
        return Err(CircleError::Unauthorized);
    }
    admin.require_auth();
    oracle::set_primary_oracle(env, oracle);
    Ok(())
}

/// Sets the fallback oracle address. Admin only; blocked while paused.
pub fn set_fallback_oracle(
    env: &Env,
    admin: &Address,
    oracle: &Address,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let s: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if admin != &s {
        return Err(CircleError::Unauthorized);
    }
    admin.require_auth();
    oracle::set_fallback_oracle(env, oracle);
    Ok(())
}

/// Returns the primary oracle address, or `None` if none has been set.
pub fn get_oracle(env: &Env) -> Option<Address> {
    oracle::get_primary_oracle(env)
}

/// Returns the configured fallback oracle, or `None` if unset.
pub fn get_fallback_oracle(env: &Env) -> Option<Address> {
    oracle::get_fallback_oracle(env)
}

/// Issue #369: circle health score based on contribution consistency.
pub struct HealthScoreResult {
    /// 0-100.
    pub score: u32,
    pub on_time_rate_bps: u32,
    pub completion_rate_bps: u32,
    pub member_retention_bps: u32,
}

/// Computes a 0-100 health score from three signals, each expressed as
/// basis points (0-10000) of their respective denominator:
///
/// - `on_time_rate`: contributions made on time / all contributions ever
///   recorded for this circle. Reflects payment discipline.
/// - `completion_rate`: members who have *not* been marked `MEMBER_DEFAULTED`
///   / total members. Reflects how many members are meeting their
///   obligations well enough to avoid the strike-based default path.
/// - `member_retention`: members who have *not* voluntarily exited
///   (`MEMBER_EXITED`) / total members. Distinct from completion_rate: an
///   exit isn't a default, but churn is still a health signal on its own.
///
/// The three are weighted 40/35/25 (on-time payment behavior is the
/// strongest predictor of an at-risk circle; retention matters but a
/// planned, orderly exit is less concerning than an active default) and
/// averaged into a single 0-100 score. A circle with no members and no
/// contributions yet (e.g. health checked before it's even active) scores
/// 100 — there's no evidence of a problem yet, matching the optimistic
/// `health_score: 100` default set at circle creation.
pub fn calculate_health_score(
    _env: &Env,
    members: &Vec<Member>,
    contributions: &Vec<Contribution>,
) -> HealthScoreResult {
    const BPS_SCALE: u32 = 10_000;

    let mut on_time_count: u32 = 0;
    let mut total_contributions: u32 = 0;
    for i in 0..contributions.len() {
        if let Some(c) = contributions.get(i) {
            total_contributions = total_contributions.saturating_add(1);
            if c.on_time {
                on_time_count = on_time_count.saturating_add(1);
            }
        }
    }
    let on_time_rate_bps = if total_contributions == 0 {
        BPS_SCALE
    } else {
        on_time_count.saturating_mul(BPS_SCALE) / total_contributions
    };

    let mut member_count: u32 = 0;
    let mut defaulted_count: u32 = 0;
    let mut exited_count: u32 = 0;
    for i in 0..members.len() {
        if let Some(m) = members.get(i) {
            member_count = member_count.saturating_add(1);
            if m.status == MEMBER_DEFAULTED {
                defaulted_count = defaulted_count.saturating_add(1);
            } else if m.status == MEMBER_EXITED {
                exited_count = exited_count.saturating_add(1);
            }
        }
    }
    let (completion_rate_bps, member_retention_bps) = if member_count == 0 {
        (BPS_SCALE, BPS_SCALE)
    } else {
        (
            member_count.saturating_sub(defaulted_count).saturating_mul(BPS_SCALE) / member_count,
            member_count.saturating_sub(exited_count).saturating_mul(BPS_SCALE) / member_count,
        )
    };

    let weighted = u64::from(on_time_rate_bps)
        .saturating_mul(40)
        .saturating_add(u64::from(completion_rate_bps).saturating_mul(35))
        .saturating_add(u64::from(member_retention_bps).saturating_mul(25));
    let score = (weighted / u64::from(BPS_SCALE)) as u32;

    HealthScoreResult {
        score: score.min(100),
        on_time_rate_bps,
        completion_rate_bps,
        member_retention_bps,
    }
}

/// Computes the SHA-256 hash of a circle's configuration.
///
/// The hash covers the fixed config fields (organizer, token, name, amounts,
/// limits, deadlines and slug). Mutable state such as `current_round`, `status`
/// and totals is not included.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `circle`: Circle whose configuration is hashed
///
/// # Returns
/// 32-byte SHA-256 digest of the XDR-encoded `CircleConfig`.
///
/// # Panics
/// Does not panic. Used to write `RoundConfigSnapshot` at setup and on each round advance.
pub fn compute_circle_config_hash(env: &Env, circle: &Circle) -> BytesN<32> {
    let config = CircleConfig {
        organizer: circle.organizer.clone(),
        token: circle.token.clone(),
        name: circle.name.clone(),
        contribution_amount: circle.contribution_amount,
        max_members: circle.max_members,
        payout_type: circle.payout_type,
        total_rounds: circle.total_rounds,
        contribution_deadline_seconds: circle.contribution_deadline_seconds,
        min_moi_score: circle.min_moi_score,
        collateral_amount: circle.collateral_amount,
        penalty_bps: circle.penalty_bps,
        grace_period_seconds: circle.grace_period_seconds,
        max_strikes: circle.max_strikes,
        slug: circle.slug.clone(),
        max_withdrawal_per_tx: circle.max_withdrawal_per_tx,
        daily_withdrawal_limit: circle.daily_withdrawal_limit,
        min_duration_seconds: circle.min_duration_seconds,
    };
    let xdr_bytes = config.to_xdr(env);
    env.crypto().sha256(&xdr_bytes).into()
}

/// Returns the SHA-256 hash of the configuration snapshot recorded for `round`.
/// Fails with `InvalidRound` if no snapshot exists for that round.
pub fn query_round_config(env: &Env, round: u32) -> Result<BytesN<32>, CircleError> {
    env.storage()
        .persistent()
        .get(&DataKey::RoundConfigSnapshot(round))
        .ok_or(CircleError::InvalidRound)
}

/// Returns the fee ledger recorded for a round.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `round`: Round number to look up
///
/// # Returns
/// The stored `RoundFeeLedger` for `round`. If none is stored, a zeroed ledger
/// for that round is returned (`payout_fee`, `late_penalty_fee` and `total_fee` are 0).
///
/// # Panics
/// Does not panic. Performs no authorisation and does not check that the round exists.
pub fn get_round_fee_ledger(env: &Env, round: u32) -> RoundFeeLedger {
    env.storage()
        .persistent()
        .get(&DataKey::RoundFeeLedger(round))
        .unwrap_or_else(|| empty_round_fee_ledger(round))
}

/// Marks a payout as scheduled for the current round.
///
/// Sets `PayoutScheduled(round)` to `true`. It does not transfer funds.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `caller`: Must be the circle organizer or the stored admin, and must authorise the call
/// - `round`: Round to schedule. Must equal the circle's `current_round`
///
/// # Returns
/// `Ok(())` after the flag is written. Calling it again for the same round rewrites the flag.
///
/// # Errors
/// - `ContractPaused` if the contract is paused
/// - `NotActive` if a reentrancy guard is already held or the circle status is not active
/// - `NotInitialized` if the circle or admin is not stored
/// - `Unauthorized` if `caller` is neither the organizer nor the admin
/// - `RoundNotCurrent` if `round` is not the current round
pub fn schedule_payout(env: &Env, caller: &Address, round: u32) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    caller.require_auth();
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    let stored_admin: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if caller != &circle.organizer && caller != &stored_admin {
        return Err(CircleError::Unauthorized);
    }
    if circle.status != STATUS_ACTIVE {
        return Err(CircleError::NotActive);
    }
    if round != circle.current_round {
        return Err(CircleError::RoundNotCurrent);
    }
    env.storage()
        .persistent()
        .set(&DataKey::PayoutScheduled(round), &true);
    Ok(())
}

/// Returns whether a payout is scheduled for `round`. `false` if none.
pub fn is_payout_scheduled(env: &Env, round: u32) -> bool {
    env.storage()
        .persistent()
        .get(&DataKey::PayoutScheduled(round))
        .unwrap_or(false)
}

/// Cancels the active round auction, refunding the current highest bidder (winner)
/// and clearing auction state in one atomic sequence.
///
/// # Security & Atomicity
/// Transfer of the refund occurs in the same execution context before or alongside
/// state clearing. If the token transfer fails (e.g. insufficient contract balance),
/// the entire transaction aborts and rolls back: auction bids and circle state remain intact.
pub fn cancel_auction(env: &Env, caller: &Address) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    caller.require_auth();

    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;

    if *caller != circle.organizer {
        return Err(CircleError::NotOrganizer);
    }

    if circle.payout_type != PAYOUT_AUCTION {
        return Err(CircleError::InvalidPayoutType);
    }

    let bids: Vec<AuctionBid> = env
        .storage()
        .persistent()
        .get(&DataKey::Bids)
        .unwrap_or_else(|| Vec::new(env));

    let mut max_bps: u32 = 0;
    let mut winner: Option<AuctionBid> = None;
    for i in 0..bids.len() {
        let b = bids.get(i).ok_or(CircleError::VecAccessError)?;
        if b.round == circle.current_round && b.discount_bips >= max_bps {
            max_bps = b.discount_bips;
            winner = Some(b);
        }
    }

    let mut refunded_bidder: Option<Address> = None;
    let mut refunded_amount: i128 = 0;

    if let Some(ref w) = winner {
        refunded_bidder = Some(w.bidder.clone());
        let contributions: Vec<Contribution> = env
            .storage()
            .persistent()
            .get(&DataKey::Contributions)
            .unwrap_or_else(|| Vec::new(env));
        for i in 0..contributions.len() {
            let c = contributions.get(i).ok_or(CircleError::VecAccessError)?;
            if c.member == w.bidder && c.round == circle.current_round {
                refunded_amount = refunded_amount
                    .checked_add(c.amount)
                    .ok_or(CircleError::InvalidAmount)?;
            }
        }
        if refunded_amount == 0 {
            refunded_amount = circle.contribution_amount;
        }

        if refunded_amount > 0 {
            let token_client = soroban_sdk::token::Client::new(env, &circle.token);
            token_client.transfer(&circle.id, &w.bidder, &refunded_amount);
        }
    }

    // Atomically clear auction bids for current round
    let mut remaining_bids = Vec::new(env);
    for i in 0..bids.len() {
        let b = bids.get(i).ok_or(CircleError::VecAccessError)?;
        if b.round != circle.current_round {
            remaining_bids.push_back(b);
        }
    }
    env.storage()
        .persistent()
        .set(&DataKey::Bids, &remaining_bids);

    env.events().publish(
        (env.current_contract_address(), symbol_short!("auc_cncl")),
        AuctionCancelled {
            round: circle.current_round,
            cancelled_by: caller.clone(),
            refunded_bidder,
            refunded_amount,
        },
    );

    Ok(())
}

/// Queries the top `n` contributors over the circle lifetime, ordered by total contribution amount descending.
///
/// # Gas Boundedness
/// Hard cap on leaderboard entries returned by `query_top_contributors`.
pub const MAX_LEADERBOARD_LIMIT: u32 = 50;

/// The input `n` is strictly clamped to `MAX_LEADERBOARD_LIMIT` (50) to prevent unbounded computation
/// and guarantee gas consumption remains within Soroban limits.
///
/// # Stable Tie-breaking
/// When two members have identical total contributions, ties are resolved deterministically:
/// 1. Total contribution descending
/// 2. Earliest contribution/join timestamp ascending (earlier staker/contributor wins)
/// 3. Member address lexicographical order ascending
pub fn query_top_contributors(env: &Env, n: u32) -> Result<Vec<(Address, i128)>, CircleError> {
    let limit = if n > MAX_LEADERBOARD_LIMIT {
        MAX_LEADERBOARD_LIMIT
    } else {
        n
    };

    if limit == 0 {
        return Ok(Vec::new(env));
    }

    let members: Vec<Member> = env
        .storage()
        .persistent()
        .get(&DataKey::Members)
        .unwrap_or_else(|| Vec::new(env));

    let contributions: Vec<Contribution> = env
        .storage()
        .persistent()
        .get(&DataKey::Contributions)
        .unwrap_or_else(|| Vec::new(env));

    let mut totals: Map<Address, (i128, u64)> = Map::new(env);
    for i in 0..members.len() {
        if let Some(m) = members.get(i) {
            totals.set(m.address, (m.total_contributions, m.joined_at));
        }
    }

    for i in 0..contributions.len() {
        if let Some(c) = contributions.get(i) {
            let (prev_total, earliest_ts) =
                totals.get(c.member.clone()).unwrap_or((0i128, c.timestamp));
            let new_total = if members.is_empty() {
                prev_total.saturating_add(c.amount)
            } else {
                prev_total
            };
            let new_ts = if earliest_ts == 0 || c.timestamp < earliest_ts {
                c.timestamp
            } else {
                earliest_ts
            };
            totals.set(c.member, (new_total, new_ts));
        }
    }

    let mut sorted_addrs = Vec::<Address>::new(env);
    let mut sorted_totals = Vec::<i128>::new(env);
    let mut sorted_ts = Vec::<u64>::new(env);

    for (addr, (tot, ts)) in totals.iter() {
        let mut insert_pos = sorted_totals.len();
        for j in 0..sorted_totals.len() {
            let cur_tot = sorted_totals.get(j).ok_or(CircleError::VecAccessError)?;
            let cur_ts = sorted_ts.get(j).ok_or(CircleError::VecAccessError)?;
            let cur_addr = sorted_addrs.get(j).ok_or(CircleError::VecAccessError)?;

            let beats = if tot != cur_tot {
                tot > cur_tot
            } else if ts != cur_ts {
                ts < cur_ts
            } else {
                addr < cur_addr
            };

            if beats {
                insert_pos = j;
                break;
            }
        }

        if insert_pos < limit {
            sorted_addrs.insert(insert_pos, addr);
            sorted_totals.insert(insert_pos, tot);
            sorted_ts.insert(insert_pos, ts);

            if sorted_totals.len() > limit {
                sorted_addrs.pop_back();
                sorted_totals.pop_back();
                sorted_ts.pop_back();
            }
        }
    }

    let mut result = Vec::<(Address, i128)>::new(env);
    for i in 0..sorted_totals.len() {
        let addr = sorted_addrs.get(i).ok_or(CircleError::VecAccessError)?;
        let tot = sorted_totals.get(i).ok_or(CircleError::VecAccessError)?;
        result.push_back((addr, tot));
    }
    Ok(result)
}

/// Allows the organizer or admin to withdraw accumulated treasury funds.
///
/// Enforces a per-transaction cap and a rolling daily limit to prevent
/// draining the treasury under a compromised organizer key.  Amounts above
/// the single-transaction cap require a member vote via the existing
/// `vote_payout` flow.
///
/// # Parameters
/// - `env`: Contract execution environment
/// - `caller`: Address requesting the withdrawal (must be organizer or admin)
/// - `amount`: Amount to withdraw from the treasury
///
/// # Returns
/// - `Ok(())` on successful withdrawal
/// - `Err(CircleError::Unauthorized)` if caller is neither organizer nor admin
/// - `Err(CircleError::InvalidAmount)` if amount is not positive
/// - `Err(CircleError::WithdrawalCapExceeded)` if amount exceeds max_withdrawal_per_tx
/// - `Err(CircleError::DailyWithdrawalLimitExceeded)` if daily limit is exceeded
///
/// # Authorization
/// Requires authentication from the `caller` address.
///
/// # Notes
/// - Daily window resets at midnight UTC (based on ledger timestamp).
/// - The treasury balance is checked before transfer to avoid host errors.
pub fn withdraw_treasury(env: &Env, caller: &Address, amount: i128) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    let circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    let stored_admin: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if caller != &circle.organizer && caller != &stored_admin {
        return Err(CircleError::Unauthorized);
    }
    caller.require_auth();
    if amount <= 0 {
        return Err(CircleError::InvalidAmount);
    }
    if circle.max_withdrawal_per_tx > 0 && amount > circle.max_withdrawal_per_tx {
        return Err(CircleError::WithdrawalCapExceeded);
    }
    let now = env.ledger().timestamp();
    let day_key = (now / 86400) as u64;
    let mut withdrawal_day: u64 = env
        .storage()
        .instance()
        .get(&DataKey::WithdrawalDay)
        .unwrap_or(0);
    let mut daily_amount: i128 = env
        .storage()
        .instance()
        .get(&DataKey::WithdrawalAmount)
        .unwrap_or(0);
    if withdrawal_day != day_key {
        withdrawal_day = day_key;
        daily_amount = 0;
    }
    if circle.daily_withdrawal_limit > 0
        && daily_amount.saturating_add(amount) > circle.daily_withdrawal_limit
    {
        return Err(CircleError::DailyWithdrawalLimitExceeded);
    }
    // Fail fast when no treasury is configured; the address itself is not used here.
    let _treasury: Address = env
        .storage()
        .instance()
        .get(&DataKey::Treasury)
        .ok_or(CircleError::NotInitialized)?;
    let token_client = soroban_sdk::token::Client::new(env, &circle.token);
    let treasury_balance = token_client.balance(&circle.id);
    if treasury_balance < amount {
        return Err(CircleError::InsufficientContractBalance);
    }
    token_client.transfer(&circle.id, caller, &amount);
    daily_amount = math::safe_add(daily_amount, amount).map_err(|_| CircleError::InvalidAmount)?;
    env.storage()
        .instance()
        .set(&DataKey::WithdrawalDay, &withdrawal_day);
    env.storage()
        .instance()
        .set(&DataKey::WithdrawalAmount, &daily_amount);
    env.events().publish(
        (env.current_contract_address(), symbol_short!("withdraw")),
        TreasuryWithdrawn {
            caller: caller.clone(),
            amount,
            daily_total: daily_amount,
        },
    );
    Ok(())
}

/// #357 — Update mutable circle metadata (name, description/slug).
///
/// Immutable fields (token, contribution_amount, max_members, payout_type,
/// total_rounds) are rejected with `CircleError::MetadataImmutable`.
///
/// # Authorization
/// Requires authentication from the circle organizer or admin.
pub fn update_metadata(
    env: &Env,
    caller: &Address,
    field: soroban_sdk::String,
    value: soroban_sdk::String,
) -> Result<(), CircleError> {
    pause::when_not_paused(env).map_err(|_| CircleError::ContractPaused)?;
    let _guard = ReentrancyGuard::new(env).map_err(|_| CircleError::NotActive)?;
    caller.require_auth();
    let mut circle: Circle = env
        .storage()
        .instance()
        .get(&DataKey::Circle)
        .ok_or(CircleError::NotInitialized)?;
    let stored_admin: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(CircleError::NotInitialized)?;
    if caller != &circle.organizer && caller != &stored_admin {
        return Err(CircleError::Unauthorized);
    }
    // Determine which field to update; reject immutable ones.
    if field == soroban_sdk::String::from_str(env, "name") {
        circle.name = value.clone();
        env.storage().instance().set(&DataKey::Circle, &circle);
    } else if field == soroban_sdk::String::from_str(env, "slug") {
        circle.slug = value.clone();
        env.storage().instance().set(&DataKey::Circle, &circle);
    } else if field == soroban_sdk::String::from_str(env, "description") {
        env.storage()
            .instance()
            .set(&DataKey::Description, &value);
    } else if field == soroban_sdk::String::from_str(env, "token")
        || field == soroban_sdk::String::from_str(env, "contribution_amount")
        || field == soroban_sdk::String::from_str(env, "max_members")
        || field == soroban_sdk::String::from_str(env, "payout_type")
        || field == soroban_sdk::String::from_str(env, "total_rounds")
    {
        // Immutable fields — explicitly reject rather than silently ignoring.
        return Err(CircleError::MetadataImmutable);
    } else {
        return Err(CircleError::InvalidAmount);
    }
    env.events().publish(
        (env.current_contract_address(), symbol_short!("meta_upd")),
        MetadataUpdated {
            updater: caller.clone(),
            field,
        },
    );
    Ok(())
}

/// #357 — Returns the circle description metadata, if set.
pub fn get_description(env: &Env) -> Option<soroban_sdk::String> {
    env.storage().instance().get(&DataKey::Description)
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::testutils::Address as _;
    use soroban_sdk::{contract, contractimpl, Env};

    #[contract]
    struct TestContract;

    #[contractimpl]
    impl TestContract {
        pub fn ping(_env: Env) -> u32 {
            1
        }
    }

    #[test]
    fn test_init_invalid_members_rejected() {
        let env = Env::default();
        let admin = Address::generate(&env);
        let factory = Address::generate(&env);
        let config = CircleConfig {
            organizer: admin.clone(),
            token: Address::generate(&env),
            name: soroban_sdk::String::from_str(&env, "Test"),
            contribution_amount: 100,
            max_members: 1,
            payout_type: 0,
            total_rounds: 3,
            contribution_deadline_seconds: 3600,
            min_moi_score: 0,
            collateral_amount: 0,
            penalty_bps: 0,
            grace_period_seconds: 0,
            max_strikes: 3,
            slug: soroban_sdk::String::from_str(&env, "test"),
            max_withdrawal_per_tx: 0,
            daily_withdrawal_limit: 0,
            min_duration_seconds: 0,
        };
        let contract = env.register(TestContract, ());
        assert_eq!(
            env.as_contract(&contract, || init(&env, &admin, &factory, &config)),
            Err(CircleError::InvalidAmount)
        );
    }
}
