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

/// A synthetic 33 × 33 map with one flat vehicle type, a local house and one
/// spawned tank at cell (10, 5). No retail assets.
fn unit_fixture() -> (Simulation, crate::rules::ruleset::RuleSet, InternedId, u64) {
    let (mut sim, rules, _registry) = crate::sim::world::entry_test_fixture::fixture_with_rules(
        "[Countries]\n0=LocalCountry\n[LocalCountry]\n\
         [VehicleTypes]\n0=TANK\n\
         [TANK]\nStrength=300\nSpeed=5\nSpeedType=Track\nMovementZone=Normal\n\
         Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n",
    );
    let name = sim.interner.intern("Local");
    let country = sim.interner.intern("LocalCountry");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            name,
            0,
            Some(country),
            true,
            10000,
            10,
        ));
    let id = sim
        .spawn_object("TANK", name, 10, 5, 0, &rules)
        .expect("synthetic tank spawns");
    (sim, rules, name, id)
}

#[test]
fn a_bookmark_recalls_the_stored_cell_and_refuses_slot_four() {
    let (sim, _rules, _house, _id) = unit_fixture();
    let mut camera = SeatCamera::default();
    assert_eq!(camera.bookmark(0), None);
    assert!(camera.set_bookmark(0, (10, 5)));
    assert_eq!(camera.bookmark(0), Some((10, 5)));
    assert!(!camera.set_bookmark(4, (1, 1)));
    assert!(!camera.set_bookmark(usize::MAX, (1, 1)));
    assert_eq!(camera.bookmark(4), None);

    assert!(camera.recall_bookmark(&sim, None, 0));
    assert_eq!(camera.centre_cell(&sim), Some((10, 5)));
    assert!(!camera.recall_bookmark(&sim, None, 1));
    assert!(!camera.recall_bookmark(&sim, None, 4));
}

#[test]
fn the_view_centre_cell_is_the_cell_under_the_tactical_centre() {
    let (sim, _rules, _house, _id) = unit_fixture();
    let mut camera = SeatCamera::default();
    camera.focus_on_cell(10, 5, 0);
    assert_eq!(camera.centre_cell(&sim), Some((10, 5)));
    camera.focus_on_cell(20, 12, 0);
    assert_eq!(camera.centre_cell(&sim), Some((20, 12)));
    // No map, no cell table: the projection has no cell to answer with.
    assert_eq!(SeatCamera::default().centre_cell(&Simulation::new()), None);
}

#[test]
fn center_base_uses_the_home_walk_not_the_opening_view() {
    let (mut sim, rules, house, _id) = unit_fixture();
    // The house has a techno but no building: the opening view sees the
    // techno, while the Home7315A0 walk (yard, other building, BaseUnit) has
    // no coordinate and the key does not move.
    assert!(opening_view(&sim, house).is_some());
    let mut camera = SeatCamera::default();
    assert!(!camera.home(&sim, &rules, house, None));
    assert_eq!(camera.position(), (0.0, 0.0));

    let nobody = sim.interner.intern("Nobody");
    assert!(!SeatCamera::default().home(&Simulation::new(), &rules, nobody, None));
}

#[test]
fn follow_latches_the_first_selected_and_a_second_toggle_releases() {
    let (mut sim, rules, _house, first) = unit_fixture();
    let second = sim
        .spawn_object("TANK", "Local", 20, 8, 0, &rules)
        .expect("second tank spawns");
    let mut camera = SeatCamera::default();
    assert_eq!(camera.follow_target(), None);
    camera.toggle_follow(&sim, &[first, second]);
    assert_eq!(camera.follow_target(), Some(first));
    // Already following anything at all: the next press releases.
    camera.toggle_follow(&sim, &[first, second]);
    assert_eq!(camera.follow_target(), None);
    // Nothing selected never latches.
    camera.toggle_follow(&sim, &[]);
    assert_eq!(camera.follow_target(), None);
}

#[test]
fn follow_centres_then_releases_a_dead_or_deselected_object() {
    let (mut sim, _rules, _house, id) = unit_fixture();
    let mut camera = SeatCamera::default();
    camera.toggle_follow(&sim, &[id]);
    assert!(camera.update_follow(&sim, &[id], &[], None));
    assert_eq!(camera.centre_cell(&sim), Some((10, 5)));

    // Deselected by the seat: release, no move.
    assert!(!camera.update_follow(&sim, &[], &[], None));
    assert_eq!(camera.follow_target(), None);

    // Dead while still selected: release, no move.
    sim.substrate
        .entities
        .get_mut(id)
        .unwrap()
        .lifecycle
        .set_object_alive_for_test(false);
    camera.toggle_follow(&sim, &[id]);
    assert_eq!(camera.follow_target(), None);
    assert!(!camera.update_follow(&sim, &[id], &[], None));
}

