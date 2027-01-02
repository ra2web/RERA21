# M5 Max native Wayland Vulkan profile

- **Run:** 2027-01-02 12:57:52 UTC, Apple M5 Max (G17C B1), aarch64 Linux `7.3.0-k114c-ARCH-m5-3in1r2`.
- **RERA21:** [`c93d0fc4a87df34addc65c00063b027c8b2beb55`](https://github.com/joshuaswarren/RERA21/commit/c93d0fc4a87df34addc65c00063b027c8b2beb55), release build with the locked dependencies. The receipt was added after the run.
- **Mesa:** [`d3ab9bb2a0872ecc9e23b4d62e4fbdb0c8df574b`](https://github.com/joshuaswarren/mesa-1/commit/d3ab9bb2a0872ecc9e23b4d62e4fbdb0c8df574b), Borealis, package `vulkan-aurora 1:27.0.0_devel.20261220.243657.d3ab9bb2a08-3`. The driver reported conformance version `0.0.0.0`, so the run explicitly allowed nonconformant adapters in wgpu and selected only the Aurora ICD.
- **Session:** Sway 1.12 on active local `seat0`, `tty8` (`Type=wayland`, `Class=user`, `Active=yes`), using the DRM backend with physical outputs DP-7 (5120×2880 at 60 Hz) and eDP-1 (3024×1986 at 120 Hz). No Xvfb or headless compositor. The RERA21 process had `DISPLAY` and `WAYLAND_SOCKET` unset and `WAYLAND_DISPLAY=wayland-2`.
- **Workload:** Yuri's Revenge direct skirmish, seed 42, 240 frames at 1280×960. The app selected Vulkan `Immediate` presentation.

| Run | Present mode | fps | p95_draw_ms | mean_submit_us | p95_present_ms |
| --- | --- | ---: | ---: | ---: | ---: |
| Native Wayland / Borealis | `Immediate` | 59.989 | 1.890 | 333.02 | 0.502 |
| Supplied XWayland/Xvfb baseline | Not supplied | 79.2 | — | — | — |

Native was 19.211 fps below the supplied baseline. This is not a matched A/B: the earlier baseline's timings, mode, and output configuration were not supplied. `Immediate` is the Vulkan swapchain mode, not a guarantee of an unpaced compositor. `mean_submit_us` and `p95_present_ms` are CPU-side timings emitted by RERA21, not display scanout latency.

## Native run and controls

From the test commit, build with `cargo build --locked --release -p rera21-desktop`. In a live Wayland desktop session, point `ASSETS` at an existing local copy of the game data and run:

```sh
export RERA21_CONFIG_DIR="$(mktemp -d)"
export RERA21_AUDIO=silent
export VK_DRIVER_FILES=/usr/share/vulkan/icd.d/aurora_icd.aarch64.json
export WGPU_ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER=1

env -u DISPLAY -u WAYLAND_SOCKET -u RERA21_WINDOW_BACKEND \
  target/release/rera21-desktop --assets "$ASSETS" --profile yuri --direct --seed 42 --frames 240
```

Native run (exit `0`):

```text
presenter surface=wayland extension=VK_KHR_wayland_surface backend=Vulkan device="Apple M5 Max (G17C B1)" driver="Borealis" driver_info="Mesa 27.0.0-devel (git-d3ab9bb2a0), Borealis" present_mode=Immediate
resized frame=0 surface=1280x960
resized frame=1 surface=1280x960
world_profile paints=319 presented=240 sampled=5104 candidates=5104 drawn=7018 mean_pose_us=1.78 mean_ground_us=98.75 mean_fog_us=180.10 mean_scenery_us=235.19 mean_bodies_us=233.95 mean_scale_us=0.11 mean_submit_us=333.02
pacing p95_present_ms=0.502 p95_event_gap_ms=15.829 tail_p95_present_ms=0.439 tail_p95_event_gap_ms=15.827
profile p95_sim_ms=0.491 p95_draw_ms=1.890 tail_p95_ms=16.919 tail_p95_sim_ms=0.433 tail_p95_draw_ms=1.724 p99_ms=17.007 over50=0
frames=240 resolution=1280x960 elapsed_ms=4000.733 tick=317 fps=59.989 p95_ms=16.889 p95_samples=0..240
```

Negative control: keep Sway's XWayland `DISPLAY` set (`:1` in this session) but remove both ways of finding the Wayland connection. This exited `1` before creating a window and did not log `VK_KHR_wayland_surface`:

```sh
env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u RERA21_WINDOW_BACKEND \
  target/release/rera21-desktop --assets "$ASSETS" --profile yuri --direct --seed 42 --frames 1
```

```text
no Wayland session (WAYLAND_DISPLAY and WAYLAND_SOCKET are unset); for X11/XWayland, set RERA21_WINDOW_BACKEND=x11 and DISPLAY
```

Explicit fallback: in that same control environment, set `RERA21_WINDOW_BACKEND=x11` instead of unsetting it. The five-frame smoke run exited `0` and logged `presenter surface=x11 backend=Vulkan` on the same Borealis device, with no Wayland extension in the presenter log. This short control is not a performance baseline.
