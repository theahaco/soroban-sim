# @theahaco/soroban-sim

Soroban simulation in the browser: the
[soroban-sim](https://github.com/theahaco/soroban-sim) WASI component, built
against the Soroban host and transpiled with Jco, plus the TypeScript around it.
Nothing is submitted to a network. The page supplies the ledger entries a call
reads, and the component asks for any it lacks.

```sh
npm install @theahaco/soroban-sim
```

## Pick the build for the network's protocol

A Soroban host executes only its own protocol, so the package carries one
component per host protocol. Each is about 3 MB of wasm, and a page loads only
the one it imports.

| Import | Host | Networks |
| --- | --- | --- |
| `@theahaco/soroban-sim/component` | protocol 29 | Mainnet |
| `@theahaco/soroban-sim/component/p30` | protocol 30 | Testnet |

Both export the same functions: `simulate`, `simulateTransaction`,
`simulateTrace`, `checkAuthorization`, `runFixture` and the `networkSession`
resource. Read the network's protocol from RPC's `getLatestLedger`
(`protocolVersion`). A build given a ledger at another protocol throws rather
than answering for the wrong host.

The package root (`@theahaco/soroban-sim`) re-exports the protocol-29 build
together with the simulator driver, state providers, caches and the
network-session API. `SorobanSimulator.create({ component })` and
`PersistentSession` take the component module to use, so pass the protocol-30
build to them on Testnet. `@theahaco/soroban-sim/browser` holds the session
helpers a page can load without the component.

## Check an authorization

`checkAuthorization` runs one contract call with its signed authorization
entries in enforcing mode and answers `accepted`, `refused` (with the host's
reasons) or `needs-state` (with the ledger keys to fetch and supply).

```ts
import { checkAuthorization } from "@theahaco/soroban-sim/component/p30";

const outcome = checkAuthorization({
  networkPassphrase: "Test SDF Network ; September 2015",
  transactionXdr, // TransactionEnvelope XDR: one InvokeHostFunction op and its signed auth
  ledger: {
    protocolVersion: 30,
    sequenceNumber, // signature expirations and TTLs are judged against it
    closeTime,
    baseReserve: 5_000_000,
    entries, // { entryXdr, liveUntilLedger }, including the network's ConfigSetting entries
    knownAbsentKeys, // LedgerKey XDR proven absent, such as an unused nonce
  },
});
if (outcome.tag === "needs-state") {
  // fetch outcome.val (LedgerKey XDR) with getLedgerEntries, add them, check again
}
```

`accepted` means the call succeeded and the run consumed every supplied
entry's nonce, so each entry was verified by the host or by the account's own
`__check_auth` and none was rolled back. An entry whose nonce was not consumed
(nothing required it, or a contract caught its failure with `try_call`) is
refused as `unused-authorization-entry`. The envelope's own signatures are not
checked, so an entry with source-account credentials is refused. To check an
authorization of a call on a contract that exists on no network, put that
contract's code and instance in `entries`.
[docs/architecture.md](https://github.com/theahaco/soroban-sim/blob/main/docs/architecture.md#the-typed-enforcing-check)
says exactly what the check accepts and refuses.

## Versions

The package version follows `soroban-sim-component`. It is published from the
same release as the crates.

## Building from source

From a checkout, with Rust's `wasm32-wasip2` target and pnpm:

```sh
pnpm install
pnpm --filter @theahaco/soroban-sim build         # both components, Jco, dist/
pnpm --filter @theahaco/soroban-sim check:packed  # install the packed package and call it
```
