//! The WIT `check-authorization` export: a typed mapping onto
//! [`soroban_sim_core::check_authorization`].

use soroban_env_host::xdr::{LedgerKey, Limits, ReadXdr, TransactionEnvelope, WriteXdr};
use soroban_sim_core as core;

use crate::{ledger_entry_from_wit, CheckOutcome, CheckRequest};

pub(crate) fn check_authorization(request: CheckRequest) -> anyhow::Result<CheckOutcome> {
    let transaction = TransactionEnvelope::from_xdr(request.transaction_xdr, Limits::none())
        .map_err(|e| anyhow::anyhow!("transaction-xdr is not a TransactionEnvelope: {e}"))?;
    let ledger = request.ledger;
    let entries = ledger.entries.into_iter().map(ledger_entry_from_wit).collect::<anyhow::Result<Vec<_>>>()?;
    let absent_keys = ledger
        .known_absent_keys
        .into_iter()
        .map(|key| LedgerKey::from_xdr(key, Limits::none()).map_err(anyhow::Error::from))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let outcome = core::check_authorization(core::CheckRequest {
        network_passphrase: request.network_passphrase,
        transaction,
        ledger: core::CheckLedger {
            protocol_version: ledger.protocol_version,
            sequence_number: ledger.sequence_number,
            close_time: ledger.close_time,
            base_reserve: ledger.base_reserve,
            entries,
            absent_keys,
        },
    })?;
    Ok(match outcome {
        core::CheckOutcome::Accepted => CheckOutcome::Accepted,
        core::CheckOutcome::Refused(reason) => CheckOutcome::Refused(reason),
        core::CheckOutcome::NeedsState(keys) => CheckOutcome::NeedsState(
            keys.iter().map(|k| k.to_xdr(Limits::none()).map_err(anyhow::Error::from)).collect::<anyhow::Result<_>>()?,
        ),
    })
}

#[cfg(test)]
mod tests {
    //! An account in the shape of a Nido ownership proof: a smart account
    //! whose passkey (a WebAuthn `External` signer, checked by a verifier
    //! contract) authorizes the account's own `execute` of a call on a
    //! do-nothing target. The ledger is built entry by entry, so every test
    //! states exactly what the check is given. Beside it: a contract that
    //! reaches the account's `execute` through `try_call`, and an account
    //! that delegates its authorization to a G address with an entry of its
    //! own.

    use super::*;
    use crate::{CheckLedger, LedgerEntry};
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    use soroban_env_host::xdr::{
        ContractDataDurability, FeeBumpTransaction, FeeBumpTransactionEnvelope, FeeBumpTransactionExt,
        FeeBumpTransactionInnerTx, HostFunction, InvokeContractArgs, InvokeHostFunctionOp, LedgerEntry as XdrLedgerEntry,
        LedgerEntryData, LedgerKeyContractData, Memo, MuxedAccount, Operation, OperationBody, Preconditions, ScAddress,
        ScBytes, ScMap, ScMapEntry, ScNonceKey, ScSymbol, ScVal, ScVec, SequenceNumber, SorobanAddressCredentials,
        SorobanAuthorizationEntry, SorobanAuthorizedFunction, SorobanAuthorizedInvocation, SorobanCredentials,
        Transaction, TransactionExt, TransactionV1Envelope, Uint256,
    };
    use soroban_sim_core::session::{
        auth_payload, network_id, sign_auth_entry, AuthSigner, Ed25519Key, ExternalKey, OzDigest, OzSigner, Secp256r1Key,
        ADDR_OZ_V1_DOMAIN,
    };
    use soroban_sim_core::{account_entry, contract_address, contract_code_entry, contract_data_key, contract_instance_entry, contract_instance_key};

    const PASSPHRASE: &str = "soroban-sim check tests ; 2026";
    const LEDGER: u32 = 10_000_000;
    const ACCOUNT: [u8; 32] = [0xA1; 32];
    const OTHER_ACCOUNT: [u8; 32] = [0xA2; 32];
    const VERIFIER: [u8; 32] = [0xB1; 32];
    /// The do-nothing target: on no network, so the caller supplies it.
    const TARGET: [u8; 32] = [0xC1; 32];
    const TRY_CALLER: [u8; 32] = [0xD1; 32];
    const DELEGATING: [u8; 32] = [0xE1; 32];
    const NONCE: i64 = 42;
    const WEBAUTHN_VERIFIER: u32 = 2;
    const ADDR_OZ_V1: u32 = 1;

