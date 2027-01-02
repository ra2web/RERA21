// The host initializes the global pool in a dedicated simulation worker
// before exposing the battle API. The browser UI thread never waits here.
pub(super) fn helpers() -> usize {
    // An uninitialized Wasm pool can fall back to running Rayon on the
    // coordinator itself. It has no external helpers. Also avoid nested
    // splitting when a pool worker is already observing a partition.
    let size = rayon_core::current_num_threads();
    if rayon_core::current_thread_index().is_some() {
        0
    } else {
        size.min(super::MAX_LANES - 1)
    }
}

pub(super) fn scope<'a, R>(work: impl FnOnce(&rayon_core::Scope<'a>) -> R) -> R {
    rayon_core::in_place_scope(work)
}
