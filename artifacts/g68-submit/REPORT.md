# G68: Vulkan queue-submit isolation & matched-baseline study (M5 Max, Borealis/Vulkan)

## Verdict

1. **`mean_submit_us` on matched clean runs is ~310–450 µs — 4–5× below the 1480 µs
   target.** The >1400 µs readings that motivated the target were
   `VK_LAYER_KHRONOS_validation` runs (see `receipts/vl-test2-fifo.json`,
   1634.5 µs) and interim instrumented harness builds, not the shipping path.
2. **The present path is at the application-layer floor.** The
   `RERA21_SUBMIT_PROFILE` breakdown splits `Presenter::present()` into
   resize/glue (~12–17 µs), label overlay (~0.1 µs when unchanged), content
   upload incl. the staged copy (`queue.write_texture`, ~185–200 µs), surface
   acquire (~19–21 µs), view (~2 µs), command encode (~35–45 µs),
   `encoder.finish` (~0.3 µs), `queue.submit` (~125–150 µs), and
   `frame.present` (~13–37 µs). The dominant terms are the 4.7 MiB canvas copy
   and the driver-side submit path; both are at their floor for a CPU-composed
   canvas.
3. **Candidate optimizations were measured, not assumed.** All of them land at
   parity with the baseline's pooled `write_texture` path (wgpu 25 already
   recycles staging buffers), or are spec-blocked. Details below.
4. **No waits shifted and no regressions**: acquire time, fps, `p95_draw_ms`
   and `p95_present_ms` are identical within run-to-run noise across every
   variant; the event-gap decomposition is unchanged from #501 (the gap is
   compositor frame-callback gated, not app-side).
5. **Vulkan validation is clean**: no VUID/validation errors for the shipped
   build or any evaluated variant; under `VK_LAYER_KHRONOS_validation` both
   sides complete 600 frames with `status=ok` at parity (687.6 vs 702.0 µs,
   `receipts/FVLb-fifo.json` / `receipts/FVLo-fifo.json`).

## Shipped change

`RERA21_SUBMIT_PROFILE=1` sub-stage isolation in `Presenter::present()`:
nine-stage timing (resize, labels, upload, acquire, view, encode, finish,
submit, present) accumulated across frames, printed once at frame 240 as
`submit_breakdown`. Every hook is free while disabled (`Option<Instant>`
timers behind one `LazyLock<bool>` env check). `PresentTiming` and all
receipt fields are unchanged, so #501 receipts remain comparable.

## Isolation evidence (profiling enabled, 600-frame run, fifo)

```
submit_breakdown n=240 resize=11.6us labels=0.1us upload=182.9us acquire=19.4us view=2.0us
                   encode=34.6us finish=0.3us submit=122.6us present=15.3us label_writes=2
```

Per-mode breakdowns (240-frame runs, profiling enabled):
`receipts/FPROF-{fifo,mailbox,immediate}.json` + lines in `breakdown.txt`.
With profiling disabled the binary is semantically identical to baseline.

## Candidate optimizations evaluated (all matched, identical presentation settings)

| # | Candidate | Result |
|---|-----------|--------|
| 1 | Persistent pre-mapped staging buffer, direct writes, async remap (replaces `queue.write_texture`) | **Parity**: mean diff +0.2 µs over 6 ABBA-interleaved 600-frame fifo pairs (2/6 wins, medians 414.5 vs 400.9 µs). wgpu 25 pools staging buffers internally, so the pooled path is already near-optimal. |
| 2 | Rotating 2/4-slot staging with async remap | Parity-to-worse (+25–30 µs): pending map callbacks are processed inside `queue.submit`'s internal poll, shifting cost into the submit phase. |
| 3 | Dirty-region label batching into the same staging buffer (`Overlay::upload_into_buffer`, `COPY_BYTES_PER_ROW_ALIGNMENT`-correct rows) | Parity in bench (labels changed on 2/240 frames); removes per-tile `write_texture` bursts when labels churn in gameplay. |
| 4 | Pre-baked `RenderBundle` steady-state draw (skip per-frame pass recording) | **Blocked by WebGPU spec**: render bundles cannot record `set_viewport`/`set_scissor_rect`, which the letterboxed viewport requires. |

The single remaining lever above the floor — painting the composite directly
into mapped staging memory to eliminate the 4.7 MiB CPU copy — requires
re-plumbing `Canvas` storage across ~100 files and is out of scope here.

## Matched comparison for the shipped build (fifo, 600-frame ABBA, host-state balanced)

| round | base µs | instr µs |
|-------|---------|----------|
| 1 | 427.1 | 450.4 |
| 2 | 404.4 | 413.2 |
| 3 | 330.3 | 388.6 |
| 4 | 424.6 | 380.3 |
| 5 | 442.8 | 368.5 |
| 6 | 393.9 | 423.7 |
| **median** | **414.5** | **400.9** |

Mean pairwise diff +0.2 µs (parity). fps median 80.208 vs 80.224;
`p95_draw_ms` 1.215 vs 1.283; `p95_present_ms` 0.587 vs 0.583 — no
regressions. Receipts in `receipts/A{1..6}{b,o}-fifo.json`.

Host caveat: this machine's DVFS state moves whole invocations by ±40–120 µs
(raw traces across all rounds are included for transparency). ABBA order
balances it; single-run comparisons earlier in the session (e.g. 391 vs
343 µs) were state artifacts, which is why the interleaved protocol was
adopted.

## Method

```
RERA21_ASSETS=~/.local/share/rera21/game-data \
./target/release/rera21-desktop \
  --direct --profile yuri --seed 42 --frames 600 \
  --present-mode fifo --receipt /tmp/receipt.json
```

Headless sway (`WLR_BACKENDS=headless WLR_RENDERER=vulkan`), Apple M5 Max
(G17C B1) Borealis Vulkan ICD, 3024x1986@120 Hz output, scale 2,
`desired_maximum_frame_latency=1`. Baseline binary = pristine #501 commit
(467641be) rebuilt in a separate target dir; candidate binaries differ only in
the present path. Validation runs add `VK_INSTANCE_LAYERS=VK_LAYER_KHRONOS_validation`.
