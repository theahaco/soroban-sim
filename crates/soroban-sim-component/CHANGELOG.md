# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0](https://github.com/theahaco/soroban-sim/compare/soroban-sim-component-v0.1.0...soroban-sim-component-v0.2.0) - 2026-12-08

### Added

- *(component)* add a typed enforcing authorization check ([#50](https://github.com/theahaco/soroban-sim/pull/50))
- *(twins)* build the component against the protocol-30 host ([#48](https://github.com/theahaco/soroban-sim/pull/48))

### Fixed

- *(serve)* keep ledger time at wall-clock pace by default ([#41](https://github.com/theahaco/soroban-sim/pull/41))

## [0.1.0](https://github.com/theahaco/soroban-sim/releases/tag/soroban-sim-component-v0.1.0) - 2026-10-25

### Added

- publish soroban-sim crates to crates.io and release CLI binaries ([#30](https://github.com/theahaco/soroban-sim/pull/30))
- *(session)* replay real transactions for fidelity and add checkpoint fork mode ([#28](https://github.com/theahaco/soroban-sim/pull/28))
- *(web)* add contract simulation workbench ([#21](https://github.com/theahaco/soroban-sim/pull/21))

### Other

- Browser network sessions: WIT session resource, IndexedDB log, virtual RPC, step timeline ([#27](https://github.com/theahaco/soroban-sim/pull/27))
- Visual time-travel debugger: trace pass, simulate-trace export, stepper UI, upload-any-contract ([#16](https://github.com/theahaco/soroban-sim/pull/16))
- Missing-state simulation loop, browser state adapter, and RPC parity (M1–M3) ([#14](https://github.com/theahaco/soroban-sim/pull/14))
- initial import of soroban-sim tree
