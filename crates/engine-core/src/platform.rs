//! Native OS window loop: winit ApplicationHandler, wgpu present, scripted input.

#[cfg(target_os = "macos")]
mod branding;
mod displays;
mod title;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod updates;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use winit::dpi::{LogicalSize, Size};
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::canvas::Canvas;
use crate::commands::Chord;
use crate::config::{Config, PresentMode};
use crate::game::{Game, INPUT_SLICE};
use crate::menu::font::Overlay;
use crate::present::{CONTENT_HEIGHT, CONTENT_WIDTH, Presenter, SurfacePresentInfo, logical};

#[cfg(target_os = "macos")]
mod mac_mouse;

// Pace the surface independently. A simulation wake does not imply a repaint.
const PAINT_PERIOD: Duration = Duration::from_millis(15);

/// Run the desktop shell until the window closes, the game quits, or `--frames` completes.
pub fn run(
    cfg: Config,
    on_window_ready: Option<fn(usize)>,
    #[cfg(target_os = "android")] android_app: winit::platform::android::activity::AndroidApp,
) -> Result<(), String> {
    #[cfg(not(target_os = "ios"))]
    let _ = on_window_ready;
    let frames_limit = cfg.frames;
    let requested_present_mode = cfg.present_mode;
    let receipt_path = cfg.receipt.clone();
    let snapshot = cfg.snapshot.clone();
    let script = match &cfg.script {
        Some(path) => load_script(path)?,
        None => Vec::new(),
    };

    let offscreen = cfg.offscreen;
    let fixed_step = fixed_capture(offscreen, &script)?;
    if fixed_step && frames_limit.is_none() {
        return Err("fixed-step requires --frames".into());
    }
    // Mid-run captures activate only with `--frames` + `--script` + `--snapshot`.
    let capture_frames = plan_capture_frames(&script, frames_limit.is_some(), snapshot.is_some());

    let title = title::Title::new(cfg.interactive(), cfg.direct);
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    let updates = updates::Check::new(&cfg, crate::BUILD_LABEL);
    let game = Game::new_boxed(cfg)?;

    // Only `--frames` measurement keeps wall samples; capacity is the bound.
    let frame_ms = match frames_limit {
        Some(n) if !offscreen => Vec::with_capacity(n as usize),
        _ => Vec::new(),
    };

    let mut app = Box::new(App {
        title,
        displays: displays::Displays::default(),
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        updates,
        game,
        #[cfg(target_os = "ios")]
        on_window_ready,
        canvas: Canvas::new(),
        window: None,
        presenter: None,
        offscreen: offscreen.then(|| Overlay::new(CONTENT_WIDTH, CONTENT_HEIGHT)),
        surface_w: CONTENT_WIDTH,
        surface_h: CONTENT_HEIGHT,
        measure_size: PhysicalSize::new(CONTENT_WIDTH, CONTENT_HEIGHT),
        script,
        script_index: 0,
        frames_limit,
        requested_present_mode,
        surface_present: None,
        unsupported_present_mode: None,
        refresh_mhz: None,
        receipt_path,
        snapshot,
        capture_frames,
        effect_captures: Vec::new(),
        presented: 0,
        submissions: Vec::new(),
        frame_ms,
        sim_ms: Vec::new(),
        draw_ms: Vec::new(),
        present_ms: Vec::new(),
        present_upload_ms: Vec::new(),
        present_acquire_ms: Vec::new(),
        present_submit_ms: Vec::new(),
        event_gap_ms: Vec::new(),
        gap_pre_wait_ms: Vec::new(),
        gap_wait_ms: Vec::new(),
        gap_dispatch_ms: Vec::new(),
        gap_redraw_ms: Vec::new(),
        gap_prewait_poll_ms: Vec::new(),
        gap_prewait_sleep_ms: Vec::new(),
        gap_wait_timer_ms: Vec::new(),
        gap_wait_cb_ms: Vec::new(),
        gap_wait_os_ms: Vec::new(),
        control_flow_poll_count: 0,
        control_flow_wait_until_count: 0,
        wait_until_ms: Vec::new(),
        about_to_wait_spins: 0,
        about_to_wait_draws: 0,
        about_to_wait_early_wakes: 0,
        frame_callback_redraws: 0,
        frame_callback_requested_this_gap: false,
        work_ended: None,
        work_end_control_flow: None,
        last_pre_wait_elapsed: Duration::ZERO,
        last_work_to_atw_elapsed: Duration::ZERO,
        last_work_to_atw_spins: 0,
        last_redraw_request: None,
        move_submit_ms: Vec::new(),
        last_frame: Instant::now(),
        next_paint: Instant::now(),
        next_lan: Instant::now(),
        shown_tick: 0,
        compose_elapsed: Duration::ZERO,
        sim_elapsed: Duration::ZERO,
        fixed_step,
        started: Instant::now(),
        focused: true,
        visibility: Visibility::default(),
        surface_needs_resize: false,
        dragging: false,
        #[cfg(target_os = "ios")]
        scroll_accum: tactum::ScrollAccumulator::default(),
        #[cfg(target_os = "ios")]
        pointer_lock: tactum::PointerLockPolicy::default(),
        #[cfg(target_os = "macos")]
        mouse: mac_mouse::Mouse::default(),
        cursor_physical: None,
        cursor_hidden: false,
        pointer_logical: None,
        modifiers: ModifiersState::empty(),
        fatal: None,
        finished: false,
    });

    // Creating the native event loop alone can activate the application.
    // Scripted captures need neither a window nor a GPU surface.
    if offscreen {
        app.game.display.use_virtual_screen();
        while !app.finished {
            if !fixed_step {
                loop {
                    let (draw, wake) = app.dispatch(true);
                    if draw {
                        break;
                    }
                    if let ControlFlow::WaitUntil(deadline) = wake {
                        std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
                    }
                }
            }
            app.render_frame()?;
        }
    } else {
        let mut builder = EventLoop::builder();
        #[cfg(target_os = "android")]
        {
            use winit::platform::android::EventLoopBuilderExtAndroid;
            builder.with_android_app(android_app);
        }
        let event_loop = builder.build().map_err(|e| format!("event loop: {e}"))?;
        #[cfg(target_os = "ios")]
        crate::host_hooks::set_event_loop_proxy(event_loop.create_proxy());
        event_loop.set_control_flow(ControlFlow::Wait);
        event_loop
            .run_app(app.as_mut())
            .map_err(|e| format!("event loop: {e}"))?;
    }

    if let Some(err) = app.fatal {
        if let Some(receipt) = app.unsupported_present_mode {
            return Err(receipt.to_string());
        }
        return Err(err);
    }
    Ok(())
}

/// Occlusion stops surface delivery and shell movies. A local battle can
/// still advance until the system suspends or the surface loses its size.
#[derive(Default)]
struct Visibility {
    occluded: bool,
    suspended: bool,
    zero_sized: bool,
    hidden_at: Option<Instant>,
}

impl Visibility {
    fn drawable(&self) -> bool {
        !self.suspended && self.hidden_at.is_none()
    }

    fn host_available(&self) -> bool {
        !self.suspended && !self.zero_sized
    }

    fn can_advance(&self, lan: bool) -> bool {
        !self.suspended && (!self.zero_sized || lan)
    }

    fn background_lan(&self, focused: bool, lan: bool) -> bool {
        lan && !self.suspended && (!focused || !self.drawable())
    }

    fn needs_frames(&self, playing: bool) -> bool {
        self.drawable() || self.host_available() && playing
    }

    fn accepts_input(&self, focused: bool) -> bool {
        focused && self.drawable()
    }

    fn update(&mut self, w: u32, h: u32, measuring: bool, now: Instant) -> Option<Instant> {
        self.zero_sized = w == 0 || h == 0;
        if !self.host_available() || (self.occluded && !measuring) {
            self.hidden_at.get_or_insert(now);
            None
        } else {
            self.hidden_at.take()
        }
    }
}

struct App {
    title: title::Title,
    displays: displays::Displays,
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    updates: Option<updates::Check>,
    game: Box<Game>,
    #[cfg(target_os = "ios")]
    on_window_ready: Option<fn(usize)>,
    canvas: Canvas,
    window: Option<Arc<Window>>,
    presenter: Option<Presenter>,
    offscreen: Option<Overlay>,
    surface_w: u32,
    surface_h: u32,
    measure_size: PhysicalSize<u32>,
    script: Vec<ScriptEvent>,
    script_index: usize,
    frames_limit: Option<u32>,
    requested_present_mode: PresentMode,
    surface_present: Option<SurfacePresentInfo>,
    unsupported_present_mode: Option<serde_json::Value>,
    refresh_mhz: Option<u32>,
    receipt_path: Option<PathBuf>,
    snapshot: Option<PathBuf>,
    /// Zero-based frames to PNG after present; empty when capture is inactive.
    capture_frames: HashSet<u32>,
    effect_captures: Vec<(String, usize)>,
    presented: u32,
    /// Only collected for real-time, surface-free measurements. Defer output
    /// until the run ends so pipe backpressure cannot change the schedule.
    submissions: Vec<(Duration, u32)>,
    frame_ms: Vec<f64>,
    sim_ms: Vec<f64>,
    draw_ms: Vec<f64>,
    present_ms: Vec<f64>,
    present_upload_ms: Vec<f64>,
    present_acquire_ms: Vec<f64>,
    present_submit_ms: Vec<f64>,
    event_gap_ms: Vec<f64>,
    gap_pre_wait_ms: Vec<f64>,
    gap_wait_ms: Vec<f64>,
    gap_dispatch_ms: Vec<f64>,
    gap_redraw_ms: Vec<f64>,
    gap_prewait_poll_ms: Vec<f64>,
    gap_prewait_sleep_ms: Vec<f64>,
    gap_wait_timer_ms: Vec<f64>,
    gap_wait_cb_ms: Vec<f64>,
    gap_wait_os_ms: Vec<f64>,
    control_flow_poll_count: u64,
    control_flow_wait_until_count: u64,
    wait_until_ms: Vec<f64>,
    about_to_wait_spins: u64,
    about_to_wait_draws: u64,
    about_to_wait_early_wakes: u64,
    frame_callback_redraws: u64,
    frame_callback_requested_this_gap: bool,
    work_ended: Option<Instant>,
    work_end_control_flow: Option<ControlFlow>,
    last_pre_wait_elapsed: Duration,
    last_work_to_atw_elapsed: Duration,
    last_work_to_atw_spins: u64,
    last_redraw_request: Option<Instant>,
    move_submit_ms: Vec<f64>,
    last_frame: Instant,
    next_paint: Instant,
    next_lan: Instant,
    shown_tick: u32,
    compose_elapsed: Duration,
    sim_elapsed: Duration,
    fixed_step: bool,
    started: Instant,
    focused: bool,
    visibility: Visibility,
    surface_needs_resize: bool,
    dragging: bool,
    #[cfg(target_os = "ios")]
    scroll_accum: tactum::ScrollAccumulator,
    #[cfg(target_os = "ios")]
    pointer_lock: tactum::PointerLockPolicy,
    #[cfg(target_os = "macos")]
    mouse: mac_mouse::Mouse,
    cursor_physical: Option<(f64, f64)>,
    cursor_hidden: bool,
    pointer_logical: Option<(i32, i32)>,
    modifiers: ModifiersState,
    fatal: Option<String>,
    finished: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct ScriptEvent {
    frame: u32,
    kind: ScriptKind,
}

#[derive(Clone, Debug, PartialEq)]
enum ScriptKind {
    Pointer {
        action: String,
        x: i32,
        y: i32,
        shift: bool,
        ctrl: bool,
        alt: bool,
    },
    Key(String),
    Text(String),
    DropFile(PathBuf),
    HeldKey(String, bool),
    Wheel(f32),
    Zoom(f32),
    Resize(PhysicalSize<u32>),
    Report,
    FixedStep,
    Realtime,
    /// Save this presented frame beside `--snapshot` as `{stem}-f{frame}.png`.
    Capture,
    /// Arm a single capture for the first presentation at or past a clip frame.
    CaptureEffect(String, usize),
}

fn fixed_capture(offscreen: bool, script: &[ScriptEvent]) -> Result<bool, String> {
    let fixed = script
        .iter()
        .any(|e| matches!(e.kind, ScriptKind::FixedStep));
    if script
        .iter()
        .any(|e| matches!(e.kind, ScriptKind::Realtime))
    {
        if fixed {
            return Err("realtime and fixed-step are mutually exclusive".into());
        }
        if !offscreen {
            return Err("realtime requires --offscreen".into());
        }
        return Ok(false);
    }
    Ok(offscreen || fixed)
}

impl App {
    fn exit_event_loop(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(target_os = "ios")]
        {
            self.game.set_audio_active(false);
            self.set_cursor_hidden(false);
            self.pointer_lock.reset();
            crate::host_hooks::notify_pointer_lock(false);
            crate::host_hooks::notify_app_exit();
        }
        event_loop.exit();
    }

    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    fn refresh_refresh_rate_for(refresh_mhz: &mut Option<u32>, window: &Window) {
        if let Some(mhz) = window
            .current_monitor()
            .or_else(|| window.primary_monitor())
            .or_else(|| window.available_monitors().next())
            .and_then(|monitor| monitor.refresh_rate_millihertz())
            .filter(|&mhz| mhz > 0)
        {
            *refresh_mhz = Some(mhz);
        }
    }

    #[cfg(any(target_os = "ios", target_os = "android"))]
    fn refresh_refresh_rate_for(&mut self, _window: &Window) {}

