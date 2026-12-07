use super::*;

#[test]
fn native_radar_surface_width_branch_projects_and_sizes_event_radius() {
    // Binary-derived `0x6548B3..0x654900`: the stored f32 140/300
    // makes the subsequently stored scaled height 83.99999, then ftol chops.
    let geometry = NativeRadarSurfaceGeometry::from_raw_rect(0, 0, 300, 180).unwrap();
    assert_eq!(geometry.raw_size(), (300, 180));
    assert_eq!(geometry.generated_size(), (140, 83));
    assert_eq!(geometry.aperture_offset(), (0, 12));
    assert_eq!(geometry.cell_to_surface_pixel((150, 0)), (69, 69));
    assert_eq!(
        geometry.world_to_surface_pixel(150 * 256, 0, true),
        (69, 69)
    );
    let pixel = geometry.cell_to_surface_pixel((120, 30));
    assert_eq!(pixel, (41, 69));
    let (width, height) = geometry.generated_size();
    assert_eq!(native_event_initial_radius(pixel, (width, height)), 99);
}

/// `CellToRadarPixel @ 0x006550C0` adds ImageRect's origin before ftol, so
/// a cell left of or above the image rounds down: raw x -3 at 140/300 is
/// -1.4, pixel -2 (not -1 and then 0), and raw y -1 is pixel -1, not 0.
#[test]
fn off_image_cells_round_down_as_native_adds_the_image_origin_first() {
    let geometry = NativeRadarSurfaceGeometry::from_raw_rect(0, 0, 300, 180).unwrap();
    assert_eq!(geometry.cell_to_surface_pixel((0, 3)), (-2, 1));
    assert_eq!(geometry.cell_to_surface_pixel((0xFFFF, 0)), (0, -1));
}

/// A one-raw-pixel-wide map scales to an empty image; `GetCrdOnRadar`'s
/// clamp (`0x006557F0`) then gives x -1 instead of stopping the game.
#[test]
fn clamping_onto_an_empty_image_gives_minus_one() {
    let geometry = NativeRadarSurfaceGeometry::from_raw_rect(0, 0, 1, 300).unwrap();
    assert_eq!(geometry.generated_size(), (0, 108));
    assert_eq!(geometry.world_to_surface_pixel(0, 0, true).0, -1);
}

#[test]
fn native_radar_surface_height_branch_projects_and_sizes_event_radius() {
    // Binary-derived `0x654902..0x654930`: 108/300, generated width truncates.
    let geometry = NativeRadarSurfaceGeometry::from_raw_rect(0, 0, 180, 300).unwrap();
    assert_eq!(geometry.raw_size(), (180, 300));
    assert_eq!(geometry.generated_size(), (64, 108));
    assert_eq!(geometry.aperture_offset(), (38, 0));
    assert_eq!(geometry.cell_to_surface_pixel((90, 0)), (32, 32));
    assert_eq!(geometry.world_to_surface_pixel(90 * 256, 0, true), (32, 32));
    let pixel = geometry.cell_to_surface_pixel((75, 15));
    assert_eq!(pixel, (21, 32));
    let (width, height) = geometry.generated_size();
    assert_eq!(native_event_initial_radius(pixel, (width, height)), 76);
}

/// The integer projection answers as the x87 model does: either side of the
/// first pixel edges, for negative raw coordinates and the ends of the i32
/// range, at a native, an HD, a whole and a small zoom.
#[test]
fn the_integer_projection_answers_as_the_x87_model() {
    let native = NativeRadarSurfaceGeometry::from_raw_rect(0, 0, 300, 180).unwrap();
    for zoom in [native.zoom(), native.subdivided(3).zoom(), 1.0, 0.1] {
        let edges = (-3..=3).map(|pixel| (f64::from(pixel) * 256.0 / f64::from(zoom)) as i32);
        let raws =
            edges
                .flat_map(|edge| [edge - 1, edge, edge + 1])
                .chain([i32::MIN, i32::MAX, -1, 0, 1]);
        for raw in raws {
            assert_eq!(
                surface_pixel(raw, zoom),
                x87_surface_pixel(raw, zoom),
                "raw {raw}, zoom {zoom}"
            );
        }
    }
}

