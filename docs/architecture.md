# Architecture

## Boundary

Soroban Sim wraps the Soroban simulator in a WASI Preview 2 component. It does **not** put a component boundary between the Soroban host and individual contracts.

```text
Browser UI
  -> TypeScript API + Web Worker
  -> Jco-transpiled WASI Preview 2 component
  -> soroban-simulation
  -> soroban-env-host
  -> soroban-wasmi
  -> existing wasm32v1-none contract bytes
```

Individual contracts stay normal Soroban core Wasm. The host loads contract code through the same Wasmi path used by native Soroban host execution.

## Crates and packages

- `crates/soroban-sim-core`: Rust simulation core. Owns in-memory snapshots, fixture construction, simulation call, and deterministic output encoding.
- `crates/soroban-sim-component`: WIT export wrapper for `wasm32-wasip2`.
- `crates/soroban-sim-facade`: the stellar-rpc and `fork_*` JSON-RPC methods over a network session, without a transport. `soroban-sim serve` and the component's `network-session` resource both use it.
- `crates/soroban-sim-cli`: the `soroban-sim` CLI (`session run`, `serve`). Its library is the engine for one host protocol; the binary (`src/main.rs`, `src/host.rs`) links two engines and picks one per run.
- `crates/soroban-sim-{core,facade,cli,component}-p30`: byte-for-byte copies of those crates' sources (`scripts/sync-protocol-twins.py`), built against the protocol-30 host. Cargo builds a package once per dependency graph, so a second host needs second packages.
- `packages/soroban-sim`: TypeScript package around the Jco output: the simulator driver, state providers, caches, and the network-session API (`src/session/`).
- `packages/web-demo`: Vite + Playwright browser demo: the workbench, the time-travel debugger, the wallet pre-submit flow and the network-session panel.

## Current WIT

`wit/simulator.wit` exports:

- `run-fixture() -> result<list<u8>, string>` for Milestone 0 proof.
- `simulate(request) -> result<outcome, string>` for host-function simulation.
- `simulate-transaction` and `simulate-trace`, the envelope and trace variants.
- `check-authorization(check-request) -> result<check-outcome, string>`: the typed enforcing check (below).
- the `network-session` interface: a `session` resource over a forked ledger that answers JSON-RPC and returns `needs-state` for base entries the caller has not provided ([`docs/browser-session.md`](browser-session.md)).

### The typed enforcing check

