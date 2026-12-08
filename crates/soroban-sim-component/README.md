# soroban-sim-component

WASI Preview 2 component interface to Soroban Sim, including simulation and
network-session resources. Build with:

```sh
cargo build -p soroban-sim-component --target wasm32-wasip2 --release
```

Besides simulation and network sessions, it exports `check-authorization`:
one contract call run with its signed authorization entries in enforcing mode,
answering accepted, refused or needs-state. Accepted means the call succeeded
and the run consumed every supplied entry's nonce, so each entry was verified
by the host or by the account's own `__check_auth` and none was rolled back; an
entry whose nonce was not consumed is refused as `unused-authorization-entry` (see the
[architecture notes](https://github.com/theahaco/soroban-sim/blob/main/docs/architecture.md#the-typed-enforcing-check)).

This crate links the protocol-29 host. `soroban-sim-component-p30` is the same
component built against the protocol-30 host; load the one that matches the
network's protocol.

The package includes its WIT interface. The component deliberately uses the
smaller recording-mode host for application; the native CLI uses exact-apply.
Use Jco to transpile the component for a browser host.

See the [browser session guide](https://github.com/theahaco/soroban-sim/blob/main/docs/browser-session.md).