/// Refactor parity, not a native golden: the pre-move client's
/// `from_raw_rect` and its projections on four retail maps, recorded from the
/// client code before the move (`RADAR_PARITY_OUT`). Raw sizes include odd
/// values (GoldSt's 198×146, XMP03T4's 140×154) and the x87 zoom is compared
/// bit for bit.
#[test]
fn moved_projection_matches_the_pre_move_client_on_retail_maps() {
    let corpus: serde_json::Value =
        serde_json::from_str(include_str!("../seat_radar_geometry_parity.json")).unwrap();
    let maps = corpus["maps"].as_array().unwrap();
    assert_eq!(maps.len(), 4);
    for map in maps {
        let geometry = NativeRadarSurfaceGeometry::from_raw_rect(
            map["raw_offset_x"].as_i64().unwrap() as i32,
            map["raw_offset_y"].as_i64().unwrap() as i32,
            map["raw_width"].as_i64().unwrap() as i32,
            map["raw_height"].as_i64().unwrap() as i32,
        )
        .unwrap();
        assert_eq!(
            geometry.raw_size(),
            (
                map["raw_size"][0].as_i64().unwrap() as i32,
                map["raw_size"][1].as_i64().unwrap() as i32
            ),
            "{}",
            map["map"]
        );
        assert_eq!(
            geometry.generated_size(),
            (
                map["generated_size"][0].as_i64().unwrap() as i32,
                map["generated_size"][1].as_i64().unwrap() as i32
            ),
            "{}",
            map["map"]
        );
        assert_eq!(
            geometry.aperture_offset(),
            (
                map["aperture_offset"][0].as_i64().unwrap() as i32,
                map["aperture_offset"][1].as_i64().unwrap() as i32
            )
        );
        assert_eq!(
            geometry.zoom().to_bits(),
            map["zoom_bits"].as_u64().unwrap() as u32
        );
        for row in map["cell_rows"].as_array().unwrap() {
            let value = |index: usize| row[index].as_i64().unwrap() as i32;
            let cell = (value(0) as u16, value(1) as u16);
            assert_eq!(
                geometry.cell_to_surface_pixel(cell),
                (value(2), value(3)),
                "{} cell {cell:?}",
                map["map"]
            );
            assert_eq!(
                geometry.surface_pixel_to_visibility_cell((value(2), value(3))),
                (value(4) as u16, value(5) as u16),
                "{} visibility cell {cell:?}",
                map["map"]
            );
            assert_eq!(
                geometry.surface_pixel_to_signed_cell((value(2), value(3))),
                (value(6) as i16, value(7) as i16),
                "{} signed cell {cell:?}",
                map["map"]
            );
            assert_eq!(
                geometry.world_to_surface_pixel(value(8), value(9), false),
                (value(10), value(11)),
                "{} world {cell:?}",
                map["map"]
            );
            assert_eq!(
                geometry.world_to_surface_pixel(value(8), value(9), true),
                (value(12), value(13)),
                "{} clamped world {cell:?}",
                map["map"]
            );
        }
        for row in map["pixel_rows"].as_array().unwrap() {
            let value = |index: usize| row[index].as_i64().unwrap() as i32;
            let pixel = (value(0), value(1));
            assert_eq!(
                geometry.surface_pixel_to_visibility_cell(pixel),
                (value(2) as u16, value(3) as u16),
                "{} pixel {pixel:?}",
                map["map"]
            );
            assert_eq!(
                geometry.surface_pixel_to_signed_cell(pixel),
                (value(4) as i16, value(5) as i16),
                "{} signed pixel {pixel:?}",
                map["map"]
            );
        }
    }
}

/// The moved `from_playfield` scan agrees with the pre-move client's raw
/// bounds on the same retail maps. Ignored without the retail install.
#[test]
#[ignore = "requires the retail install: checks the pre-move surface bounds"]
fn moved_from_playfield_matches_the_pre_move_client() {
    let Some(root) = std::env::var_os("RA2_DIR") else {
        return;
    };
    let root = std::path::PathBuf::from(root);
    let corpus: serde_json::Value =
        serde_json::from_str(include_str!("../seat_radar_geometry_parity.json")).unwrap();
    for map in corpus["maps"].as_array().unwrap() {
        let name = map["map"].as_str().unwrap();
        let launch = crate::headless_scenario::battle_session(name, &[]);
        let scene = crate::headless_scenario::load_session(&root, name, 0x1234_5678, launch)
            .unwrap_or_else(|error| panic!("load {name}: {error}"));
        let sim = scene.sim();
        let terrain = sim.resolved_terrain().expect("resolved terrain");
        let bounds = sim.playfield_bounds().expect("playfield bounds");
        let geometry = NativeRadarSurfaceGeometry::from_playfield(terrain, bounds)
            .unwrap_or_else(|| panic!("{name} generates a surface"));
        assert_eq!(
            geometry.raw_size(),
            (
                map["raw_size"][0].as_i64().unwrap() as i32,
                map["raw_size"][1].as_i64().unwrap() as i32
            ),
            "{name}"
        );
        assert_eq!(
            geometry.zoom().to_bits(),
            map["zoom_bits"].as_u64().unwrap() as u32,
            "{name}"
        );
    }
}

