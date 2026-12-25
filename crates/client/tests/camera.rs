use glam::Vec3;
use rera21_client::camera::{CameraError, CameraRig, Mode, RtsView, map_position};
use rera21_render_api::view::{EntityView, WorldView};

const RTS: RtsView = RtsView {
    focus: [5.0, 3.0, 2.0],
    span: 24.0,
};
const OBSERVER: EntityView = EntityView {
    id: 7,
    position: [4.0, 2.0, 1.0],
    yaw_radians: 0.0,
    eye_height: 1.5,
};

fn view(entities: &[EntityView]) -> WorldView<'_> {
    WorldView { tick: 17, entities }
}

#[test]
fn map_diamond_and_elevation_match_the_rts_grid() {
    for (width, height, scale) in [
        (1094, 650, 1.0),
        (1280, 720, 0.75),
        (1920, 1080, 2.5),
        (390, 744, 0.46875),
    ] {
        let focus = map_position(521., 499., 3.);
        let rts = RtsView::for_map(focus, height, scale).unwrap();
        let mut rig = CameraRig::new(rts).unwrap();
        let projection = rig
            .view_projection(&view(&[]), width as f32 / height as f32)
            .unwrap();
        // Handwritten screen displacements from the viewport center at 1×.
        for (x, y, level, dx, dy) in [
            (521., 499., 3., 0., 0.),
            (522., 499., 3., 30., 15.),
            (521., 500., 3., -30., 15.),
            (522., 500., 3., 0., 30.),
            (521., 499., 4., 0., -15.),
            (520., 497., 1., 30., -15.),
        ] {
            let p = projection.project_point3(map_position(x, y, level).into());
            assert!((p.x * width as f32 * 0.5 - dx * scale).abs() < 0.02);
            assert!((-p.y * height as f32 * 0.5 - dy * scale).abs() < 0.02);
        }
    }
}

#[test]
fn rts_camera_keeps_the_two_to_one_ground_diamond() {
    let aspect = 1.6;
    let mut rig = CameraRig::new(RTS).unwrap();
    let projection = rig.view_projection(&view(&[]), aspect).unwrap();
    let focus = Vec3::from(RTS.focus);
    let center = projection.project_point3(focus);
    let step_x = projection.project_point3(focus + Vec3::X) - center;
    let step_y = projection.project_point3(focus + Vec3::Y) - center;
    // 45° azimuth: both ground axes advance the same screen distance.
    assert!((step_x.x - step_y.x).abs() < 1e-6);
    assert!(step_x.x > 0.0);
    // Their vertical legs oppose; on screen, width over height is
    // 1/sin(pitch), so a 2:1 diamond pins the pitch to the 30° the
    // orthographic comment claims. NDC x carries the viewport aspect.
    assert!((step_x.y + step_y.y).abs() < 1e-6);
    let width = (step_x.x + step_y.x) * aspect;
    let height = step_y.y - step_x.y;
    assert!((width / height - 2.0).abs() < 1e-5);
}

#[test]
fn malformed_map_views_do_not_reach_the_renderer() {
    for scale in [0., -1., f32::INFINITY, f32::NAN] {
        assert!(RtsView::for_map([0.; 3], 720, scale).is_err());
    }
    assert!(RtsView::for_map([0.; 3], 0, 1.).is_err());
}

#[test]
fn round_trip_preserves_framing_and_world() {
    let entities = [OBSERVER];
    let world = view(&entities);
    let mut rig = CameraRig::new(RTS).unwrap();
    let rts = rig.view_projection(&world, 2.0).unwrap();
    let focus = Vec3::from(RTS.focus);
    assert!(rts.project_point3(focus).abs_diff_eq(Vec3::Z * 0.5, 0.0001));
    let right = Vec3::new(1.0, 1.0, 0.0).normalize();
    let edge = rts.project_point3(focus + right * RTS.span);
    assert!((edge.x - 1.0).abs() < 0.0001);
    assert!(rts.project_point3(focus + Vec3::Z).z < 0.5);
    for _ in 0..128 {
        rig.enter_first_person(&world, 7).unwrap();
        assert_eq!(rig.mode(), Mode::FirstPerson(7));
        let first = rig.view_projection(&world, 2.0).unwrap();
        assert_ne!(first, rts);
        rig.return_to_rts();
        assert_eq!(rig.mode(), Mode::Rts);
        assert_eq!(rig.view_projection(&world, 2.0).unwrap(), rts);
    }
    assert_eq!(world, view(&[OBSERVER]));
}