    fn refresh_refresh_rate(&mut self) {
        if let Some(window) = self.window.as_ref() {
            Self::refresh_refresh_rate_for(&mut self.refresh_mhz, window);
        }
    }

    fn write_receipt(&self, receipt: &serde_json::Value) {
        let Some(path) = &self.receipt_path else {
            return;
        };
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(err) = fs::create_dir_all(parent)
        {
            eprintln!("receipt mkdir: {err}");
            return;
        }
        match serde_json::to_string_pretty(receipt) {
            Ok(mut text) => {
                text.push('\n');
                if let Err(err) = fs::write(path, text) {
                    eprintln!("receipt write: {err}");
                }
            }
            Err(err) => eprintln!("receipt serialize: {err}"),
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, err: String) {
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&err)
            && parsed.get("actual_present_mode").and_then(|v| v.as_str()) == Some("unsupported")
        {
            let refresh_hz = self.refresh_mhz.map(|mhz| round3(f64::from(mhz) / 1000.0));
            let requested_present_mode = parsed
                .get("requested_present_mode")
                .and_then(|v| v.as_str())
                .unwrap_or(self.requested_present_mode.as_str())
                .to_owned();
            let supported_present_modes = parsed
                .get("supported_present_modes")
                .cloned()
                .unwrap_or_else(|| serde_json::json!([]));
            let error_msg = parsed
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or(&err)
                .to_owned();
            let receipt = ProfileReceipt {
                status: "unsupported",
                error: Some(error_msg),
                build_label: crate::BUILD_LABEL,
                backend: None,
                adapter: None,
                refresh_rate_hz: refresh_hz,
                refresh_rate_mhz: self.refresh_mhz,
                requested_present_mode: requested_present_mode.clone(),
                actual_present_mode: "unsupported".to_owned(),
                supported_present_modes: supported_present_modes.clone(),
                frames: 0,
                resolution: format!("{}x{}", self.surface_w, self.surface_h),
                resolution_w: self.surface_w,
                resolution_h: self.surface_h,
                elapsed_ms: 0.0,
                tick: self.game.tick(),
                fps: None,
                p95_ms: None,
                p99_ms: None,
                over50: 0,
                p95_sim_ms: None,
                p95_draw_ms: None,
                tail_p95_ms: None,
                tail_p95_sim_ms: None,
                tail_p95_draw_ms: None,
                mean_submit_us: None,
                p50_submit_us: None,
                p95_submit_us: None,
                p99_submit_us: None,
                p95_present_ms: None,
                tail_p95_present_ms: None,
                mean_present_upload_ms: None,
                p95_present_upload_ms: None,
                mean_present_acquire_ms: None,
                p95_present_acquire_ms: None,
                mean_present_submit_ms: None,
                p95_present_submit_ms: None,
                p95_event_gap_ms: None,
                tail_p95_event_gap_ms: None,
                p50_event_gap_ms: None,
                mean_event_gap_ms: None,
                event_gap_breakdown: None,
                event_loop: None,
            };
            let receipt_json = serde_json::to_value(&receipt).unwrap_or(serde_json::Value::Null);
            println!(
                "receipt status=unsupported refresh_rate_hz={} requested_present_mode={requested_present_mode} actual_present_mode=unsupported supported_present_modes={supported_present_modes} frames=0",
                format_refresh_hz(self.refresh_mhz),
            );
            self.write_receipt(&receipt_json);
            self.unsupported_present_mode = Some(receipt_json);
        }
        self.fatal = Some(err);
        self.finished = true;
        self.exit_event_loop(event_loop);
    }

    fn finish_frames(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.refresh_refresh_rate();
        if let Some(path) = self.snapshot.take()
            && let Err(err) = self.write_canvas(&path)
        {
            self.fatal = Some(err);
        }
        if let Some(profile) = self.game.render_profile() {
            profile.report(self.offscreen.is_some());
        }
        if self.offscreen.is_some() {
            for (frame, (elapsed, tick)) in self.submissions.iter().enumerate() {
                println!(
                    "submission frame={frame} elapsed_ns={} tick={tick}",
                    elapsed.as_nanos()
                );
            }
            println!(
                "offscreen frames={} tick={}",
                self.presented,
                self.game.tick()
            );
            return;
        }
        if !self.move_submit_ms.is_empty() {
            println!(
                "move_submit samples={} p50_ms={:.3} p95_ms={:.3} p99_ms={:.3}",
                self.move_submit_ms.len(),
                percentile_ms(&self.move_submit_ms, 0.5),
                percentile_ms(&self.move_submit_ms, 0.95),
                percentile_ms(&self.move_submit_ms, 0.99),
            );
        }
        let elapsed_ms = self.started.elapsed().as_secs_f64() * 1000.0;
        let fps = if elapsed_ms > 0.0 {
            f64::from(self.presented) * 1000.0 / elapsed_ms
        } else {
            0.0
        };
        let tail = self.frame_ms.len() * 3 / 4;
        let present_tail = self.present_ms.len() * 3 / 4;
        let gap_tail = self.event_gap_ms.len() * 3 / 4;
        let p95_ms = percentile_ms(&self.frame_ms, 0.95);
        let p95_sim_ms = percentile_ms(&self.sim_ms, 0.95);
        let p95_draw_ms = percentile_ms(&self.draw_ms, 0.95);
        let mean_submit_us = mean_us(&self.present_ms);
        let p50_submit_us = percentile_us(&self.present_ms, 0.50);
        let p95_submit_us = percentile_us(&self.present_ms, 0.95);
        let p99_submit_us = percentile_us(&self.present_ms, 0.99);
        let p95_present_ms = percentile_ms(&self.present_ms, 0.95);
        let tail_p95_present_ms = percentile_ms(&self.present_ms[present_tail..], 0.95);
        let p95_present_upload_ms = percentile_ms(&self.present_upload_ms, 0.95);
        let p95_present_acquire_ms = percentile_ms(&self.present_acquire_ms, 0.95);
        let p95_present_submit_ms = percentile_ms(&self.present_submit_ms, 0.95);
        let mean_present_upload_ms = mean_ms(&self.present_upload_ms);
        let mean_present_acquire_ms = mean_ms(&self.present_acquire_ms);
        let mean_present_submit_ms = mean_ms(&self.present_submit_ms);
        let p95_event_gap_ms = percentile_ms(&self.event_gap_ms, 0.95);
        let tail_p95_event_gap_ms = percentile_ms(&self.event_gap_ms[gap_tail..], 0.95);
        let p50_event_gap_ms = percentile_ms(&self.event_gap_ms, 0.50);
        let mean_event_gap_ms = mean_ms(&self.event_gap_ms);
        let mean_gap_pre_wait_ms = mean_ms(&self.gap_pre_wait_ms);
        let mean_gap_wait_ms = mean_ms(&self.gap_wait_ms);
        let mean_gap_dispatch_ms = mean_ms(&self.gap_dispatch_ms);
        let mean_gap_redraw_ms = mean_ms(&self.gap_redraw_ms);
        let mean_gap_prewait_poll_ms = mean_ms(&self.gap_prewait_poll_ms);
        let mean_gap_prewait_sleep_ms = mean_ms(&self.gap_prewait_sleep_ms);
        let mean_gap_wait_timer_ms = mean_ms(&self.gap_wait_timer_ms);
        let mean_gap_wait_cb_ms = mean_ms(&self.gap_wait_cb_ms);
        let mean_gap_wait_os_ms = mean_ms(&self.gap_wait_os_ms);
        let p50_gap_pre_wait_ms = percentile_ms(&self.gap_pre_wait_ms, 0.50);
        let p50_gap_wait_ms = percentile_ms(&self.gap_wait_ms, 0.50);
        let p50_gap_dispatch_ms = percentile_ms(&self.gap_dispatch_ms, 0.50);
        let p50_gap_redraw_ms = percentile_ms(&self.gap_redraw_ms, 0.50);
        let p50_gap_prewait_poll_ms = percentile_ms(&self.gap_prewait_poll_ms, 0.50);
        let p50_gap_prewait_sleep_ms = percentile_ms(&self.gap_prewait_sleep_ms, 0.50);
        let p50_gap_wait_timer_ms = percentile_ms(&self.gap_wait_timer_ms, 0.50);
        let p50_gap_wait_cb_ms = percentile_ms(&self.gap_wait_cb_ms, 0.50);
        let p50_gap_wait_os_ms = percentile_ms(&self.gap_wait_os_ms, 0.50);
        let p95_gap_pre_wait_ms = percentile_ms(&self.gap_pre_wait_ms, 0.95);
        let p95_gap_wait_ms = percentile_ms(&self.gap_wait_ms, 0.95);
        let p95_gap_dispatch_ms = percentile_ms(&self.gap_dispatch_ms, 0.95);
        let p95_gap_redraw_ms = percentile_ms(&self.gap_redraw_ms, 0.95);
        let p95_gap_prewait_poll_ms = percentile_ms(&self.gap_prewait_poll_ms, 0.95);
        let p95_gap_prewait_sleep_ms = percentile_ms(&self.gap_prewait_sleep_ms, 0.95);
        let p95_gap_wait_timer_ms = percentile_ms(&self.gap_wait_timer_ms, 0.95);
        let p95_gap_wait_cb_ms = percentile_ms(&self.gap_wait_cb_ms, 0.95);
        let p95_gap_wait_os_ms = percentile_ms(&self.gap_wait_os_ms, 0.95);

        let refresh_hz = self.refresh_mhz.map(|mhz| f64::from(mhz) / 1000.0);
        let requested_mode_str = self
            .surface_present
            .as_ref()
            .map(|info| info.requested_mode.as_str())
            .unwrap_or(self.requested_present_mode.as_str());
        let actual_mode_str = self
            .surface_present
            .as_ref()
            .map(|info| info.actual_mode.as_str())
            .unwrap_or("unknown");
        let supported_modes: Vec<&'static str> = self
            .surface_present
            .as_ref()
            .map(|info| info.supported_modes.iter().map(|m| m.as_str()).collect())
            .unwrap_or_default();
        let backend = self
            .surface_present
            .as_ref()
            .map(|info| info.backend.as_str())
            .unwrap_or("unknown");
        let adapter = self
            .surface_present
            .as_ref()
            .map(|info| info.adapter.as_str())
            .unwrap_or("unknown");

        println!(
            "pacing p95_present_ms={p95_present_ms:.3} p95_event_gap_ms={p95_event_gap_ms:.3} \
             tail_p95_present_ms={tail_p95_present_ms:.3} tail_p95_event_gap_ms={tail_p95_event_gap_ms:.3}"
        );
        println!(
            "profile p95_sim_ms={p95_sim_ms:.3} p95_draw_ms={p95_draw_ms:.3} \
             mean_submit_us={mean_submit_us:.3} p95_submit_us={p95_submit_us:.3} \
             tail_p95_ms={:.3} tail_p95_sim_ms={:.3} tail_p95_draw_ms={:.3} p99_ms={:.3} over50={}",
            percentile_ms(&self.frame_ms[tail..], 0.95),
            percentile_ms(&self.sim_ms[tail..], 0.95),
            percentile_ms(&self.draw_ms[tail..], 0.95),
            percentile_ms(&self.frame_ms, 0.99),
            self.frame_ms.iter().filter(|&&v| v > 50.0).count(),
        );
        println!(
            "present_mode refresh_rate_hz={} requested_present_mode={requested_mode_str} \
             actual_present_mode={actual_mode_str} supported_present_modes=[{}] backend={backend} adapter={adapter:?}",
            format_refresh_hz(self.refresh_mhz),
            supported_modes.join(","),
        );
        println!(
            "present_breakdown mean_upload_ms={mean_present_upload_ms:.3} p95_upload_ms={p95_present_upload_ms:.3} \
             mean_acquire_ms={mean_present_acquire_ms:.3} p95_acquire_ms={p95_present_acquire_ms:.3} \
             mean_submit_gpu_ms={mean_present_submit_ms:.3} p95_submit_gpu_ms={p95_present_submit_ms:.3}"
        );
        println!(
            "event_gap_breakdown mean_gap_ms={mean_event_gap_ms:.3} p50_gap_ms={p50_event_gap_ms:.3} p95_gap_ms={p95_event_gap_ms:.3} \
             mean_pre_wait_ms={mean_gap_pre_wait_ms:.3} mean_wait_ms={mean_gap_wait_ms:.3} \
             mean_dispatch_ms={mean_gap_dispatch_ms:.3} mean_redraw_ms={mean_gap_redraw_ms:.3} \
             mean_prewait_poll_ms={mean_gap_prewait_poll_ms:.3} mean_prewait_sleep_ms={mean_gap_prewait_sleep_ms:.3} \
             mean_wait_timer_ms={mean_gap_wait_timer_ms:.3} mean_wait_cb_ms={mean_gap_wait_cb_ms:.3} mean_wait_os_ms={mean_gap_wait_os_ms:.3} \
             p50_prewait_sleep_ms={p50_gap_prewait_sleep_ms:.3} p50_wait_cb_ms={p50_gap_wait_cb_ms:.3} p50_wait_os_ms={p50_gap_wait_os_ms:.3} \
             p95_prewait_sleep_ms={p95_gap_prewait_sleep_ms:.3} p95_wait_cb_ms={p95_gap_wait_cb_ms:.3} p95_wait_os_ms={p95_gap_wait_os_ms:.3} \
             atw_spins={} atw_draws={} atw_early_wakes={} frame_cb_redraws={} cf_poll={} cf_wait_until={}",
            self.about_to_wait_spins,
            self.about_to_wait_draws,
            self.about_to_wait_early_wakes,
            self.frame_callback_redraws,
            self.control_flow_poll_count,
            self.control_flow_wait_until_count,
        );
        print_run_report(
            self.presented,
            self.surface_w,
            self.surface_h,
            elapsed_ms,
            self.game.tick(),
            &self.frame_ms,
        );
        println!(
            "receipt status=ok refresh_rate_hz={} requested_present_mode={requested_mode_str} \
             actual_present_mode={actual_mode_str} fps={fps:.3} p95_draw_ms={p95_draw_ms:.3} \
             mean_submit_us={mean_submit_us:.3} p95_present_ms={p95_present_ms:.3} \
             p95_event_gap_ms={p95_event_gap_ms:.3} p95_gap_prewait_sleep_ms={p95_gap_prewait_sleep_ms:.3} \
             p95_gap_wait_cb_ms={p95_gap_wait_cb_ms:.3} p95_gap_wait_os_ms={p95_gap_wait_os_ms:.3}",
            format_refresh_hz(self.refresh_mhz),
        );
        let receipt = ProfileReceipt {
            status: "ok",
            error: None,
            build_label: crate::BUILD_LABEL,
            backend: Some(backend.to_owned()),
            adapter: Some(adapter.to_owned()),
            refresh_rate_hz: refresh_hz.map(round3),
            refresh_rate_mhz: self.refresh_mhz,
            requested_present_mode: requested_mode_str.to_owned(),
            actual_present_mode: actual_mode_str.to_owned(),
            supported_present_modes: serde_json::json!(supported_modes),
            frames: self.presented,
            resolution: format!("{}x{}", self.surface_w, self.surface_h),
            resolution_w: self.surface_w,
            resolution_h: self.surface_h,
            elapsed_ms: round3(elapsed_ms),
            tick: self.game.tick(),
            fps: Some(round3(fps)),
            p95_ms: Some(round3(p95_ms)),
            p99_ms: Some(round3(percentile_ms(&self.frame_ms, 0.99))),
            over50: self.frame_ms.iter().filter(|&&v| v > 50.0).count(),
            p95_sim_ms: Some(round3(p95_sim_ms)),
            p95_draw_ms: Some(round3(p95_draw_ms)),
            tail_p95_ms: Some(round3(percentile_ms(&self.frame_ms[tail..], 0.95))),
            tail_p95_sim_ms: Some(round3(percentile_ms(&self.sim_ms[tail..], 0.95))),
            tail_p95_draw_ms: Some(round3(percentile_ms(&self.draw_ms[tail..], 0.95))),
            mean_submit_us: Some(round3(mean_submit_us)),
            p50_submit_us: Some(round3(p50_submit_us)),
            p95_submit_us: Some(round3(p95_submit_us)),
            p99_submit_us: Some(round3(p99_submit_us)),
            p95_present_ms: Some(round3(p95_present_ms)),
            tail_p95_present_ms: Some(round3(tail_p95_present_ms)),
            mean_present_upload_ms: Some(round3(mean_present_upload_ms)),
            p95_present_upload_ms: Some(round3(p95_present_upload_ms)),
            mean_present_acquire_ms: Some(round3(mean_present_acquire_ms)),
            p95_present_acquire_ms: Some(round3(p95_present_acquire_ms)),
            mean_present_submit_ms: Some(round3(mean_present_submit_ms)),
            p95_present_submit_ms: Some(round3(p95_present_submit_ms)),
            p95_event_gap_ms: Some(round3(p95_event_gap_ms)),
            tail_p95_event_gap_ms: Some(round3(tail_p95_event_gap_ms)),
            p50_event_gap_ms: Some(round3(p50_event_gap_ms)),
            mean_event_gap_ms: Some(round3(mean_event_gap_ms)),
            event_gap_breakdown: Some(EventGapBreakdownReceipt {
                mean_pre_wait_ms: round3(mean_gap_pre_wait_ms),
                mean_wait_ms: round3(mean_gap_wait_ms),
                mean_dispatch_ms: round3(mean_gap_dispatch_ms),
                mean_redraw_ms: round3(mean_gap_redraw_ms),
                mean_prewait_poll_ms: round3(mean_gap_prewait_poll_ms),
                mean_prewait_sleep_ms: round3(mean_gap_prewait_sleep_ms),
                mean_wait_timer_ms: round3(mean_gap_wait_timer_ms),
                mean_wait_cb_ms: round3(mean_gap_wait_cb_ms),
                mean_wait_os_ms: round3(mean_gap_wait_os_ms),
                p50_pre_wait_ms: round3(p50_gap_pre_wait_ms),
                p50_wait_ms: round3(p50_gap_wait_ms),
                p50_dispatch_ms: round3(p50_gap_dispatch_ms),
                p50_redraw_ms: round3(p50_gap_redraw_ms),
                p50_prewait_poll_ms: round3(p50_gap_prewait_poll_ms),
                p50_prewait_sleep_ms: round3(p50_gap_prewait_sleep_ms),
                p50_wait_timer_ms: round3(p50_gap_wait_timer_ms),
                p50_wait_cb_ms: round3(p50_gap_wait_cb_ms),
                p50_wait_os_ms: round3(p50_gap_wait_os_ms),
                p95_pre_wait_ms: round3(p95_gap_pre_wait_ms),
                p95_wait_ms: round3(p95_gap_wait_ms),
                p95_dispatch_ms: round3(p95_gap_dispatch_ms),
                p95_redraw_ms: round3(p95_gap_redraw_ms),
                p95_prewait_poll_ms: round3(p95_gap_prewait_poll_ms),
                p95_prewait_sleep_ms: round3(p95_gap_prewait_sleep_ms),
                p95_wait_timer_ms: round3(p95_gap_wait_timer_ms),
                p95_wait_cb_ms: round3(p95_gap_wait_cb_ms),
                p95_wait_os_ms: round3(p95_gap_wait_os_ms),
            }),
            event_loop: Some(EventLoopReceipt {
                about_to_wait_spins: self.about_to_wait_spins,
                about_to_wait_draws: self.about_to_wait_draws,
                about_to_wait_early_wakes: self.about_to_wait_early_wakes,
                frame_callback_redraws: self.frame_callback_redraws,
                control_flow_poll: self.control_flow_poll_count,
                control_flow_wait_until: self.control_flow_wait_until_count,
                mean_wait_until_ms: round3(mean_ms(&self.wait_until_ms)),
                p95_wait_until_ms: round3(percentile_ms(&self.wait_until_ms, 0.95)),
            }),
        };
        if let Ok(receipt_json) = serde_json::to_value(&receipt) {
            self.write_receipt(&receipt_json);
        }
    }

