### Git Branch & Commit

* **Branch:** `docs/835-testnet-deploy-verification-checklist`
* **Commit:** `docs(contracts): add testnet deployment and verification checklist (#835)`
* **PR Body Note:** `Closes #835`

### End-to-End Testnet Workflow (`docs/testnet-deploy.md`)

1. **Preflight & identity check**
Confirm your Stellar CLI identity is funded on testnet and `networkPassphrase` matches the target RPC before building:
```bash
stellar keys address deployer
stellar keys fund deployer --network testnet

```


2. **Build & optimize WASM (`make optimize`)**
Produce deterministic, size-reduced WASM artifacts under `target/wasm32-unknown-unknown/release/` (and confirm reproducibility matches the `#832` hash check):
```bash
make optimize
sha256sum target/wasm32-unknown-unknown/release/*.wasm

```


3. **Deploy to testnet (`make deploy-testnet`)**
Deploy contracts with your deployer identity and capture the emitted `C...` contract IDs (and deployment tx hashes):
```bash
make deploy-testnet

```


If your `Makefile` writes a manifest (e.g., `deployments/testnet.json`), archive it with the commit SHA and deployer address for auditability.
4. **Verify deployed contract IDs on-chain**
Confirm bytecode exists on testnet, inspect the uploaded WASM hash, and run a read-only smoke call (such as `version` or `admin`) against each `C...` ID:
```bash
stellar contract fetch --id "$CONTRACT_ID" --network testnet --out-file /tmp/fetched.wasm
sha256sum /tmp/fetched.wasm

stellar contract invoke \
  --id "$CONTRACT_ID" \
  --source deployer \
  --network testnet \
  -- admin

```



### Frontend & Backend ID Update Checklist

### Common Pitfalls

* **Stale `.env` / cached bindings:** Regenerate TypeScript/client bindings after ID rotation so UI calls do not hit a prior testnet deployment.
* **Ledger TTL / rent:** If a newly fetched contract fails simulation immediately, check instance/code TTL bumps and re-verify RPC `networkPassphrase` alignment.