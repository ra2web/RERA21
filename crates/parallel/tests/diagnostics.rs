//! Each integration test binary has its own pool and task counter.
#![cfg(feature = "diagnostics")]

use std::sync::atomic::{AtomicU32, Ordering};

use rera21_parallel::{
    completed_tasks, for_each_chunk, for_each_frame_slice, for_each_slice, helper_count, join,
    render_tasks,
};

#[test]
fn only_completed_helper_partitions_count() {
    let here = std::thread::current().id();
    let helpers = helper_count();
    let mut parts = Vec::new();
    let mut cells = vec![0u8; 65536];

    // The coordinator does all the work below the scheduling threshold.
    for_each_chunk(1, &mut parts, |range, n| *n = range.len());
    assert_eq!(parts, [1]);
    assert_eq!(completed_tasks(), 0);

    // A split join always keeps its first operation on the caller.
    let who = || std::thread::current().id();
    let (first, second) = join(4096, who, who);
    assert_eq!(first, here);
    assert_eq!(second != here, helpers > 0);
    assert_eq!(completed_tasks(), u32::from(second != here));

    for_each_chunk(65536, &mut parts, |range, n| *n = range.len());
    assert_eq!(parts.len(), helpers + 1);
    assert_eq!(parts.iter().sum::<usize>(), 65536);
    let after_chunks = u32::from(second != here) + helpers as u32;
    assert_eq!(completed_tasks(), after_chunks);

    let observed = AtomicU32::new(0);
    for_each_slice(&mut cells, |_, rows| {
        rows.fill(1);
        if who() != here {
            observed.fetch_add(1, Ordering::Relaxed);
        }
    });
    assert!(cells.iter().all(|&v| v == 1));
    let simulation = after_chunks + observed.into_inner();
    assert_eq!(completed_tasks(), simulation);
    assert_eq!(render_tasks(), 0);

    let mut pixels = vec![[0; 4]; 256 * 1024 + 1];
    let rendered = AtomicU32::new(0);
    for_each_frame_slice(&mut pixels, |start, part| {
        for (offset, pixel) in part.iter_mut().enumerate() {
            *pixel = ((start + offset) as u32).to_le_bytes();
        }
        if who() != here {
            rendered.fetch_add(1, Ordering::Relaxed);
        }
    });
    assert!(
        pixels
            .iter()
            .enumerate()
            .all(|(i, &p)| u32::from_le_bytes(p) == i as u32)
    );
    assert_eq!(render_tasks(), rendered.into_inner());
    assert_eq!(render_tasks() > 0, helpers > 0);
    assert_eq!(completed_tasks(), simulation);
}
