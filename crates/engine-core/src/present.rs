//! Native GPU present path: upload the logical RGBA8 sRGB frames to a
//! letterboxed fullscreen triangle with pixel coverage at fractional scales.

mod sampling;
#[cfg(any(target_arch = "wasm32", test))]
mod web;
pub(crate) use rera21_client::surface::{fit_for, logical_for};
pub(crate) use sampling::composite;
#[cfg(target_arch = "wasm32")]
pub(crate) use web::composite_web;

#[cfg(not(target_arch = "wasm32"))]
use crate::{canvas::Canvas, config::PresentMode, menu::font::Overlay};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

#[cfg(not(target_arch = "wasm32"))]
use winit::window::Window;

/// Metadata reported by the GPU surface after configuring presentation.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub(crate) struct SurfacePresentInfo {
    pub backend: String,
    pub adapter: String,
    pub requested_mode: PresentMode,
    pub actual_mode: PresentMode,
    pub supported_modes: Vec<PresentMode>,
}

/// Sub-stage timings inside `Presenter::present`.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct PresentTiming {
    pub upload: Duration,
    pub acquire: Duration,
    pub submit: Duration,
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn to_wgpu_present_mode(mode: PresentMode) -> wgpu::PresentMode {
    match mode {
        PresentMode::AutoNoVsync => wgpu::PresentMode::AutoNoVsync,
        PresentMode::AutoVsync => wgpu::PresentMode::AutoVsync,
        PresentMode::Fifo => wgpu::PresentMode::Fifo,
        PresentMode::FifoRelaxed => wgpu::PresentMode::FifoRelaxed,
        PresentMode::Mailbox => wgpu::PresentMode::Mailbox,
        PresentMode::Immediate => wgpu::PresentMode::Immediate,
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn from_wgpu_present_mode(mode: wgpu::PresentMode) -> PresentMode {
    match mode {
        wgpu::PresentMode::AutoNoVsync => PresentMode::AutoNoVsync,
        wgpu::PresentMode::AutoVsync => PresentMode::AutoVsync,
        wgpu::PresentMode::Fifo => PresentMode::Fifo,
        wgpu::PresentMode::FifoRelaxed => PresentMode::FifoRelaxed,
        wgpu::PresentMode::Mailbox => PresentMode::Mailbox,
        wgpu::PresentMode::Immediate => PresentMode::Immediate,
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub(crate) struct UnsupportedPresentMode {
    pub requested: PresentMode,
    pub supported: Vec<PresentMode>,
    pub message: String,
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn select_present_mode(
    requested: PresentMode,
    supported: &[wgpu::PresentMode],
) -> Result<(wgpu::PresentMode, PresentMode), UnsupportedPresentMode> {
    let supported_modes: Vec<PresentMode> = supported
        .iter()
        .copied()
        .map(from_wgpu_present_mode)
        .collect();
    let supported_names: Vec<&'static str> = supported_modes.iter().map(|m| m.as_str()).collect();
    let to_err = |msg: String| UnsupportedPresentMode {
        requested,
        supported: supported_modes.clone(),
        message: msg,
    };
    match requested {
        PresentMode::AutoVsync | PresentMode::AutoNoVsync => {
            let actual = if supported.contains(&wgpu::PresentMode::Fifo) {
                wgpu::PresentMode::Fifo
            } else if let Some(&first) = supported.first() {
                first
            } else {
                return Err(to_err("surface reports no supported present modes".into()));
            };
            Ok((actual, from_wgpu_present_mode(actual)))
        }
        explicit => {
            let desired = to_wgpu_present_mode(explicit);
            if !supported.contains(&desired) {
                return Err(to_err(format!(
                    "requested present mode '{}' is unsupported by surface (supported: [{}])",
                    explicit.as_str(),
                    supported_names.join(", ")
                )));
            }
            Ok((desired, explicit))
        }
    }
}

/// Fixed content width in logical canvas pixels.
pub const CONTENT_WIDTH: u32 = 1280;
/// Fixed content height in logical canvas pixels.
pub const CONTENT_HEIGHT: u32 = 960;

#[cfg(not(target_arch = "wasm32"))]
const SHADER: &str = r#"
struct VOut {
    @builtin(position) clip: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> VOut {
    var pos = array<vec2f, 3>(
        vec2f(-1.0, -1.0),
        vec2f(3.0, -1.0),
        vec2f(-1.0, 3.0),
    );
    let p = pos[i];
    var out: VOut;
    out.clip = vec4f(p, 0.0, 1.0);
    // Clip y-up → texture y-down (row 0 at top of content).
    out.uv = vec2f(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@group(0) @binding(0) var samp: sampler;
@group(0) @binding(1) var tex: texture_2d<f32>;

@group(0) @binding(2) var labels: texture_2d<f32>;

@fragment
fn fs(in: VOut) -> @location(0) vec4f {
    let size = textureDimensions(tex);
    let display = textureDimensions(labels);
    let pixel = min(vec2u(in.uv * vec2f(display)), display - vec2u(1u));
    let ink = textureLoad(labels, vec2i(pixel), 0);
    var art: vec4f;
    if all(display % size == vec2u(0u)) {
        art = textureLoad(tex, vec2i(in.uv * vec2f(size)), 0);
    } else {
        // Interpolate only where a physical pixel straddles an art texel
        // edge. A reduction falls back to linear filtering. Labels stay 1:1.
        let scale = vec2f(display) / vec2f(size);
        let p = (vec2f(pixel) + vec2f(0.5)) / scale;
        let edge = round(p);
        let offset = clamp((p - edge) * max(scale, vec2f(1.0)), vec2f(-0.5), vec2f(0.5));
        art = textureSampleLevel(tex, samp, (edge + offset) / vec2f(size), 0.0);
    }
    if ink.a == 0.0 {return art;}
    // Grayscale glyph coverage is premultiplied in display space. Keep the
    // exact same edge intensity on sRGB surfaces and in exported snapshots.
    let bg = select(1.055 * pow(art.rgb, vec3f(1.0 / 2.4)) - 0.055, art.rgb * 12.92, art.rgb <= vec3f(0.0031308));
    let rgb = ink.rgb + bg * (1.0 - ink.a);
    return vec4f(select(pow((rgb + 0.055) / 1.055, vec3f(2.4)), rgb / 12.92, rgb <= vec3f(0.04045)), 1.0);
}
"#;

/// Optional isolation of the present sub-stages, enabled with
/// `RERA21_SUBMIT_PROFILE=1`. Nanoseconds accumulate per stage and the mean
/// split is printed once after 240 presented frames. Every hook is free
/// while profiling is disabled.
#[cfg(not(target_arch = "wasm32"))]
mod submit_profile {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::LazyLock;
    use std::time::{Duration, Instant};

    pub(crate) const RESIZE: usize = 0;
    pub(crate) const LABELS: usize = 1;
    pub(crate) const UPLOAD: usize = 2;
    pub(crate) const ACQUIRE: usize = 3;
    pub(crate) const VIEW: usize = 4;
    pub(crate) const ENCODE: usize = 5;
    pub(crate) const FINISH: usize = 6;
    pub(crate) const SUBMIT: usize = 7;
    pub(crate) const PRESENT: usize = 8;
    const STAGES: usize = 9;
    const REPORT_FRAMES: u64 = 240;
    const NAMES: [&str; STAGES] = [
        "resize", "labels", "upload", "acquire", "view", "encode", "finish", "submit", "present",
    ];

    static ENABLED: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("RERA21_SUBMIT_PROFILE").is_some());
    static FRAMES: AtomicU64 = AtomicU64::new(0);
    static LABEL_WRITES: AtomicU64 = AtomicU64::new(0);
    static NS: [AtomicU64; STAGES] = {
        #[allow(clippy::declare_interior_mutable_const)]
        const ZERO: AtomicU64 = AtomicU64::new(0);
        [ZERO; STAGES]
    };

    pub(crate) fn enabled() -> bool {
        *ENABLED
    }

    pub(crate) fn record(stage: usize, elapsed: Duration) {
        NS[stage].fetch_add(elapsed.as_nanos() as u64, Ordering::Relaxed);
    }

    /// Stage timer that stays `None` (and free) while profiling is disabled.
    pub(crate) fn now(enabled: bool) -> Option<Instant> {
        enabled.then(Instant::now)
    }

    /// Close a stage timer opened with [`now`](Self::now).
    pub(crate) fn stamp(enabled: bool, stage: usize, start: &Option<Instant>) {
        if enabled
            && let Some(start) = start
        {
            record(stage, start.elapsed());
        }
    }

    /// Record `elapsed` for `stage` while profiling is enabled.
    pub(crate) fn stamp_elapsed(enabled: bool, stage: usize, elapsed: Duration) {
        if enabled {
            record(stage, elapsed);
        }
    }

    /// Print the mean sub-stage split once, after `REPORT_FRAMES` frames.
    pub(crate) fn maybe_report(labels_written: bool) {
        if !enabled() {
            return;
        }
        if labels_written {
            LABEL_WRITES.fetch_add(1, Ordering::Relaxed);
        }
        let n = FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
        if n != REPORT_FRAMES {
            return;
        }
        let us = |stage: usize| NS[stage].load(Ordering::Relaxed) as f64 * 1e-3 / REPORT_FRAMES as f64;
        let split: String = (0..STAGES)
            .map(|stage| format!("{}={:.1}us", NAMES[stage], us(stage)))
            .collect::<Vec<_>>()
            .join(" ");
        eprintln!(
            "submit_breakdown n={n} {split} label_writes={}",
            LABEL_WRITES.load(Ordering::Relaxed),
        );
    }
}

/// Choose the limiting axis exactly. A floating-point scale multiplied back
/// by the canvas extent can put the viewport just outside a resized surface.
/// The viewport, scissor and pointer all share these physical pixel edges.
#[cfg(any(test, not(target_arch = "wasm32")))]
pub(crate) fn fit(width: u32, height: u32) -> Option<(u32, u32, u32, u32)> {
    fit_for(width, height, (CONTENT_WIDTH, CONTENT_HEIGHT))
}

/// Map a physical pointer into content pixels, excluding letterbox bars.
///
/// `width`/`height` are the physical surface size; `x`/`y` are physical
/// coordinates in the same space. Returns `None` when the point lies on a
/// black bar or the surface has no drawable content area.
pub fn logical(width: u32, height: u32, x: f64, y: f64) -> Option<(i32, i32)> {
    logical_for(width, height, x, y, (CONTENT_WIDTH, CONTENT_HEIGHT))
}

/// Metal / Vulkan / DX12 presenter for the fixed-size game canvas.
#[cfg(not(target_arch = "wasm32"))]
pub struct Presenter {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    content: wgpu::Texture,
    sampler: wgpu::Sampler,
    layout: wgpu::BindGroupLayout,
    text_texture: wgpu::Texture,
    overlay: Overlay,
    width: u32,
    height: u32,
}

#[cfg(not(target_arch = "wasm32"))]
impl Presenter {
    /// Synchronously initialize a safe `'static` surface for `window`.
    pub fn new(
        window: Arc<Window>,
        requested_present_mode: PresentMode,
    ) -> Result<(Self, SurfacePresentInfo), String> {
        #[cfg(target_os = "ios")]
        let size = window.outer_size();
        #[cfg(not(target_os = "ios"))]
        let size = window.inner_size();
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            flags: wgpu::InstanceFlags::default()
                | wgpu::InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER,
            ..Default::default()
        });
        let surface = instance
            .create_surface(window)
            .map_err(|e| format!("create surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .map_err(|e| format!("request adapter: {e}"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("rera21-desktop"),
            required_features: wgpu::Features::empty(),
            required_limits: if cfg!(target_os = "android") {
                wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())
            } else {
                wgpu::Limits::default()
            },
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|e| format!("request device: {e}"))?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| "surface has no texture formats".to_string())?;
        let alpha_mode = caps
            .alpha_modes
            .iter()
            .copied()
            .find(|m| *m == wgpu::CompositeAlphaMode::Opaque)
            .or_else(|| caps.alpha_modes.first().copied())
            .unwrap_or(wgpu::CompositeAlphaMode::Auto);

        let (present_mode, actual_mode) = select_present_mode(
            requested_present_mode,
            &caps.present_modes,
        )
        .map_err(|err| {
            serde_json::json!({
                "requested_present_mode": err.requested.as_str(),
                "actual_present_mode": "unsupported",
                "supported_present_modes": err.supported.iter().map(|m| m.as_str()).collect::<Vec<_>>(),
                "error": err.message,
            })
            .to_string()
        })?;
        let supported_modes: Vec<PresentMode> = caps
            .present_modes
            .iter()
            .copied()
            .map(from_wgpu_present_mode)
            .collect();
        let info = SurfacePresentInfo {
            backend: format!("{:?}", adapter.get_info().backend),
            adapter: adapter.get_info().name,
            requested_mode: requested_present_mode,
            actual_mode,
            supported_modes,
        };

        let width = size.width.max(1);
        let height = size.height.max(1);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode,
            desired_maximum_frame_latency: 1,
            alpha_mode,
            view_formats: vec![],
        };
        surface.configure(&device, &config);

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("present"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("present-bind-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("present-pipeline-layout"),
            bind_group_layouts: &[&bind_layout],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("present-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });

        let content = Self::content_texture(&device, (CONTENT_WIDTH, CONTENT_HEIGHT));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("content-pixel-coverage"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let (overlay, text_texture, bind_group) =
            Self::layers(&device, &bind_layout, &sampler, &content, width, height);
        Ok((
            Self {
                surface,
                device,
                queue,
                config,
                pipeline,
                bind_group,
                content,
                sampler,
                layout: bind_layout,
                text_texture,
                overlay,
                width: size.width,
                height: size.height,
            },
            info,
        ))
    }

    fn content_texture(device: &wgpu::Device, size: (u32, u32)) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("content"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    }

    fn layers(
        device: &wgpu::Device,
        bind_layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        content: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> (Overlay, wgpu::Texture, wgpu::BindGroup) {
        let (_, _, dw, dh) =
            fit_for(width, height, (content.width(), content.height())).unwrap_or((0, 0, 1, 1));
        let (dw, dh) = (dw.max(1), dh.max(1));
        let text_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("native labels"),
            size: wgpu::Extent3d {
                width: dw,
                height: dh,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let content_view = content.create_view(&wgpu::TextureViewDescriptor::default());
        let text_view = text_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("present-bind"),
            layout: bind_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&content_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&text_view),
                },
            ],
        });

        (Overlay::new(dw, dh), text_texture, bind_group)
    }
    pub fn capture(&self, c: &Canvas) -> Canvas {
        self.overlay.capture(c)
    }

    /// Update the swapchain to the physical window size.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    /// Upload an RGBA8 frame and present it letterboxed.
    pub fn present(&mut self, canvas: &Canvas) -> Result<PresentTiming, String> {
        let upload_start = Instant::now();
        let rgba = &canvas.pixels;
        let size = (canvas.w as u32, canvas.h as u32);
        let expected = canvas.w * canvas.h * 4;
        if rgba.len() != expected {
            return Err(format!(
                "rgba length {} != expected {}",
                rgba.len(),
                expected
            ));
        }
        if self.width == 0 || self.height == 0 {
            return Ok(PresentTiming::default());
        }

        // Allocate at most once per presented frame, even during a live resize.
        let prof = submit_profile::enabled();
        let resize_start = submit_profile::now(prof);
        let changed = (self.content.width(), self.content.height()) != size;
        if changed {
            self.content = Self::content_texture(&self.device, size);
        }
        if let Some((_, _, w, h)) = fit_for(self.width, self.height, size)
            && (changed || (w, h) != (self.text_texture.width(), self.text_texture.height()))
        {
            (self.overlay, self.text_texture, self.bind_group) = Self::layers(
                &self.device,
                &self.layout,
                &self.sampler,
                &self.content,
                self.width,
                self.height,
            );
        }
        submit_profile::stamp(prof, submit_profile::RESIZE, &resize_start);
        let labels_start = submit_profile::now(prof);
        let labels_changed = self.overlay.update(&canvas.labels);
        if labels_changed {
            let upload_labels_start = submit_profile::now(prof);
            self.overlay.upload(&self.queue, &self.text_texture);
            submit_profile::stamp(prof, submit_profile::UPLOAD, &upload_labels_start);
        }
        submit_profile::stamp(prof, submit_profile::LABELS, &labels_start);
        let content_start = submit_profile::now(prof);
        self.queue.write_texture(
            self.content.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.0 * 4),
                rows_per_image: Some(size.1),
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
        submit_profile::stamp(prof, submit_profile::UPLOAD, &content_start);
        let upload = upload_start.elapsed();

        let acquire_start = Instant::now();
        let Some(frame) = self.acquire()? else {
            return Ok(PresentTiming {
                upload,
                acquire: acquire_start.elapsed(),
                submit: Duration::ZERO,
            });
        };
        let acquire = acquire_start.elapsed();
        submit_profile::stamp_elapsed(prof, submit_profile::ACQUIRE, acquire);

        let submit_start = Instant::now();
        let view_start = submit_profile::now(prof);
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        submit_profile::stamp(prof, submit_profile::VIEW, &view_start);
        let encode_start = submit_profile::now(prof);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("present"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            if let Some((ox, oy, dw, dh)) =
                fit_for(frame.texture.width(), frame.texture.height(), size)
            {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.bind_group, &[]);
                pass.set_viewport(ox as f32, oy as f32, dw as f32, dh as f32, 0.0, 1.0);
                pass.set_scissor_rect(ox, oy, dw, dh);
                pass.draw(0..3, 0..1);
            }
        }
        submit_profile::stamp(prof, submit_profile::ENCODE, &encode_start);
        let finish_start = submit_profile::now(prof);
        let commands = encoder.finish();
        submit_profile::stamp(prof, submit_profile::FINISH, &finish_start);
        let queue_start = submit_profile::now(prof);
        self.queue.submit(std::iter::once(commands));
        submit_profile::stamp(prof, submit_profile::SUBMIT, &queue_start);
        let present_start = submit_profile::now(prof);
        frame.present();
        if prof {
            submit_profile::stamp(prof, submit_profile::PRESENT, &present_start);
            submit_profile::maybe_report(labels_changed);
        }
        let submit = submit_start.elapsed();
        Ok(PresentTiming {
            upload,
            acquire,
            submit,
        })
    }

    fn reconfigure(&mut self) {
        if self.config.width == 0 || self.config.height == 0 {
            self.config.width = self.width.max(1);
            self.config.height = self.height.max(1);
        }
        self.surface.configure(&self.device, &self.config);
    }

    fn acquire(&mut self) -> Result<Option<wgpu::SurfaceTexture>, String> {
        match self.surface.get_current_texture() {
            Ok(frame) => Ok(Some(frame)),
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.reconfigure();
                self.surface
                    .get_current_texture()
                    .map(Some)
                    .map_err(|e| format!("surface after recover: {e}"))
            }
            Err(wgpu::SurfaceError::Timeout) => match self.surface.get_current_texture() {
                Ok(frame) => Ok(Some(frame)),
                #[cfg(target_os = "ios")]
                Err(wgpu::SurfaceError::Timeout) => Ok(None),
                Err(e) => Err(format!("surface timeout retry: {e}")),
            },
            Err(e) => Err(format!("surface: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CONTENT_HEIGHT, CONTENT_WIDTH, logical};

    #[test]
    fn resized_viewport_stays_inside_the_drawable_and_matches_pointer_bounds() {
        assert_eq!(super::fit(1294, 962), Some((5, 0, 1283, 962)));
        for h in 1..=4096u32 {
            let ideal = h * 4 / 3;
            for w in [1, ideal, ideal + 1, ideal + 12, 1280, 2560, 5120] {
                let (x, y, dw, dh) = super::fit(w, h).unwrap();
                assert!(dw > 0 && dh > 0 && x + dw <= w && y + dh <= h);
                assert!(dw == w || dh == h);
                assert!((dw * 3).abs_diff(dh * 4) <= 2);
                let (l, t) = (f64::from(x), f64::from(y));
                let (r, b) = (f64::from(x + dw), f64::from(y + dh));
                assert_eq!(logical(w, h, l, t), Some((0, 0)));
                assert_eq!(logical(w, h, r - 0.0001, b - 0.0001), Some((1279, 959)));
                assert_eq!(logical(w, h, l - 0.1, t), None);
                assert_eq!(logical(w, h, r, t), None);
                assert_eq!(logical(w, h, l, b), None);
            }
        }
        assert_eq!(logical(1294, 962, f64::NAN, 0.0), None);
    }

    #[test]
    fn logical_maps_exact_content_window() {
        assert_eq!(
            logical(CONTENT_WIDTH, CONTENT_HEIGHT, 0.0, 0.0),
            Some((0, 0))
        );
        assert_eq!(
            logical(CONTENT_WIDTH, CONTENT_HEIGHT, 1279.9, 959.9),
            Some((1279, 959))
        );
        assert_eq!(logical(CONTENT_WIDTH, CONTENT_HEIGHT, -0.1, 0.0), None);
        assert_eq!(logical(CONTENT_WIDTH, CONTENT_HEIGHT, 1280.0, 0.0), None);
    }

    #[test]
    fn logical_excludes_side_letterbox() {
        // 2x wide, height matches → scale 1, bars of 640px each side.
        let w = CONTENT_WIDTH * 2;
        let h = CONTENT_HEIGHT;
        assert_eq!(logical(w, h, 639.0, 10.0), None);
        assert_eq!(logical(w, h, 640.0, 0.0), Some((0, 0)));
        assert_eq!(logical(w, h, 640.0 + 1279.0, 100.0), Some((1279, 100)));
        assert_eq!(logical(w, h, 640.0 + 1280.0, 0.0), None);
    }

    #[test]
    fn logical_excludes_top_bottom_letterbox() {
        let w = CONTENT_WIDTH;
        let h = CONTENT_HEIGHT * 2;
        assert_eq!(logical(w, h, 10.0, 479.0), None);
        assert_eq!(logical(w, h, 0.0, 480.0), Some((0, 0)));
        assert_eq!(logical(w, h, 100.0, 480.0 + 959.0), Some((100, 959)));
        assert_eq!(logical(w, h, 0.0, 480.0 + 960.0), None);
    }

    #[test]
    fn logical_scales_down_preserving_aspect() {
        let w = CONTENT_WIDTH / 2;
        let h = CONTENT_HEIGHT / 2;
        assert_eq!(logical(w, h, 0.0, 0.0), Some((0, 0)));
        assert_eq!(logical(w, h, 639.9, 479.9), Some((1279, 959)));
        assert_eq!(logical(w, h, 640.0, 0.0), None);
    }

    #[test]
    fn logical_rejects_empty_surface() {
        assert_eq!(logical(0, CONTENT_HEIGHT, 1.0, 1.0), None);
        assert_eq!(logical(CONTENT_WIDTH, 0, 1.0, 1.0), None);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn select_present_mode_returns_unsupported_without_fallback() {
        use crate::config::PresentMode;
        use wgpu::PresentMode as WgpuMode;

        let (cfg, actual) =
            super::select_present_mode(PresentMode::Mailbox, &[WgpuMode::Fifo, WgpuMode::Mailbox])
                .expect("mailbox supported");
        assert_eq!(cfg, WgpuMode::Mailbox);
        assert_eq!(actual, PresentMode::Mailbox);

        let err = super::select_present_mode(PresentMode::Immediate, &[WgpuMode::Fifo])
            .expect_err("immediate must be rejected when unsupported");
        assert_eq!(err.requested, PresentMode::Immediate);
        assert_eq!(err.supported, vec![PresentMode::Fifo]);
        assert!(err.message.contains("unsupported"));

        let (cfg, actual) =
            super::select_present_mode(PresentMode::AutoNoVsync, &[WgpuMode::Mailbox])
                .expect("auto falls back to first supported");
        assert_eq!(cfg, WgpuMode::Mailbox);
        assert_eq!(actual, PresentMode::Mailbox);
    }
}