#[test]
fn first_person_tracks_position_eye_height_and_heading() {
    let mut rig = CameraRig::new(RTS).unwrap();
    rig.enter_first_person(&view(&[OBSERVER]), 7).unwrap();
    let first = rig.view_projection(&view(&[OBSERVER]), 1.0).unwrap();
    let eye = Vec3::new(4.0, 2.0, 2.5);
    let straight = first.project_point3(eye + Vec3::Y);
    assert!(straight.x.abs() < 0.0001 && straight.y > 0.0);
    assert!((0.0..1.0).contains(&straight.z));
    let near = first.project_point3(eye + Vec3::Y + Vec3::X);
    let far = first.project_point3(eye + Vec3::Y * 2.0 + Vec3::X);
    assert!(near.x > far.x && far.x > 0.0 && near.z < far.z);
    let moved = EntityView {
        position: [12.0, -3.0, 0.0],
        yaw_radians: std::f32::consts::FRAC_PI_2,
        ..OBSERVER
    };
    let next = rig.view_projection(&view(&[moved]), 1.0).unwrap();
    let east = next.project_point3(Vec3::new(13.0, -3.0, 1.5));
    assert!(east.abs_diff_eq(straight, 0.0001));
}

#[test]
fn lost_target_restores_rts_without_attaching_to_a_different_entity() {
    let mut rig = CameraRig::new(RTS).unwrap();
    let original = rig.view_projection(&view(&[]), 1.5).unwrap();
    rig.enter_first_person(&view(&[OBSERVER]), 7).unwrap();
    let other = EntityView { id: 9, ..OBSERVER };
    assert_eq!(rig.view_projection(&view(&[other]), 1.5).unwrap(), original);
    assert_eq!(rig.mode(), Mode::Rts);
    assert_eq!(
        rig.view_projection(&view(&[OBSERVER]), 1.5).unwrap(),
        original
    );
}

#[test]
fn invalid_values_do_not_switch_modes() {
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::MAX] {
        assert!(CameraRig::new(RtsView { span: bad, ..RTS }).is_err());
    }
    assert!(
        CameraRig::new(RtsView {
            focus: [f32::NAN; 3],
            ..RTS
        })
        .is_err()
    );
    let mut rig = CameraRig::new(RTS).unwrap();
    assert_eq!(
        rig.enter_first_person(&view(&[]), 7),
        Err(CameraError::TargetMissing(7))
    );
    assert_eq!(rig.mode(), Mode::Rts);
    rig.enter_first_person(&view(&[OBSERVER]), 7).unwrap();
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::MAX] {
        assert_eq!(
            rig.view_projection(&view(&[]), bad),
            Err(CameraError::InvalidAspect)
        );
    }
    for bad in [
        EntityView {
            position: [f32::NAN; 3],
            ..OBSERVER
        },
        EntityView {
            yaw_radians: f32::INFINITY,
            ..OBSERVER
        },
        EntityView {
            eye_height: -1.0,
            ..OBSERVER
        },
    ] {
        assert_eq!(
            rig.view_projection(&view(&[bad]), 1.0),
            Err(CameraError::InvalidTarget(7))
        );
        let replacement = EntityView { id: 99, ..bad };
        assert_eq!(
            rig.enter_first_person(&view(&[replacement]), 99),
            Err(CameraError::InvalidTarget(99))
        );
        assert_eq!(rig.mode(), Mode::FirstPerson(7));
    }
}