    fn wasm(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/fixtures/contracts/{name}.wasm", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn sym(s: &str) -> ScVal {
        ScVal::Symbol(ScSymbol(s.try_into().unwrap()))
    }

    fn vec(v: Vec<ScVal>) -> ScVal {
        ScVal::Vec(Some(ScVec(v.try_into().unwrap())))
    }

    /// Instance storage, sorted by key as the host requires.
    fn storage(mut pairs: Vec<(ScVal, ScVal)>) -> ScMap {
        pairs.sort_by(|a, b| a.0.cmp(&b.0));
        ScMap(pairs.into_iter().map(|(key, val)| ScMapEntry { key, val }).collect::<Vec<_>>().try_into().unwrap())
    }

    fn passkey() -> ExternalKey {
        ExternalKey::WebAuthn { key: Secp256r1Key::throwaway("passkey"), credential_id: b"credential".to_vec() }
    }

    fn signer(key: ExternalKey) -> AuthSigner {
        AuthSigner::OzSmartAccount {
            rule_ids: vec![0],
            digest: OzDigest::AddressBound { domain: ADDR_OZ_V1_DOMAIN.to_vec() },
            signers: vec![OzSigner::External { verifier: contract_address(VERIFIER), key }],
        }
    }

    /// The smart account's constructor storage: `[External(verifier, key)]`,
    /// the `addr_oz_v1` digest, no expiry.
    fn account_storage(key: &ExternalKey) -> ScMap {
        let registered = vec(vec![sym("External"), ScVal::Address(contract_address(VERIFIER)), ScVal::Bytes(ScBytes(key.key_data().try_into().unwrap()))]);
        storage(vec![
            (vec(vec![sym("Signers")]), vec(vec![registered])),
            (vec(vec![sym("Scheme")]), ScVal::U32(ADDR_OZ_V1)),
            (vec(vec![sym("ValidUntil")]), ScVal::U32(0)),
        ])
    }

    fn present(entry: XdrLedgerEntry) -> LedgerEntry {
        let live_until = matches!(entry.data, LedgerEntryData::ContractCode(_) | LedgerEntryData::ContractData(_)).then_some(LEDGER + 100_000);
        LedgerEntry { entry_xdr: entry.to_xdr(Limits::none()).unwrap(), live_until_ledger: live_until }
    }

    /// Real testnet network settings, from the committed parity capture.
    fn settings() -> Vec<LedgerEntry> {
        let json: serde_json::Value = serde_json::from_str(include_str!("../fixtures/parity/native-sac-transfer.json")).unwrap();
        json["snapshot"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| {
                let entry = XdrLedgerEntry::from_xdr(B64.decode(e["entryXdr"].as_str().unwrap()).unwrap(), Limits::none()).unwrap();
                matches!(entry.data, LedgerEntryData::ConfigSetting(_)).then(|| present(entry))
            })
            .collect()
    }

    /// The G address the delegating account's `__check_auth` asks.
    fn delegate() -> Ed25519Key {
        Ed25519Key::throwaway("delegate")
    }

    fn delegate_nonce_key() -> Vec<u8> {
        LedgerKey::ContractData(LedgerKeyContractData {
            contract: ScAddress::Account(delegate().account_id()),
            key: ScVal::LedgerKeyNonce(ScNonceKey { nonce: NONCE }),
            durability: ContractDataDurability::Temporary,
        })
        .to_xdr(Limits::none())
        .unwrap()
    }

    fn nonce_key(account: [u8; 32]) -> Vec<u8> {
        contract_data_key(account, ScVal::LedgerKeyNonce(ScNonceKey { nonce: NONCE }), ContractDataDurability::Temporary)
            .to_xdr(Limits::none())
            .unwrap()
    }

