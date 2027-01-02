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
use crate::{canvas::Canvas, menu::font::Overlay};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
use winit::window::Window;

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
    pub fn new(window: Arc<Window>) -> Result<Self, String> {
        #[cfg(target_os = "ios")]
        let size = window.outer_size();
        #[cfg(not(target_os = "ios"))]
        let size = window.inner_size();
        #[cfg(target_os = "linux")]
        let window_handle = {
            use winit::raw_window_handle::HasWindowHandle;
            window
                .window_handle()
                .map_err(|e| format!("window handle: {e}"))?
                .as_raw()
        };
        // Keep the default conformance check, but honor wgpu's environment
        // flags so developers can explicitly test an experimental Vulkan ICD.
        #[cfg(target_os = "linux")]
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            flags: wgpu::InstanceFlags::default().with_env(),
            ..Default::default()
        });
        #[cfg(not(target_os = "linux"))]
        let instance = wgpu::Instance::default();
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

        let width = size.width.max(1);
        let height = size.height.max(1);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode: no_vsync_present_mode(&caps.present_modes),
            desired_maximum_frame_latency: 1,
            alpha_mode,
            view_formats: vec![],
        };
        surface.configure(&device, &config);
        #[cfg(target_os = "linux")]
        {
            use winit::raw_window_handle::RawWindowHandle;
            let info = adapter.get_info();
            let (platform, extension) = match (info.backend, window_handle) {
                (wgpu::Backend::Vulkan, RawWindowHandle::Wayland(_)) => {
                    ("wayland", " extension=VK_KHR_wayland_surface")
                }
                (_, RawWindowHandle::Wayland(_)) => ("wayland", ""),
                (_, RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)) => ("x11", ""),
                _ => ("unknown", ""),
            };
            println!(
                "presenter surface={platform}{extension} backend={:?} device={:?} driver={:?} driver_info={:?} present_mode={:?}",
                info.backend, info.name, info.driver, info.driver_info, config.present_mode
            );
        }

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
        Ok(Self {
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
        })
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
    pub fn present(&mut self, canvas: &Canvas) -> Result<(), String> {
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
            return Ok(());
        }

        // Allocate at most once per presented frame, even during a live resize.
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
        if self.overlay.update(&canvas.labels) {
            self.overlay.upload(&self.queue, &self.text_texture);
        }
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

        let Some(frame) = self.acquire()? else {
            return Ok(());
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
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
        self.queue.submit(std::iter::once(encoder.finish()));
        frame.present();
        Ok(())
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

/// Resolve wgpu's AutoNoVsync preference explicitly so the log can name
/// the selected mode. FIFO is the required fallback for a supported surface.
#[cfg(not(target_arch = "wasm32"))]
fn no_vsync_present_mode(supported: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    use wgpu::PresentMode::{Fifo, Immediate, Mailbox};
    [Immediate, Mailbox]
        .into_iter()
        .find(|mode| supported.contains(mode))
        .unwrap_or(Fifo)
}

#[cfg(test)]
mod tests {
    use super::{CONTENT_HEIGHT, CONTENT_WIDTH, logical};

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn no_vsync_preference_matches_wgpu() {
        use super::no_vsync_present_mode;
        use wgpu::PresentMode::{Fifo, Immediate, Mailbox};

        assert_eq!(
            no_vsync_present_mode(&[Fifo, Mailbox, Immediate]),
            Immediate
        );
        assert_eq!(no_vsync_present_mode(&[Fifo, Mailbox]), Mailbox);
        assert_eq!(no_vsync_present_mode(&[Fifo]), Fifo);
    }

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
}
