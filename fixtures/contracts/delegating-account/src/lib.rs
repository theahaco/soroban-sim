//! An account that delegates its authorization to one signer address: its
//! `__check_auth` requires the signer's own authorization of the payload, so
//! the signer's entry travels beside the account's as a separate top-level
//! entry.
#![no_std]

use soroban_sdk::{
    auth::{Context, CustomAccountInterface},
    contract, contracterror, contractimpl,
    crypto::Hash,
    symbol_short, Address, Env, IntoVal, Symbol, Val, Vec,
};

const SIGNER: Symbol = symbol_short!("signer");

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    NoSigner = 1,
}

#[contract]
pub struct DelegatingAccount;

#[contractimpl]
impl DelegatingAccount {
    pub fn __constructor(env: Env, signer: Address) {
        env.storage().instance().set(&SIGNER, &signer);
    }

    /// Requires this account's own authorization, then echoes `x`.
    pub fn guarded(env: Env, x: u32) -> u32 {
        env.current_contract_address().require_auth();
        x
    }
}

#[contractimpl]
impl CustomAccountInterface for DelegatingAccount {
    type Signature = Val;
    type Error = Error;

    fn __check_auth(env: Env, signature_payload: Hash<32>, _signature: Val, _contexts: Vec<Context>) -> Result<(), Error> {
        let signer: Address = env.storage().instance().get(&SIGNER).ok_or(Error::NoSigner)?;
        signer.require_auth_for_args((signature_payload.to_bytes(),).into_val(&env));
        Ok(())
    }
}