    /// Everything the self-execute call reads: settings, the account (and a
    /// second account with the same passkey), its verifier, the target, a
    /// contract that calls the account's `execute` through `try_call`, the
    /// delegating account and its G-address signer, and every proof's nonce
    /// proven unused.
    fn ledger() -> CheckLedger {
        let (account, verifier, target, try_caller, delegating) =
            (wasm("smart_account"), wasm("verifier"), wasm("add_i32"), wasm("try_caller"), wasm("delegating_account"));
        let mut entries = settings();
        for code in [&account, &verifier, &target, &try_caller, &delegating] {
            entries.push(present(contract_code_entry(code).unwrap()));
        }
        for id in [ACCOUNT, OTHER_ACCOUNT] {
            entries.push(present(contract_instance_entry(id, &account, Some(account_storage(&passkey()))).unwrap()));
        }
        entries.push(present(contract_instance_entry(VERIFIER, &verifier, Some(storage(vec![(sym("KIND"), ScVal::U32(WEBAUTHN_VERIFIER))]))).unwrap()));
        entries.push(present(contract_instance_entry(TARGET, &target, None).unwrap()));
        entries.push(present(contract_instance_entry(TRY_CALLER, &try_caller, None).unwrap()));
        let signer = storage(vec![(sym("signer"), ScVal::Address(ScAddress::Account(delegate().account_id())))]);
        entries.push(present(contract_instance_entry(DELEGATING, &delegating, Some(signer)).unwrap()));
        entries.push(present(account_entry(delegate().public_key())));
        CheckLedger {
            protocol_version: soroban_env_host::meta::INTERFACE_VERSION.protocol,
            sequence_number: LEDGER,
            close_time: 1_790_000_000,
            base_reserve: 5_000_000,
            entries,
            known_absent_keys: vec![nonce_key(ACCOUNT), nonce_key(OTHER_ACCOUNT), nonce_key(DELEGATING), delegate_nonce_key()],
        }
    }

    /// `account.execute(target, "add", [1, 2])`.
    fn execute(account: [u8; 32]) -> InvokeContractArgs {
        InvokeContractArgs {
            contract_address: contract_address(account),
            function_name: ScSymbol("execute".try_into().unwrap()),
            args: vec![ScVal::Address(contract_address(TARGET)), sym("add"), vec(vec![ScVal::I32(1), ScVal::I32(2)])].try_into().unwrap(),
        }
    }

    /// The ownership proof: `account` authorizes its own `execute`, signed by
    /// `key`, valid through `expiration`.
    fn proof(account: [u8; 32], key: ExternalKey, expiration: u32) -> SorobanAuthorizationEntry {
        let mut entry = SorobanAuthorizationEntry {
            credentials: SorobanCredentials::Address(SorobanAddressCredentials {
                address: contract_address(account),
                nonce: NONCE,
                signature_expiration_ledger: 0,
                signature: ScVal::Void,
            }),
            root_invocation: SorobanAuthorizedInvocation {
                function: SorobanAuthorizedFunction::ContractFn(execute(account)),
                sub_invocations: Default::default(),
            },
        };
        sign_auth_entry(&mut entry, &signer(key), network_id(PASSPHRASE), expiration).unwrap();
        entry
    }

    /// An unsigned envelope calling `call` with `auth`, from a throwaway source.
    fn envelope(call: InvokeContractArgs, auth: Vec<SorobanAuthorizationEntry>) -> TransactionEnvelope {
        TransactionEnvelope::Tx(TransactionV1Envelope {
            tx: Transaction {
                source_account: MuxedAccount::Ed25519(Uint256(Ed25519Key::throwaway("prover").public_key())),
                fee: 0,
                seq_num: SequenceNumber(0),
                cond: Preconditions::None,
                memo: Memo::None,
                operations: vec![Operation {
                    source_account: None,
                    body: OperationBody::InvokeHostFunction(InvokeHostFunctionOp {
                        host_function: HostFunction::InvokeContract(call),
                        auth: auth.try_into().unwrap(),
                    }),
                }]
                .try_into()
                .unwrap(),
                ext: TransactionExt::V0,
            },
            signatures: Default::default(),
        })
    }

