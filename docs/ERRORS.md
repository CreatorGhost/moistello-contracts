# Contract Error Response Envelope Specification

This document specifies the standard error response envelope for Moistello contracts, simplifying client-side and frontend error parsing across all contract endpoints.

## Error Envelope Schema

All contract errors map deterministically to the standard `ErrorEnvelope`:

```rust
pub struct ErrorEnvelope {
    pub code: u32,
    pub message: String,
    pub details: String,
    pub request_id: u64,
}
```

### Fields

- `code`: The unique numeric error code identifying the failure variant.
- `message`: Canonical human-readable description of the error code.
- `details`: Context-specific error detail (e.g. invalid parameter description, member address, bounds).
- `request_id`: Client-supplied correlation identifier or nonce for tracing and deduplication.

---

## Circle Error Code Mapping

| Code | Variant | Description |
|---|---|---|
| 1 | `NotInitialized` | Contract has not been initialized |
| 2 | `NotActive` | Circle status is not active or action requires active state |
| 3 | `CircleFull` | Maximum member capacity reached |
| 4 | `AlreadyMember` | Member address has already joined the circle |
| 5 | `NotMember` | Address is not an active circle member |
| 6 | `InsufficientMoiScore` | Member MOI reputation score does not meet minimum tier |
| 7 | `RoundNotCurrent` | Specified round does not match contract's current round |
| 8 | `InvalidAmount` | Supplied amount or configuration parameter is out of bounds |
| 9 | `PaymentDeadlinePassed` | Contribution deadline for the round has expired |
| 10 | `MaxStrikesReached` | Member reached maximum allowed default strikes |
| 11 | `NotOrganizer` | Caller is not the registered circle organizer |
| 12 | `ContractPaused` | Contract is currently paused by admin |
| 13 | `InvalidInviteCode` | Supplied invitation code is invalid or expired |
| 14 | `AuctionAlreadyResolved` | Auction payout for this round was already settled |
| 15 | `VoteQuorumNotMet` | Required voting quorum has not been reached |
| 16 | `AlreadyContributed` | Member has already contributed for this round |
| 17 | `AlreadyVoted` | Member has already cast a vote for this round |
| 18 | `AlreadyBidded` | Member has already submitted a bid for this round |
| 19 | `PayoutAlreadyExecuted` | Payout for this round has already been executed |
| 20 | `InvalidPayoutType` | Unknown or unsupported payout strategy |
| 21 | `InvalidRound` | Round index out of range or unrecorded historical round |
| 22 | `ContributionMismatch` | Supplied amount does not equal configured contribution amount |
| 23 | `CircleNotFull` | Circle cannot start until max_members capacity is met |
| 24 | `NotEnoughVotes` | Vote tally insufficient to determine winner |
| 25 | `DisputeAlreadyRaised` | Active dispute is already pending for this circle |
| 26 | `NoActiveDispute` | No open dispute exists to resolve or challenge |
| 27 | `Unauthorized` | Caller lacks permissions for the requested action |
| 28 | `InvalidBid` | Bid discount basis points invalid |
| 29 | `InvalidMemberStatus` | Member is exited, defaulted, or ineligible |
| 30 | `EmptyPayoutOrder` | Payout sequence is unpopulated |
| 31 | `CircleSizeExceedsTier` | Circle size exceeds organizer tier limit |
| 32 | `ContributionExceedsTier` | Contribution amount exceeds organizer tier limit |
| 33 | `VecAccessError` | Vector indexing or collection access error |
| 34 | `AllowlistNotPermitted` | Member is not in the private circle allowlist |
| 35 | `InsufficientContractBalance` | Contract token reserve insufficient for transfer |
| 36 | `SelfReferral` | Referrer cannot refer their own address |
| 37 | `OracleUnavailable` | Price/yield oracle did not respond |
| 38 | `NotImplemented` | Feature variant not implemented |
| 39 | `ZeroPayoutAmount` | Net payout calculates to zero or negative |
| 59 | `PayoutAlreadyScheduled` | Round payout scheduling has begun; contributions locked |

