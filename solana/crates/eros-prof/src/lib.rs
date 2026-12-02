//! Safe wrappers over the two syscalls `eros_math::prof` needs: a remaining-compute-units log line
//! and a five-value log line. Linked only by the `cu-profile` feature (profile builds, never deployed).
#![no_std]

/// `sol_log_compute_units`: logs `Program consumption: <n> units remaining` (nothing off the SBF
/// target). Used instead of `sol_remaining_compute_units`, which the pinned LiteSVM runtime
/// does not register.
#[inline(always)]
pub fn log_remaining() {
    #[cfg(target_os = "solana")]
    // SAFETY: a syscall with no arguments.
    unsafe {
        solana_define_syscall::definitions::sol_log_compute_units_()
    }
}

/// `sol_log_64`: one log line of five values (nothing off the SBF target).
#[inline(always)]
pub fn log5(a: u64, b: u64, c: u64, d: u64, e: u64) {
    #[cfg(target_os = "solana")]
    // SAFETY: a syscall taking five plain values.
    unsafe {
        solana_define_syscall::definitions::sol_log_64_(a, b, c, d, e)
    }
    #[cfg(not(target_os = "solana"))]
    let _ = (a, b, c, d, e);
}
