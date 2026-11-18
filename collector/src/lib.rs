// SPDX-License-Identifier: Apache-2.0 OR MIT

// Optional global allocator. glibc arenas retained ~150MB of free pages on
// 1M-event runs; mimalloc is a drop-in A/B candidate. Off by default so the
// production allocator is an explicit deployment choice.
#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Eagerly return free mimalloc pages to the OS. No-op without the feature.
///
/// SAFETY: `mi_collect` has no pointer/lifetime preconditions; it only asks
/// mimalloc to purge its own free lists. The symbol comes from the same
/// libmimalloc-sys build linked by the global allocator.
#[cfg(feature = "mimalloc")]
pub fn trim_allocator(force: bool) {
    unsafe { libmimalloc_sys::mi_collect(force) };
}

#[cfg(not(feature = "mimalloc"))]
pub fn trim_allocator(_force: bool) {}

pub mod doctor;
pub mod export;
pub mod framework;
pub mod responsibility;
pub mod server;
pub mod telemetry;