    fn check(transaction: TransactionEnvelope, ledger: CheckLedger) -> Result<CheckOutcome, String> {
        check_authorization(CheckRequest {
            network_passphrase: PASSPHRASE.into(),
            transaction_xdr: transaction.to_xdr(Limits::none()).unwrap(),
            ledger,
        })
        .map_err(|e| format!("{e:#}"))
    }

    fn refused(outcome: Result<CheckOutcome, String>) -> String {
        match outcome {
            Ok(CheckOutcome::Refused(reason)) => reason,
            other => panic!("expected refused, got {other:?}"),
        }
    }

    fn needs_state(outcome: Result<CheckOutcome, String>) -> Vec<Vec<u8>> {
        match outcome {
            Ok(CheckOutcome::NeedsState(keys)) => keys,
            other => panic!("expected needs-state, got {other:?}"),
        }
    }

    #[test]
    fn a_passkey_signed_self_execute_is_accepted() {
        let outcome = check(envelope(execute(ACCOUNT), vec![proof(ACCOUNT, passkey(), LEDGER + 10)]), ledger());
        assert!(matches!(outcome, Ok(CheckOutcome::Accepted)), "{outcome:?}");
    }

    /// `target.add(1, 2)`: a call that asks for nobody's authorization.
    fn add() -> InvokeContractArgs {
        InvokeContractArgs {
            contract_address: contract_address(TARGET),
            function_name: ScSymbol("add".try_into().unwrap()),
            args: vec![ScVal::I32(1), ScVal::I32(2)].try_into().unwrap(),
        }
    }

    fn assert_unused(reason: &str, account: [u8; 32]) {
        assert!(reason.starts_with("unused-authorization-entry"), "{reason}");
        assert!(reason.contains(&format!("{}.execute", contract_address(account))), "{reason}");
    }

    #[test]
    fn a_garbage_signed_entry_the_call_never_asks_for_is_refused() {
        // The call succeeds without asking ACCOUNT, so nothing checks this
        // signature or consumes its nonce.
        let reason = refused(check(envelope(add(), vec![garbage_signed()]), ledger()));
        assert_unused(&reason, ACCOUNT);
    }

    /// ACCOUNT's proof with a signature nothing could verify.
    fn garbage_signed() -> SorobanAuthorizationEntry {
        let mut entry = proof(ACCOUNT, passkey(), LEDGER + 10);
        let SorobanCredentials::Address(creds) = &mut entry.credentials else { unreachable!() };
        creds.signature = ScVal::Bytes(ScBytes(b"garbage".to_vec().try_into().unwrap()));
        entry
    }

    /// The enforcing run fails, so the check stops there with the call's own
    /// error and does not go on to report the entry as unused.
    #[test]
    fn a_call_failing_in_the_enforcing_run_is_refused_with_its_own_error() {
        let mut call = add();
        call.function_name = ScSymbol("no_such_function".try_into().unwrap());
        let reason = refused(check(envelope(call, vec![garbage_signed()]), ledger()));
        assert!(!reason.contains("unused-authorization-entry"), "{reason}");
        assert!(reason.contains("no_such_function"), "{reason}");
    }

    /// The enforcing run reads an unknown key, so the check stops there asking
    /// for it and does not go on to report the entry as unused.
    #[test]
    fn a_call_missing_state_in_the_enforcing_run_needs_state() {
        let mut ledger = ledger();
        let target = present(contract_instance_entry(TARGET, &wasm("add_i32"), None).unwrap());
        ledger.entries.retain(|e| e.entry_xdr != target.entry_xdr);
        let outcome = check(envelope(add(), vec![garbage_signed()]), ledger);
        assert_eq!(needs_state(outcome), vec![contract_instance_key(TARGET).to_xdr(Limits::none()).unwrap()]);
    }

    #[test]
    fn an_unused_entry_beside_a_valid_one_is_refused() {
        let auth = vec![proof(ACCOUNT, passkey(), LEDGER + 10), proof(OTHER_ACCOUNT, passkey(), LEDGER + 10)];
        let reason = refused(check(envelope(execute(ACCOUNT), auth), ledger()));
        assert_unused(&reason, OTHER_ACCOUNT);
    }