`check-authorization` takes a network passphrase, a `TransactionEnvelope` with exactly one `InvokeHostFunction` operation and its signed authorization entries, and the ledger to run against: protocol version, sequence number, close time, base reserve, present entries (with the network's `ConfigSetting` entries) and keys known to be absent. It runs the call in enforcing mode, so an entry a `require_auth` asks for has its signature checked by the host or by the account's own `__check_auth`, its expiration against the sequence number and its nonce against the ledger. Nothing is submitted and nothing stands in for a verifier. The host ignores an entry no `require_auth` asks for, and a contract can catch a failed authorization with `try_call` and still succeed, so success alone does not say an entry was verified. Its nonce does: the host consumes an entry's nonce when it authenticates the entry, and rolls that back with the call the authentication failed in. The answer is one of:

- `accepted`: the call succeeded and the run consumed every supplied entry's nonce, so each entry was verified by the host or by the account's own `__check_auth`, and none was rolled back;
- `refused(reason)`: the host's error, then each error the host or a contract reported on the way (`C…: Contract(1)`, `C…: WasmVm(InvalidAction): VM call trapped … verify`, `Auth(InvalidAction): Unauthorized function call for address C…`); or, for a call that succeeded without consuming a supplied entry's nonce, `unused-authorization-entry: the run did not consume the nonce of the entry of C… authorizing C….execute …`, naming the entry's address and root function, then any errors the run reported;
- `needs-state(keys)`: the call read keys the ledger neither held nor listed as absent. Fetch them and check again, as with `simulate`.

`Err` means the request cannot be checked: XDR that does not decode, an envelope that is not one `InvokeHostFunction` operation (fee-bump and v0 envelopes included), a muxed source, or a ledger at a protocol other than the component's host. An entry with source-account credentials is refused without running: the envelope's signatures authorize it, and the check does not verify those.

The run consumes the nonce of an entry it verified, whoever asked for it: an account's own entry, an entry for a delegated or G-address signer that an account's `__check_auth` asks for, or several entries for one address. It does not consume, and the check refuses as `unused-authorization-entry`:

- an entry no `require_auth` asked for;
- an entry whose authentication failed in a call a contract caught with `try_call`;
- the second of two entries that share an address and a nonce, since the host can consume only one of them.

The decision reads the run's ledger changes, not its diagnostics, which a contract can exhaust. Accepted says every entry was verified, not that the call used every sub-invocation an entry signs: as on the network, the host accepts a signed tree that authorizes more than the call asks for.

The caller supplies everything the call reads. To check an account's authorization of a call on a contract that exists on no network, put that contract's code and an instance entry at its address in `entries`; list the entry's nonce key (a temporary `ContractData` key `LedgerKeyNonce`) as absent to say it is unused. `crates/soroban-sim-component/src/check.rs` tests exactly this: a smart account whose passkey authorizes its own `execute` of a call on a do-nothing target, under both hosts.

The request carries XDR bytes for host function, source account, and ledger entries. Ledger context is a small WIT record because `LedgerInfo` is host-side context, not Stellar XDR.

`request` fields:

- `host-function-xdr` / `source-account-xdr`: stellar-xdr `HostFunction` and `AccountId` (transaction-envelope XDR is deferred past M1).
- `ledger-context`: host-side `LedgerInfo`.
- `ledger-entries`: entries the caller **knows are present**, each with an optional `live-until-ledger`. `ContractData` / `ContractCode` entries MUST carry a TTL or the host aborts. Any `ConfigSetting` entries live here too (see network config below).
- `known-absent-keys: list<list<u8>>`: `LedgerKey` XDR the caller has **proven absent**. These map to `Ok(None)` in the snapshot and are never re-emitted as needs-state, which is what stops the rerun loop from re-requesting a confirmed-absent key.
- `base-prng-seed`, `enable-diagnostics`: determinism + diagnostic-event toggle.

`outcome` is a variant:

- `complete(list<u8>)`: the deterministic SSIM-encoded result. A genuine contract failure is encoded **inline** here (not surfaced as an error).
- `needs-state(list<list<u8>>)`: `LedgerKey` XDR that were read while Unknown. The caller refetches them and reruns.

`result::err(string)` is reserved for real decode / infrastructure errors, never for missing state.

Network config is loaded from `ConfigSetting` ledger entries supplied through `ledger-entries` (via `NetworkConfig::load_from_snapshot`), so it is **not** a WIT field. There is no canonical `NetworkConfig` XDR to encode; config settings are ordinary fetchable state, so a missing one produces needs-state like any other key. The component sets `NetworkConfigSource::FromLedgerEntries`; the fixture / native complete-snapshot path uses an explicit fixture config to keep the golden stable.

## Fixture execution path

The M0 fixture:

1. builds `fixtures/contracts/add-i32` as `wasm32v1-none`;
2. stores the compiled contract bytes in `fixtures/contracts/add_i32.wasm`;
3. creates `ContractCode` and `ContractData` ledger entries in memory;
4. invokes `add(40, 2)` through `HostFunction::InvokeContract`;
5. runs `soroban-simulation::simulate_invoke_host_function_op`;
6. encodes invocation result, auth, events, diagnostics, transaction data, measurements, and modified entries into deterministic bytes;
7. compares native / Wasmtime / browser Worker SHA-256.

## State-loading model for Milestone 1

Snapshot lookups distinguish three states, supplied by the caller through the request:

- **present**: ledger entry plus actual TTL (`ledger-entries`);
- **absent**: proven absence (`known-absent-keys`), returned to the host as `Ok(None)`;
- **unknown**: neither supplied — a cache miss / not yet resolved.

`SnapshotSource::get` returns `Option<EntryWithLiveUntil>`, so `None` already means absent to the host. Unknown cannot be represented as `None`, so it is handled out of band.

`ThreeStateSnapshot` (in `crates/soroban-sim-core/src/snapshot.rs`) implements this:

1. A key in `ledger-entries` resolves to `Ok(Some(entry))`; a key in `known-absent-keys` resolves to `Ok(None)`.
2. Any other key follows `UnmappedPolicy`. The WIT `simulate` path uses `UnmappedPolicy::Unknown` (fail-closed): the key XDR is recorded into a `RefCell<BTreeSet<LedgerKey>>` buffer and `get` returns the **sentinel** error `(ScErrorType::Storage, ScErrorCode::ExceededLimit)`. The fixture / complete-snapshot path uses `UnmappedPolicy::Absent`, matching the old in-memory source and preserving the golden.
3. The sentinel is chosen because it is non-recoverable (a nested `try_call` cannot swallow it), is never produced by the env-host in recording mode, and survives error decoration unchanged.

**Needs-state classification is buffer-authoritative.** A `get` error does not surface as the outer `Result::Err` of `simulate_invoke_host_function_op`; the host's post-invocation footprint re-scan returns `Ok(result)` with `invoke_result = Err(sentinel)`. So after the call the core checks `probe.take_needed()` **first**: if the recorded-keys buffer is non-empty the outcome is `NeedsState(keys)`; otherwise it is `Complete` (a genuine contract failure is encoded inline in the Complete bytes). The buffer — written only by our `get` — is the sole needs-state trigger; `is_unknown_state_error` is only a debug aid.

Local protocol:

1. The snapshot source classifies each key `Present` / `Absent` / `Unknown` from the request.
2. On an Unknown lookup it records the ledger-key XDR and aborts with the sentinel.
3. The wrapper maps a non-empty recorded-key set to `outcome::needs-state(keys)` (LedgerKey XDR).
4. JavaScript fetches those keys asynchronously via RPC or another provider.
5. The response, including known absence, is persisted in IndexedDB under the exact context and fed back as `ledger-entries` / `known-absent-keys` on rerun.
6. Simulation reruns deterministically from the beginning; feeding refetched-absent keys as `known-absent-keys` guarantees they are not re-requested, so the loop terminates.

First implementation discovers one key per run (the sentinel aborts on the first Unknown read). Batching comes after correctness.

## Cache identity

Browser cache keys must include:

- network passphrase or network ID;
- ledger sequence;
- optional transaction hash / transaction position;
- ledger-key XDR hash;
- protocol version where needed.

The cache is **tri-state**: present entries (with their real TTL) and explicit absent markers are both stored. Caching absence is required — a confirmed-absent key must be feedable as `known-absent-keys` on rerun so it is never re-requested, otherwise the needs-state loop cannot terminate.

TTL must be preserved from source data. No synthetic `u32::MAX` TTL for transaction simulation.

## Browser model

The component runs in a dedicated Worker. Main-thread API should:

- create/terminate worker;
- pass explicit ledger context and deterministic seed;
- enforce iteration and input limits;
- support cancellation via Worker termination;
- never hold secret keys or request signatures.

## Non-goals kept out of the architecture

- Converting Soroban contracts into components.
- Describing all host functions in WIT.
- Static composition of contracts with simulator.
- Replacing Wasmi with browser-native `WebAssembly.instantiate` for contracts.
- Running ordinary WASI components as Soroban contracts.
