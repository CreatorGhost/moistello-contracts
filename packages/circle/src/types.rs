use soroban_sdk::{contracterror, contracttype, Address, BytesN, String};
pub const PAYOUT_RANDOM: u32 = 0;
pub const PAYOUT_FIXED: u32 = 1;
pub const PAYOUT_AUCTION: u32 = 2;
pub const PAYOUT_VOTE: u32 = 3;
pub const STATUS_PENDING: u32 = 0;
pub const STATUS_ACTIVE: u32 = 1;
pub const STATUS_COMPLETED: u32 = 2;
pub const STATUS_CANCELLED: u32 = 3;
pub const STATUS_DISPUTED: u32 = 4;
pub const MEMBER_ACTIVE: u32 = 0;
pub const MEMBER_EXITED: u32 = 1;
pub const MEMBER_DEFAULTED: u32 = 2;
pub const RESOLVE_DISMISS: u32 = 1;
pub const RESOLVE_PENALIZE: u32 = 2;
pub const RESOLVE_FORCE_PAYOUT: u32 = 3;
pub const AUCTION_MODE_ENGLISH: u32 = 0;
pub const AUCTION_MODE_DUTCH: u32 = 1;
/// Issue #332: full-scale time weight, expressed in basis points (10_000 bps = 1.0x).
pub const TIME_WEIGHT_BPS_MAX: u64 = 10_000;
#[contracttype]
#[derive(Clone, Debug)]
pub struct PayoutFailed {
    pub recipient: Address,
    pub round: u32,
    pub amount: i128,
    pub reason_code: u32,
}
/// #351: emitted when a circle completes and all active members receive a
/// reputation graduation boost via the reputation registry.
#[contracttype]
#[derive(Clone, Debug)]
pub struct AuctionBid {
    pub bidder: Address,
    pub discount_bips: u32,
    pub round: u32,
    pub timestamp: u64,
    /// Tokens escrowed with the bid. Refunded to losing bidders in batches
    /// after the auction resolves (`refund_losing_bids`).
    pub deposit: i128,
}
/// Configuration for a Dutch-style auction on `round`: `discount_bips` starts at
/// `start_bips` at `start_ledger` and decays by `decay_bips_per_ledger` per elapsed
/// ledger down to a floor of `floor_bips`. The first bid clears at whatever the
/// current decayed price is. If no bid lands within `expiry_ledgers` of
/// `start_ledger`, the auction is expired and must be reconfigured.
#[contracttype]
#[derive(Clone, Debug)]
pub struct DutchAuctionConfig {
    pub round: u32,
    pub start_bips: u32,
    pub floor_bips: u32,
    pub decay_bips_per_ledger: u32,
    pub start_ledger: u32,
    pub expiry_ledgers: u32,
    pub resolved: bool,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct VoteEntry {
    pub voter: Address,
    pub vote_for: Address,
    pub round: u32,
    pub timestamp: u64,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct DisputeEntry {
    pub raised_by: Address,
    pub evidence_hash: BytesN<32>,
    pub raised_at: u64,
    pub resolved_at: u64,
    pub resolution: u32,
    pub resolved_by: Address,
}
#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    Circle,
    Admin,
    Factory,
    Members,
    Contributions,
    Payouts,
    Bids,
    Votes,
    Dispute,
    FeeBps,
    Treasury,
    Allowlist,
    Token,
    Referrals,
    Streaks,
    ReputationRegistry,
    OracleContract,
    FallbackOracle,
    RoundConfigSnapshot(u32),
    PayoutScheduled(u32),
    DutchAuction(u32),
    RoundFeeLedger(u32),
    /// Winner of a resolved English auction for this round. Presence means
    /// losing-bid refunds may begin.
    AuctionWinner(u32),
    /// Issue #326: O(1) `(member, round) -> contributed` uniqueness index used
    /// to reject a second contribution for the same round before any transfer
    /// happens. It is a derived index over `Contributions` and is rebuilt
    /// lazily on first write if it is missing (documented migration path).
    ContributionIndex,
}
pub use common::types::ErrorEnvelope;
#[contracterror]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CircleError {
    NotInitialized = 1,
    NotActive = 2,
    CircleFull = 3,
    AlreadyMember = 4,
    NotMember = 5,
    InsufficientMoiScore = 6,
    RoundNotCurrent = 7,
    InvalidAmount = 8,
    PaymentDeadlinePassed = 9,
    MaxStrikesReached = 10,
    NotOrganizer = 11,
    ContractPaused = 12,
    InvalidInviteCode = 13,
    AuctionAlreadyResolved = 14,
    VoteQuorumNotMet = 15,
    AlreadyContributed = 16,
    AlreadyVoted = 17,
    AlreadyBidded = 18,
    PayoutAlreadyExecuted = 19,
    InvalidPayoutType = 20,
    InvalidRound = 21,
    ContributionMismatch = 22,
    CircleNotFull = 23,
    NotEnoughVotes = 24,
    DisputeAlreadyRaised = 25,
    NoActiveDispute = 26,
    Unauthorized = 27,
    InvalidBid = 28,
    InvalidMemberStatus = 29,
    EmptyPayoutOrder = 30,
    CircleSizeExceedsTier = 31,
    ContributionExceedsTier = 32,
    VecAccessError = 33,
    AllowlistNotPermitted = 34,
    InsufficientContractBalance = 35,
    SelfReferral = 36,
    OracleUnavailable = 37,
    NotImplemented = 38,
    ZeroPayoutAmount = 39,
    PayoutAlreadyScheduled = 59,
    DutchAuctionNotConfigured = 60,
    DutchAuctionExpired = 61,
    InvalidDutchConfig = 62,
    /// Losing-bid refunds were requested before the auction winner was recorded.
    AuctionNotResolved = 63,
    /// Issue #340: a dispute was raised (or a resolution was attempted) without
    /// a non-zero evidence commitment. An all-zero hash is not a commitment to
    /// any evidence and is rejected rather than treated as "no evidence".
    EvidenceRequired = 64,
    /// Issue #340: the supplied evidence preimage does not hash to the
    /// commitment stored on the dispute.
    EvidenceMismatch = 65,
}