    fn measuring(&self) -> bool {
        self.frames_limit.is_some()
    }

    fn live_input(&self) -> bool {
        self.script.is_empty()
            && !self.showing_title()
            && self.visibility.accepts_input(self.focused)
    }

    fn set_focus(&mut self, focused: bool) {
        self.focused = focused;
        if !focused {
            self.set_cursor_hidden(false);
            if self.script.is_empty() {
                self.clear_presses();
            }
        }
        #[cfg(target_os = "ios")]
        self.sync_ios_pointer_lock();
    }

    fn update_visibility(&mut self) {
        let now = Instant::now();
        let was_drawable = self.visibility.drawable();
        let measuring = self.measuring();
        let resumed = self
            .visibility
            .update(self.surface_w, self.surface_h, measuring, now);
        let available = self.visibility.can_advance(self.game.needs_lan_frames());
        let changed = self.game.set_host_available(available);
        if !self.game.running() {
            self.game.suspend_clock(now);
        }
        // The surface may still be occluded after sleep or a zero size.
        if resumed.is_some() || (changed && available) {
            self.last_frame = now;
            self.next_paint = now;
        }
        if let Some(hidden_at) = resumed {
            if self.showing_title() {
                self.title.resume(hidden_at, now);
            } else {
                self.game.resume_after_hide(hidden_at, now);
            }
            self.game.discard_prepared_view();
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        } else if was_drawable && !self.visibility.drawable() {
            self.game.discard_prepared_view();
            if self.script.is_empty() {
                self.clear_presses();
            }
        }
    }

    fn clear_presses(&mut self) {
        #[cfg(target_os = "ios")]
        self.scroll_accum.reset();
        self.game.clear_keys();
        self.modifiers = ModifiersState::empty();
        self.cursor_physical = None;
        self.leave_canvas();
    }

    fn shift(&self) -> bool {
        self.modifiers.shift_key()
    }

    fn ctrl(&self) -> bool {
        self.modifiers.control_key()
    }

    fn leave_canvas(&mut self) {
        self.game.cancel_contacts();
        self.dragging = false;
        self.pointer_logical = None;
        self.set_cursor_hidden(false);
    }

    fn canvas_size(&self) -> (u32, u32) {
        (self.canvas.w as u32, self.canvas.h as u32)
    }

    fn logical_point(&self, x: f64, y: f64) -> Option<(i32, i32)> {
        crate::present::logical_for(self.surface_w, self.surface_h, x, y, self.canvas_size())
    }

    fn prepare_surface(&mut self, resized: bool) {
        self.commit_display();
        let previous = self.canvas_size();
        self.game
            .set_surface(self.surface_w, self.surface_h, &mut self.canvas);
        // Opening a fixed-size panel on a wide battlefield changes the
        // projection even if the OS sends no resize or cursor event. Scripts
        // already supply logical coordinates and must never be projected twice.
        if (resized || previous != self.canvas_size())
            && self.script.is_empty()
            && let Some((x, y)) = self.cursor_physical
        {
            self.on_cursor(x, y);
        }
    }

    fn resize_surface(&mut self, size: PhysicalSize<u32>) {
        #[cfg(target_os = "macos")]
        if self.mouse.locked() && (size.width, size.height) != (self.surface_w, self.surface_h) {
            self.mouse.release(None);
            self.clear_presses();
        }
        #[cfg(target_os = "ios")]
        if self.pointer_lock.locked()
            && (size.width, size.height) != (self.surface_w, self.surface_h)
        {
            self.pointer_lock.on_pointer_left();
            self.pointer_lock.on_lock_changed(false);
            self.sync_ios_pointer_lock();
            self.scroll_accum.reset();
            self.cursor_physical = None;
            self.pointer_logical = None;
            self.set_cursor_hidden(false);
        }
        if self.game.has_touch_input() {
            self.dragging = false;
            self.game.cancel_contacts();
        }
        self.surface_w = size.width;
        self.surface_h = size.height;
        self.update_visibility();
        if size.width > 0 && size.height > 0 {
            self.prepare_surface(true);
        }
        if self.visibility.suspended {
            self.surface_needs_resize = true;
            return;
        }
        self.surface_needs_resize = false;
        if let Some(presenter) = self.presenter.as_mut() {
            presenter.resize(size.width, size.height);
        }
    }

    fn apply_script_for_frame(&mut self) {
        let frame = self.presented;
        while self.script_index < self.script.len() {
            let event = &self.script[self.script_index];
            if event.frame > frame {
                break;
            }
            if event.frame < frame {
                self.script_index += 1;
                continue;
            }
            let kind = event.kind.clone();
            if !matches!(kind, ScriptKind::Capture | ScriptKind::Report) {
                self.game.discard_prepared_view();
            }
            self.script_index += 1;
            match kind {
                ScriptKind::Pointer {
                    action,
                    x,
                    y,
                    shift,
                    ctrl,
                    alt,
                } => {
                    if action == "down" {
                        self.dragging = true;
                    } else if action == "up" || action == "right" {
                        self.dragging = false;
                    }
                    self.pointer_logical = Some((x, y));
                    if alt {
                        self.game.pointer_with_alt(&action, x, y, shift, ctrl, true);
                    } else {
                        self.game.pointer(&action, x, y, shift, ctrl);
                    }
                }
                ScriptKind::Wheel(lines) => self.game.wheel_lines(lines),
                ScriptKind::Zoom(lines) => self.game.zoom_wheel(lines),
                ScriptKind::DropFile(path) => {
                    if self.offscreen.is_some() {
                        self.game.dropped_file(&path);
                    }
                }
                ScriptKind::Text(value) => {
                    self.game.input_text(&value);
                }
                ScriptKind::Key(key) => match key.as_str() {
                    "Ctrl+Shift+0" => self.game.key("Ctrl+Shift+Digit0"),
                    "Alt+Enter" | "F11"
                        if Chord::script(&key)
                            .is_some_and(|chord| !self.game.has_battle_binding(chord)) =>
                    {
                        self.game.display.shortcut()
                    }
                    _ => self.game.key(&key),
                },
                ScriptKind::HeldKey(key, down) => {
                    if let Some(chord) = Chord::script(&key) {
                        self.game.key_event(chord, down);
                    }
                }
                ScriptKind::Resize(size) => {
                    self.measure_size = size;
                    if self.offscreen.is_some() {
                        self.resize_surface(size);
                    } else if let Some(actual) = self
                        .window
                        .as_ref()
                        .and_then(|w| w.request_inner_size(size))
                    {
                        self.resize_surface(actual);
                    }
                }
                ScriptKind::FixedStep | ScriptKind::Realtime => {}
                ScriptKind::Report => {
                    self.prepare_surface(false);
                    // `presented` is the zero-based frame about to be drawn.
                    let elapsed_ms = self.started.elapsed().as_secs_f64() * 1000.0;
                    println!(
                        "frame={} {} elapsed_ms={elapsed_ms:.3}",
                        self.presented,
                        self.game.report()
                    );
                }
                ScriptKind::CaptureEffect(name, first) => {
                    if self.frames_limit.is_some() && self.snapshot.is_some() {
                        self.effect_captures.push((name, first));
                    }
                }
                ScriptKind::Capture => {
                    // Planned at startup; write happens after present succeeds.
                }
            }
        }
    }

