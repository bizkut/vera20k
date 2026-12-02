//! Camera geometry parity: the pre-move client functions, pinned as refactor
//! fixtures (not native goldens), plus the per-seat camera owner.
use super::*;

/// Refactor parity: `app/input/camera.rs`'s
/// `oversized_view_is_centered_and_repeated_clamps_are_stable` before the move.
#[test]
fn oversized_view_is_centered_and_repeated_clamps_are_stable() {
    // Shifted world rectangle; the horizontal camera margin is still 30 px.
    let area = (130., 200., 1800., 1305.);
    for (viewport, zoom) in [
        ((2392., 1568.), 1.), // 2560x1600, normal sidebar and command bar
        ((2392., 1408.), 1.), // 2560x1440
        ((1196., 784.), 0.5),
        ((4784., 3136.), 2.),
    ] {
        for seed in [(-10000., -10000.), (0., 0.), (10000., 10000.)] {
            let mut point = clamp_camera_point_to_rect(seed, area, viewport, zoom);
            let center = tactical_camera_center(point, viewport.0, viewport.1, zoom);
            assert_eq!(center, (1000., 852.5));
            for _ in 0..60 {
                let next = clamp_camera_point_to_rect(point, area, viewport, zoom);
                assert_eq!(next, point, "idle frame must not move the camera");
                point = next;
            }
        }
    }
}

/// Refactor parity: the pre-move client's per-axis clip case.
#[test]
fn only_the_oversized_axis_is_fixed_and_fitting_axes_still_scroll() {
    let area = (130., 200., 1800., 1305.);
    for (viewport, low, high) in [
        ((2392., 1000.), (-196., 200.), (-196., 505.)),
        ((1200., 1568.), (100., 68.5), (700., 68.5)),
        ((1800., 1305.), (100., 200.), (100., 200.)),
        ((1200., 1000.), (100., 200.), (700., 505.)),
    ] {
        assert_eq!(
            clamp_camera_point_to_rect((-10000., -10000.), area, viewport, 1.),
            low
        );
        assert_eq!(
            clamp_camera_point_to_rect((10000., 10000.), area, viewport, 1.),
            high
        );
        assert_eq!(clamp_camera_point_to_rect(low, area, viewport, 1.), low);
        assert_eq!(clamp_camera_point_to_rect(high, area, viewport, 1.), high);
    }
    assert_eq!(
        clamp_camera_point_to_rect((400., 350.), area, (1200., 1000.), 1.),
        (400., 350.)
    );
}

/// Refactor parity: `oversized_local_bounds_keep_scroll_and_cinematic_focus_stable`'s
/// clamp through the LocalSize owner.
#[test]
fn oversized_local_bounds_keep_the_center_fixed() {
    let bounds = PlayfieldBounds::from_normalized_local_size(10, 0, 0, 4, 4);
    let viewport = (640., 480.);
    let mut current = clamp_camera_point_to_local_bounds((0., 0.), bounds, viewport, 1.);
    let centered = current;
    for point in [(-10000., -10000.), (10000., 10000.), (0., 0.)] {
        current = clamp_camera_point_to_local_bounds(point, bounds, viewport, 1.);
        assert_eq!(current, centered);
    }
}

#[test]
fn a_seat_camera_centres_a_lepton_point_and_keeps_the_z_lift() {
    let mut camera = SeatCamera::default();
    // A cell-centre coordinate with a height: the projected point keeps Z.
    let coord = [40 * 256 + 128, 20 * 256 + 128, 4];
    camera.focus_on_lepton(coord);
    let world = crate::util::lepton::absolute_leptons_to_screen(coord[0], coord[1], coord[2]);
    assert_eq!(camera.centre_world(), world);
    assert_eq!(
        camera.position(),
        tactical_camera_top_left(
            world,
            DEFAULT_TACTICAL_SIZE.0 as f32,
            DEFAULT_TACTICAL_SIZE.1 as f32,
            1.0
        )
    );
}

#[test]
fn a_seat_camera_clamps_a_target_off_the_map_to_the_bound_it_never_refuses() {
    let bounds = PlayfieldBounds::from_normalized_local_size(10, 0, 0, 4, 4);
    let mut camera = SeatCamera::default();
    camera.focus_on_lepton([-100_000, -100_000, 0]);
    camera.clamp(Some(bounds));
    let low = camera.world_origin();
    camera.focus_on_lepton([100_000, 100_000, 0]);
    camera.clamp(Some(bounds));
    let high = camera.world_origin();
    assert!(low.0 <= high.0 && low.1 <= high.1);
    // A target past the low edge lands on the low bound, not on an error.
    let mut again = SeatCamera::default();
    again.focus_on_lepton([-100_000, -100_000, 0]);
    again.clamp(Some(bounds));
    assert_eq!(again.world_origin(), low);
    // Repeated clamps leave a committed view untouched.
    let mut stable = SeatCamera::default();
    stable.focus_on_lepton([20_000, 20_000, 0]);
    stable.clamp(Some(bounds));
    let settled = stable.position();
    for _ in 0..8 {
        stable.clamp(Some(bounds));
        assert_eq!(stable.position(), settled);
    }
}

#[test]
fn the_stock_view_is_the_original_1024_by_768_layout() {
    let view = CameraView::stock();
    assert_eq!(view.origin, (0, 0));
    assert_eq!(view.tactical, (856, 736));
    assert_eq!(view.zoom, 1.0);
    assert_eq!(view.centring_size(), (856, 736));
}