#[test]
fn home_releases_follow_even_without_a_coordinate_and_the_next_frame_stays_put() {
    let (sim, rules, house, id) = unit_fixture();
    let mut camera = SeatCamera::default();
    camera.toggle_follow(&sim, &[id]);
    assert_eq!(camera.follow_target(), Some(id));
    assert!(!camera.home(&sim, &rules, house, None));
    assert_eq!(camera.follow_target(), None, "Home releases Follow");
    let before = camera.position();
    // The next frame with the object still selected does not re-latch.
    assert!(!camera.update_follow(&sim, &[id], &[], None));
    assert_eq!(camera.follow_target(), None);
    assert_eq!(camera.position(), before);
}

#[test]
fn a_follow_released_output_releases_a_still_selected_object() {
    let (sim, _rules, _house, id) = unit_fixture();
    let mut camera = SeatCamera::default();
    camera.toggle_follow(&sim, &[id]);
    let released = [crate::sim::world::LifecycleOutput::FollowReleased { stable_id: id }];
    assert!(!camera.update_follow(&sim, &[id], &released, None));
    assert_eq!(
        camera.follow_target(),
        None,
        "a Deselect/Detach_All release clears the latch even when the final selection holds it"
    );

    // Another object's release does not touch this latch.
    let mut camera = SeatCamera::default();
    camera.toggle_follow(&sim, &[id]);
    let other = [crate::sim::world::LifecycleOutput::FollowReleased { stable_id: id + 1 }];
    assert!(camera.update_follow(&sim, &[id], &other, None));
    assert_eq!(camera.follow_target(), Some(id));
}

#[test]
fn held_scroll_moves_clamps_and_an_idle_repeat_is_stable() {
    let mut camera = SeatCamera::default();
    camera.scroll(60.0, 30.0, None);
    assert_eq!(camera.position(), (60.0, 30.0));
    camera.scroll(-60.0, -30.0, None);
    assert_eq!(camera.position(), (0.0, 0.0));

    let bounds = Some(PlayfieldBounds::from_normalized_local_size(10, 0, 0, 4, 4));
    camera.scroll(1_000_000.0, 1_000_000.0, bounds);
    let clamped = camera.position();
    assert_ne!(clamped, (1_000_000.0, 1_000_000.0));
    for _ in 0..8 {
        camera.scroll(0.0, 0.0, bounds);
        assert_eq!(camera.position(), clamped, "idle scroll must not move");
    }
    camera.scroll(-1_000_000.0, -1_000_000.0, bounds);
    let low = camera.position();
    assert!(low.0 <= clamped.0 && low.1 <= clamped.1);
}

/// The refactor-parity fixtures the phase 5 `seat_interface_parity` suite
/// runs for the camera part.
pub(super) fn parity_corpus() {
    oversized_view_is_centered_and_repeated_clamps_are_stable();
    only_the_oversized_axis_is_fixed_and_fitting_axes_still_scroll();
    oversized_local_bounds_keep_the_center_fixed();
    a_seat_camera_centres_a_lepton_point_and_keeps_the_z_lift();
    a_seat_camera_clamps_a_target_off_the_map_to_the_bound_it_never_refuses();
    the_stock_view_is_the_original_1024_by_768_layout();
}

#[test]
fn a_scroll_against_the_edge_commits_at_most_one_revision() {
    let bounds = PlayfieldBounds::from_normalized_local_size(10, 0, 0, 40, 40);
    let mut camera = SeatCamera::default();
    // One combined move to the far bound: the unclamped target and its
    // correction are committed once.
    camera.focus_on_world_clamped((100_000.0, 100_000.0), Some(bounds));
    let settled = (camera.position(), camera.revision());
    assert_ne!(settled.0, (0.0, 0.0));
    // Pushing further into the edge moves nothing and counts nothing.
    for _ in 0..5 {
        camera.scroll(1_000.0, 1_000.0, Some(bounds));
        assert_eq!((camera.position(), camera.revision()), settled);
    }
    // A real move counts exactly once.
    camera.scroll(-50.0, 0.0, Some(bounds));
    assert_eq!(camera.revision(), settled.1 + 1);
    assert_ne!(camera.position(), settled.0);
}