    #[test]
    fn a_tampered_signature_is_refused() {
        let mut entry = proof(ACCOUNT, passkey(), LEDGER + 10);
        // The signature covers the nonce; a different nonce is a different payload.
        let SorobanCredentials::Address(creds) = &mut entry.credentials else { unreachable!() };
        creds.nonce = NONCE + 1;
        let mut ledger = ledger();
        ledger.known_absent_keys.push(
            contract_data_key(ACCOUNT, ScVal::LedgerKeyNonce(ScNonceKey { nonce: NONCE + 1 }), ContractDataDurability::Temporary)
                .to_xdr(Limits::none())
                .unwrap(),
        );
        let reason = refused(check(envelope(execute(ACCOUNT), vec![entry]), ledger));
        assert_verifier_rejected(&reason);
    }

    /// The verifier traps on the signature and the account's `__check_auth`
    /// fails with it.
    fn assert_verifier_rejected(reason: &str) {
        assert!(reason.contains("VM call trapped") && reason.contains("verify"), "{reason}");
        assert!(reason.contains("failed account authentication"), "{reason}");
    }

    #[test]
    fn a_passkey_the_account_does_not_hold_is_refused() {
        let reason = refused(check(envelope(execute(ACCOUNT), vec![proof(ACCOUNT, stranger(), LEDGER + 10)]), ledger()));
        // The account's own UnknownSigner (1), before any verifier runs.
        assert!(reason.contains("Contract(1)") && !reason.contains("verify"), "{reason}");
        assert!(reason.contains("failed account authentication"), "{reason}");
    }

    /// `try_caller.<function>(ACCOUNT, target, "add", [1, 2])`: the account's
    /// `execute`, reached through a `try_call` that catches its failure.
    fn through_try_caller(function: &str) -> InvokeContractArgs {
        let mut args = vec![ScVal::Address(contract_address(ACCOUNT))];
        args.extend(execute(ACCOUNT).args.to_vec());
        InvokeContractArgs {
            contract_address: contract_address(TRY_CALLER),
            function_name: ScSymbol(function.try_into().unwrap()),
            args: args.try_into().unwrap(),
        }
    }

    fn try_execute() -> InvokeContractArgs {
        through_try_caller("try_execute")
    }

    fn stranger() -> ExternalKey {
        ExternalKey::WebAuthn { key: Secp256r1Key::throwaway("stranger"), credential_id: b"credential".to_vec() }
    }

    #[test]
    fn a_passkey_signed_execute_behind_a_try_call_is_accepted() {
        let outcome = check(envelope(try_execute(), vec![proof(ACCOUNT, passkey(), LEDGER + 10)]), ledger());
        assert!(matches!(outcome, Ok(CheckOutcome::Accepted)), "{outcome:?}");
    }

    /// The `try_call` catches the account's refusal and the call succeeds, but
    /// the host rolled the entry's nonce back with the caught call.
    #[test]
    fn an_authorization_failure_caught_by_a_try_call_is_refused() {
        let reason = refused(check(envelope(try_execute(), vec![proof(ACCOUNT, stranger(), LEDGER + 10)]), ledger()));
        assert_unused(&reason, ACCOUNT);
        assert!(reason.contains("failed account authentication"), "{reason}");
    }

    /// The same forgery after the contract has logged the host out of the
    /// budget it records diagnostics on: the host reports no authorization
    /// failure, and the nonce still says the entry was not verified.
    #[test]
    fn a_caught_authorization_failure_the_host_reports_nothing_about_is_refused() {
        let call = through_try_caller("flood_try_execute");
        let reason = refused(check(envelope(call, vec![proof(ACCOUNT, stranger(), LEDGER + 10)]), ledger()));
        assert_unused(&reason, ACCOUNT);
        assert!(!reason.contains("failed account authentication"), "the diagnostics were not exhausted: {reason}");
    }

