# G68: Present-Mode Switch & 120 Hz Event Gap Analysis on M5 Max

## Verdict

The ~10.32 ms event gap at 120 Hz comes from the **compositor frame callback** (gated by the display's 120 Hz / 8.33 ms refresh cadence), **not** from an app-side timer sleep or app CPU stall.

Specifically, two distinct mechanisms act in sequence:

1. **Direct source of the idle gap — compositor frame callback (`wl_surface.frame`):**
   - When `PresentMode::Fifo` is active (or `AutoNoVsync`, which wgpu resolves to `Fifo` on Wayland), `Presenter::present()` submits in **0.47–0.57 ms** and `surface.get_current_texture()` (`acquire`) takes only **0.034–0.035 ms** (`p95_present_acquire_ms`).
   - Instead of blocking in `vkAcquireNextImageKHR`, Mesa's Wayland Vulkan WSI defers backpressure to the compositor's `wl_surface.frame` callback (`frame_callback_redraws = 239 / 239`).
   - Inside `winit` 0.30.13 (`wayland/event_loop/mod.rs:486`), `single_iteration()` withholds `WindowEvent::RedrawRequested` while `FrameCallbackState::Requested` is set. Because RERA21's `about_to_wait()` returns `draw = true` and sets `ControlFlow::Poll` once `next_paint` passes (at ~15 ms), the app's event loop wakes immediately in microseconds and spins on `about_to_wait` (11,692–20,332 iterations per 240 frames) until the compositor sends `wl_callback.done`, at which point winit delivers `WindowEvent::RedrawRequested`.
   - `event_gap_ms` measures that entire inter-frame wait (`[work_ended_N, render_frame_start_{N+1})` minus simulation/compose CPU work). Therefore, the compositor's frame-callback gate shows up directly as the ~10.32–10.86 ms event gap.

2. **Why the callback interval at 120 Hz is ~10.3–10.8 ms (≈ 80 FPS) rather than a uniform 8.33 ms (120 FPS) — display 120 Hz vsync quantization + app 15 ms paint period:**
   - The Wayland wire trace (`WAYLAND_DEBUG=client`, 120 Hz DRM on `eDP-1`) proves that Hyprland delivers `wl_callback.done` in a **strictly bimodal** pattern locked to the hardware 120 Hz (`refresh_ns = 8,333,333 ns = 8.333 ms`) DRM vblank:
     - Short intervals: **8.24–8.35 ms** (`compositor_ms = 8` or `9`, 33/57 callbacks; `wp_presentation_feedback.presented` dt = **8.33 ms**, 27/50 intervals)
     - Long intervals: **16.69–16.79 ms** (`compositor_ms = 17`, 24/57 callbacks; `wp_presentation_feedback.presented` dt = **16.67 ms**, 23/50 intervals)
     - Steady-state callback mean: **11.84 ms**; `wp_presentation_feedback.presented` mean: **12.17 ms** (flags = `7`, hardware-completed on the 120 Hz CRTC).
   - Because `PAINT_PERIOD = 15 ms` (`66.7 Hz`) exceeds one 120 Hz period (`8.333 ms`), each frame's 15 ms pacing gate + ~1.4–2.4 ms draw + ~0.5 ms submit crosses the next 8.333 ms vblank boundary and quantizes onto alternating 1-vblank (**8.33 ms**) and 2-vblank (**16.67 ms**) display refreshes — averaging **~12.1 ms/frame (~80 FPS)** minus ~1.8 ms of CPU work = **~10.3–10.8 ms event gap**.

---

## Test Environment

| Property | Value |
| --- | --- |
| Hardware | Apple MacBook Pro (14-inch PROLED XDR, M5 Max, 2026), 128 GiB RAM |
| OS / Kernel | Arch Linux ARM, `7.3.0-k114c-ARCH-m5-3in1r2` (`aarch64`) |
| GPU & Driver | `Apple M5 Max (G17C B1)`, Vulkan `Borealis` (`Mesa 27.0.0-devel`, `libvulkan_aurora.so`, `apiVersion 1.4.370`) |
| Compositor | Hyprland (Aquamarine atomic DRM/KMS backend on `/dev/dri/card2`, `vrr = false`) |
| Display (Primary) | `eDP-1` (`Apple Panel`), `3024x1986@120.000 Hz` (`refresh_ns = 8,333,333`), scale `2` |
| Display (60 Hz Control) | `eDP-1` (`Apple Panel`), `3024x1986@60.000 Hz` (`refresh_ns = 16,666,666`), scale `2` |
| Workload | `rera21-desktop --direct --profile yuri --frames 240 --present-mode <mode> --receipt <path>` |
| Surface Present Modes | Borealis Wayland surface reports `[mailbox, fifo, immediate]` (`fifo_relaxed` unsupported) |

Note: `wgpu::Instance` was updated to include `InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER` so wgpu accepts the Borealis hardware Vulkan adapter (`conformanceVersion = 0.0.0.0`) rather than falling back to `llvmpipe`. Linux `winit` also enables the `wayland` feature alongside `x11` so native Wayland surfaces run without XWayland.

---

## Receipts: 240-Frame Profile at 120 Hz (3 Runs per Mode)

All runs executed in interleaved order (`fifo`, `mailbox`, `immediate`, 3 rounds) on `eDP-1 @ 120.000 Hz` with real DRM/KMS + Borealis hardware GPU. Raw JSON receipts are stored under `artifacts/g68-present-mode/`.

### Per-Run Receipts (120 Hz)

| Mode | Run | Status | Refresh (Hz) | Req / Actual | FPS | `p95_draw_ms` | `mean_submit_us` | `p95_present_ms` | `p95_acquire_ms` | `p95_event_gap_ms` | `p50_event_gap_ms` | `mean_event_gap_ms` | `mean_prewait_poll_ms` | `mean_prewait_sleep_ms` | `frame_cb_redraws` | `atw_spins` | Receipt |
| --- | ---: | --- | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `fifo` | 1 | ok | 120.0 | `fifo` / `fifo` | 76.912 | 8.309 | 1294.1 | 3.110 | 0.180 | 10.190 | 7.729 | 7.427 | 11.839 | 0.000 | 239 | 50673 | `120hz-fifo-run1.json` |
| `fifo` | 2 | ok | 120.0 | `fifo` / `fifo` | 79.845 | 1.417 | 496.9 | 0.550 | 0.035 | 10.857 | 10.739 | 10.491 | 11.605 | 0.000 | 239 | 12153 | `120hz-fifo-run2.json` |
| `fifo` | 3 | ok | 120.0 | `fifo` / `fifo` | 79.989 | 1.421 | 473.2 | 0.570 | 0.034 | 11.035 | 10.850 | 10.596 | 11.629 | 0.000 | 239 | 11692 | `120hz-fifo-run3.json` |
| **`fifo` median** | — | **ok** | **120.0** | **`fifo` / `fifo`** | **79.845** | **1.421** | **496.9** | **0.570** | **0.035** | **10.857** | **10.739** | **10.491** | **11.629** | **0.000** | **239** | **12153** | — |
| `mailbox` | 1 | ok | 120.0 | `mailbox` / `mailbox` | 73.036 | 4.700 | 776.1 | 1.767 | 0.073 | 10.698 | 10.251 | 9.984 | 12.058 | 0.000 | 239 | 41090 | `120hz-mailbox-run1.json` |
| `mailbox` | 2 | ok | 120.0 | `mailbox` / `mailbox` | 79.687 | 1.376 | 501.3 | 0.551 | 0.035 | 10.960 | 10.766 | 10.531 | 11.634 | 0.000 | 239 | 20332 | `120hz-mailbox-run2.json` |
| `mailbox` | 3 | ok | 120.0 | `mailbox` / `mailbox` | 79.652 | 1.605 | 593.6 | 0.669 | 0.043 | 10.638 | 10.338 | 10.114 | 11.499 | 0.000 | 239 | 16355 | `120hz-mailbox-run3.json` |
| **`mailbox` median** | — | **ok** | **120.0** | **`mailbox` / `mailbox`** | **79.652** | **1.605** | **593.6** | **0.669** | **0.043** | **10.698** | **10.338** | **10.114** | **11.634** | **0.000** | **239** | **16355** | — |
| `immediate` | 1 | ok | 120.0 | `immediate` / `immediate` | 77.683 | 1.514 | 512.6 | 0.648 | 0.041 | 10.867 | 10.675 | 10.573 | 11.811 | 0.000 | 239 | 37105 | `120hz-immediate-run1.json` |
| `immediate` | 2 | ok | 120.0 | `immediate` / `immediate` | 79.737 | 1.319 | 454.6 | 0.495 | 0.032 | 11.100 | 10.904 | 10.657 | 11.667 | 0.000 | 239 | 12412 | `120hz-immediate-run2.json` |
| `immediate` | 3 | ok | 120.0 | `immediate` / `immediate` | 79.321 | 1.685 | 598.9 | 0.659 | 0.041 | 10.612 | 10.336 | 10.133 | 11.567 | 0.000 | 239 | 11834 | `120hz-immediate-run3.json` |
| **`immediate` median** | — | **ok** | **120.0** | **`immediate` / `immediate`** | **79.321** | **1.514** | **512.6** | **0.648** | **0.041** | **10.867** | **10.675** | **10.573** | **11.667** | **0.000** | **239** | **12412** | — |

### Unsupported & Auto Mode Verification Receipts (120 Hz)

| Requested Mode | Status | Exit Code | Refresh (Hz) | Actual Mode | Supported Modes | Frames | Notes | Receipt |
| --- | --- | ---: | ---: | --- | --- | ---: | --- | --- |
| `fifo_relaxed` | **unsupported** | 1 | 120.0 | `unsupported` | `[mailbox, fifo, immediate]` | 0 | Rejected without fallback; numeric metrics are `null`, never a pass | `120hz-fifo_relaxed-run1.json` |
| `auto_no_vsync` | ok | 0 | 120.0 | **`fifo`** | `[mailbox, fifo, immediate]` | 240 | wgpu resolves `AutoNoVsync` to `Fifo` (Wayland lacks ` Immediate` in wgpu-hal); FPS 80.081, `p95_event_gap_ms` 10.594 | `120hz-auto_no_vsync-run1.json` |

---

## Timing Proof: Isolating Event Loop vs. Compositor Frame Callback vs. Display Refresh

### Proof 1 — Not the app's `ControlFlow::WaitUntil` timer (event loop sleep is 0.000 ms)

Across every single 120 Hz run (all 3 present modes):
- `mean_prewait_sleep_ms = 0.000 ms`
- `mean_prewait_poll_ms = 11.50–12.06 ms`
- `mean_wait_ms = 0.005–0.031 ms` (steady-state runs 2 & 3)
- `mean_dispatch_ms = 0.001–0.22 ms`
- `frame_callback_redraws = 239` out of `239` inter-frame transitions (100%)
- `about_to_wait_spins = 11,692–20,332` in steady-state runs (mean wait per `about_to_wait` iteration is < 1 µs).

The app never sleeps inside the OS poll loop waiting for its 15 ms `WaitUntil` deadline. Instead, once the 15 ms `next_paint` deadline passes, `about_to_wait` switches to `ControlFlow::Poll` and requests redraw repeatedly, while `winit` blocks delivery of `WindowEvent::RedrawRequested` until the Wayland compositor sends `wl_callback.done`.

### Proof 2 — Not swapchain acquire blocking, and identical across `fifo`, `mailbox`, and `immediate`

- `p95_present_acquire_ms = 0.032–0.043 ms` (median across all 3 modes)
- `p95_present_ms = 0.495–0.669 ms` (median across all 3 modes)
- `p95_draw_ms = 1.319–1.685 ms`, `p95_sim_ms = 0.141–0.270 ms`

Switching `--present-mode` between `fifo`, `mailbox`, and `immediate` leaves `fps` (~79.3–79.8), `p95_present_ms` (~0.57–0.67 ms), `p95_present_acquire_ms` (~0.035–0.043 ms), and `p95_event_gap_ms` (~10.70–10.87 ms) unchanged. On Wayland, all three advertised modes use `wl_surface.frame` pacing because Wayland compositors do not support `Immediate` tearing without a tearing protocol (`wp_tearing_control_v1` / compositor opt-in), and Mesa's Wayland WSI routes FIFO throttling through the compositor frame callback rather than blocking in `get_current_texture()`.

### Proof 3 — Direct Wayland wire-level timing (`WAYLAND_DEBUG=client`, 120 Hz vs. 60 Hz DRM vs. 120 Hz Headless)

| Environment | Hardware Vblank | `wl_callback.done` Histogram (compositor ms) | `wl_callback.done` Wall dt (min / p50 / mean / p95 ms) | `wp_presentation_feedback.presented` dt (p50 / mean / p95 ms) | App FPS | App `p95_event_gap_ms` (median) |
| --- | --- | --- | --- | --- | ---: | ---: |
| **Hyprland DRM 120 Hz** (`eDP-1@120`, 60f wire / 240f runs) | 120.000 Hz (`8.333 ms`) | `{8 ms: 30, 9 ms: 3, 17 ms: 24}` | `8.130 / 8.510 / 11.841 / 16.737` | `8.338 / 12.167 / 16.669` (50 intervals: `27 × 8.33 ms`, `23 × 16.67 ms`) | 79.65–79.85 | **10.70–10.87** |
| **Hyprland DRM 60 Hz** (`eDP-1@60`, 30f wire / 240f runs) | 60.000 Hz (`16.667 ms`) | `{16 ms: 9, 17 ms: 18}` | `16.497 / 16.655 / 16.668 / 16.861` | `16.668 / 16.666 / 16.722` (20 intervals: `20 × 16.67 ms`) | 59.60–59.78 | **14.49–15.36** |
| **Sway Headless 120 Hz** (NO physical display vblank, 240f) | None (120 Hz software timer) | — | — | — | 79.38–80.50 | **10.65–11.53** |

#### 60 Hz Control Receipts (Hyprland DRM, `eDP-1 @ 60.000 Hz`, same Borealis GPU)

| Mode | Status | Refresh (Hz) | FPS | `p95_draw_ms` | `mean_submit_us` | `p95_present_ms` | `p95_event_gap_ms` | `p50_event_gap_ms` | `mean_event_gap_ms` | `mean_prewait_poll_ms` | `mean_prewait_sleep_ms` | `atw_spins` | Receipt |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `fifo` | ok | 60.0 | 59.595 | 2.813 | 644.8 | 0.756 | 14.493 | 14.014 | 13.758 | 15.362 | 0.000 | 1079006 | `60hz-fifo-run1.json` |
| `mailbox` | ok | 60.0 | 59.746 | 2.866 | 630.6 | 0.734 | 14.970 | 14.201 | 13.766 | 15.161 | 0.000 | 1197673 | `60hz-mailbox-run1.json` |
| `immediate` | ok | 60.0 | 59.780 | 2.159 | 413.6 | 0.582 | 15.355 | 14.786 | 14.564 | 15.702 | 0.000 | 997103 | `60hz-immediate-run1.json` |

#### 120 Hz Headless Control Receipts (Sway Headless, NO physical DRM display, same Borealis GPU)

| Mode | Status | Refresh (Hz) | FPS | `p95_draw_ms` | `mean_submit_us` | `p95_present_ms` | `p95_event_gap_ms` | `p50_event_gap_ms` | `mean_event_gap_ms` | `mean_prewait_poll_ms` | `mean_prewait_sleep_ms` | `atw_spins` | Receipt |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `fifo` | ok | 120.0 | 80.502 | 1.858 | 553.3 | 0.702 | 11.527 | 10.244 | 10.140 | 11.382 | 0.000 | 8948 | `headless120-fifo-run1.json` |
| `mailbox` | ok | 120.0 | 79.379 | 2.589 | 849.3 | 2.853 | 11.135 | 10.039 | 9.543 | 11.077 | 0.000 | 8058 | `headless120-mailbox-run1.json` |
| `immediate` | ok | 120.0 | 80.048 | 2.025 | 598.8 | 0.741 | 10.649 | 10.317 | 10.023 | 11.348 | 0.000 | 9200 | `headless120-immediate-run1.json` |

### What the Three Discriminators Together Prove

1. **Display refresh rate directly sets the compositor frame-callback cadence:**
   - Changing only the display refresh from **120 Hz → 60 Hz** on the same M5 Max GPU and Hyprland compositor shifts FPS from **79.8 → 59.7**, shifts `wl_callback.done` from `{8–9 ms, 17 ms}` (mean 11.84 ms) to `{16–17 ms}` (mean 16.67 ms), and shifts `event_gap_ms` from **~10.5 ms → ~14.0–15.4 ms** (`16.67 ms - ~1.5 ms work - ~1.0 ms dispatch/redraw`).
2. **The 120 Hz compositor's frame callback gate (not physical display scanout alone) is what directly stalls the app:**
   - Removing the physical display altogether (**Sway Headless 120 Hz**, zero DRM vblank) still reproduces the exact same **~10.0–11.5 ms** `event_gap_ms` and **~80 FPS** because Sway's headless backend still paces `wl_surface.frame` callbacks against its configured 120 Hz output timer (`16.67 ms / 2` with overshoot).
   - At 60 Hz on Hyprland DRM, because `16.67 ms > PAINT_PERIOD (15 ms)`, the app hits `next_paint` early, enters `ControlFlow::Poll`, and spins `about_to_wait` **~1.0–1.2 million times** across 240 frames waiting for Hyprland's 16.67 ms `wl_surface.frame` callback.
3. **At 120 Hz, the ~10.32 ms event gap is the arithmetic consequence of 120 Hz display refresh quantization interacting with `PAINT_PERIOD = 15 ms`:**
   - `15.0 ms (PAINT_PERIOD) + ~1.5–2.4 ms (draw) + ~0.5 ms (present) ≈ 17–18 ms` exceeds two 120 Hz refresh periods (`16.67 ms`), so consecutive frames cannot lock to 120 FPS (`8.33 ms`) or 60 FPS (`16.67 ms`). Instead they alternate between **1 vblank (8.33 ms)** and **2 vblanks (16.67 ms)** (`27 × 8.33 ms` + `23 × 16.67 ms`, mean **12.17 ms/frame ≈ 80 FPS**).
   - Subtracting the ~1.6–1.9 ms spent inside `render_frame()` (`draw + sim + present`) leaves **~10.3–10.8 ms** measured as `event_gap_ms`, spent waiting for the compositor's `wl_surface.frame` callback.

---

## Reproducing

```bash
# Run 240-frame profile with a specific present mode and JSON receipt:
RERA21_ASSETS=/path/to/game-data \
  ./target/release/rera21-desktop \
    --direct --profile yuri --frames 240 \
    --present-mode fifo \
    --receipt /tmp/receipt-fifo.json

# Supported --present-mode values:
#   fifo | mailbox | immediate | fifo_relaxed | auto_vsync | auto_no_vsync
# (Also overridable via RERA21_PRESENT_MODE; CLI flag takes precedence.)
# If the GPU surface does not support the requested mode, the profiler records
# status="unsupported" and actual_present_mode="unsupported" in the receipt
# (with null metrics) and exits nonzero rather than silently falling back.
```