impl CircleError {
    pub fn to_envelope(
        &self,
        env: &soroban_sdk::Env,
        details: &str,
        request_id: u64,
    ) -> ErrorEnvelope {
        let (code, msg) = match self {
            CircleError::NotInitialized => (1, "Circle not initialized"),
            CircleError::NotActive => (2, "Circle not active"),
            CircleError::CircleFull => (3, "Circle is full"),
            CircleError::AlreadyMember => (4, "Already a member"),
            CircleError::NotMember => (5, "Not a member"),
            CircleError::InsufficientMoiScore => (6, "Insufficient MoiScore"),
            CircleError::RoundNotCurrent => (7, "Round not current"),
            CircleError::InvalidAmount => (8, "Invalid amount"),
            CircleError::PaymentDeadlinePassed => (9, "Payment deadline passed"),
            CircleError::MaxStrikesReached => (10, "Max strikes reached"),
            CircleError::NotOrganizer => (11, "Not organizer"),
            CircleError::ContractPaused => (12, "Contract paused"),
            CircleError::InvalidInviteCode => (13, "Invalid invite code"),
            CircleError::AuctionAlreadyResolved => (14, "Auction already resolved"),
            CircleError::VoteQuorumNotMet => (15, "Vote quorum not met"),
            CircleError::AlreadyContributed => (16, "Already contributed"),
            CircleError::AlreadyVoted => (17, "Already voted"),
            CircleError::AlreadyBidded => (18, "Already placed bid"),
            CircleError::PayoutAlreadyExecuted => (19, "Payout already executed"),
            CircleError::InvalidPayoutType => (20, "Invalid payout type"),
            CircleError::InvalidRound => (21, "Invalid round"),
            CircleError::ContributionMismatch => (22, "Contribution mismatch"),
            CircleError::CircleNotFull => (23, "Circle not full"),
            CircleError::NotEnoughVotes => (24, "Not enough votes"),
            CircleError::DisputeAlreadyRaised => (25, "Dispute already raised"),
            CircleError::NoActiveDispute => (26, "No active dispute"),
            CircleError::Unauthorized => (27, "Unauthorized"),
            CircleError::InvalidBid => (28, "Invalid bid"),
            CircleError::InvalidMemberStatus => (29, "Invalid member status"),
            CircleError::EmptyPayoutOrder => (30, "Empty payout order"),
            CircleError::CircleSizeExceedsTier => (31, "Circle size exceeds tier"),
            CircleError::ContributionExceedsTier => (32, "Contribution exceeds tier"),
            CircleError::VecAccessError => (33, "Vector access error"),
            CircleError::AllowlistNotPermitted => (34, "Allowlist not permitted"),
            CircleError::InsufficientContractBalance => (35, "Insufficient contract balance"),
            CircleError::SelfReferral => (36, "Self referral not allowed"),
            CircleError::OracleUnavailable => (37, "Oracle unavailable"),
            CircleError::NotImplemented => (38, "Not implemented"),
            CircleError::ZeroPayoutAmount => (39, "Zero payout amount"),
            CircleError::PayoutAlreadyScheduled => (59, "Payout already scheduled"),
            CircleError::DutchAuctionNotConfigured => (60, "Dutch auction not configured"),
            CircleError::DutchAuctionExpired => (61, "Dutch auction expired"),
            CircleError::InvalidDutchConfig => (62, "Invalid Dutch auction config"),
            CircleError::AuctionNotResolved => (63, "Auction not resolved"),
            CircleError::EvidenceRequired => (64, "Dispute evidence required"),
            CircleError::EvidenceMismatch => (65, "Dispute evidence hash mismatch"),
        };
        ErrorEnvelope::new(env, code, msg, details, request_id)
    }