#[test]
fn a_clamped_focus_counts_once_and_a_repeat_counts_nothing() {
    let bounds = PlayfieldBounds::from_normalized_local_size(10, 0, 0, 40, 40);
    let mut camera = SeatCamera::default();
    // Far outside the map: the clamp lands on the bound in the same commit.
    camera.focus_on_lepton_clamped([100_000_000, 100_000_000, 0], Some(bounds));
    assert_eq!(camera.revision(), 1);
    camera.focus_on_lepton_clamped([100_000_000, 100_000_000, 0], Some(bounds));
    assert_eq!(camera.revision(), 1);
    // A second target inside the map counts one more.
    camera.focus_on_cell_clamped(5, 5, 0, Some(bounds));
    assert_eq!(camera.revision(), 2);
}

#[test]
fn the_revision_can_be_raised_across_a_restore_and_never_lowered() {
    let mut camera = SeatCamera::default();
    camera.set_position((10.0, 10.0));
    assert_eq!(camera.revision(), 1);
    camera.ensure_revision_at_least(0);
    assert_eq!(camera.revision(), 1);
    camera.ensure_revision_at_least(5);
    assert_eq!(camera.revision(), 5);
    assert!(!camera.admits_revision(4));
    assert!(camera.admits_revision(5));
}

#[test]
fn following_at_the_map_edge_counts_one_move_then_stays_put() {
    let (sim, _rules, _house, id) = unit_fixture();
    // An oversized viewport on a small map: every follow frame clamps to the
    // same centred position.
    let bounds = Some(PlayfieldBounds::from_normalized_local_size(10, 0, 0, 4, 4));
    let mut camera = SeatCamera::default();
    camera.toggle_follow(&sim, &[id]);
    assert!(camera.update_follow(&sim, &[id], &[], bounds));
    let settled = camera.revision();
    assert_ne!(camera.position(), (0.0, 0.0));
    // The follow commit is already clamped: the frame's clamp moves nothing.
    camera.clamp(bounds);
    assert_eq!(
        camera.revision(),
        settled,
        "the follow commit is already clamped"
    );
    for _ in 0..5 {
        assert!(!camera.update_follow(&sim, &[id], &[], bounds));
        assert_eq!(camera.revision(), settled);
        assert_eq!(camera.follow_target(), Some(id));
    }
}

/// `AppendVisibleBuildingSelectables @ 0x006D9CE0` registers the live
/// buildings in bulk, outside the display list: the band's caught-anything
/// list holds an on-screen building the screen list does not.
#[test]
fn the_band_preflight_registers_live_buildings_the_display_list_lacks() {
    let rules = crate::rules::ruleset::RuleSet::from_ini_with_fixed_art_for_test(
        &crate::rules::ini_parser::IniFile::from_str(
            "[InfantryTypes]\n[AircraftTypes]\n[VehicleTypes]\n\
             [BuildingTypes]\n0=PLAIN\n[PLAIN]\nStrength=1000\n[Clear]\nBuildable=yes\n",
        ),
        &crate::rules::ini_parser::IniFile::from_str("[PLAIN]\nFoundation=2x2\n"),
    )
    .expect("synthetic rules");
    let mut sim = Simulation::new();
    crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
    let owner = sim.interner.intern("Local");
    let country = sim.interner.intern("Americans");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            owner,
            0,
            Some(country),
            true,
            10_000,
            10,
        ));
    let building = sim
        .spawn_object("PLAIN", "Local", 10, 5, 0, &rules)
        .expect("synthetic building spawns");
    // A live building outside the Display vectors: only the bulk building
    // registration reaches it.
    assert!(sim.substrate.display.remove(building));
    let mut camera = SeatCamera::default();
    camera.focus_on_cell(10, 5, 0);
    let order = crate::sim::seat_pick::PickFrame::of_simulation(&sim, Some(&rules)).order;
    assert!(
        !camera.screen_order(&sim, &order).contains(&building),
        "the building is not a display member"
    );
    assert!(
        camera
            .band_preflight_order(&sim, &rules, owner, &order)
            .contains(&building),
        "the bulk registration adds it"
    );
    // Off screen, the preflight leaves it out like any other object.
    camera.focus_on_cell(30, 30, 0);
    assert!(
        !camera
            .band_preflight_order(&sim, &rules, owner, &order)
            .contains(&building)
    );
}
