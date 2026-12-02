//! Compute-unit profiling probes (CU optimisation, step 0). With the `cu-profile` feature on the
//! SBF target, `prof!(b"tag")` logs `PROF <tag> <enter=1|exit=0>` (`sol_log_64`) and then the
//! remaining compute units (`sol_log_compute_units`) when the scope opens and when it closes, and
//! `solana/scripts/cu_profile.py`
//! turns the log into a per-tag table. Everywhere else a probe is an empty zero-sized value that
//! the optimiser removes, so the production build is unchanged. Probes never touch program state.

/// Marks a profiled scope until the end of the enclosing block.
#[macro_export]
macro_rules! prof {
    ($tag:expr) => {
        let _prof = $crate::prof::Span::new($crate::prof::tag($tag));
    };
}

/// Up to eight ASCII bytes packed little-endian, so the log line reads as the tag.
pub const fn tag(t: &[u8]) -> u64 {
    let mut v = 0u64;
    let mut i = 0;
    while i < t.len() && i < 8 {
        // i < 8, so the shift is below 64.
        #[allow(clippy::cast_possible_truncation)]
        let sh = (i as u32).wrapping_mul(8);
        v |= (t[i] as u64).wrapping_shl(sh);
        i = i.wrapping_add(1);
    }
    v
}

/// `"PROF"` as the first `sol_log_64` argument.
pub const MAGIC: u64 = 0x464f_5250;

#[cfg(all(feature = "cu-profile", target_os = "solana"))]
mod imp {
    pub struct Span(u64);

    impl Span {
        #[inline(always)]
        pub fn new(id: u64) -> Self {
            eros_prof::log5(super::MAGIC, id, 1, 0, 0);
            eros_prof::log_remaining();
            Span(id)
        }
    }

    impl Drop for Span {
        #[inline(always)]
        fn drop(&mut self) {
            eros_prof::log5(super::MAGIC, self.0, 0, 0, 0);
            eros_prof::log_remaining();
        }
    }
}

#[cfg(not(all(feature = "cu-profile", target_os = "solana")))]
mod imp {
    pub struct Span;

    impl Span {
        #[inline(always)]
        pub fn new(_id: u64) -> Self {
            Span
        }
    }
}

pub use imp::Span;
