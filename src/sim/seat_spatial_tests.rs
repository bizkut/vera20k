//! Spatial projection and camera revision (RFC 0002 section 11, phase 6).
use super::*;
use crate::sim::intern::InternedId;
use crate::sim::seat_camera::{DEFAULT_TACTICAL_SIZE, DEFAULT_VIEW_ORIGIN, SeatCamera};
use crate::sim::world::Simulation;

#[test]
fn a_spatial_setup_refuses_zero_and_absurd_sizes_and_defaults_to_stock() {
    let stock = SpatialCameraSetup::stock();
    assert_eq!(stock, SpatialCameraSetup::default());
    assert_eq!(stock.screen(), DEFAULT_SCREEN_SIZE);
    assert_eq!(stock.minimap(), DEFAULT_MINIMAP_SIZE);
    assert_eq!(stock.viewport(), DEFAULT_TACTICAL_SIZE);
    assert_eq!(stock.camera_view().origin, DEFAULT_VIEW_ORIGIN);
    assert_eq!(stock.camera_view().tactical, DEFAULT_TACTICAL_SIZE);
    assert_eq!(stock.camera_view().zoom, 1.0);

    // A zero dimension is refused, not silently replaced.
    assert_eq!(
        SpatialCameraSetup::new((0, 64), (64, 64), (856, 736)),
        Err(SpatialSetupError::ZeroSize)
    );
    assert_eq!(
        SpatialCameraSetup::new((64, 64), (64, 64), (856, 0)),
        Err(SpatialSetupError::ZeroSize)
    );
    // An absurd one is refused too.
    assert_eq!(
        SpatialCameraSetup::new((MAX_SPATIAL_SIZE + 1, 64), (64, 64), (856, 736)),
        Err(SpatialSetupError::TooLarge)
    );
    // The bounds themselves are admitted.
    let setup = SpatialCameraSetup::new((MAX_SPATIAL_SIZE, MAX_SPATIAL_SIZE), (1, 1), (1, 1))
        .expect("the bound is admitted");
    assert_eq!(setup.screen(), (MAX_SPATIAL_SIZE, MAX_SPATIAL_SIZE));

    // Partial requests keep the stock value for what they leave out.
    let overridden = SpatialCameraSetup::with_overrides(Some((128, 96)), None, Some((400, 300)))
        .expect("a checked override");
    assert_eq!(overridden.screen(), (128, 96));
    assert_eq!(overridden.minimap(), DEFAULT_MINIMAP_SIZE);
    assert_eq!(overridden.viewport(), (400, 300));
    assert_eq!(
        SpatialCameraSetup::with_overrides(Some((0, 64)), None, None),
        Err(SpatialSetupError::ZeroSize)
    );
}

fn projection(screen: (u32, u32), viewport: (u32, u32), camera: &SeatCamera) -> SpatialProjection {
    let setup = SpatialCameraSetup::new(screen, DEFAULT_MINIMAP_SIZE, viewport).unwrap();
    SpatialProjection::new(setup, camera)
}

#[test]
fn screen_bins_tile_the_viewport_half_open_and_sample_their_centres() {
    let camera = SeatCamera::default();
    let projection = projection((3, 3), DEFAULT_TACTICAL_SIZE, &camera);
    let (vw, vh) = DEFAULT_TACTICAL_SIZE;
    for j in 0..3 {
        for i in 0..3 {
            let ((x0, y0), (x1, y1)) = projection.screen_bin_rect(i, j).unwrap();
            assert!(x0 < x1 && y0 < y1);
            // Half-open tiling: no gap and no overlap between neighbours.
            if j > 0 {
                assert_eq!(x0, projection.screen_bin_rect(i, j - 1).unwrap().1.0);
            }
            if i > 0 {
                assert_eq!(y0, projection.screen_bin_rect(i - 1, j).unwrap().1.1);
            }
            let (sx, sy) = projection.screen_bin_sample(i, j).unwrap();
            assert_eq!((sx, sy), ((x0 + x1) * 0.5, (y0 + y1) * 0.5));
        }
    }
    assert_eq!(projection.screen_bin_rect(0, 0).unwrap().0, (0.0, 0.0));
    assert_eq!(
        projection.screen_bin_rect(2, 2).unwrap().1,
        (vw as f32, vh as f32)
    );
    // The odd 3 × 3 grid has a true centre bin: its sample is the viewport's
    // exact centre, so a camera centred on a cell samples that cell.
    assert_eq!(projection.screen_bin_sample(1, 1), Some((428.0, 368.0)));
    assert_eq!(projection.screen_bin_sample(3, 0), None);
    assert_eq!(projection.screen_bin_sample(0, 3), None);
}

/// A synthetic 33 × 33 map with one flat vehicle type, a local house and one
/// spawned tank at cell (10, 5); no retail assets.
fn unit_fixture() -> (Simulation, crate::rules::ruleset::RuleSet, InternedId) {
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
    sim.spawn_object("TANK", name, 10, 5, 0, &rules)
        .expect("synthetic tank spawns");
    (sim, rules, name)
}

#[test]
fn the_centre_bin_maps_back_to_the_cell_the_camera_centres_on() {
    let (sim, _rules, _house) = unit_fixture();
    let mut camera = SeatCamera::default();
    camera.focus_on_cell(10, 5, 0);
    let projection = projection((3, 3), DEFAULT_TACTICAL_SIZE, &camera);
    let terrain = sim.resolved_terrain().expect("the fixture has terrain");
    let cells = Some(terrain as &dyn crate::map::terrain::TacticalCellLookup);
    assert_eq!(projection.screen_bin_cell(1, 1, cells), Some((10, 5)));
    // A neighbour bin names a different cell, not the centre one.
    assert_ne!(projection.screen_bin_cell(0, 0, cells), Some((10, 5)));
    // Without a cell table the fallback cell is still the inverse's, and an
    // off-map sample names nothing.
    assert!(projection.screen_bin_cell(1, 1, None).is_some());
}