    /// Two entries with one address and nonce: the host consumes the first,
    /// and its nonce does not vouch for the second.
    #[test]
    fn an_unused_entry_sharing_a_consumed_nonce_is_refused() {
        let auth = vec![proof(ACCOUNT, passkey(), LEDGER + 10), garbage_signed()];
        let reason = refused(check(envelope(execute(ACCOUNT), auth), ledger()));
        assert_unused(&reason, ACCOUNT);
    }

    /// `delegating.guarded(7)` with the delegating account's entry, and the
    /// separate entry its `__check_auth` asks `key`'s G address for: that
    /// address's authorization of `__check_auth(payload)`.
    fn delegated(key: &Ed25519Key) -> TransactionEnvelope {
        let guarded = InvokeContractArgs {
            contract_address: contract_address(DELEGATING),
            function_name: ScSymbol("guarded".try_into().unwrap()),
            args: vec![ScVal::U32(7)].try_into().unwrap(),
        };
        let credentials = |address| SorobanAddressCredentials {
            address,
            nonce: NONCE,
            signature_expiration_ledger: LEDGER + 10,
            signature: ScVal::Void,
        };
        let entry = |address, call| SorobanAuthorizationEntry {
            credentials: SorobanCredentials::Address(credentials(address)),
            root_invocation: SorobanAuthorizedInvocation {
                function: SorobanAuthorizedFunction::ContractFn(call),
                sub_invocations: Default::default(),
            },
        };
        let account = entry(contract_address(DELEGATING), guarded.clone());
        let payload = auth_payload(network_id(PASSPHRASE), &credentials(contract_address(DELEGATING)), &account, None).unwrap();
        let check_auth = InvokeContractArgs {
            contract_address: contract_address(DELEGATING),
            function_name: ScSymbol("__check_auth".try_into().unwrap()),
            args: vec![ScVal::Bytes(ScBytes(payload.to_vec().try_into().unwrap()))].try_into().unwrap(),
        };
        let mut signer = entry(ScAddress::Account(delegate().account_id()), check_auth);
        sign_auth_entry(&mut signer, &AuthSigner::classic(vec![key.clone()]), network_id(PASSPHRASE), LEDGER + 10).unwrap();
        envelope(guarded, vec![account, signer])
    }

    #[test]
    fn a_delegated_signers_own_entry_is_accepted() {
        let outcome = check(delegated(&delegate()), ledger());
        assert!(matches!(outcome, Ok(CheckOutcome::Accepted)), "{outcome:?}");
    }

    #[test]
    fn a_delegated_signers_entry_signed_by_another_key_is_refused() {
        let reason = refused(check(delegated(&Ed25519Key::throwaway("stranger")), ledger()));
        assert!(reason.contains("failed account authentication"), "{reason}");
    }

    #[test]
    fn an_expired_entry_is_refused() {
        let reason = refused(check(envelope(execute(ACCOUNT), vec![proof(ACCOUNT, passkey(), LEDGER - 1)]), ledger()));
        assert!(reason.contains("signature has expired"), "{reason}");
    }

    #[test]
    fn an_entry_made_for_another_account_is_refused() {
        // Same passkey, valid signature, but it authorizes OTHER_ACCOUNT's
        // execute, so nothing authorizes ACCOUNT's.
        let reason = refused(check(envelope(execute(ACCOUNT), vec![proof(OTHER_ACCOUNT, passkey(), LEDGER + 10)]), ledger()));
        assert!(reason.contains("Unauthorized function call"), "{reason}");
        assert!(!reason.contains("failed account authentication"), "no account was asked: {reason}");
    }

    #[test]
    fn a_reused_nonce_is_refused() {
        let mut ledger = ledger();
        ledger.known_absent_keys.retain(|k| k != &nonce_key(ACCOUNT));
        let used = soroban_sim_core::contract_data_entry(
            ACCOUNT,
            ScVal::LedgerKeyNonce(ScNonceKey { nonce: NONCE }),
            ContractDataDurability::Temporary,
            ScVal::Void,
        );
        ledger.entries.push(present(used));
        let reason = refused(check(envelope(execute(ACCOUNT), vec![proof(ACCOUNT, passkey(), LEDGER + 10)]), ledger));
        assert!(reason.contains("nonce already exists"), "{reason}");
    }