---

## Governance Token Error Code Mapping

| Code | Variant | Description |
|---|---|---|
| 1 | `NotInitialized` | Token contract not initialized |
| 2 | `Unauthorized` | Spender or caller unauthorized |
| 3 | `InsufficientBalance` | Account balance lower than transfer/burn amount |
| 4 | `InvalidAmount` | Amount must be strictly greater than zero |
| 5 | `Overflow` | Numeric addition overflow |
| 6 | `AllowanceExpired` | Spend allowance ledger expired |
| 7 | `AllowanceExceeded` | Transfer amount exceeds approved allowance |
| 8 | `NegativeAllowance` | Allowance cannot be negative |
| 9 | `NotAdmin` | Caller is not token admin |
| 10 | `ContractPaused` | Operations paused |
| 11 | `Underflow` | Numeric subtraction underflow |
| 12 | `Frozen` | Account is frozen by admin |
| 13 | `RecipientNotAllowlisted` | Transfer recipient is not on the allowlist while allowlist mode is on |
| 14 | `InvalidExpirationLedger` | Live allowance expiry ledger is in the past (SEP-41) |
| 16 | `CannotTransferToSelf` | Transfer, transfer_from, or mint to token contract address rejected |

---

## Client Integration

When invoking contract methods via Soroban RPC, contract error codes are returned in the simulation or invocation result as `Error(Contract, #code)`. Frontend clients should map these codes using `ErrorEnvelope`:

```typescript
export interface ErrorEnvelope {
  code: number;
  message: string;
  details: string;
  request_id: bigint;
}

export function parseContractError(errCode: number, details = "", requestId = 0n): ErrorEnvelope {
  const message = ERROR_CODE_MAP[errCode] ?? "Unknown contract error";
  return { code: errCode, message, details, request_id: requestId };
}
```

# Contract Error Codes & Recovery Guide

On Soroban, `#[contracterror]` enums serialize on-chain as numeric `u32` codes inside host errors (`Error::FromContractError(code)`). This guide maps every package range, variant, CLI/SDK decoding format, and recovery action so engineers, indexers, and support operators can diagnose failures without inspecting Rust source files.

## Allocation Policy

- **Range partitioning:** Each crate owns a disjoint `u32` slice so cross-contract calls, RPC diagnostics, and indexer logs never collide.
- **Immutability:** Never renumber or reuse a published numeric code. Deprecate obsolete variants in place and add new variants at the end of the package's slice.
- **Source of truth:** Keep numeric discriminants synchronized with `#[contracterror]` definitions and enforced by unit tests in each crate.

### Adding or retiring a variant safely

1. **Adding:** append the new variant at the end of the crate's range with the
   next unused discriminant. Never insert it between existing variants or
   reuse a gap — that would renumber nothing on-chain but would desync any
   client/indexer map that assumes contiguous codes.
2. **Retiring ("burning") a code:** delete the Rust variant but keep its
   number permanently reserved — never let a later variant reuse it. A real
   example already in this codebase: `governance-token`'s `TokenError` range
   jumps from `14` (`InvalidExpirationLedger`) straight to `16`
   (`CannotTransferToSelf`); `15` was a retired variant and stays burned.
3. **Client checklist when a variant changes:** (a) regenerate the Go
   `ClassifySorobanError` map in `MOISTELLO_FIXES.md`/backend config, (b) keep
   a `default:` fallback for unmapped codes so old clients degrade instead of
   panicking, (c) never treat an unmapped code as success.

## Package Error Tables

### `packages/common` (`1000–1999`)

Shared fixed-point arithmetic, bounds checking, and cryptographic validation helpers.