    /// The OS loop and real-time offscreen runs must make the same decision
    /// about advancing a turn, publishing a frame or sleeping until a deadline.
    fn dispatch(&mut self, active: bool) -> (bool, ControlFlow) {
        let now = Instant::now();
        if self.measuring() && self.work_ended.is_some() {
            self.last_pre_wait_elapsed = self
                .work_ended
                .map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
        }
        if let Some(wake) = self.title.wake(now) {
            return wake;
        }
        let advance = !self.fixed_step && active;
        let next_step = if advance && self.presented != 0 {
            self.pump(now)
        } else {
            None
        };
        let wake = next_step.map_or(self.next_paint, |t| t.min(self.next_paint));
        let urgent = advance && self.game.order_needs_paint();
        let end = Instant::now();
        let flow = if urgent || wake <= end {
            self.control_flow_poll_count += 1;
            ControlFlow::Poll
        } else {
            let playing = advance && self.game.running() && !self.game.free_running();
            let target = timer_wake(end, wake, playing);
            self.control_flow_wait_until_count += 1;
            if self.measuring() {
                self.wait_until_ms
                    .push(target.saturating_duration_since(end).as_secs_f64() * 1000.0);
            }
            ControlFlow::WaitUntil(target)
        };
        // A wake can straddle the next step. When the surface already has
        // this tick, poll the clock again before presenting a timed frame.
        let paired = next_step.is_some() && self.game.presentation_period(PAINT_PERIOD).is_some();
        let draw = presentation_due(
            end,
            self.next_paint,
            urgent,
            paired,
            self.shown_tick,
            self.game.tick(),
        );
        if self.measuring() && self.work_ended.is_some() {
            self.last_work_to_atw_elapsed += end.saturating_duration_since(now);
            self.last_work_to_atw_spins += 1;
        }
        (draw, flow)
    }

    fn pump(&mut self, now: Instant) -> Option<Instant> {
        if self.game.free_running() {
            let before = self.game.tick();
            let next = self.game.pump_clock(now, self.next_paint, self.shown_tick);
            let at = Instant::now();
            if self.measuring() {
                self.sim_elapsed += at.saturating_duration_since(now);
            }
            if self.game.tick() != before {
                self.prepare_until_paint(at);
            }
            return next;
        }
        let before = self.game.tick();
        let next = pump_due(
            now,
            self.next_paint,
            self.game.can_catch_up_before_paint(self.shown_tick),
            |deadline| self.game.pump_clock(now, deadline, self.shown_tick),
            Instant::now,
        );
        let at = Instant::now();
        if self.measuring() {
            self.sim_elapsed += at.saturating_duration_since(now);
        }
        if let Some(deadline) = next
            && let Some(period) = self.game.presentation_period(PAINT_PERIOD)
        {
            // A separate repeating paint timer drifts across step boundaries.
            // Reserve the first quarter of the step for scene composition.
            // Urgent feedback can still request an immediate redraw.
            self.next_paint = if self.game.tick() == self.shown_tick {
                deadline
            } else {
                deadline - period * 3 / 4
            };
            if self.game.tick() != before {
                self.prepare_until_paint(at);
            }
        }
        next
    }

    fn prepare_until_paint(&mut self, at: Instant) {
        self.game.discard_prepared_view();
        if at < self.next_paint && !self.game.order_needs_paint() {
            self.prepare_surface(false);
            self.canvas.labels.begin();
            self.game.prepare_world(&mut self.canvas);
            if self.measuring() {
                self.compose_elapsed += at.elapsed();
            }
        }
    }

    /// Some desktop compositors stop sending redraws after focus loss without
    /// reporting occlusion. Keep a separate timer that a redraw cannot reset.
    fn background_lan(&mut self) -> ControlFlow {
        let now = Instant::now();
        if now >= self.next_lan {
            let visible = self.visibility.drawable();
            let step = self
                .game
                .pump_clock(now, now + PAINT_PERIOD, self.shown_tick);
            if !visible || now.duration_since(self.last_frame) >= Duration::from_millis(100) {
                self.game.hidden_lan_frame(&mut self.canvas);
                self.shown_tick = self.game.tick();
            }
            if visible
                && now >= self.next_paint
                && let Some(window) = &self.window
            {
                window.request_redraw();
            }
            self.next_lan = lan_deadline(Instant::now(), step, visible || self.game.running());
        }
        ControlFlow::WaitUntil(self.next_lan)
    }

    fn render_frame(&mut self) -> Result<(), String> {
        if self.finished {
            return Ok(());
        }
        if let Some(limit) = self.frames_limit
            && self.presented >= limit
        {
            self.finish_frames();
            return Ok(());
        }

        if self.present_title()? {
            return Ok(());
        }
        let now = Instant::now();
        if self.fixed_step {
            // Fixed captures use the same elapsed time on either surface.
            // Do not count PNG encoding, scheduling delays or simulation ticks.
            self.game
                .set_capture_time(self.started + PAINT_PERIOD * self.presented);
        }
        let wall_ms = if self.offscreen.is_some() && self.fixed_step {
            PAINT_PERIOD.as_secs_f64() * 1000.0
        } else {
            now.duration_since(self.last_frame).as_secs_f64() * 1000.0
        };
        self.last_frame = now;
        self.next_paint = paint_deadline(self.next_paint, now);

        let between_paints = std::mem::take(&mut self.sim_elapsed);
        let between_views = std::mem::take(&mut self.compose_elapsed);
        if self.visibility.drawable() {
            self.apply_script_for_frame();
        }
        if self.measuring()
            && self.presented < 8
            && (self.surface_w, self.surface_h)
                != (self.measure_size.width, self.measure_size.height)
        {
            // Initial screen migration can deliver a stale resize after a
            // scale change. Request physical pixels and verify the real result.
            if let Some(window) = self.window.as_ref() {
                let actual = window
                    .request_inner_size(self.measure_size)
                    .unwrap_or_else(|| window.inner_size());
                self.resize_surface(actual);
            }
        }
        // A command can be admitted after the redraw was requested.
        // Advance it once here only if dispatch has not already done so.
        if !self.fixed_step && self.game.order_needs_step() {
            self.pump(Instant::now());
        }
        let input_done = (self.measuring() && self.offscreen.is_none()).then(Instant::now);
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        self.poll_picked_path();
        self.prepare_surface(false);
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        if let Some(check) = &mut self.updates
            && let Some(menu) = self.game.main_menu_mut()
            && let Some(version) = check.poll(Instant::now())
        {
            menu.offer_update(version);
        }
        self.canvas.labels.begin();
        let after_submit = self.game.frame(wall_ms, &mut self.canvas);
        // Setup can install a new library during this frame. Replace the old
        // setup canvas immediately, before submitting the handoff to the window.
        if matches!(self.title, title::Title::Waiting) && self.present_title()? {
            return Ok(());
        }
        self.game.timing_ms.1 += between_views.as_secs_f64() * 1000.0;
        let pos = if self.script.is_empty() {
            self.cursor_physical
                .filter(|_| self.focused)
                .and_then(|(x, y)| self.logical_point(x, y))
        } else {
            self.pointer_logical
        };
        let painted = pos.is_some_and(|p| self.game.draw_pointer(&mut self.canvas, p, wall_ms));
        self.set_cursor_hidden(painted && self.live_input());
        #[cfg(target_os = "ios")]
        self.sync_ios_pointer_lock();

        let submitting = Instant::now();
        let submit = input_done.map(|_| submitting);
        if !self.fixed_step && self.game.free_running() {
            // A late composition must not shorten the next surface interval.
            // The loop keeps updating the scene while the surface waits.
            self.next_paint = submitting + PAINT_PERIOD;
        }
        // A covered battle still completes the frame, including the command
        // feedback barrier. No surface, capture or submission counter is used.
        if !self.visibility.drawable() {
            self.game.finish_hidden_frame();
            self.shown_tick = self.game.tick();
            return Ok(());
        }
        let canvas_size = self.canvas_size();
        let mut present_timing = crate::present::PresentTiming::default();
        if let Some(overlay) = self.offscreen.as_mut() {
            if let Some((_, _, w, h)) =
                crate::present::fit_for(self.surface_w, self.surface_h, canvas_size)
                && (overlay.pixels.w, overlay.pixels.h) != (w as usize, h as usize)
            {
                *overlay = Overlay::new(w.max(1), h.max(1));
            }
            if !self.fixed_step {
                self.submissions
                    .push((submitting.duration_since(self.started), self.game.tick()));
            }
            overlay.update(&self.canvas.labels);
        } else if let Some(presenter) = self.presenter.as_mut() {
            present_timing = presenter.present(&self.canvas)?;
        } else {
            return Ok(());
        }

        let submitted = submit.map(|_| Instant::now());
        if after_submit.is_some()
            && let Some(profile) = self.game.render_profile()
        {
            profile.submit += submitted
                .unwrap_or_else(Instant::now)
                .duration_since(submitting);
            profile.presented += 1;
        }
        self.game.presented();
        if std::mem::take(&mut self.game.capture_requested)
            && let Err(e) = self.save_screenshot()
        {
            eprintln!("Screenshot: {e}");
        }
        // Optional mid-run PNG: same canvas as this present, never the final path.
        self.write_capture_if_needed()?;

        // Frame-indexed capture is opt-in. All other simulations advance
        // independently in the event pump, including timed measurements.
        let during_paint = std::mem::take(&mut self.sim_elapsed);
        if let Some(frame) = after_submit {
            if frame.new_move {
                if self.offscreen.is_some() {
                    self.game.drain_move_inputs(|_| {});
                } else if let Some(end) = submitted {
                    // A later input can already be queued when this order first appears.
                    self.game.drain_move_inputs(|release| {
                        self.move_submit_ms
                            .push(end.duration_since(release).as_secs_f64() * 1000.0);
                    });
                }
            }
            if self.fixed_step {
                let start = Instant::now();
                self.game.capture_step();
                self.sim_elapsed += start.elapsed();
            }
        }
        let post_ms =
            (between_paints + std::mem::take(&mut self.sim_elapsed)).as_secs_f64() * 1000.0;
        self.game.timing_ms.0 = post_ms + during_paint.as_secs_f64() * 1000.0;

        // Include all simulation work in the CPU budget, excluding PNG
        // encoding. Submission time alone measures the response to input.
        if let (Some(input_done), Some(submit), Some(end)) = (input_done, submit, submitted) {
            let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
            let total_ms = ms(end.duration_since(now) + between_views) + post_ms;
            if total_ms >= 50.0 {
                println!(
                    "slow_frame={} tick={} total_ms={total_ms:.3} input_ms={:.3} sim_ms={:.3} draw_ms={:.3} present_ms={:.3}",
                    self.presented,
                    self.game.tick(),
                    ms(input_done.duration_since(now)),
                    self.game.timing_ms.0,
                    self.game.timing_ms.1,
                    ms(end.duration_since(submit))
                );
            }
            // Measure only framed runs. The gap includes event dispatch and
            // waiting for another redraw, excluding the previous frame's work.
            let gap = self.work_ended.map_or(0.0, |t| {
                ms(now
                    .duration_since(t)
                    .saturating_sub(between_paints + between_views))
            });
            let pre_wait_ms = if self.work_ended.is_some() {
                ms(self.last_pre_wait_elapsed)
            } else {
                0.0
            };
            let wait_ms = if self.work_ended.is_some() {
                ms(self.last_work_to_atw_elapsed)
            } else {
                0.0
            };
            let dispatch_ms = ms(input_done.duration_since(now));
            let redraw_ms = ms(submit.duration_since(input_done));
            let (prewait_poll_ms, prewait_sleep_ms, wait_timer_ms, wait_cb_ms, wait_os_ms) =
                if self.work_ended.is_some() {
                    match self.work_end_control_flow {
                        Some(ControlFlow::Poll) => (pre_wait_ms + wait_ms, 0.0, 0.0, 0.0, 0.0),
                        Some(ControlFlow::WaitUntil(target)) => {
                            if self.frame_callback_requested_this_gap && now < target {
                                // Woke before our WaitUntil deadline with an external redraw
                                // (e.g. Wayland wl_surface.frame callback).
                                (pre_wait_ms, 0.0, 0.0, wait_ms, 0.0)
                            } else if self.last_work_to_atw_spins == 0
                                && now.saturating_duration_since(target) > Duration::from_millis(2)
                            {
                                // Slept past our WaitUntil deadline inside OS event delivery.
                                (pre_wait_ms, 0.0, wait_ms, 0.0, wait_ms)
                            } else {
                                let past_target = now.saturating_duration_since(target);
                                let sleep_ms = wait_ms.min(ms(past_target));
                                let os_ms = (wait_ms - sleep_ms).max(0.0);
                                (pre_wait_ms, sleep_ms, sleep_ms, 0.0, os_ms)
                            }
                        }
                        _ => (pre_wait_ms, 0.0, 0.0, 0.0, wait_ms),
                    }
                } else {
                    (0.0, 0.0, 0.0, 0.0, 0.0)
                };
            self.present_ms.push(ms(end.duration_since(submit)));
            self.present_upload_ms.push(ms(present_timing.upload));
            self.present_acquire_ms.push(ms(present_timing.acquire));
            self.present_submit_ms.push(ms(present_timing.submit));
            self.event_gap_ms.push(gap);
            self.gap_pre_wait_ms.push(pre_wait_ms);
            self.gap_wait_ms.push(wait_ms);
            self.gap_dispatch_ms.push(dispatch_ms);
            self.gap_redraw_ms.push(redraw_ms);
            self.gap_prewait_poll_ms.push(prewait_poll_ms);
            self.gap_prewait_sleep_ms.push(prewait_sleep_ms);
            self.gap_wait_timer_ms.push(wait_timer_ms);
            self.gap_wait_cb_ms.push(wait_cb_ms);
            self.gap_wait_os_ms.push(wait_os_ms);
            self.frame_ms.push(wall_ms);
            self.sim_ms.push(self.game.timing_ms.0);
            self.draw_ms.push(self.game.timing_ms.1);
            self.work_ended = Some(Instant::now());
            self.frame_callback_requested_this_gap = false;
        }
        self.shown_tick = self.game.tick();
        self.presented = self.presented.saturating_add(1);

        if let Some(limit) = self.frames_limit {
            if self.game.quit || self.presented >= limit {
                self.finish_frames();
            }
        } else if self.game.quit {
            self.finished = true;
        }
        Ok(())
    }

