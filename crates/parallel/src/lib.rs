//! Parallel observation of simulation snapshots and disjoint frame composition.
//! The caller owns time, command order, conflict resolution, and the simulation RNG.
//! Workers may only read the snapshot and fill their disjoint result slots.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::vec::Vec;
use core::ops::Range;

#[cfg(all(not(target_arch = "wasm32"), feature = "native"))]
mod native;
#[cfg(all(target_arch = "wasm32", feature = "web-threads"))]
mod web;

#[cfg(all(not(target_arch = "wasm32"), feature = "native"))]
use native as backend;
#[cfg(all(target_arch = "wasm32", feature = "web-threads"))]
use web as backend;

#[cfg(not(any(
    all(not(target_arch = "wasm32"), feature = "native"),
    all(target_arch = "wasm32", feature = "web-threads")
)))]
mod backend {
    pub(super) fn helpers() -> usize {
        0
    }
    pub(super) fn scope<R>(work: impl FnOnce(&Serial) -> R) -> R {
        work(&Serial)
    }
    pub(super) struct Serial;
    impl Serial {
        pub(super) fn spawn(&self, work: impl FnOnce(&Self) + Send) {
            work(self)
        }
    }
}

// Scheduling changes the partition only. No chunk may rely on its size,
// neighbours or completion order. Keep small workloads on the caller.
const ROSTER_GRAIN: usize = 1024;
const CELL_GRAIN: usize = 16384;
pub const MAX_LANES: usize = 16;

fn lanes(count: usize, grain: usize) -> usize {
    if count < 2 * grain {
        return 1;
    }
    (count / grain).min(backend::helpers() + 1)
}

/// Number of additional execution lanes available to this caller.
#[cfg(feature = "diagnostics")]
pub fn helper_count() -> usize {
    backend::helpers()
}

#[cfg(feature = "diagnostics")]
static TASKS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

#[cfg(feature = "diagnostics")]
static RENDER_TASKS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Simulation work only, never the calling lane or frame composition.
#[cfg(feature = "diagnostics")]
pub fn completed_tasks() -> u32 {
    TASKS.load(core::sync::atomic::Ordering::Relaxed)
}

/// Completed frame partitions on pool threads. A frame can have several.
#[cfg(feature = "diagnostics")]
pub fn render_tasks() -> u32 {
    RENDER_TASKS.load(core::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone, Copy)]
enum Task {
    Simulation,
    Render,
}

impl Task {
    #[inline]
    fn completed(self) {
        // A submitted closure is not evidence of work on another thread.
        #[cfg(all(
            feature = "diagnostics",
            any(feature = "native", feature = "web-threads")
        ))]
        if rayon_core::current_thread_index().is_some() {
            let counter = match self {
                Self::Simulation => &TASKS,
                Self::Render => &RENDER_TASKS,
            };
            counter.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// Avoid allocating parallel staging buffers when a direct pass is cheaper.
pub fn split_roster(count: usize) -> bool {
    lanes(count, ROSTER_GRAIN) > 1
}

/// Observe two independent views. Caller retains the first (usually larger) job.
pub fn join<A, B: Send>(
    work: usize,
    first: impl FnOnce() -> A,
    second: impl FnOnce() -> B + Send,
) -> (A, B) {
    if !split_roster(work) {
        return (first(), second());
    }
    let mut right = None;
    let left = backend::scope(|scope| {
        scope.spawn(|_| {
            right = Some(second());
            Task::Simulation.completed();
        });
        first()
    });
    (
        left,
        right.expect("observation completed before scope exit"),
    )
}

/// Feed each contiguous sub-slice to one lane, with its original start index.
fn split<T: Send>(
    items: &mut [T],
    parts: usize,
    task: Task,
    visit: impl Fn(usize, &mut [T]) + Sync,
) {
    if parts == 1 {
        if !items.is_empty() {
            visit(0, items);
        }
        return;
    }
    let width = items.len().div_ceil(parts);
    let (first, tail) = items.split_at_mut(width);
    let visit = &visit;
    backend::scope(|scope| {
        for (i, part) in tail.chunks_mut(width).enumerate() {
            scope.spawn(move |_| {
                visit((i + 1) * width, part);
                task.completed();
            });
        }
        visit(0, first);
    });
}

/// One reusable output per range, always returned in ascending roster order.
pub fn for_each_chunk<T: Default + Send>(
    count: usize,
    buffers: &mut Vec<T>,
    visit: impl Fn(Range<usize>, &mut T) + Sync,
) {
    if count == 0 {
        buffers.clear();
        return;
    }
    let parts = lanes(count, ROSTER_GRAIN);
    buffers.resize_with(parts, T::default);
    let base = count / parts;
    let extra = count % parts;
    split(buffers, parts, Task::Simulation, |i, slot| {
        let start = base * i + i.min(extra);
        visit(start..start + base + usize::from(i < extra), &mut slot[0]);
    });
}

/// Project a dense map. Contiguous non-overlapping writes do not require a merge.
pub fn for_each_slice<T: Send>(items: &mut [T], visit: impl Fn(usize, &mut [T]) + Sync) {
    split(
        items,
        lanes(items.len(), CELL_GRAIN),
        Task::Simulation,
        visit,
    );
}

/// Divide a dense grid into whole rows, with reusable per-band scratch.
/// Returns false without touching either buffer if a direct pass is cheaper.
/// The caller receives completed bands in scan order, regardless of timing.
#[must_use]
pub fn try_split_rows<T: Send, B: Default + Send>(
    items: &mut [T],
    width: usize,
    buffers: &mut Vec<B>,
    visit: impl Fn(usize, &mut [T], &mut B) + Sync,
) -> bool {
    if width == 0 || !items.len().is_multiple_of(width) {
        return false;
    }
    let rows = items.len() / width;
    let parts = lanes(items.len(), CELL_GRAIN).min(rows);
    if parts < 2 {
        return false;
    }
    let band = rows.div_ceil(parts) * width;
    buffers.resize_with(items.len().div_ceil(band), B::default);
    let (first, rest) = items.split_at_mut(band);
    let (head, tail) = buffers.split_at_mut(1);
    let visit = &visit;
    backend::scope(|scope| {
        for (i, (part, scratch)) in rest.chunks_mut(band).zip(tail).enumerate() {
            scope.spawn(move |_| {
                visit((i + 1) * band, part, scratch);
                Task::Simulation.completed();
            });
        }
        visit(0, first, &mut head[0]);
    });
    true
}

/// Keep the render plane separate from simulation scheduling and diagnostics.
/// Each lane writes at least 256 KiB on a split.
pub fn for_each_frame_slice(pixels: &mut [[u8; 4]], visit: impl Fn(usize, &mut [[u8; 4]]) + Sync) {
    const PIXELS_PER_LANE: usize = 64 * 1024;
    split(
        pixels,
        lanes(pixels.len(), PIXELS_PER_LANE),
        Task::Render,
        visit,
    );
}

#[cfg(test)]
mod tests;