#[test]
fn minimap_pixels_sample_the_generated_surface_and_use_the_radar_inverse() {
    let surface = NativeRadarSurfaceGeometry::from_raw_rect(0, 0, 140, 108).unwrap();
    let camera = SeatCamera::default();
    let setup = SpatialCameraSetup::new((64, 64), (2, 2), DEFAULT_TACTICAL_SIZE).unwrap();
    let projection = SpatialProjection::new(setup, &camera);
    // A 2 × 2 layer samples the pixel holding each layer pixel's centre.
    let (generated_w, generated_h) = surface.generated_size();
    let sample = |index: u32, extent: i32| {
        ((f64::from(index) + 0.5) * f64::from(extent) / 2.0).floor() as i32
    };
    assert_eq!(
        projection.minimap_pixel_surface_pixel((0, 0), surface),
        Some((sample(0, generated_w), sample(0, generated_h)))
    );
    assert_eq!(
        projection.minimap_pixel_surface_pixel((1, 1), surface),
        Some((sample(1, generated_w), sample(1, generated_h)))
    );
    // The layer pixel's cell is the radar inverse of its sample pixel.
    let (rx, ry) =
        surface.surface_pixel_to_signed_cell((sample(0, generated_w), sample(0, generated_h)));
    assert_eq!(
        projection.minimap_pixel_cell((0, 0), surface),
        Some((rx as u16, ry as u16))
    );
    // Off the grid there is no pixel to name.
    assert_eq!(
        projection.minimap_pixel_surface_pixel((2, 0), surface),
        None
    );
    assert_eq!(projection.minimap_pixel_cell((0, 2), surface), None);
}

#[test]
fn a_minimap_camera_pixel_uses_the_radar_click_clamp_and_centres_the_camera() {
    let (sim, _rules, _house) = unit_fixture();
    // A 1:1 generated surface keeps the radar cell projection exact.
    let surface = NativeRadarSurfaceGeometry::from_raw_rect(0, 0, 140, 108).unwrap();
    let map_size = (33, 33);
    let terrain = sim.resolved_terrain();
    // A cell in the far half survives the native viewport clamp on this
    // small map (the stock viewport is larger than a 33 × 33 map, so the
    // clamp pushes cells in the near corner).
    let pixel = surface.cell_to_surface_pixel((30, 30));
    let mut camera = SeatCamera::default();
    let cell = focus_camera_on_radar_pixel(&mut camera, surface, pixel, map_size, terrain, None);
    assert_eq!(cell, (30, 30));
    // The camera looks at the cell's own centre coordinate, and the view
    // centre cell is that cell.
    let world = crate::sim::seat_camera::cell_centre_world_point(30, 30, 0);
    assert_eq!(camera.centre_world(), world);
    assert_eq!(camera.centre_cell(&sim), Some((30, 30)));

    // The layer form samples the same cell when the layer pixel is the one
    // holding that surface pixel.
    let setup = SpatialCameraSetup::new((64, 64), (140, 108), DEFAULT_TACTICAL_SIZE).unwrap();
    let mut layered = SeatCamera::default();
    let layer_pixel = (pixel.0 as u32, pixel.1 as u32);
    let before = layered.revision();
    assert_eq!(
        focus_camera_on_minimap_pixel(
            &mut layered,
            setup,
            surface,
            layer_pixel,
            map_size,
            terrain,
            None,
        ),
        Some((30, 30))
    );
    assert!(layered.revision() > before);
}

#[test]
fn a_camera_revision_counts_only_committed_changes_and_admits_its_own() {
    let (sim, _rules, _house) = unit_fixture();
    let mut camera = SeatCamera::default();
    assert_eq!(camera.revision(), 0);
    // The same position is not a change.
    camera.set_position((0.0, 0.0));
    assert_eq!(camera.revision(), 0);
    camera.set_position((100.0, 50.0));
    assert_eq!(camera.revision(), 1);
    camera.set_position((100.0, 50.0));
    assert_eq!(camera.revision(), 1);
    // A viewport change is a change of its own.
    let mut wider = camera.view();
    wider.tactical = (640, 480);
    camera.set_view(wider);
    assert_eq!(camera.revision(), 2);
    camera.set_view(wider);
    assert_eq!(camera.revision(), 2);
    // A move to the same place is not.
    camera.focus_on_lepton([2048, 2048, 0]);
    let settled = camera.revision();
    camera.focus_on_lepton([2048, 2048, 0]);
    assert_eq!(camera.revision(), settled);
    // A scroll of zero and a clamp that does not move leave it alone.
    camera.scroll(0.0, 0.0, None);
    camera.clamp(None);
    assert_eq!(camera.revision(), settled);
    // A bookmark recall moves the camera and counts once.
    camera.set_bookmark(0, (5, 6));
    let before = camera.revision();
    assert!(camera.recall_bookmark(&sim, None, 0));
    assert_eq!(camera.revision(), before + 1);
    // A failed recall and a Home without a base coordinate do not move it.
    assert!(!camera.recall_bookmark(&sim, None, 1));
    assert_eq!(camera.revision(), before + 1);
    // The stale stamp: a revision the camera has moved past is refused.
    assert!(camera.admits_revision(0));
    assert!(camera.admits_revision(camera.revision()));
    assert!(!camera.admits_revision(camera.revision() + 1));
    assert!(!camera.admits_revision(camera.revision().wrapping_sub(1)));
}