    fn set_cursor_hidden(&mut self, hidden: bool) {
        if self.cursor_hidden != hidden
            && let Some(window) = &self.window
        {
            window.set_cursor_visible(!hidden);
            #[cfg(target_os = "ios")]
            crate::host_hooks::notify_cursor_hidden(hidden);
            self.cursor_hidden = hidden;
        }
    }

    fn on_cursor(&mut self, x: f64, y: f64) {
        if !self.script.is_empty() || !self.visibility.drawable() {
            return;
        }
        // Remember the position for a click that reactivates the window,
        // without forwarding hover or drag events to an inactive game.
        self.cursor_physical = Some((x, y));
        if !self.focused || self.showing_title() {
            return;
        }
        match self.logical_point(x, y) {
            Some((lx, ly)) => {
                self.pointer_logical = Some((lx, ly));
                self.game.pointer_with_alt(
                    "move",
                    lx,
                    ly,
                    self.shift(),
                    self.ctrl(),
                    self.modifiers.alt_key(),
                );
            }
            None => self.leave_canvas(),
        }
    }

    fn on_mouse(&mut self, state: ElementState, button: MouseButton) {
        if state == ElementState::Pressed && self.live_input() {
            self.game.use_mouse();
        }
        if !self.live_input() {
            return;
        }
        let logical_pos = self
            .cursor_physical
            .and_then(|(x, y)| self.logical_point(x, y));

        match (button, state) {
            (MouseButton::Left, ElementState::Pressed) => {
                if let Some((lx, ly)) = logical_pos {
                    self.pointer_logical = Some((lx, ly));
                    self.dragging = true;
                    self.game.pointer_with_alt(
                        "down",
                        lx,
                        ly,
                        self.shift(),
                        self.ctrl(),
                        self.modifiers.alt_key(),
                    );
                }
            }
            (MouseButton::Left, ElementState::Released) => {
                if !self.dragging {
                    return;
                }
                match logical_pos {
                    Some((lx, ly)) => {
                        self.pointer_logical = Some((lx, ly));
                        self.dragging = false;
                        self.game.pointer_with_alt(
                            "up",
                            lx,
                            ly,
                            self.shift(),
                            self.ctrl(),
                            self.modifiers.alt_key(),
                        );
                    }
                    None => {
                        // Release outside content: cancel instead of committing.
                        self.leave_canvas();
                    }
                }
            }
            (MouseButton::Right, edge) => {
                if let Some((lx, ly)) = logical_pos {
                    self.pointer_logical = Some((lx, ly));
                    let action = if edge == ElementState::Pressed {
                        "rightdown"
                    } else {
                        "rightup"
                    };
                    self.game.pointer_with_alt(
                        action,
                        lx,
                        ly,
                        self.shift(),
                        self.ctrl(),
                        self.modifiers.alt_key(),
                    );
                } else if edge == ElementState::Released {
                    self.leave_canvas();
                }
            }
            _ => {}
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    fn poll_picked_path(&mut self) -> bool {
        // Host pickers are asynchronous and may return while a job or dialog
        // owns the page. Do not lose the result or interpret it as a mod drop.
        let Some(page) = &mut self.game.asset_page else {
            return false;
        };
        if page.accepts_choice()
            && let Some(path) = crate::host_hooks::next_picked_path()
        {
            page.choose(&path);
            return true;
        }
        false
    }

    fn on_touch(&mut self, touch: winit::event::Touch) {
        #[cfg(target_os = "ios")]
        {
            // Swift device notifications precede the next UIKit contact.
            self.drain_host_inputs();
            if !self.live_input() {
                return;
            }
            if touch.phase == winit::event::TouchPhase::Started {
                self.dragging = false;
                self.pointer_lock.on_touch();
                self.sync_ios_pointer_lock();
                self.game.set_input_source(tactum::InputSource::Touch);
            }
            self.game
                .set_contact_modifiers(self.shift(), self.ctrl(), self.modifiers.alt_key());
        }
        use rera21_client::{surface::Contact, touch::Phase};
        use winit::event::TouchPhase;
        let phase = match touch.phase {
            TouchPhase::Started => Phase::Start,
            TouchPhase::Moved => Phase::Move,
            TouchPhase::Ended => Phase::End,
            TouchPhase::Cancelled => Phase::Cancel,
        };
        let contact = Contact::from_surface(
            touch.id,
            phase,
            (touch.location.x, touch.location.y),
            (self.surface_w, self.surface_h),
            self.canvas_size(),
        );
        self.cursor_physical = None;
        self.pointer_logical = None;
        self.game.contact(contact.id, contact.phase, contact.pos);
    }

    fn on_physical_key(&mut self, code: KeyCode, down: bool, repeat: bool) {
        if repeat {
            return;
        }
        if self.game.in_shell() {
            if down {
                self.game.key(&format!("{code:?}"));
            }
        } else if let Some(chord) = Chord::physical(code, self.modifiers) {
            self.game.key_event(chord, down);
        }
    }

    fn sync_ime(&mut self, editing: Option<crate::menu::dialogs::Rect>) {
        let edit_now = self.game.text_input_area();
        if edit_now != editing
            && let Some(window) = &self.window
        {
            window.set_ime_allowed(edit_now.is_some());
            if let Some((left, top, width, height)) = edit_now
                && let Some((x, y, w, h)) =
                    crate::present::fit_for(self.surface_w, self.surface_h, self.canvas_size())
            {
                window.set_ime_cursor_area(
                    winit::dpi::PhysicalPosition::new(
                        (x + left as u32 * w / self.canvas.w as u32) as i32,
                        (y + top as u32 * h / self.canvas.h as u32) as i32,
                    ),
                    PhysicalSize::new(
                        width as u32 * w / self.canvas.w as u32,
                        height as u32 * h / self.canvas.h as u32,
                    ),
                );
            }
        }
    }

    #[cfg(target_os = "ios")]
    fn sync_ios_pointer_lock(&mut self) {
        let inputs = tactum::PointerLockInputs {
            live_input: self.live_input(),
            measuring: self.measuring(),
            finished: self.finished,
            running: self.game.asset_page.is_none(),
            cursor_painted: self.cursor_hidden,
            has_pointer_pos: self.pointer_logical.is_some(),
            super_held: self.modifiers.super_key(),
        };
        if let Some(want) = self.pointer_lock.sync(inputs) {
            crate::host_hooks::notify_pointer_lock(want);
        }
    }

    #[cfg(target_os = "ios")]
    fn drain_host_inputs(&mut self) -> bool {
        let events = crate::host_hooks::take_host_inputs();
        if events.is_empty() {
            return false;
        }
        let editing = self.game.text_input_area();
        use crate::host_hooks::HostEvent;
        for event in events {
            match event {
                HostEvent::Input(input) => self.handle_host_input(input),
                HostEvent::HardwareChanged(present) => {
                    self.dragging = false;
                    self.scroll_accum.reset();
                    self.game.set_hardware_input(present);
                }
                HostEvent::CancelPointer => {
                    self.scroll_accum.reset();
                    self.dragging = false;
                    self.game.cancel_pointer();
                }
                HostEvent::CancelKeys => {
                    self.modifiers = ModifiersState::empty();
                    self.game.clear_keys();
                    self.game.pointer_modifiers(false, false, false);
                    self.game.set_contact_modifiers(false, false, false);
                }
            }
        }
        self.sync_ios_pointer_lock();
        self.sync_ime(editing);
        true
    }

    #[cfg(target_os = "ios")]
    fn handle_host_input(&mut self, event: crate::host_hooks::HostInputEvent) {
        use crate::host_hooks::HostInputEvent;
        match event {
            HostInputEvent::Modifiers { flags } => {
                self.modifiers = modifiers_to_winit(tactum::Modifiers::from_bits(flags));
                self.game.set_contact_modifiers(
                    self.shift(),
                    self.ctrl(),
                    self.modifiers.alt_key(),
                );
                if self.live_input() {
                    self.game.pointer_modifiers(
                        self.shift(),
                        self.ctrl(),
                        self.modifiers.alt_key(),
                    );
                }
            }
            HostInputEvent::CursorMoved { x, y, .. } => {
                if self.pointer_lock.locked() {
                    return;
                }
                if self.live_input() {
                    if self.game.contact_active() {
                        // Remember the position for a real button press. Mere
                        // hover must not take ownership of a finger gesture.
                        self.cursor_physical = Some((x, y));
                        return;
                    }
                    self.game.set_input_source(tactum::InputSource::Pointer);
                    self.game.use_mouse();
                }
                self.pointer_lock.on_pointer_activity();
                self.game.discard_prepared_view();
                self.on_cursor(x, y);
            }
            HostInputEvent::PointerDelta { dx, dy } => {
                if !self.pointer_lock.locked() || !self.live_input() || self.game.contact_active() {
                    return;
                }
                self.game.set_input_source(tactum::InputSource::Pointer);
                self.game.use_mouse();
                let at = self.cursor_physical.unwrap_or((
                    f64::from(self.surface_w) * 0.5,
                    f64::from(self.surface_h) * 0.5,
                ));
                let scale = self
                    .window
                    .as_ref()
                    .map_or(1.0, |window| window.scale_factor());
                if let Some((x, y)) = crate::pointer::advance(
                    (self.surface_w, self.surface_h),
                    self.canvas_size(),
                    scale,
                    at,
                    (dx, dy),
                ) {
                    self.pointer_lock.on_pointer_activity();
                    self.game.discard_prepared_view();
                    self.on_cursor(x, y);
                }
            }
            HostInputEvent::PointerLockChanged { locked } => {
                self.pointer_lock.on_lock_changed(locked);
            }
            HostInputEvent::CursorLeft => {
                self.pointer_lock.on_pointer_left();
                self.set_cursor_hidden(false);
                self.cursor_physical = None;
                self.pointer_logical = None;
                self.dragging = false;
                if self.live_input() {
                    self.game.cancel_pointer();
                }
            }
            HostInputEvent::MouseButton {
                button, pressed, ..
            } => {
                if !pressed && !self.game.pointer_active() {
                    return;
                }
                let mouse_button = match button {
                    tactum::MouseButton::Left => MouseButton::Left,
                    tactum::MouseButton::Right => MouseButton::Right,
                    tactum::MouseButton::Middle => MouseButton::Middle,
                    tactum::MouseButton::Back => MouseButton::Back,
                    tactum::MouseButton::Forward => MouseButton::Forward,
                    _ => return,
                };
                if pressed && self.live_input() {
                    self.game.set_input_source(tactum::InputSource::Pointer);
                }
                if self.showing_title()
                    && self.visibility.accepts_input(self.focused)
                    && button == tactum::MouseButton::Left
                    && pressed
                {
                    let _ = self.title.handle_pointer_press(
                        self.cursor_physical,
                        (self.surface_w, self.surface_h),
                    );
                    return;
                }
                let state = if pressed {
                    ElementState::Pressed
                } else {
                    ElementState::Released
                };
                self.game.discard_prepared_view();
                self.on_mouse(state, mouse_button);
            }
            HostInputEvent::Scroll { dx, dy, unit, .. } => {
                let continuous = unit == tactum::ScrollUnit::ContinuousPixels;
                if !self.live_input() {
                    return;
                }
                self.game.discard_prepared_view();
                let on_field = self
                    .pointer_logical
                    .is_some_and(|pt| self.game.pointer_on_field(pt));
                if on_field
                    && (self.ctrl()
                        || self.game.display.applied().wheel == crate::display::WheelMode::Always)
                {
                    let lines = (dy / 30.0) as f32;
                    if lines.is_finite() && lines != 0.0 {
                        self.game.zoom_wheel(lines);
                    }
                } else if on_field && continuous {
                    let scale = self
                        .window
                        .as_ref()
                        .map_or(1.0, |window| window.scale_factor());
                    if let Some((_, _, fit_w, fit_h)) =
                        crate::present::fit_for(self.surface_w, self.surface_h, self.canvas_size())
                        && fit_w > 0
                        && fit_h > 0
                    {
                        let (cw, ch) = self.canvas_size();
                        let dx_logical = (dx * scale * f64::from(cw) / f64::from(fit_w)).round();
                        let dy_logical = (dy * scale * f64::from(ch) / f64::from(fit_h)).round();
                        if dx_logical.is_finite()
                            && dy_logical.is_finite()
                            && (dx_logical != 0.0 || dy_logical != 0.0)
                        {
                            self.game
                                .pointer_pan((0, 0), (dx_logical as i32, dy_logical as i32));
                        }
                    }
                } else if !continuous {
                    self.scroll_accum.reset();
                    let lines = (dy / 30.0) as f32;
                    if lines.is_finite() && lines != 0.0 {
                        self.game.wheel_lines(lines);
                    }
                } else {
                    let steps = self.scroll_accum.push(dy);
                    if steps != 0.0 {
                        self.game.wheel_lines(steps);
                    }
                }
            }
            HostInputEvent::PinchZoom { ratio, x, y, .. } => {
                if self.live_input()
                    && let Some((lx, ly)) = self.logical_point(x, y)
                {
                    self.game.discard_prepared_view();
                    self.game.pointer_zoom(ratio, (lx, ly));
                }
            }
            HostInputEvent::Key {
                hid_usage, pressed, ..
            } => {
                let Some(key) = tactum::PhysicalKey::from_hid_usage(hid_usage) else {
                    return;
                };
                let Some(code) = physical_key_to_winit(key) else {
                    return;
                };
                if self.showing_title() && self.visibility.accepts_input(self.focused) {
                    if pressed {
                        let _ = self.title.handle_key_press(code);
                    }
                    return;
                }
                if !self.live_input() {
                    return;
                }
                // The matching key-down owns its release, even if Command or
                // a text editor gained focus in the meantime.
                if !pressed {
                    self.on_physical_key(code, false, false);
                    return;
                }
                if self.modifiers.super_key()
                    && key == tactum::PhysicalKey::KeyG
                    && self.game.asset_page.is_none()
                {
                    self.pointer_lock.toggle_user_disabled();
                    self.sync_ios_pointer_lock();
                    return;
                }
                self.game.discard_prepared_view();
                if self.game.text_input_area().is_some() {
                    if self.modifiers.super_key() || self.modifiers.control_key() {
                        if key == tactum::PhysicalKey::KeyA {
                            self.game.select_all_text();
                        } else if key == tactum::PhysicalKey::KeyV {
                            if let Some(page) = &mut self.game.asset_page {
                                page.paste();
                            } else if let Some(text) = crate::host_hooks::read_clipboard() {
                                self.game.input_text(text.trim());
                            }
                        }
                    } else if key.is_text_editing_passthrough() {
                        self.on_physical_key(code, true, false);
                    }
                    return;
                }
                if !self.modifiers.super_key() {
                    self.on_physical_key(code, true, false);
                }
            }
            _ => {}
        }
    }

    fn on_key(&mut self, event: KeyEvent) {
        if !self.live_input() {
            return;
        }
        #[cfg(target_os = "macos")]
        if self.modifiers.super_key()
            && event.physical_key == PhysicalKey::Code(winit::keyboard::KeyCode::KeyG)
            && self.game.running()
        {
            if event.state == ElementState::Pressed && !event.repeat {
                self.mouse.toggle();
            }
            return;
        }
        if event.state == ElementState::Pressed && self.game.text_input_area().is_some() {
            if self.modifiers.super_key() || self.modifiers.control_key() {
                if matches!(
                    event.physical_key,
                    PhysicalKey::Code(winit::keyboard::KeyCode::KeyA)
                ) {
                    self.game.select_all_text();
                } else if matches!(
                    event.physical_key,
                    PhysicalKey::Code(winit::keyboard::KeyCode::KeyV)
                ) && !event.repeat
                {
                    if let Some(page) = &mut self.game.asset_page {
                        page.paste();
                    } else {
                        #[cfg(any(
                            target_os = "linux",
                            target_os = "macos",
                            target_os = "windows"
                        ))]
                        if let Ok(text) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                            self.game.input_text(text.trim());
                        }
                        #[cfg(not(any(
                            target_os = "linux",
                            target_os = "macos",
                            target_os = "windows"
                        )))]
                        if let Some(text) = crate::host_hooks::read_clipboard() {
                            self.game.input_text(text.trim());
                        }
                    }
                }
                return;
            }
            if let Some(text) = event.text.as_deref()
                && text.chars().any(|ch| !ch.is_control())
            {
                self.game.input_text(text);
                return;
            }
        }
        if event.repeat {
            return;
        }
        let PhysicalKey::Code(code) = event.physical_key else {
            return;
        };
        let down = event.state == ElementState::Pressed;
        self.on_physical_key(code, down, false);
    }

    /// Preserve fractional vertical motion for camera input. A sidebar event
    /// only asks for a direction, independent of the wheel's travel.
    fn on_wheel(&mut self, delta: MouseScrollDelta) {
        if !self.live_input() {
            return;
        }
        let Some(lines) = wheel_lines(delta) else {
            return;
        };
        if self.ctrl() && self.game.running() && self.pointer_logical.is_some() {
            self.game.zoom_wheel(lines);
        } else {
            self.game.wheel_lines(lines);
        }
    }

    fn save_screenshot(&self) -> Result<(), String> {
        let frame;
        let canvas = if let Some(overlay) = &self.offscreen {
            frame = overlay.capture(&self.canvas);
            &frame
        } else if let Some(presenter) = &self.presenter {
            frame = presenter.capture(&self.canvas);
            &frame
        } else {
            &self.canvas
        };
        crate::commands::save_screenshot(canvas)
    }

    fn write_canvas(&self, path: &Path) -> Result<(), String> {
        if let Some(overlay) = &self.offscreen {
            write_png(path, &overlay.capture(&self.canvas))
        } else if let Some(presenter) = &self.presenter {
            write_png(path, &presenter.capture(&self.canvas))
        } else {
            write_png(path, &self.canvas)
        }
    }

    /// After a successful present: write `{stem}-f{presented}.png` when planned.
    fn write_capture_if_needed(&mut self) -> Result<(), String> {
        if self.capture_frames.is_empty() && self.effect_captures.is_empty() {
            return Ok(());
        }
        let before = self.effect_captures.len();
        self.effect_captures
            .retain(|(name, first)| !self.game.drew_effect(name, *first));
        if before == self.effect_captures.len() && !self.capture_frames.contains(&self.presented) {
            return Ok(());
        }
        let Some(base) = self.snapshot.as_ref() else {
            return Ok(());
        };
        self.write_canvas(&capture_frame_path(base, self.presented))?;
        // Script reports run before stepping. Pair each PNG with the state
        // actually presented, including camera scroll and any ticks just run.
        println!("captured={} {}", self.presented, self.game.report());
        Ok(())
    }
}

