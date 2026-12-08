//! The typed enforcing check: run one contract call with the signed
//! authorization entries its transaction carries, in enforcing mode, and say
//! whether the host accepts it. Nothing is submitted and nothing is
//! substituted: a signature is checked by the host or by the account's own
//! `__check_auth`, exactly as on the network.
//!
//! The host checks an entry only when a `require_auth` in the call asks for
//! it, and ignores the rest. A contract can also catch a failed authorization
//! with `try_call` and still succeed. So success alone does not say an entry
//! was verified; its nonce does. The host consumes an entry's nonce when it
//! authenticates the entry, and rolls that back with the call the
//! authentication failed in. A supplied entry whose nonce the run did not
//! consume is refused.

use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};
use soroban_env_host::e2e_invoke::RecordingInvocationAuthMode;
use soroban_env_host::xdr::{
    AccountId, ContractDataDurability, ContractEventBody, DiagnosticEvent, HostFunction, LedgerEntryData, LedgerKey,
    LedgerKeyContractData, Limits, OperationBody, ScAddress, ScError, ScNonceKey, ScVal, SorobanAddressCredentials,
    SorobanAuthorizationEntry, SorobanAuthorizedFunction, SorobanCredentials, TransactionEnvelope,
    TransactionV1Envelope, WriteXdr,
};
use soroban_env_host::{meta, LedgerInfo};
use soroban_simulation::simulation::{simulate_invoke_host_function_op, SimulationAdjustmentConfig};
use soroban_simulation::NetworkConfig;
use std::rc::Rc;

use crate::session::network_id;
use crate::{muxed_to_account_id, LedgerEntryWithLiveUntil, ThreeStateSnapshot, UnmappedPolicy};

/// The ledger the checked call runs against.
#[derive(Clone, Debug)]
pub struct CheckLedger {
    /// Must be this host's protocol.
    pub protocol_version: u32,
    /// The ledger the call runs in: signature expirations and TTLs are judged
    /// against it.
    pub sequence_number: u32,
    pub close_time: u64,
    /// Stroops, from the ledger header; native balances are checked against it.
    pub base_reserve: u32,
    /// Present entries, including the network's `ConfigSetting` entries.
    pub entries: Vec<LedgerEntryWithLiveUntil>,
    /// Keys proven absent. A key the call reads that is in neither list comes
    /// back as needs-state.
    pub absent_keys: Vec<LedgerKey>,
}

#[derive(Clone, Debug)]
pub struct CheckRequest {
    pub network_passphrase: String,
    /// One `InvokeHostFunction` operation and its signed authorization
    /// entries. The envelope's own signatures are not checked.
    pub transaction: TransactionEnvelope,
    pub ledger: CheckLedger,
}

/// What the host decided about the call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckOutcome {
    /// The call succeeded and the run consumed every supplied entry's nonce:
    /// each entry was verified, by the host or by the account's own
    /// `__check_auth`, and none was rolled back.
    Accepted,
    /// The host or a contract refused the call: the error and the diagnostics
    /// that explain it. Or the call succeeded and the run did not consume a
    /// supplied entry's nonce: `unused-authorization-entry`, then the entry's
    /// address and root function, then any errors the run reported.
    Refused(String),
    /// The call read these keys, which the ledger neither held nor listed as
    /// absent. Fetch them and check again.
    NeedsState(Vec<LedgerKey>),
}