    #[test]
    fn an_unproven_nonce_needs_state() {
        let mut ledger = ledger();
        ledger.known_absent_keys.retain(|k| k != &nonce_key(ACCOUNT));
        let outcome = check(envelope(execute(ACCOUNT), vec![proof(ACCOUNT, passkey(), LEDGER + 10)]), ledger);
        assert_eq!(needs_state(outcome), vec![nonce_key(ACCOUNT)]);
    }

    #[test]
    fn a_missing_account_needs_state() {
        let mut ledger = ledger();
        let instance = present(contract_instance_entry(ACCOUNT, &wasm("smart_account"), Some(account_storage(&passkey()))).unwrap());
        ledger.entries.retain(|e| e.entry_xdr != instance.entry_xdr);
        let outcome = check(envelope(execute(ACCOUNT), vec![proof(ACCOUNT, passkey(), LEDGER + 10)]), ledger);
        let keys = needs_state(outcome);
        assert!(keys.contains(&contract_instance_key(ACCOUNT).to_xdr(Limits::none()).unwrap()), "{keys:?}");
    }

    #[test]
    fn source_account_credentials_are_refused_unrun() {
        let mut entry = proof(ACCOUNT, passkey(), LEDGER + 10);
        entry.credentials = SorobanCredentials::SourceAccount;
        let reason = refused(check(envelope(execute(ACCOUNT), vec![entry]), ledger()));
        assert!(reason.contains("source-account credentials"), "{reason}");
    }

    #[test]
    fn another_protocol_cannot_be_checked() {
        let mut ledger = ledger();
        ledger.protocol_version -= 1;
        let err = check(envelope(execute(ACCOUNT), vec![proof(ACCOUNT, passkey(), LEDGER + 10)]), ledger).unwrap_err();
        assert!(err.contains("protocol"), "{err}");
    }

    #[test]
    fn a_fee_bump_cannot_be_checked() {
        let TransactionEnvelope::Tx(inner) = envelope(execute(ACCOUNT), vec![proof(ACCOUNT, passkey(), LEDGER + 10)]) else { unreachable!() };
        let bump = TransactionEnvelope::TxFeeBump(FeeBumpTransactionEnvelope {
            tx: FeeBumpTransaction {
                fee_source: inner.tx.source_account.clone(),
                fee: 0,
                inner_tx: FeeBumpTransactionInnerTx::Tx(inner),
                ext: FeeBumpTransactionExt::V0,
            },
            signatures: Default::default(),
        });
        let err = check(bump, ledger()).unwrap_err();
        assert!(err.contains("fee-bump"), "{err}");
    }

    #[test]
    fn undecodable_xdr_cannot_be_checked() {
        let err = check_authorization(CheckRequest { network_passphrase: PASSPHRASE.into(), transaction_xdr: vec![1, 2, 3], ledger: ledger() })
            .unwrap_err();
        assert!(format!("{err:#}").contains("TransactionEnvelope"), "{err:#}");
    }

    #[test]
    fn the_target_is_the_callers_to_supply() {
        // A target that exists on no network is read like any other contract:
        // without it the check asks for it rather than accepting or refusing.
        let mut ledger = ledger();
        let target = present(contract_instance_entry(TARGET, &wasm("add_i32"), None).unwrap());
        ledger.entries.retain(|e| e.entry_xdr != target.entry_xdr);
        let outcome = check(envelope(execute(ACCOUNT), vec![proof(ACCOUNT, passkey(), LEDGER + 10)]), ledger);
        assert_eq!(needs_state(outcome), vec![contract_instance_key(TARGET).to_xdr(Limits::none()).unwrap()]);
    }

    #[test]
    fn a_signature_for_another_network_is_refused() {
        let entry = proof(ACCOUNT, passkey(), LEDGER + 10);
        let outcome = check_authorization(CheckRequest {
            network_passphrase: "another network".into(),
            transaction_xdr: envelope(execute(ACCOUNT), vec![entry]).to_xdr(Limits::none()).unwrap(),
            ledger: ledger(),
        })
        .map_err(|e| format!("{e:#}"));
        assert_verifier_rejected(&refused(outcome));
    }
}