impl ApplicationHandler for App {
    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        #[cfg(target_os = "macos")]
        self.mouse.release(None);
        #[cfg(target_os = "ios")]
        {
            self.pointer_lock.on_lock_changed(false);
            self.sync_ios_pointer_lock();
            self.game.set_audio_active(false);
        }
        self.visibility.suspended = true;
        self.update_visibility();
        // Android invalidates the native window when this callback returns.
        // Keep the game and input settings, rebuild only the surface on resume.
        #[cfg(target_os = "android")]
        {
            self.presenter = None;
            self.window = None;
            self.surface_needs_resize = false;
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.visibility.suspended = false;
        #[cfg(target_os = "ios")]
        self.game.set_audio_active(true);
        if self.window.is_some() {
            self.update_visibility();
            if self.surface_needs_resize && self.surface_w > 0 && self.surface_h > 0 {
                self.surface_needs_resize = false;
                if let Some(presenter) = self.presenter.as_mut() {
                    presenter.resize(self.surface_w, self.surface_h);
                }
            }
            if self.visibility.drawable()
                && let Some(window) = &self.window
            {
                window.request_redraw();
            }
            return;
        }

        let measuring = self.measuring();
        #[cfg(any(target_os = "ios", target_os = "android"))]
        let attrs = Window::default_attributes()
            .with_title("rera21")
            .with_active(!measuring);
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        let attrs = {
            let size = adapted_window_size(event_loop, measuring);
            Window::default_attributes()
                .with_title("rera21")
                .with_active(!measuring)
                .with_inner_size(size)
        };
        let attrs = self
            .displays
            .startup(event_loop, &mut self.game.display, attrs, measuring);
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                self.fail(event_loop, format!("create window: {err}"));
                return;
            }
        };

        #[cfg(target_os = "ios")]
        if let Some(hook) = self.on_window_ready {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = window.window_handle()
                && let RawWindowHandle::UiKit(uikit) = handle.as_raw()
            {
                hook(uikit.ui_view.as_ptr() as usize);
            }
        }
        #[cfg(target_os = "macos")]
        branding::install(&window, &self.game);
        #[cfg(target_os = "ios")]
        let inner = window.outer_size();
        #[cfg(not(target_os = "ios"))]
        let inner = window.inner_size();
        self.surface_w = inner.width;
        self.surface_h = inner.height;
        Self::refresh_refresh_rate_for(&mut self.refresh_mhz, &window);

        let (presenter, surface_present) =
            match Presenter::new(Arc::clone(&window), self.requested_present_mode) {
                Ok(pair) => pair,
                Err(err) => {
                    self.window = Some(window);
                    self.fail(event_loop, err);
                    return;
                }
            };
        self.window = Some(window);

        self.surface_present = Some(surface_present);
        self.started = Instant::now();
        self.last_frame = Instant::now();
        self.presenter = Some(presenter);
        self.update_visibility();
        self.refresh_refresh_rate();

        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }

    #[cfg(target_os = "macos")]
    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: winit::event::DeviceId,
        event: winit::event::DeviceEvent,
    ) {
        if let winit::event::DeviceEvent::MouseMotion { delta } = event
            && self.mouse.locked()
            && !self.mouse.releasing()
            && self.live_input()
            && let (Some(window), Some(at)) = (&self.window, self.cursor_physical)
            && let Some((x, y)) = crate::pointer::advance(
                (self.surface_w, self.surface_h),
                self.canvas_size(),
                window.scale_factor(),
                at,
                delta,
            )
        {
            self.game.discard_prepared_view();
            self.on_cursor(x, y);
        }
    }

    #[cfg(target_os = "macos")]
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.mouse.release(None);
        self.set_cursor_hidden(false);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        if self.finished {
            return;
        }

        if self.script.is_empty() && self.visibility.accepts_input(self.focused) {
            if let WindowEvent::ModifiersChanged(mods) = &event {
                self.modifiers = mods.state();
            }
            #[cfg(not(target_os = "ios"))]
            if let WindowEvent::KeyboardInput {
                event: key,
                is_synthetic: false,
                ..
            } = &event
                && fullscreen_key(key.physical_key, self.modifiers)
                && let PhysicalKey::Code(code) = key.physical_key
                && Chord::physical(code, self.modifiers)
                    .is_some_and(|chord| !self.game.has_battle_binding(chord))
            {
                if key.state == ElementState::Pressed && !key.repeat {
                    self.game.display.shortcut();
                    self.commit_display();
                }
                return;
            }
        }

        if self.showing_title()
            && self.visibility.accepts_input(self.focused)
            && self.title.handle(
                &event,
                self.cursor_physical,
                (self.surface_w, self.surface_h),
            )
        {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            return;
        }
        let editing = self.game.text_input_area();
        if self.measuring()
            && self.work_ended.is_some()
            && matches!(event, WindowEvent::RedrawRequested)
        {
            self.frame_callback_redraws += 1;
            self.frame_callback_requested_this_gap = true;
        }
        if !matches!(event, WindowEvent::RedrawRequested) {
            self.game.discard_prepared_view();
        }
        match event {
            WindowEvent::CloseRequested => {
                self.finished = true;
                self.exit_event_loop(event_loop);
            }
            WindowEvent::ScaleFactorChanged {
                mut inner_size_writer,
                ..
            } if self.measuring() => {
                let _ = inner_size_writer.request_inner_size(self.measure_size);
            }
            WindowEvent::Moved(_) => self.native_display(false),
            WindowEvent::Resized(size) => {
                self.native_display(false);
                self.resize_surface(size);
                if self.measuring() {
                    println!(
                        "resized frame={} surface={}x{}",
                        self.presented, size.width, size.height
                    );
                }
                if let Some(window) = self.window.as_ref() {
                    window.request_redraw();
                }
            }
            WindowEvent::Occluded(occluded) => {
                self.visibility.occluded = occluded;
                self.update_visibility();
            }
            WindowEvent::Focused(focused) => {
                if focused {
                    self.native_display(true);
                }
                self.set_focus(focused);
            }
            WindowEvent::ModifiersChanged(modifiers) if self.live_input() => {
                self.modifiers = modifiers.state();
                self.game
                    .pointer_modifiers(self.shift(), self.ctrl(), self.modifiers.alt_key());
            }
            WindowEvent::CursorMoved { position, .. } => {
                // When locked the OS reports the stationary anchor. Only relative
                // device motion updates the software cursor in that mode.
                #[cfg(target_os = "macos")]
                if self.mouse.locked() {
                    return;
                }
                self.on_cursor(position.x, position.y);
            }
            WindowEvent::CursorLeft { .. } => {
                self.set_cursor_hidden(false);
                self.cursor_physical = None;
                if self.live_input() {
                    self.leave_canvas();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.on_mouse(state, button);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.on_wheel(delta);
            }
            WindowEvent::DroppedFile(path) if self.live_input() => {
                self.game.dropped_file(&path);
            }
            WindowEvent::Touch(touch) if self.live_input() => self.on_touch(touch),
            WindowEvent::Ime(winit::event::Ime::Commit(text))
                if editing.is_some() && self.live_input() =>
            {
                self.game.input_text(&text);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                self.on_key(event);
            }
            WindowEvent::RedrawRequested
                if self.visibility.drawable() && !self.visibility.suspended =>
            {
                self.last_redraw_request = Some(Instant::now());
                if let Some(window) = self.window.as_ref() {
                    window.pre_present_notify();
                }
                if let Err(err) = self.render_frame() {
                    self.fail(event_loop, err);
                } else if self.finished {
                    self.exit_event_loop(event_loop);
                }
            }
            _ => {}
        }
        #[cfg(target_os = "macos")]
        self.sync_mouse();
        #[cfg(target_os = "ios")]
        self.sync_ios_pointer_lock();
        self.sync_ime(editing);
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: ()) {
        #[cfg(target_os = "ios")]
        {
            if self.finished {
                return;
            }
            let picked = self.poll_picked_path();
            let input = self.drain_host_inputs();
            if (picked || input)
                && self.visibility.drawable()
                && let Some(window) = self.window.as_ref()
            {
                window.request_redraw();
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Android delivers this even for Activity pauses that leave the
        // native window intact. Keep stream control on its owning thread.
        #[cfg(target_os = "android")]
        self.game.set_audio_active(
            crate::host_hooks::android_resumed()
                && self.window.is_some()
                && self.visibility.host_available(),
        );
        // A hidden window may receive no further redraws after focus loss.
        #[cfg(target_os = "macos")]
        if self.mouse.releasing() {
            self.mouse.release(None);
        }
        if self.finished {
            return;
        }
        #[cfg(target_os = "ios")]
        {
            let picked = self.poll_picked_path();
            let input = self.drain_host_inputs();
            if (picked || input)
                && self.visibility.drawable()
                && let Some(window) = self.window.as_ref()
            {
                window.request_redraw();
            }
        }
        #[cfg(not(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "windows",
            target_os = "ios"
        )))]
        if self.poll_picked_path()
            && self.visibility.drawable()
            && let Some(window) = self.window.as_ref()
        {
            window.request_redraw();
        }
        // macOS can finish a green-button transition *after* the last resize.
        // Check the mode alone here and query the monitor only on a change.
        #[cfg(target_os = "macos")]
        if !self.measuring()
            && self.window.as_ref().is_some_and(|window| {
                window.fullscreen().is_some() != self.game.display.applied().fullscreen
            })
        {
            self.native_display(false);
        }
        if self.window.is_none() {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        if self
            .visibility
            .background_lan(self.focused, self.game.needs_lan_frames())
        {
            event_loop.set_control_flow(self.background_lan());
            return;
        }
        if !self.visibility.needs_frames(self.game.running()) {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }

        let (draw, flow) = self.dispatch(self.visibility.host_available());
        if self.measuring() && self.work_ended.is_some() {
            self.about_to_wait_spins += 1;
            if let ControlFlow::WaitUntil(target) = flow
                && Instant::now() + Duration::from_micros(200) < target
            {
                self.about_to_wait_early_wakes += 1;
            }
        }
        if draw {
            if self.measuring() && self.work_ended.is_some() {
                self.about_to_wait_draws += 1;
                self.last_redraw_request = Some(Instant::now());
            }
            if !self.visibility.drawable() {
                // An occluded window may never receive RedrawRequested.
                if let Err(err) = self.render_frame() {
                    self.fail(event_loop, err);
                    return;
                }
            } else if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }
        if self.measuring() {
            self.work_end_control_flow = Some(flow);
            if matches!(flow, ControlFlow::WaitUntil(_)) {
                self.last_work_to_atw_elapsed = Duration::ZERO;
                self.last_work_to_atw_spins = 0;
            }
        }
        event_loop.set_control_flow(flow);
    }
}