| Code | Variant | Meaning | Retryable? |
| :--- | :--- | :--- | :--- |
| `1001` | `MathOverflow` | Intermediate or final product/sum exceeded type bounds | No (rescale input) |
| `1002` | `DivisionByZero` | Denominator or fee basis divisor evaluated to zero | No (fix params) |
| `1003` | `InvalidPrecision` | Unsupported decimal scale or rounding mode | No (fix params) |
| `1004` | `InvalidSignature` | Ed25519 signature, domain passphrase, or nonce check failed | Yes (re-sign) |

### `packages/circle` (`2000–2999`)

ROSCA lifecycle, membership, and round-transition invariants.

| Code | Variant | Meaning | Retryable? |
| :--- | :--- | :--- | :--- |
| `2001` | `CircleNotFound` | Referenced circle ID does not exist in contract storage | No |
| `2002` | `InvalidState` | Action is invalid for the circle's current lifecycle phase | Conditional (re-read state) |
| `2003` | `MemberExists` | Account is already registered in the circle | No (idempotent check) |
| `2004` | `RoundMismatch` | Submitted round index does not match the active ledger round | Yes (sync round) |

### `packages/contributions` (`3000–3999`)

Deposit windows, minimum amounts, and token allowance enforcement.

| Code | Variant | Meaning | Retryable? |
| :--- | :--- | :--- | :--- |
| `3001` | `AlreadyContributed` | Member already fulfilled the current round's contribution | No (idempotent no-op) |
| `3002` | `AmountBelowMinimum` | Contribution amount is smaller than the circle floor | No (adjust amount) |
| `3003` | `WindowClosed` | Ledger timestamp/sequence is outside the deposit window | No (wait next round) |
| `3004` | `AllowanceInsufficient` | Token allowance granted to the contract is below required transfer | Yes (after approval) |

### `packages/payouts` (`4000–4999`)

Distribution claims, quorum checks, and recipient validation.

| Code | Variant | Meaning | Retryable? |
| :--- | :--- | :--- | :--- |
| `4001` | `NothingToClaim` | Caller or round has no undistributed balance available | No |
| `4002` | `AlreadyClaimed` | Payout for this round/recipient was already settled | No (terminal success) |
| `4003` | `QuorumNotMet` | Required vote or attestation threshold has not been reached | Yes (after quorum) |
| `4004` | `InvalidRecipient` | Destination address is unapproved or malformed | No |

### `packages/treasury` (`5000–5999`)

Protocol pauses, timelocks, fee caps, and circuit breakers.

| Code | Variant | Meaning | Retryable? |
| :--- | :--- | :--- | :--- |
| `5001` | `Paused` | Contract or subsystem is halted by governance | Yes (backoff / DLQ) |
| `5002` | `TimelockActive` | Operation attempted before timelock expiration | Yes (after ETA) |
| `5003` | `FeeCapExceeded` | Proposed fee exceeds configured basis-point ceiling | No |
| `5004` | `CircuitBreakerOpen` | Automated anomaly guard tripped; manual review required | No (escalate) |

### `packages/reputation` (`6000–6999`)

Score updates, bounds, and snapshot reconciliation.

| Code | Variant | Meaning | Retryable? |
| :--- | :--- | :--- | :--- |
| `6001` | `UnauthorizedUpdater` | Caller lacks permission to mutate reputation state | No |
| `6002` | `ScoreOutOfBounds` | Resulting score falls outside allowed `[min, max]` range | No |
| `6003` | `SnapshotConflict` | Epoch/root hash conflicts with previously committed snapshot | Conditional (re-index) |

## CLI & SDK Decoding Examples

### Stellar / Soroban CLI

Simulation and submission failures typically surface as `HostError: Error(Contract, #<CODE>)` or `Status(ContractError(<CODE>))`:

```bash
# Extract numeric contract error codes from simulation or tx logs
stellar contract invoke \
  --id "$CONTRACT_ID" \
  --source "$CALLER_ALIAS" \
  --network testnet \
  -- claim_payout --round 4 2>&1 \
  | grep -oE '(Contract, #|ContractError\()[0-9]+'