/// Run the transaction's contract call in enforcing mode against `ledger`.
///
/// `Err` is reserved for a request that cannot be checked: an envelope that is
/// not exactly one `InvokeHostFunction` operation, a muxed source, a protocol
/// other than this host's, or XDR that does not encode. Whatever the host
/// decides about the call itself is a [`CheckOutcome`].
///
/// An entry with source-account credentials is refused without running the
/// call: it is authorized by the envelope's signatures, which this check does
/// not verify, so accepting it would accept an unsigned authorization.
///
/// A call that succeeds is accepted only if the run created the nonce entry
/// of every supplied entry. The host consumes a nonce when it authenticates
/// an entry, so an entry no `require_auth` asked for is refused as
/// `unused-authorization-entry`. So is an entry whose authentication failed
/// in a call a contract caught with `try_call`, because the host rolls the
/// nonce back with that call, and so is the second of two entries that share
/// an address and a nonce, because the host can consume only one of them.
///
/// Accepted says every entry was verified. It does not say the call used
/// every sub-invocation an entry signs: as on the network, the host accepts a
/// signed tree that authorizes more than the call asks for.
pub fn check_authorization(request: CheckRequest) -> Result<CheckOutcome> {
    let host_protocol = meta::INTERFACE_VERSION.protocol;
    if request.ledger.protocol_version != host_protocol {
        bail!(
            "this host runs protocol {host_protocol}, but the ledger is at protocol {}: use the build for that protocol",
            request.ledger.protocol_version
        );
    }
    let (host_function, auth, source) = single_invocation(&request.transaction)?;
    let mut nonces = Vec::with_capacity(auth.len());
    for entry in &auth {
        let Some(credentials) = address_credentials(&entry.credentials) else {
            return Ok(CheckOutcome::Refused(
                "an authorization entry uses source-account credentials, which the envelope's signatures authorize; this check does not verify envelope signatures".into(),
            ));
        };
        nonces.push((entry, credentials, nonce_key(credentials)));
    }

    let ledger = request.ledger;
    let snapshot = Rc::new(ThreeStateSnapshot::new(ledger.entries, ledger.absent_keys, UnmappedPolicy::Unknown)?);
    let probe = snapshot.clone();
    let network_config = match NetworkConfig::load_from_snapshot(snapshot.as_ref()) {
        Ok(config) => config,
        Err(err) => {
            let needed = probe.take_needed();
            if !needed.is_empty() {
                return Ok(CheckOutcome::NeedsState(needed));
            }
            return Err(err).context("loading network config from ledger entries");
        }
    };
    let mut ledger_info = LedgerInfo {
        protocol_version: ledger.protocol_version,
        sequence_number: ledger.sequence_number,
        timestamp: ledger.close_time,
        network_id: network_id(&request.network_passphrase),
        base_reserve: ledger.base_reserve,
        ..Default::default()
    };
    network_config.fill_config_fields_in_ledger_info(&mut ledger_info);
    let seed: [u8; 32] = Sha256::digest(request.transaction.to_xdr(Limits::none())?).into();

    let enforced = simulate_invoke_host_function_op(
        snapshot,
        &network_config,
        &SimulationAdjustmentConfig::no_adjustments(),
        &ledger_info,
        host_function,
        RecordingInvocationAuthMode::Enforcing(auth.clone()),
        &source,
        seed,
        true,
    )
    .context("running the call")?;
    // A read of an unknown key is the authoritative needs-state signal; the
    // failure it caused is not the host's verdict.
    let needed = probe.take_needed();
    if !needed.is_empty() {
        return Ok(CheckOutcome::NeedsState(needed));
    }
    if let Err(e) = enforced.invoke_result {
        return Ok(CheckOutcome::Refused(refusal(format!("{:?}", e.error), &enforced.diagnostic_events)));
    }

    // The host consumes an entry's nonce when it authenticates the entry, and
    // rolls it back with the call the authentication failed in. Ledger
    // changes, unlike diagnostics, do not depend on the shadow budget.
    let created: Vec<LedgerKey> = enforced
        .modified_entries
        .iter()
        .filter(|diff| diff.state_before.is_none())
        .filter_map(|diff| match &diff.state_after.as_ref()?.data {
            LedgerEntryData::ContractData(data) => Some(LedgerKey::ContractData(LedgerKeyContractData {
                contract: data.contract.clone(),
                key: data.key.clone(),
                durability: data.durability,
            })),
            _ => None,
        })
        .collect();
    for (index, (entry, credentials, nonce)) in nonces.iter().enumerate() {
        // Two entries with one nonce cannot both be consumed.
        let repeated = nonces[..index].iter().any(|(_, _, earlier)| earlier == nonce);
        if repeated || !created.contains(nonce) {
            return Ok(CheckOutcome::Refused(refusal(
                format!(
                    "unused-authorization-entry: the run did not consume the nonce of the entry of {} authorizing {}, so it did not verify it",
                    address(&credentials.address),
                    root_function(&entry.root_invocation.function)
                ),
                &enforced.diagnostic_events,
            )));
        }
    }
    Ok(CheckOutcome::Accepted)
}

