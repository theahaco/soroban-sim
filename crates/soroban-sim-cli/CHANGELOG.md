# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0](https://github.com/theahaco/soroban-sim/compare/soroban-sim-cli-v0.1.0...soroban-sim-cli-v0.2.0) - 2026-12-08

### Added

- *(component)* add a typed enforcing authorization check ([#50](https://github.com/theahaco/soroban-sim/pull/50))
- *(snapshot)* export a session's state and capture network settings ([#42](https://github.com/theahaco/soroban-sim/pull/42))
- *(soroban-sign-dialog)* add embeddable sign dialog with a lazy p29/p30 preview engine ([#35](https://github.com/theahaco/soroban-sim/pull/35))
- *(cli)* link the protocol-29 and protocol-30 hosts and pick one per run ([#38](https://github.com/theahaco/soroban-sim/pull/38))

### Fixed

- *(snapshot)* keep deployed contracts' storage off the network ([#44](https://github.com/theahaco/soroban-sim/pull/44))
- *(serve)* keep ledger time at wall-clock pace by default ([#41](https://github.com/theahaco/soroban-sim/pull/41))

## [0.1.0](https://github.com/theahaco/soroban-sim/releases/tag/soroban-sim-cli-v0.1.0) - 2026-10-25

### Added

- publish soroban-sim crates to crates.io and release CLI binaries ([#30](https://github.com/theahaco/soroban-sim/pull/30))
- *(session)* replay real transactions for fidelity and add checkpoint fork mode ([#28](https://github.com/theahaco/soroban-sim/pull/28))

### Other

- Browser network sessions: WIT session resource, IndexedDB log, virtual RPC, step timeline ([#27](https://github.com/theahaco/soroban-sim/pull/27))
- RPC facade: soroban-sim serve with fork_* admin methods (#23 phase 3) ([#26](https://github.com/theahaco/soroban-sim/pull/26))
- Network-session engine: forked-ledger sessions, plans, CLI and reports (#23 phases 1-2) ([#25](https://github.com/theahaco/soroban-sim/pull/25))
