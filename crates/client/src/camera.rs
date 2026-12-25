//! Presentation-only cameras. Selection and observation never issue a game command.
use glam::{Mat4, Vec3};
use rera21_render_api::view::{EntityView, WorldView};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RtsView {
    pub focus: [f32; 3],
    /// Vertical extent of the view plane in world units.
    pub span: f32,
}

/// Convert map tiles and discrete height levels to Z-up display units.
/// Pose samples in display coordinates have already passed this boundary.
pub fn map_position(x: f32, y: f32, levels: f32) -> [f32; 3] {
    [x, -y, levels / 6.0_f32.sqrt()]
}

impl RtsView {
    /// Height is the visible battlefield in logical pixels, after HUD layout.
    /// The caller combines gameplay zoom and device presentation scale once.
    pub fn for_map(focus: [f32; 3], height: u32, scale: f32) -> Result<Self, CameraError> {
        let span = height as f32 / (30.0 * std::f32::consts::SQRT_2 * scale);
        let view = Self { focus, span };
        view.validate()?;
        Ok(view)
    }

    fn validate(self) -> Result<(), CameraError> {
        if valid_position(self.focus) && (0.01..=EXTENT).contains(&self.span) {
            Ok(())
        } else {
            Err(CameraError::InvalidRtsView)
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Rts,
    FirstPerson(u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraError {
    InvalidRtsView,
    InvalidAspect,
    TargetMissing(u32),
    InvalidTarget(u32),
}

impl fmt::Display for CameraError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRtsView => f.write_str("invalid RTS focus or span"),
            Self::InvalidAspect => f.write_str("invalid viewport aspect ratio"),
            Self::TargetMissing(id) => write!(f, "entity {id} is absent from the visible view"),
            Self::InvalidTarget(id) => write!(f, "invalid observer pose for entity {id}"),
        }
    }
}

impl std::error::Error for CameraError {}

/// Store only the view to restore and the observed ID. Resolve the latest visible
/// pose on every frame so hidden or removed entities cannot leave a stale camera.
#[derive(Debug)]
pub struct CameraRig {
    rts: RtsView,
    mode: Mode,
}

// Bound f32 inputs before converting positions into clip-space matrices.
const EXTENT: f32 = 1_000_000.0;

fn valid_position(p: [f32; 3]) -> bool {
    p.iter().all(|x| x.abs() <= EXTENT)
}

fn observer(view: &WorldView<'_>, id: u32) -> Result<EntityView, CameraError> {
    let entity = view
        .entities
        .iter()
        .find(|e| e.id == id)
        .ok_or(CameraError::TargetMissing(id))?;
    if !valid_position(entity.position)
        || !entity.yaw_radians.is_finite()
        || !(0.0..=EXTENT).contains(&entity.eye_height)
    {
        return Err(CameraError::InvalidTarget(id));
    }
    Ok(*entity)
}

impl CameraRig {
    pub fn new(rts: RtsView) -> Result<Self, CameraError> {
        rts.validate()?;
        Ok(Self {
            rts,
            mode: Mode::Rts,
        })
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn enter_first_person(&mut self, view: &WorldView<'_>, id: u32) -> Result<(), CameraError> {
        observer(view, id)?;
        self.mode = Mode::FirstPerson(id);
        Ok(())
    }

    pub fn return_to_rts(&mut self) {
        self.mode = Mode::Rts;
    }

    /// Right-handed projection with wgpu depth in [0, 1]. Losing visibility of
    /// the observer restores the original RTS view on this very frame.
    pub fn view_projection(
        &mut self,
        view: &WorldView<'_>,
        aspect: f32,
    ) -> Result<Mat4, CameraError> {
        if !(1.0 / 64.0..=64.0).contains(&aspect) {
            return Err(CameraError::InvalidAspect);
        }
        if let Mode::FirstPerson(id) = self.mode {
            match observer(view, id) {
                Ok(entity) => return Ok(first_person(entity, aspect)),
                Err(CameraError::TargetMissing(_)) => self.return_to_rts(),
                Err(error) => return Err(error),
            }
        }
        Ok(orthographic(self.rts, aspect))
    }
}

fn orthographic(rts: RtsView, aspect: f32) -> Mat4 {
    let half_h = 0.5 * rts.span;
    let half_w = half_h * aspect;
    // 45° azimuth and 30° pitch give the 2:1 diamond used by the map.
    let depth = (4.0 * half_w.max(half_h)).max(128.0);
    let projection = Mat4::orthographic_rh(-half_w, half_w, -half_h, half_h, -depth, depth);
    let (sin_pitch, cos_pitch) = 30.0_f32.to_radians().sin_cos();
    let side = cos_pitch * std::f32::consts::FRAC_1_SQRT_2;
    let direction = Vec3::new(-side, side, -sin_pitch);
    projection * Mat4::look_to_rh(rts.focus.into(), direction, Vec3::Z)
}

fn first_person(entity: EntityView, aspect: f32) -> Mat4 {
    let eye = Vec3::from(entity.position) + Vec3::Z * entity.eye_height;
    let (sin, cos) = entity.yaw_radians.sin_cos();
    let direction = Vec3::new(sin, cos, -6.0_f32.to_radians().tan());
    let projection = Mat4::perspective_rh(65.0_f32.to_radians(), aspect, 0.05, 4096.0);
    projection * Mat4::look_to_rh(eye, direction, Vec3::Z)
}

pub mod picking;