/// Refactor-parity corpus runs for the `seat_interface_parity` suite.
pub(super) fn parity_corpus() {
    moved_projection_matches_the_pre_move_client_on_retail_maps();
    moved_from_playfield_matches_the_pre_move_client();
}

/// The live `RadarClass` input owner's camera-branch clamp
/// (`0x00653D7A..0x00653E66`), moved from `render/radar/interaction.rs`: the
/// four corrections are signed-word deltas applied in this order, and each
/// branch is strict.
#[test]
fn radar_click_clamp_preserves_signed_words_and_strict_branch_equality() {
    let map = (100, 100);
    let tactical = (632, 570);
    assert_eq!(clamp_radar_click_cell((50, 143), map, tactical), (50, 143));
    assert_eq!(clamp_radar_click_cell((50, 144), map, tactical), (51, 143));
    assert_eq!(clamp_radar_click_cell((142, 50), map, tactical), (142, 50));
    assert_eq!(clamp_radar_click_cell((143, 50), map, tactical), (142, 51));
    assert_eq!(clamp_radar_click_cell((55, 55), map, tactical), (55, 55));
    assert_eq!(clamp_radar_click_cell((54, 55), map, tactical), (55, 56));
    assert_eq!(
        clamp_radar_click_cell((145, 145), map, tactical),
        (145, 145)
    );
    assert_eq!(
        clamp_radar_click_cell((145, 146), map, tactical),
        (144, 145)
    );
}

#[test]
fn native_viewport_rect_matches_wide_and_tall_binary_arithmetic() {
    let wide = NativeRadarSurfaceGeometry::from_raw_rect(0, 0, 300, 180).unwrap();
    assert_eq!(
        native_viewport_rect(wide, (80, 50), 632, 570, 1.0),
        NativeRadarRect {
            x: 9,
            y: 52,
            w: 10,
            h: 17
        }
    );
    assert_eq!(
        native_viewport_rect(wide, (0, 0), 632, 570, 1.0),
        NativeRadarRect {
            x: 0,
            y: 0,
            w: 10,
            h: 17
        }
    );

    let tall = NativeRadarSurfaceGeometry::from_raw_rect(0, 0, 180, 300).unwrap();
    assert_eq!(
        native_viewport_rect(tall, (80, 60), 632, 570, 1.0),
        NativeRadarRect {
            x: 4,
            y: 44,
            w: 8,
            h: 13
        }
    );
    assert_eq!(
        native_viewport_rect(tall, (179, 0), 632, 570, 1.0),
        NativeRadarRect {
            x: 55,
            y: 58,
            w: 8,
            h: 13
        }
    );
}

#[test]
fn wheel_zoom_viewport_tracks_visible_world_extents() {
    let surface = NativeRadarSurfaceGeometry::from_raw_rect(0, 0, 300, 180).unwrap();
    let normal = native_viewport_rect(surface, (140, 50), 632, 570, 1.0);
    let zoomed_in = native_viewport_rect(surface, (140, 50), 632, 570, 1.25);
    let zoomed_out = native_viewport_rect(surface, (140, 50), 632, 570, 2.0 / 3.0);
    assert!(zoomed_in.w < normal.w && zoomed_in.h < normal.h);
    assert!(zoomed_out.w > normal.w && zoomed_out.h > normal.h);
    assert_eq!(
        native_viewport_rect(surface, (140, 50), 1264, 1140, 2.0),
        normal,
        "the same visible world extent keeps the same radar rectangle"
    );
}

#[test]
fn native_viewport_rect_stores_vertical_divisor_and_preserves_oversize_branch_order() {
    let tiny = NativeRadarSurfaceGeometry::from_raw_rect(0, 0, 19, 10).unwrap();
    assert_eq!(tiny.generated_size(), (140, 73));

    // At `0x00657050`, native stores 30/zoom to f32. With the old extended
    // Rust quotient this fixture produced h=280 and half-height=140.
    assert_eq!(
        native_viewport_rect_from_center(tiny, (0, 0), 632, 570),
        NativeRadarRect {
            x: 0,
            y: 0,
            w: 156,
            h: 279
        },
    );

    // The clamp is an ordered if/else-if on each axis. It deliberately does
    // not revisit the lower bound after an oversize right/bottom clamp, so an
    // oversize window approached from inside can acquire a negative origin.
    assert_eq!(
        native_viewport_rect_from_center(tiny, (300, 300), 632, 570),
        NativeRadarRect {
            x: -17,
            y: -207,
            w: 156,
            h: 279
        },
    );
}