/// An entry's address credentials; source-account credentials have none.
fn address_credentials(credentials: &SorobanCredentials) -> Option<&SorobanAddressCredentials> {
    match credentials {
        SorobanCredentials::SourceAccount => None,
        SorobanCredentials::Address(c) | SorobanCredentials::AddressV2(c) => Some(c),
        SorobanCredentials::AddressWithDelegates(c) => Some(&c.address_credentials),
    }
}

/// The ledger key the host writes when it consumes an entry's nonce.
fn nonce_key(credentials: &SorobanAddressCredentials) -> LedgerKey {
    LedgerKey::ContractData(LedgerKeyContractData {
        contract: credentials.address.clone(),
        key: ScVal::LedgerKeyNonce(ScNonceKey { nonce: credentials.nonce }),
        durability: ContractDataDurability::Temporary,
    })
}

fn root_function(function: &SorobanAuthorizedFunction) -> String {
    match function {
        SorobanAuthorizedFunction::ContractFn(call) => {
            format!("{}.{}", address(&call.contract_address), call.function_name.to_utf8_string_lossy())
        }
        SorobanAuthorizedFunction::CreateContractHostFn(_) | SorobanAuthorizedFunction::CreateContractV2HostFn(_) => {
            "create-contract".into()
        }
    }
}

/// `headline`, then every error the host or a contract reported on the way,
/// in order: `[contract] error: message`. A refusal inside an account's
/// `__check_auth` (a verifier trap, the account's own error code) shows here,
/// not only the `require_auth` failure it became.
fn refusal(headline: String, events: &[DiagnosticEvent]) -> String {
    let mut parts = vec![headline];
    for event in events {
        let ContractEventBody::V0(body) = &event.event.body;
        if body.topics.first() != Some(&ScVal::Symbol("error".try_into().expect("a valid symbol"))) {
            continue;
        }
        let mut words = vec![];
        let mut describe = |v: &ScVal| match v {
            ScVal::String(s) => words.push(s.to_utf8_string_lossy()),
            ScVal::Symbol(s) => words.push(s.to_utf8_string_lossy()),
            ScVal::Address(a) => words.push(address(a)),
            _ => {}
        };
        match &body.data {
            ScVal::Vec(Some(items)) => items.iter().for_each(&mut describe),
            other => describe(other),
        }
        // The host re-reports an error as it escalates; keep only a
        // contract's own error code from those reports.
        let contract_code = matches!(body.topics.get(1), Some(ScVal::Error(ScError::Contract(_))));
        if words.first().is_some_and(|w| w.starts_with("escalating")) {
            if !contract_code {
                continue;
            }
            words.clear();
        }
        let code = body.topics.get(1).map(|t| match t {
            ScVal::Error(e) => format!("{e:?}"),
            other => format!("{other:?}"),
        });
        let source = event.event.contract_id.as_ref().map(|id| format!("{}: ", stellar_strkey::Contract(id.0 .0)));
        let message = if words.is_empty() { String::new() } else { format!(": {}", words.join(" ")) };
        parts.push(format!("{}{}{message}", source.unwrap_or_default(), code.unwrap_or_default()));
    }
    parts.join("; ")
}

fn address(a: &ScAddress) -> String {
    match a {
        ScAddress::Contract(id) => stellar_strkey::Contract(id.0 .0).to_string(),
        other => other.to_string(),
    }
}

/// The envelope's one operation, which must invoke a host function, with its
/// authorization entries and its source (the operation's, else the
/// transaction's).
fn single_invocation(envelope: &TransactionEnvelope) -> Result<(HostFunction, Vec<SorobanAuthorizationEntry>, AccountId)> {
    let tx = match envelope {
        TransactionEnvelope::Tx(TransactionV1Envelope { tx, .. }) => tx,
        TransactionEnvelope::TxV0(_) => bail!("a v0 envelope cannot carry a contract call"),
        TransactionEnvelope::TxFeeBump(_) => bail!("a fee-bump envelope is not checked; check its inner transaction"),
    };
    let [operation] = tx.operations.as_slice() else {
        bail!("the transaction must have exactly one operation, not {}", tx.operations.len());
    };
    let OperationBody::InvokeHostFunction(invoke) = &operation.body else {
        bail!("the transaction's operation must be InvokeHostFunction");
    };
    let source = muxed_to_account_id(operation.source_account.as_ref().unwrap_or(&tx.source_account))
        .map_err(|e| anyhow!("{e:#}"))?;
    Ok((invoke.host_function.clone(), invoke.auth.to_vec(), source))
}