// A late step or uncapped speed must still let the event loop sleep. Lobby
// sockets and the 15 Hz loading gate can use a slower timer while hidden.
fn lan_deadline(now: Instant, step: Option<Instant>, active: bool) -> Instant {
    if !active {
        return now + Duration::from_millis(50);
    }
    let latest = now + PAINT_PERIOD;
    step.unwrap_or(latest)
        .clamp(now + Duration::from_millis(3), latest)
}

// Local macOS measurements saw coalesced timers oversleep by up to 25%.
// Leave that much headroom relative to the requested sleep (4/5 + 1/5).
// Recheck an early wake, but let the OS sleep through the sub-millisecond
// tail. Neither the simulation clock nor the paint deadline moves.
fn timer_wake(now: Instant, deadline: Instant, playing: bool) -> Instant {
    let remaining = deadline.saturating_duration_since(now);
    if cfg!(target_os = "macos") && playing && remaining > Duration::from_micros(250) {
        deadline - remaining / 5
    } else {
        deadline
    }
}

fn presentation_due(
    end: Instant,
    deadline: Instant,
    urgent: bool,
    paired: bool,
    shown: u32,
    tick: u32,
) -> bool {
    urgent || (end >= deadline && (!paired || tick != shown))
}

// Timed work may span multiple dispatches per wake.
fn pump_due(
    now: Instant,
    paint: Instant,
    catch_up: bool,
    mut dispatch: impl FnMut(Instant) -> Option<Instant>,
    mut read_time: impl FnMut() -> Instant,
) -> Option<Instant> {
    // A blocking present can consume the entire frame period. If the last
    // displayed state is still current, give all overdue batches one shared
    // input slice. Keep the actual surface deadline due for this dispatch.
    let deadline = if catch_up && paint <= now {
        now + INPUT_SLICE
    } else {
        paint
    };
    let yield_at = deadline.min(now + INPUT_SLICE);
    loop {
        let next = dispatch(deadline)?;
        if next > now || read_time() >= yield_at {
            return Some(next);
        }
    }
}

// Keep timer jitter out of the long-term period. A stalled/early paint starts
// a new span, without scheduling a burst of catch-up draws.
fn paint_deadline(previous: Instant, now: Instant) -> Instant {
    if now < previous || now >= previous + PAINT_PERIOD {
        now + PAINT_PERIOD
    } else {
        previous + PAINT_PERIOD
    }
}

/// Measurement / script: fixed 1280×960 **physical** pixels.
/// Live client: 1280×960 **logical** points (HiDPI-aware), scaled to fit, ≥800×600 when possible.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn adapted_window_size(event_loop: &ActiveEventLoop, measuring: bool) -> Size {
    if measuring {
        return Size::Physical(PhysicalSize::new(CONTENT_WIDTH, CONTENT_HEIGHT));
    }

    let (max_w, max_h) = match event_loop.primary_monitor() {
        Some(monitor) => {
            let scale = monitor.scale_factor().max(0.1);
            let size = monitor.size();
            // Decoration margin in logical points so the window fits the desktop.
            let max_w = (f64::from(size.width) / scale - 32.0).max(320.0);
            let max_h = (f64::from(size.height) / scale - 64.0).max(240.0);
            (max_w, max_h)
        }
        None => (f64::from(CONTENT_WIDTH), f64::from(CONTENT_HEIGHT)),
    };
    Size::Logical(live_window_logical(max_w, max_h))
}

/// Largest ≤1280×960 logical 4:3 box that fits; prefer ≥800×600 when the display allows.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn live_window_logical(max_w: f64, max_h: f64) -> LogicalSize<f64> {
    const TARGET_W: f64 = CONTENT_WIDTH as f64;
    const TARGET_H: f64 = CONTENT_HEIGHT as f64;
    const MIN_W: f64 = 800.0;
    const MIN_H: f64 = 600.0;

    let fit = (max_w / TARGET_W).min(max_h / TARGET_H).max(0.0);
    let mut scale = fit.min(1.0);

    // HiDPI used to open Physical(1280×960) as a tiny logical window; floor at 800×600.
    if max_w >= MIN_W && max_h >= MIN_H {
        let min_scale = (MIN_W / TARGET_W).max(MIN_H / TARGET_H);
        if scale < min_scale {
            scale = min_scale.min(fit);
        }
    }

    if scale <= 0.0 {
        scale = (max_w / TARGET_W).min(max_h / TARGET_H).max(0.01);
    }

    LogicalSize::new(TARGET_W * scale, TARGET_H * scale)
}

#[cfg(any(not(target_os = "ios"), test))]
fn fullscreen_key(key: PhysicalKey, mods: ModifiersState) -> bool {
    (key == PhysicalKey::Code(KeyCode::F11) && mods.is_empty())
        || (mods == ModifiersState::ALT
            && matches!(
                key,
                PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter)
            ))
}

fn wheel_lines(delta: MouseScrollDelta) -> Option<f32> {
    let lines = match delta {
        MouseScrollDelta::LineDelta(_, y) => y,
        MouseScrollDelta::PixelDelta(pos) if pos.y.is_finite() => (pos.y / 30.) as f32,
        _ => return None,
    };
    (lines != 0. && lines.is_finite()).then_some(lines)
}

#[cfg(any(target_os = "ios", test))]
fn modifiers_to_winit(mods: tactum::Modifiers) -> ModifiersState {
    let mut state = ModifiersState::empty();
    if mods.shift() {
        state |= ModifiersState::SHIFT;
    }
    if mods.ctrl() {
        state |= ModifiersState::CONTROL;
    }
    if mods.alt() {
        state |= ModifiersState::ALT;
    }
    if mods.super_key() {
        state |= ModifiersState::SUPER;
    }
    state
}

#[cfg(any(target_os = "ios", test))]
fn physical_key_to_winit(key: tactum::PhysicalKey) -> Option<KeyCode> {
    use tactum::PhysicalKey as P;
    Some(match key {
        P::KeyA => KeyCode::KeyA,
        P::KeyB => KeyCode::KeyB,
        P::KeyC => KeyCode::KeyC,
        P::KeyD => KeyCode::KeyD,
        P::KeyE => KeyCode::KeyE,
        P::KeyF => KeyCode::KeyF,
        P::KeyG => KeyCode::KeyG,
        P::KeyH => KeyCode::KeyH,
        P::KeyI => KeyCode::KeyI,
        P::KeyJ => KeyCode::KeyJ,
        P::KeyK => KeyCode::KeyK,
        P::KeyL => KeyCode::KeyL,
        P::KeyM => KeyCode::KeyM,
        P::KeyN => KeyCode::KeyN,
        P::KeyO => KeyCode::KeyO,
        P::KeyP => KeyCode::KeyP,
        P::KeyQ => KeyCode::KeyQ,
        P::KeyR => KeyCode::KeyR,
        P::KeyS => KeyCode::KeyS,
        P::KeyT => KeyCode::KeyT,
        P::KeyU => KeyCode::KeyU,
        P::KeyV => KeyCode::KeyV,
        P::KeyW => KeyCode::KeyW,
        P::KeyX => KeyCode::KeyX,
        P::KeyY => KeyCode::KeyY,
        P::KeyZ => KeyCode::KeyZ,
        P::Digit0 => KeyCode::Digit0,
        P::Digit1 => KeyCode::Digit1,
        P::Digit2 => KeyCode::Digit2,
        P::Digit3 => KeyCode::Digit3,
        P::Digit4 => KeyCode::Digit4,
        P::Digit5 => KeyCode::Digit5,
        P::Digit6 => KeyCode::Digit6,
        P::Digit7 => KeyCode::Digit7,
        P::Digit8 => KeyCode::Digit8,
        P::Digit9 => KeyCode::Digit9,
        P::Enter => KeyCode::Enter,
        P::Escape => KeyCode::Escape,
        P::Backspace => KeyCode::Backspace,
        P::Tab => KeyCode::Tab,
        P::Space => KeyCode::Space,
        P::Minus => KeyCode::Minus,
        P::Equal => KeyCode::Equal,
        P::BracketLeft => KeyCode::BracketLeft,
        P::BracketRight => KeyCode::BracketRight,
        P::Backslash => KeyCode::Backslash,
        P::Semicolon => KeyCode::Semicolon,
        P::Quote => KeyCode::Quote,
        P::Backquote => KeyCode::Backquote,
        P::Comma => KeyCode::Comma,
        P::Period => KeyCode::Period,
        P::Slash => KeyCode::Slash,
        P::CapsLock => KeyCode::CapsLock,
        P::F1 => KeyCode::F1,
        P::F2 => KeyCode::F2,
        P::F3 => KeyCode::F3,
        P::F4 => KeyCode::F4,
        P::F5 => KeyCode::F5,
        P::F6 => KeyCode::F6,
        P::F7 => KeyCode::F7,
        P::F8 => KeyCode::F8,
        P::F9 => KeyCode::F9,
        P::F10 => KeyCode::F10,
        P::F11 => KeyCode::F11,
        P::F12 => KeyCode::F12,
        P::F13 => KeyCode::F13,
        P::F14 => KeyCode::F14,
        P::F15 => KeyCode::F15,
        P::F16 => KeyCode::F16,
        P::F17 => KeyCode::F17,
        P::F18 => KeyCode::F18,
        P::F19 => KeyCode::F19,
        P::F20 => KeyCode::F20,
        P::PrintScreen => KeyCode::PrintScreen,
        P::ScrollLock => KeyCode::ScrollLock,
        P::Pause => KeyCode::Pause,
        P::Insert => KeyCode::Insert,
        P::Home => KeyCode::Home,
        P::PageUp => KeyCode::PageUp,
        P::Delete => KeyCode::Delete,
        P::End => KeyCode::End,
        P::PageDown => KeyCode::PageDown,
        P::ArrowRight => KeyCode::ArrowRight,
        P::ArrowLeft => KeyCode::ArrowLeft,
        P::ArrowDown => KeyCode::ArrowDown,
        P::ArrowUp => KeyCode::ArrowUp,
        P::NumLock => KeyCode::NumLock,
        P::NumpadDivide => KeyCode::NumpadDivide,
        P::NumpadMultiply => KeyCode::NumpadMultiply,
        P::NumpadSubtract => KeyCode::NumpadSubtract,
        P::NumpadAdd => KeyCode::NumpadAdd,
        P::NumpadEnter => KeyCode::NumpadEnter,
        P::Numpad0 => KeyCode::Numpad0,
        P::Numpad1 => KeyCode::Numpad1,
        P::Numpad2 => KeyCode::Numpad2,
        P::Numpad3 => KeyCode::Numpad3,
        P::Numpad4 => KeyCode::Numpad4,
        P::Numpad5 => KeyCode::Numpad5,
        P::Numpad6 => KeyCode::Numpad6,
        P::Numpad7 => KeyCode::Numpad7,
        P::Numpad8 => KeyCode::Numpad8,
        P::Numpad9 => KeyCode::Numpad9,
        P::NumpadDecimal => KeyCode::NumpadDecimal,
        P::NumpadEqual => KeyCode::NumpadEqual,
        _ => return None,
    })
}