    pub fn from_code(code: u32) -> Option<Self> {
        match code {
            1 => Some(CircleError::NotInitialized),
            2 => Some(CircleError::NotActive),
            3 => Some(CircleError::CircleFull),
            4 => Some(CircleError::AlreadyMember),
            5 => Some(CircleError::NotMember),
            6 => Some(CircleError::InsufficientMoiScore),
            7 => Some(CircleError::RoundNotCurrent),
            8 => Some(CircleError::InvalidAmount),
            9 => Some(CircleError::PaymentDeadlinePassed),
            10 => Some(CircleError::MaxStrikesReached),
            11 => Some(CircleError::NotOrganizer),
            12 => Some(CircleError::ContractPaused),
            13 => Some(CircleError::InvalidInviteCode),
            14 => Some(CircleError::AuctionAlreadyResolved),
            15 => Some(CircleError::VoteQuorumNotMet),
            16 => Some(CircleError::AlreadyContributed),
            17 => Some(CircleError::AlreadyVoted),
            18 => Some(CircleError::AlreadyBidded),
            19 => Some(CircleError::PayoutAlreadyExecuted),
            20 => Some(CircleError::InvalidPayoutType),
            21 => Some(CircleError::InvalidRound),
            22 => Some(CircleError::ContributionMismatch),
            23 => Some(CircleError::CircleNotFull),
            24 => Some(CircleError::NotEnoughVotes),
            25 => Some(CircleError::DisputeAlreadyRaised),
            26 => Some(CircleError::NoActiveDispute),
            27 => Some(CircleError::Unauthorized),
            28 => Some(CircleError::InvalidBid),
            29 => Some(CircleError::InvalidMemberStatus),
            30 => Some(CircleError::EmptyPayoutOrder),
            31 => Some(CircleError::CircleSizeExceedsTier),
            32 => Some(CircleError::ContributionExceedsTier),
            33 => Some(CircleError::VecAccessError),
            34 => Some(CircleError::AllowlistNotPermitted),
            35 => Some(CircleError::InsufficientContractBalance),
            36 => Some(CircleError::SelfReferral),
            37 => Some(CircleError::OracleUnavailable),
            38 => Some(CircleError::NotImplemented),
            39 => Some(CircleError::ZeroPayoutAmount),
            59 => Some(CircleError::PayoutAlreadyScheduled),
            60 => Some(CircleError::DutchAuctionNotConfigured),
            61 => Some(CircleError::DutchAuctionExpired),
            62 => Some(CircleError::InvalidDutchConfig),
            63 => Some(CircleError::AuctionNotResolved),
            64 => Some(CircleError::EvidenceRequired),
            65 => Some(CircleError::EvidenceMismatch),
            _ => None,
        }
    }
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct MemberJoined {
    pub member: Address,
    pub position: u32,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct ContributionRecorded {
    pub member: Address,
    pub round: u32,
    pub amount: i128,
    pub on_time: bool,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct PayoutExecuted {
    pub recipient: Address,
    pub round: u32,
    pub amount: i128,
    pub fee: i128,
    pub payout_type: u32,
}
/// Issue #369: emitted whenever the circle's health score is recomputed
/// (currently: after every trigger_payout). `on_time_rate`, `completion_rate`,
/// and `member_retention` are basis points (0-10000) so off-chain consumers
/// don't need to guess a fixed-point scale.
#[contracttype]
#[derive(Clone, Debug)]
pub struct CircleHealthUpdated {
    pub health_score: u32,
    pub on_time_rate_bps: u32,
    pub completion_rate_bps: u32,
    pub member_retention_bps: u32,
    pub round: u32,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct MemberExited {
    pub member: Address,
    pub penalty: i128,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct MemberDefaulted {
    pub member: Address,
    pub strikes: u32,
}
#[contracttype]
#[derive(Clone, Debug, Default)]
pub struct CircleCompleted {
    pub total_payouts: i128,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct CircleCancelled {
    pub circle_id: Address,
    pub member_count: u32,
    pub total_payouts: i128,
    pub boost_applied: bool,
}
/// #357: emitted when the organizer successfully updates mutable circle metadata.
#[contracttype]
#[derive(Clone, Debug)]
pub struct DisputeRaised {
    pub member: Address,
    pub evidence_hash: BytesN<32>,
}
/// Issue #340: emitted by `verify_evidence` each time a candidate preimage is
/// hashed and compared against the dispute's on-chain commitment, so the
/// verification trail is auditable off-chain.
#[contracttype]
#[derive(Clone, Debug)]
pub struct EvidenceVerified {
    pub raised_by: Address,
    pub evidence_hash: BytesN<32>,
    pub verified: bool,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct AuctionBidPlaced {
    pub bidder: Address,
    pub discount_bips: u32,
    pub round: u32,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct AuctionLoserRefunded {
    pub bidder: Address,
    pub round: u32,
    pub amount: i128,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct VoteCast {
    pub voter: Address,
    pub vote_for: Address,
    pub round: u32,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct ReferralRegistered {
    pub referrer: Address,
    pub referred: Address,
    pub bonus_pct: u32,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct OracleFallbackUsed {
    pub round: u32,
    pub primary_oracle: Address,
    pub fallback_oracle: Address,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct LatePenaltyApplied {
    pub member: Address,
    pub round: u32,
    pub penalty: i128,
}
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum PayoutType {
    Random = 0,
    Fixed = 1,
    Auction = 2,
    Vote = 3,
}
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum CircleStatus {
    Pending = 0,
    Active = 1,
    Completed = 2,
    Cancelled = 3,
    Disputed = 4,
}
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum MemberStatus {
    Active = 0,
    Exited = 1,
    Defaulted = 2,
}
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum DisputeResolution {
    Dismiss = 1,
    Penalize = 2,
    ForcePayout = 3,
    Refund = 4,
}
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum CircleFrequency {
    Daily = 0,
    Weekly = 1,
    Biweekly = 2,
    Monthly = 3,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct Referral {
    pub referrer: Address,
    pub referred: Address,
    pub bonus_pct: u32,
    pub timestamp: u64,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct Streak {
    pub member: Address,
    pub current_streak: u32,
    pub longest_streak: u32,
    pub last_round: u32,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct LatePenaltyApplied {
    pub member: Address,
    pub round: u32,
    pub penalty: i128,
}
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum PayoutType {
    Random = 0,
    Fixed = 1,
    Auction = 2,
    Vote = 3,
}
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum CircleStatus {
    Pending = 0,
    Active = 1,
    Completed = 2,
    Cancelled = 3,
    Disputed = 4,
}
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum MemberStatus {
    Active = 0,
    Exited = 1,
    Defaulted = 2,
}
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum DisputeResolution {
    Dismiss = 1,
    Penalize = 2,
    ForcePayout = 3,
    Refund = 4,
}
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum CircleFrequency {
    Daily = 0,
    Weekly = 1,
    Biweekly = 2,
    Monthly = 3,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct Referral {
    pub referrer: Address,
    pub referred: Address,
    pub bonus_pct: u32,
    pub timestamp: u64,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct Streak {
    pub member: Address,
    pub current_streak: u32,
    pub longest_streak: u32,
    pub last_round: u32,
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct AuctionCancelled {
    pub round: u32,
    pub cancelled_by: Address,
    pub refunded_bidder: Option<Address>,
    pub refunded_amount: i128,
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct TreasuryWithdrawn {
    pub caller: Address,
    pub amount: i128,
    pub daily_total: i128,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_circle_error_mappings() {
        assert_eq!(CircleError::NotInitialized as u32, 1);
        assert_eq!(CircleError::NotActive as u32, 2);
        assert_eq!(CircleError::CircleFull as u32, 3);
        assert_eq!(CircleError::AlreadyMember as u32, 4);
    }

    #[test]
    fn test_circle_status_variants() {
        let active = CircleStatus::Active;
        let pending = CircleStatus::Pending;
        assert_ne!(active, pending);
    }
}
