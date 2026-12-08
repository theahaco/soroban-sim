#![no_std]

use soroban_sdk::{contract, contractimpl, Address, Env, EnvBase, Error, IntoVal, Symbol, Val, Vec};

#[contract]
pub struct TryCaller;

#[contractimpl]
impl TryCaller {
    /// Calls `account.execute(target, target_fn, target_args)` and catches its
    /// failure: `true` if the call succeeded.
    pub fn try_execute(env: Env, account: Address, target: Address, target_fn: Symbol, target_args: Vec<Val>) -> bool {
        env.try_invoke_contract::<Val, Error>(
            &account,
            &Symbol::new(&env, "execute"),
            (target, target_fn, target_args).into_val(&env),
        )
        .is_ok()
    }

    /// `try_execute`, after logging enough to spend the budget the host
    /// records diagnostics on (twice the transaction memory limit) but not
    /// the call's own, so the host reports nothing more about the call.
    pub fn flood_try_execute(env: Env, account: Address, target: Address, target_fn: Symbol, target_args: Vec<Val>) -> bool {
        let zeros = [0u8; 1 << 18];
        let message = core::str::from_utf8(&zeros).unwrap();
        for _ in 0..96 {
            let _ = env.log_from_slice(message, &[]);
        }
        Self::try_execute(env, account, target, target_fn, target_args)
    }
}
