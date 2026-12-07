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

/// A world point falls in the half-open bin whose edges `screen_bin_rect`
/// reports: an edge belongs to the bin that starts there, every interior
/// point to its own bin, and nothing outside the viewport has a bin.
#[test]
fn a_world_point_falls_in_the_half_open_bin_that_holds_it() {
    let mut camera = SeatCamera::default();
    camera.set_position((1000.0, 500.0));
    let (ox, oy) = camera.world_origin();
    let projection = projection((3, 7), DEFAULT_TACTICAL_SIZE, &camera);
    let (vw, vh) = DEFAULT_TACTICAL_SIZE;
    for i in 0..7 {
        for j in 0..3 {
            let edge = |index: u32, extent: u32, resolution: u32| {
                f64::from(index) * f64::from(extent) / f64::from(resolution)
            };
            let (x0, y0) = (edge(j, vw, 3), edge(i, vh, 7));
            let (x1, y1) = (edge(j + 1, vw, 3), edge(i + 1, vh, 7));
            let world = |x: f64, y: f64| ((f64::from(ox) + x) as f32, (f64::from(oy) + y) as f32);
            let (x, y) = world((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            assert_eq!(projection.screen_world_point_bin(x, y), Some((i, j)));
        }
    }
    // On an exact edge (856 / 4 = 214): the bin that starts there.
    let quarters = super::SpatialProjection::new(
        SpatialCameraSetup::new((4, 1), DEFAULT_MINIMAP_SIZE, DEFAULT_TACTICAL_SIZE).unwrap(),
        &camera,
    );
    assert_eq!((ox + 214.0) - ox, 214.0, "an exactly representable edge");
    assert_eq!(
        quarters.screen_world_point_bin(ox + 214.0, oy),
        Some((0, 1))
    );
    assert_eq!(
        quarters.screen_world_point_bin(ox + 213.75, oy),
        Some((0, 0))
    );
    // Outside the viewport: left/top of the origin, and its far edges.
    assert_eq!(projection.screen_world_point_bin(ox - 0.5, oy), None);
    assert_eq!(projection.screen_world_point_bin(ox, oy - 0.5), None);
    assert_eq!(projection.screen_world_point_bin(ox + vw as f32, oy), None);
    assert_eq!(projection.screen_world_point_bin(ox, oy + vh as f32), None);
    assert_eq!(
        projection.screen_world_point_bin(ox + vw as f32 - 0.5, oy + vh as f32 - 0.5),
        Some((6, 2))
    );
    // The edges decide, not one division's estimate: 5·100/19 estimates bin
    // 4 at its own edge, and just below 100/7 estimates bin 1.
    let edge = 5.0 * 100.0 / 19.0;
    assert_eq!(
        (edge * 19.0 / 100.0_f64).floor(),
        4.0,
        "the estimate is off"
    );
    assert_eq!(bin_index(edge, 100, 19), Some(5));
    let below = (100.0_f64 / 7.0).next_down();
    assert_eq!((below * 7.0 / 100.0).floor(), 1.0, "the estimate is off");
    assert_eq!(bin_index(below, 100, 7), Some(0));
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

/// The painter's rule (`surface_pixel_minimap_pixel`): each surface pixel
/// belongs to the layer pixel holding its centre, so the layer pixels own
/// contiguous half-open runs that tile the surface; and where the surface is
/// at least as large as the layer, a layer pixel's own sample (the camera
/// click's) is one of the surface pixels it owns. A 140-pixel surface on a
/// 64-pixel layer included (a dot at surface x = 10 belongs to layer x = 4,
/// whose sample is x = 9).
#[test]
fn a_layer_pixel_owns_the_surface_pixels_whose_centres_it_holds_and_its_sample() {
    let camera = SeatCamera::default();
    for raw in [(140, 108), (100, 100), (64, 64), (333, 97)] {
        let surface = NativeRadarSurfaceGeometry::from_raw_rect(0, 0, raw.0, raw.1).unwrap();
        let (generated_w, generated_h) = surface.generated_size();
        for layer in [(64, 64), (50, 37), (7, 3)] {
            let setup = SpatialCameraSetup::new((64, 64), layer, DEFAULT_TACTICAL_SIZE).unwrap();
            let projection = SpatialProjection::new(setup, &camera);
            let owner = |x: i32, y: i32| projection.surface_pixel_minimap_pixel((x, y), surface);
            // The runs are contiguous and ascending: the owner never steps
            // back, and on a surface at least as wide it skips no pixel.
            let dense = generated_w >= layer.0 as i32;
            let mut last = 0;
            for x in 0..generated_w {
                let (lx, _) = owner(x, 0).expect("on the surface");
                assert!(lx >= last && lx < layer.0, "{raw:?} {layer:?} x={x}");
                assert!(!dense || lx <= last + 1, "{raw:?} {layer:?} x={x}");
                last = lx;
            }
            assert!(!dense || last == layer.0 - 1, "{raw:?} {layer:?}");
            assert_eq!(owner(generated_w, 0), None);
            assert_eq!(owner(0, generated_h), None);
            if generated_w >= layer.0 as i32 && generated_h >= layer.1 as i32 {
                for ly in 0..layer.1 {
                    for lx in 0..layer.0 {
                        let sample = projection
                            .minimap_pixel_surface_pixel((lx, ly), surface)
                            .expect("in the grid");
                        assert_eq!(
                            owner(sample.0, sample.1),
                            Some((lx, ly)),
                            "{raw:?} {layer:?}"
                        );
                    }
                }
            }
        }
    }
    let surface = NativeRadarSurfaceGeometry::from_raw_rect(0, 0, 140, 108).unwrap();
    let setup = SpatialCameraSetup::new((64, 64), (64, 64), DEFAULT_TACTICAL_SIZE).unwrap();
    let projection = SpatialProjection::new(setup, &camera);
    assert_eq!(surface.generated_size().0, 140);
    assert_eq!(projection.surface_pixel_minimap_pixel((10, 0), surface), Some((4, 0)));
    assert_eq!(projection.minimap_pixel_surface_pixel((4, 0), surface).map(|p| p.0), Some(9));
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

fn sampler_setup(screen: (u32, u32)) -> SpatialCameraSetup {
    SpatialCameraSetup::new(screen, (8, 8), DEFAULT_TACTICAL_SIZE).expect("a checked setup")
}

#[test]
fn a_screen_sampler_is_current_only_for_its_own_camera_setup_and_terrain() {
    let (sim, _rules, _house) = unit_fixture();
    let mut camera = SeatCamera::default();
    camera.focus_on_cell(10, 5, 0);
    let setup = sampler_setup((3, 3));
    let terrain = sim.resolved_terrain().expect("the fixture has terrain");
    let revision = terrain.cell_revision();
    let cells = Some(terrain as &dyn crate::map::terrain::TacticalCellLookup);
    let sampler = ScreenSampler::build(setup, &camera, cells, 7, revision);
    assert_eq!(sampler.len(), 9);
    assert!(sampler.is_current(setup, &camera, 7, revision));
    assert!(
        !sampler.is_current(setup, &camera, 8, revision),
        "playfield moved"
    );
    assert!(
        !sampler.is_current(setup, &camera, 7, revision + 1),
        "terrain moved"
    );
    assert!(
        !sampler.is_current(sampler_setup((4, 3)), &camera, 7, revision),
        "setup moved"
    );
    let before = sampler.clone();
    camera.set_position((camera.world_origin().0 + 64.0, camera.world_origin().1));
    assert!(
        !sampler.is_current(setup, &camera, 7, revision),
        "camera moved"
    );
    let rebuilt = ScreenSampler::build(setup, &camera, cells, 7, revision);
    assert_ne!(rebuilt, before, "a moved camera samples other cells");
}

#[test]
fn a_screen_sampler_reads_a_raised_cell_and_a_bridge_deck_through_the_inverse() {
    // A 33 × 33 map with one raised cell: the centre bin focused on it must
    // name it, not the flat ground in front of it.
    let terrain = crate::map::resolved_terrain::test_grid(33, 33, |rx, ry| {
        let mut cell = crate::map::resolved_terrain::test_flat_cell(rx, ry);
        if (rx, ry) == (10, 5) {
            cell.level = 6;
        }
        cell
    });
    let mut camera = SeatCamera::default();
    camera.focus_on_cell(10, 5, 6);
    let setup = sampler_setup((3, 3));
    let sampler = ScreenSampler::build(setup, &camera, Some(&terrain), 0, terrain.cell_revision());
    assert_eq!(sampler.cell(1, 1), Some((10, 5)));
    assert_ne!(sampler.cell(0, 0), Some((10, 5)));

    // The bridge deck: every cell is a structural deck four levels above its
    // base, and the centre sample on the deck names its cell.
    use crate::map::terrain::{TacticalBridgeCell, TacticalCellFixture};
    let levels = (0..33u16)
        .flat_map(|ry| (0..33u16).map(move |rx| ((rx, ry), 12u8)))
        .collect();
    let bridges = (0..33u16)
        .flat_map(|ry| {
            (0..33u16).map(move |rx| {
                (
                    (rx, ry),
                    TacticalBridgeCell {
                        structural: true,
                        direction_zero: true,
                    },
                )
            })
        })
        .collect();
    let fixture = TacticalCellFixture {
        levels: &levels,
        bridges: Some(&bridges),
    };
    let mut camera = SeatCamera::default();
    camera.focus_on_cell(16, 16, 16);
    let sampler = ScreenSampler::build(sampler_setup((3, 3)), &camera, Some(&fixture), 0, 9);
    assert_eq!(sampler.cell(1, 1), Some((16, 16)));
}

#[test]
fn a_low_resolution_sampler_drops_cells_between_its_centres() {
    let (sim, _rules, _house) = unit_fixture();
    let camera = SeatCamera::default();
    let terrain = sim.resolved_terrain().expect("the fixture has terrain");
    let cells = Some(terrain as &dyn crate::map::terrain::TacticalCellLookup);
    let dense = ScreenSampler::build(sampler_setup((16, 16)), &camera, cells, 0, 0);
    let sparse = ScreenSampler::build(sampler_setup((2, 2)), &camera, cells, 0, 0);
    assert_eq!(sparse.len(), 4);
    // Every sparse sample is still one real cell of the same inverse; a
    // low-resolution layer only names cells at its four centres.
    let terrain = sim.resolved_terrain().expect("the fixture has terrain");
    for cell in sparse.cells().iter().flatten() {
        assert!(
            terrain.cell(cell.0, cell.1).is_some(),
            "a sample is a real cell"
        );
    }
    let dense_cells: std::collections::BTreeSet<_> =
        dense.cells().iter().flatten().copied().collect();
    let sparse_cells: std::collections::BTreeSet<_> =
        sparse.cells().iter().flatten().copied().collect();
    assert!(
        sparse_cells.len() < dense_cells.len(),
        "four centre samples name fewer cells than the 16 × 16 layer"
    );
}