pub(crate) fn write_png(path: &Path, canvas: &Canvas) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("snapshot mkdir: {e}"))?;
    }
    let file = fs::File::create(path).map_err(|e| format!("snapshot create: {e}"))?;
    let mut encoder = png::Encoder::new(file, canvas.w as u32, canvas.h as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("snapshot header: {e}"))?;
    writer
        .write_image_data(&canvas.pixels)
        .map_err(|e| format!("snapshot data: {e}"))?;
    writer
        .finish()
        .map_err(|e| format!("snapshot finish: {e}"))?;
    Ok(())
}

/// Sibling of `--snapshot`: `{stem}-f{frame}.png` in the same directory.
fn capture_frame_path(snapshot: &Path, frame: u32) -> PathBuf {
    let parent = snapshot.parent().unwrap_or_else(|| Path::new(""));
    let stem = snapshot
        .file_stem()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    parent.join(format!("{stem}-f{frame}.png"))
}

/// Unique capture frames when `--frames`/`--script`/`--snapshot` are all set; else empty.
/// Only explicit frame requests are scheduled here. Effect triggers are
/// resolved as clips are drawn. Each capture is written before the next frame.
fn plan_capture_frames(
    script: &[ScriptEvent],
    has_frames: bool,
    has_snapshot: bool,
) -> HashSet<u32> {
    if !has_frames || !has_snapshot {
        return HashSet::new();
    }
    script
        .iter()
        .filter_map(|event| matches!(event.kind, ScriptKind::Capture).then_some(event.frame))
        .collect()
}

fn print_run_report(
    frames: u32,
    resolution_w: u32,
    resolution_h: u32,
    elapsed_ms: f64,
    tick: u32,
    frame_ms: &[f64],
) {
    let fps = if elapsed_ms > 0.0 {
        f64::from(frames) * 1000.0 / elapsed_ms
    } else {
        0.0
    };
    let p95 = percentile_ms(frame_ms, 0.95);
    let (sample_lo, sample_hi) = p95_sample_range(frame_ms.len());
    println!(
        "frames={frames} resolution={resolution_w}x{resolution_h} elapsed_ms={elapsed_ms:.3} \
         tick={tick} fps={fps:.3} p95_ms={p95:.3} p95_samples={sample_lo}..{sample_hi}"
    );
}

/// Inclusive-exclusive index range of samples feeding p95 (`0..n`, empty → `0..0`).
fn p95_sample_range(sample_count: usize) -> (usize, usize) {
    (0, sample_count)
}

#[derive(serde::Serialize)]
struct EventGapBreakdownReceipt {
    mean_pre_wait_ms: f64,
    mean_wait_ms: f64,
    mean_dispatch_ms: f64,
    mean_redraw_ms: f64,
    mean_prewait_poll_ms: f64,
    mean_prewait_sleep_ms: f64,
    mean_wait_timer_ms: f64,
    mean_wait_cb_ms: f64,
    mean_wait_os_ms: f64,
    p50_pre_wait_ms: f64,
    p50_wait_ms: f64,
    p50_dispatch_ms: f64,
    p50_redraw_ms: f64,
    p50_prewait_poll_ms: f64,
    p50_prewait_sleep_ms: f64,
    p50_wait_timer_ms: f64,
    p50_wait_cb_ms: f64,
    p50_wait_os_ms: f64,
    p95_pre_wait_ms: f64,
    p95_wait_ms: f64,
    p95_dispatch_ms: f64,
    p95_redraw_ms: f64,
    p95_prewait_poll_ms: f64,
    p95_prewait_sleep_ms: f64,
    p95_wait_timer_ms: f64,
    p95_wait_cb_ms: f64,
    p95_wait_os_ms: f64,
}

#[derive(serde::Serialize)]
struct EventLoopReceipt {
    about_to_wait_spins: u64,
    about_to_wait_draws: u64,
    about_to_wait_early_wakes: u64,
    frame_callback_redraws: u64,
    control_flow_poll: u64,
    control_flow_wait_until: u64,
    mean_wait_until_ms: f64,
    p95_wait_until_ms: f64,
}

#[derive(serde::Serialize)]
struct ProfileReceipt {
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    build_label: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    backend: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    adapter: Option<String>,
    refresh_rate_hz: Option<f64>,
    refresh_rate_mhz: Option<u32>,
    requested_present_mode: String,
    actual_present_mode: String,
    supported_present_modes: serde_json::Value,
    frames: u32,
    resolution: String,
    resolution_w: u32,
    resolution_h: u32,
    elapsed_ms: f64,
    tick: u32,
    fps: Option<f64>,
    p95_ms: Option<f64>,
    p99_ms: Option<f64>,
    over50: usize,
    p95_sim_ms: Option<f64>,
    p95_draw_ms: Option<f64>,
    tail_p95_ms: Option<f64>,
    tail_p95_sim_ms: Option<f64>,
    tail_p95_draw_ms: Option<f64>,
    mean_submit_us: Option<f64>,
    p50_submit_us: Option<f64>,
    p95_submit_us: Option<f64>,
    p99_submit_us: Option<f64>,
    p95_present_ms: Option<f64>,
    tail_p95_present_ms: Option<f64>,
    mean_present_upload_ms: Option<f64>,
    p95_present_upload_ms: Option<f64>,
    mean_present_acquire_ms: Option<f64>,
    p95_present_acquire_ms: Option<f64>,
    mean_present_submit_ms: Option<f64>,
    p95_present_submit_ms: Option<f64>,
    p95_event_gap_ms: Option<f64>,
    tail_p95_event_gap_ms: Option<f64>,
    p50_event_gap_ms: Option<f64>,
    mean_event_gap_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    event_gap_breakdown: Option<EventGapBreakdownReceipt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    event_loop: Option<EventLoopReceipt>,
}

fn format_refresh_hz(refresh_mhz: Option<u32>) -> String {
    match refresh_mhz {
        Some(mhz) if mhz > 0 => format!("{:.3}", f64::from(mhz) / 1000.0),
        _ => "unknown".to_owned(),
    }
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn mean_ms(samples: &[f64]) -> f64 {
    if samples.is_empty() {
        0.0
    } else {
        samples.iter().sum::<f64>() / samples.len() as f64
    }
}

fn mean_us(samples_ms: &[f64]) -> f64 {
    mean_ms(samples_ms) * 1000.0
}

fn percentile_us(samples_ms: &[f64], p: f64) -> f64 {
    percentile_ms(samples_ms, p) * 1000.0
}

fn percentile_ms(samples: &[f64], p: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let rank = (p * sorted.len() as f64).ceil() as usize;
    let idx = rank.saturating_sub(1).min(sorted.len() - 1);
    sorted[idx]
}

fn load_script(path: &Path) -> Result<Vec<ScriptEvent>, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("script read: {e}"))?;
    parse_script(&text)
}

fn parse_script(text: &str) -> Result<Vec<ScriptEvent>, String> {
    let mut events = Vec::new();
    for (line_no, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let event =
            parse_script_line(line).map_err(|e| format!("script line {}: {e}", line_no + 1))?;
        events.push(event);
    }
    events.sort_by_key(|e| e.frame);
    Ok(events)
}

fn parse_script_line(line: &str) -> Result<ScriptEvent, String> {
    let mut parts = line.split_whitespace();
    let frame_tok = parts.next().ok_or_else(|| "missing frame".to_string())?;
    let frame: u32 = frame_tok
        .parse()
        .map_err(|_| format!("invalid frame '{frame_tok}'"))?;
    let action = parts.next().ok_or_else(|| "missing action".to_string())?;

    match action {
        "drop-file" => {
            let path = line
                .trim_start()
                .strip_prefix(frame_tok)
                .unwrap()
                .trim_start()
                .strip_prefix(action)
                .unwrap()
                .trim();
            if path.is_empty() {
                return Err("missing dropped file".into());
            }
            Ok(ScriptEvent {
                frame,
                kind: ScriptKind::DropFile(PathBuf::from(path)),
            })
        }
        "realtime" => {
            if frame != 0 || parts.next().is_some() {
                return Err("realtime is a frame-zero directive without arguments".into());
            }
            Ok(ScriptEvent {
                frame,
                kind: ScriptKind::Realtime,
            })
        }
        "fixed-step" => {
            if frame != 0 || parts.next().is_some() {
                return Err("fixed-step is a frame-zero directive without arguments".into());
            }
            Ok(ScriptEvent {
                frame,
                kind: ScriptKind::FixedStep,
            })
        }
        "report" => {
            if parts.next().is_some() {
                return Err("report takes no arguments".into());
            }
            Ok(ScriptEvent {
                frame,
                kind: ScriptKind::Report,
            })
        }
        "capture-effect" => {
            let name = parts.next().ok_or("missing clip name")?;
            let first = parts
                .next()
                .and_then(|v| v.parse::<usize>().ok())
                .ok_or("missing or invalid clip frame")?;
            if parts.next().is_some() {
                return Err("capture-effect takes a clip name and frame".into());
            }
            Ok(ScriptEvent {
                frame,
                kind: ScriptKind::CaptureEffect(name.to_owned(), first),
            })
        }
        "capture" => {
            // No script-supplied path: output is derived from `--snapshot` only.
            if parts.next().is_some() {
                return Err("capture takes no arguments".into());
            }
            Ok(ScriptEvent {
                frame,
                kind: ScriptKind::Capture,
            })
        }
        "resize" => {
            let dimension = |value: Option<&str>| {
                value
                    .and_then(|v| v.parse::<u32>().ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(|| "resize requires positive physical width and height".to_owned())
            };
            let size = PhysicalSize::new(dimension(parts.next())?, dimension(parts.next())?);
            // The scripted surface can allocate an entire RGBA text overlay.
            // Reject dimensions outside the portable texture envelope before allocation.
            if size.width.max(size.height) > wgpu::Limits::default().max_texture_dimension_2d {
                return Err("resize exceeds the texture dimension limit".into());
            }
            if parts.next().is_some() {
                return Err("resize takes only width and height".into());
            }
            Ok(ScriptEvent {
                frame,
                kind: ScriptKind::Resize(size),
            })
        }
        "hold" | "release" => {
            let key = parts.next().ok_or_else(|| "expected key".to_string())?;
            if Chord::script(key).is_none() || parts.next().is_some() {
                return Err("expected one key".into());
            }
            Ok(ScriptEvent {
                frame,
                kind: ScriptKind::HeldKey(key.to_owned(), action == "hold"),
            })
        }
        "text" => {
            let value = line[frame_tok.len()..].trim_start()[action.len()..].trim();
            if value.is_empty() {
                return Err("text requires a value".into());
            }
            Ok(ScriptEvent {
                frame,
                kind: ScriptKind::Text(value.to_owned()),
            })
        }
        "key" => {
            let key = parts
                .next()
                .ok_or_else(|| "key requires KeyCode name".to_string())?;
            if parts.next().is_some() {
                return Err("key takes a single KeyCode name".into());
            }
            if key.is_empty() || key.starts_with('-') {
                return Err(format!("invalid key '{key}'"));
            }
            Ok(ScriptEvent {
                frame,
                kind: ScriptKind::Key(key.to_string()),
            })
        }
        "wheel" => {
            let kind = match (parts.next(), parts.next(), parts.next()) {
                (Some(amount), modifier @ (None | Some("ctrl")), None) => {
                    let lines = match amount {
                        "up" => 1.,
                        "down" => -1.,
                        _ => amount.parse::<f32>().map_err(|_| "invalid wheel lines")?,
                    };
                    if lines == 0. || !lines.is_finite() {
                        return Err("wheel lines must be finite and nonzero".into());
                    }
                    if modifier.is_some() {
                        ScriptKind::Zoom(lines)
                    } else {
                        ScriptKind::Wheel(lines)
                    }
                }
                _ => return Err("expected wheel up/down or wheel <lines> ctrl".into()),
            };
            Ok(ScriptEvent { frame, kind })
        }
        "move" | "down" | "up" | "right" | "rightdown" | "rightup" => {
            let x_tok = parts.next().ok_or_else(|| format!("{action} requires x"))?;
            let y_tok = parts.next().ok_or_else(|| format!("{action} requires y"))?;
            let x: i32 = x_tok.parse().map_err(|_| format!("invalid x '{x_tok}'"))?;
            let y: i32 = y_tok.parse().map_err(|_| format!("invalid y '{y_tok}'"))?;
            let mut shift = false;
            let mut ctrl = false;
            let mut alt = false;
            for flag in parts {
                match flag {
                    "shift" => shift = true,
                    "ctrl" => ctrl = true,
                    "alt" => alt = true,
                    other => return Err(format!("unknown pointer flag '{other}'")),
                }
            }
            Ok(ScriptEvent {
                frame,
                kind: ScriptKind::Pointer {
                    action: action.to_string(),
                    x,
                    y,
                    shift,
                    ctrl,
                    alt,
                },
            })
        }
        other => Err(format!("unknown action '{other}'")),
    }
}

#[cfg(test)]
mod tests;
