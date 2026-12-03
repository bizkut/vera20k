//! The seat's screen feature layers (RFC 0002 section 11, phase 6): one
//! value per camera bin, sampled at the bin's centre through the game's own
//! `screen_to_cell_tactical_inverse` (`sim::seat_spatial`).
//!
//! Every value comes through the same read gate as the raw interface, so a
//! layer and `ObservationRaw` never disagree: public cells answer anywhere,
//! and overlay, ore, radiation and passability only in current sight (RFC
//! 0002 section 6). `visibility_map` is the seat's own fog planes. The
//! `placement` layer reads the seat's armed sidebar building through the
//! gate's `Placeable`, which is the same owner the placement preview uses.
//!
//! One pass fills every layer from the cached bin → cell map: the inverse is
//! run once per bin per (setup, camera revision, terrain cell revision), never per
//! layer. Terrain-only bytes (height, land type, buildable) are cached by the
//! same key; the dynamic layers are rebuilt per observation. Off the map or
//! without a value a bin is 0.

use std::collections::BTreeMap;

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::rules::locomotor_type::SpeedType;
use vera20k_core::rules::object_type::ObjectCategory;
use vera20k_core::sim::ext_modules::client_cell_ref;
use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::seat_camera::SeatCamera;
use vera20k_core::sim::seat_spatial::{ScreenSampler, SpatialCameraSetup};
use vera20k_core::sim::world::Simulation;
use vera20k_wasm_ext::NAME_OVERLAY;
use vera20k_wasm_ext::property_id;

use super::effects::effect_area_cells;
use super::observe::{read, type_reference};
use crate::proto;

/// The seat's cached screen sampling: the bin → cell map, and the terrain
/// bytes that derive only from it. Invalidated when the camera, the setup or
/// the loaded terrain changes.
#[derive(Debug, Clone, Default)]
pub(crate) struct SpatialCache {
    sampler: Option<ScreenSampler>,
    terrain: Option<TerrainBytes>,
}

/// The three layers that are a pure function of the sampled terrain cells:
/// height, land type and the terrain's own buildable flag.
#[derive(Debug, Clone)]
struct TerrainBytes {
    height: Vec<u8>,
    land_type: Vec<u8>,
    buildable: Vec<u8>,
}

impl SpatialCache {
    /// The seat's screen layers at this frame. `armed` is the seat sidebar's
    /// armed building type, if it is one.
    pub(crate) fn screen_layers(
        &mut self,
        scenario: &HeadlessScenario,
        view: &ClientView<'_>,
        camera: &SeatCamera,
        setup: SpatialCameraSetup,
        armed: Option<InternedId>,
        effects: &[proto::Effect],
    ) -> proto::SpatialScreenLayers {
        let sim = scenario.sim();
        let terrain = sim.resolved_terrain();
        let playfield_revision = sim.playfield_revision();
        let terrain_revision = terrain.map_or(0, |terrain| terrain.cell_revision());
        let cells =
            terrain.map(|terrain| terrain as &dyn vera20k_core::map::terrain::TacticalCellLookup);

        if !self.sampler.as_ref().is_some_and(|sampler| {
            sampler.is_current(setup, camera, playfield_revision, terrain_revision)
        }) {
            let sampler =
                ScreenSampler::build(setup, camera, cells, playfield_revision, terrain_revision);
            self.terrain = Some(terrain_bytes(&sampler, terrain));
            self.sampler = Some(sampler);
        }
        let sampler = self.sampler.as_ref().expect("the sampler was just built");
        let terrain_bytes = self
            .terrain
            .as_ref()
            .expect("terrain bytes follow the sampler");
        dynamic_layers(scenario, view, sim, sampler, terrain_bytes, armed, effects)
    }
}

/// The terrain-only bytes for `sampler`'s cells.
fn terrain_bytes(
    sampler: &ScreenSampler,
    terrain: Option<&vera20k_core::map::resolved_terrain::ResolvedTerrainGrid>,
) -> TerrainBytes {
    let len = sampler.len();
    let mut height = Vec::with_capacity(len);
    let mut land_type = Vec::with_capacity(len);
    let mut buildable = Vec::with_capacity(len);
    for cell in sampler.cells() {
        let sampled = cell.and_then(|(rx, ry)| terrain.and_then(|terrain| terrain.cell(rx, ry)));
        height.push(sampled.map_or(0, |cell| cell.level));
        land_type.push(sampled.map_or(0, |cell| cell.land_type));
        buildable.push(u8::from(
            sampled.is_some_and(|cell| !cell.base_build_blocked),
        ));
    }
    TerrainBytes {
        height,
        land_type,
        buildable,
    }
}

/// Fill the layers that change per frame from one pass over the sampled
/// cells. `visibility_map` is the seat's fog; the gate answers the rest.
fn dynamic_layers(
    scenario: &HeadlessScenario,
    view: &ClientView<'_>,
    sim: &Simulation,
    sampler: &ScreenSampler,
    terrain_bytes: &TerrainBytes,
    armed: Option<InternedId>,
    effects: &[proto::Effect],
) -> proto::SpatialScreenLayers {
    let setup = sampler.setup();
    let rules = &scenario.runtime.resources.rules;
    let len = sampler.len();
    let mut visibility = vec![0u8; len];
    let mut resources = vec![0u32; len];
    let mut overlay = vec![0u8; len];
    let mut radiation = vec![0u32; len];
    let mut pathable = vec![0u8; len];
    let mut placement = vec![0u8; len];
    let passable = passable_property(setup.speed_type());
    // Resolve the seat's armed building once per observation; each distinct
    // sampled cell asks its placement once (a bin may repeat a cell).
    let placing = armed
        .and_then(|id| sim.interner().try_resolve(id).map(str::to_owned))
        .and_then(|name| rules.object(&name))
        .filter(|object| object.category == ObjectCategory::Building);
    let mut placement_cells: BTreeMap<(u16, u16), u8> = BTreeMap::new();
    let effects = effect_grid(scenario, view, sampler, effects);

    for (index, cell) in sampler.cells().iter().enumerate() {
        let Some((rx, ry)) = *cell else {
            continue;
        };
        let in_sight = client_reads::cell_in_sight(view, rx, ry);
        let reference = client_cell_ref(rx, ry);
        visibility[index] = if in_sight {
            2
        } else if read(view, reference, "Revealed").is_some_and(|value| value != 0) {
            1
        } else {
            0
        };
        if !in_sight {
            continue;
        }
        resources[index] = read(view, reference, "Ore")
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(0);
        overlay[index] = overlay_category(view, rules, sim, rx, ry);
        radiation[index] = radiation_level(sim, rx, ry);
        if let Some(passable) = passable {
            pathable[index] =
                u8::from(read_in(view, reference, passable).is_some_and(|value| value != 0));
        }
        if let Some(object) = placing {
            placement[index] = *placement_cells.entry((rx, ry)).or_insert_with(|| {
                match client_reads::placeable_object(view, rx, ry, object) {
                    Ok((value, vera20k_wasm_ext::Status::Ok)) => {
                        if value != 0 {
                            1
                        } else {
                            2
                        }
                    }
                    _ => 0,
                }
            });
        }
    }

    proto::SpatialScreenLayers {
        height_map: Some(image8(setup, terrain_bytes.height.clone())),
        visibility_map: Some(image8(setup, visibility)),
        land_type: Some(image8(setup, terrain_bytes.land_type.clone())),
        resources: Some(image32(setup, &resources)),
        overlay: Some(image8(setup, overlay)),
        radiation: Some(image32(setup, &radiation)),
        effects: Some(image8(setup, effects)),
        buildable: Some(image8(setup, terrain_bytes.buildable.clone())),
        pathable: Some(image8(setup, pathable)),
        placement: Some(image8(setup, placement)),
    }
}

/// The `effects` layer: the effect kind covering each sampled cell. Areas come
/// from each effect owner's own shape (`effect_area_cells`). Every area is
/// gated to current sight except gap cover, which is the seat's own per-viewer
/// plane and is exactly what `cell_in_sight` conceals. Where areas overlap the
/// later effect in the report's order wins.
fn effect_grid(
    scenario: &HeadlessScenario,
    view: &ClientView<'_>,
    sampler: &ScreenSampler,
    effects: &[proto::Effect],
) -> Vec<u8> {
    if effects.is_empty() {
        return vec![0u8; sampler.len()];
    }
    let mut cells: BTreeMap<(u16, u16), u8> = BTreeMap::new();
    for effect in effects {
        let kind = u8::try_from(effect.kind).unwrap_or(0);
        // Gap cover is the seat's own per-viewer plane (`MapState.gap_cover`
        // reads the same `is_cell_gap_covered`), and those cells are exactly
        // the ones `cell_in_sight` hides (FLAG_GAP_COVERED). Paint them
        // without the sight filter; every other effect area stays gated.
        let gap_cover = effect.kind == proto::EffectKind::GapGenerator as i32;
        for cell in effect_area_cells(scenario, effect) {
            if gap_cover || client_reads::cell_in_sight(view, cell.0, cell.1) {
                cells.insert(cell, kind);
            }
        }
    }
    sampler
        .cells()
        .iter()
        .map(|cell| cell.and_then(|cell| cells.get(&cell).copied()).unwrap_or(0))
        .collect()
}

/// The gate's `Overlay` category for the layer: 0 none, 1 wall, 2 bridge,
/// 3 crate, 4 other. Wall and crate are the overlay type's own flags; a
/// bridge is a cell with a deck (`ResolvedTerrainCell::bridge_deck_level_if_any`),
/// the owner `StartRaw.bridges` reads.
fn overlay_category(
    view: &ClientView<'_>,
    rules: &vera20k_core::rules::ruleset::RuleSet,
    sim: &Simulation,
    rx: u16,
    ry: u16,
) -> u8 {
    let bridge = sim
        .resolved_terrain()
        .and_then(|terrain| terrain.cell(rx, ry))
        .is_some_and(|cell| cell.bridge_deck_level_if_any().is_some());
    let Some(reference) = read(view, client_cell_ref(rx, ry), "Overlay") else {
        return if bridge { 2 } else { 0 };
    };
    if reference == 0 {
        return if bridge { 2 } else { 0 };
    }
    let Some((kind, id)) = type_reference(reference) else {
        return if bridge { 2 } else { 4 };
    };
    if kind != NAME_OVERLAY {
        return if bridge { 2 } else { 4 };
    }
    let flags = u8::try_from(id)
        .ok()
        .and_then(|id| rules.overlay_registry().flags(id));
    match flags {
        Some(flags) if flags.wall => 1,
        Some(flags) if flags.crate_type => 3,
        _ if bridge => 2,
        _ => 4,
    }
}

/// A cell's radiation level (`RadiationState::cell_level`, `CellClass+0x128`),
/// truncated like the raw `MapState.radiation`.
fn radiation_level(sim: &Simulation, rx: u16, ry: u16) -> u32 {
    let level = sim.radiation().cell_level((rx, ry));
    if level.is_finite() && level > 0.0 {
        level as u32
    } else {
        0
    }
}

/// The gate property name of the setup's speed type.
fn passable_property(speed: SpeedType) -> Option<i32> {
    let name = match speed {
        SpeedType::Foot => "Passable.Foot",
        SpeedType::Track => "Passable.Track",
        SpeedType::Wheel => "Passable.Wheel",
        SpeedType::Hover => "Passable.Hover",
        SpeedType::Winged => "Passable.Winged",
        SpeedType::Float => "Passable.Float",
        SpeedType::Amphibious => "Passable.Amphibious",
        SpeedType::FloatBeach => "Passable.FloatBeach",
        SpeedType::Invalid => return None,
    };
    property_id(name)
}

/// One gate read by property id (the layer already knows the cell is in
/// sight and names the same name `read` would).
fn read_in(view: &ClientView<'_>, reference: i64, prop: i32) -> Option<i64> {
    match client_reads::get(view, reference, prop) {
        Ok((value, vera20k_wasm_ext::Status::Ok)) => Some(value),
        _ => None,
    }
}

fn image8(setup: SpatialCameraSetup, data: Vec<u8>) -> proto::ImageData {
    let (x, y) = setup.screen();
    debug_assert_eq!(data.len(), x as usize * y as usize);
    proto::ImageData {
        bits_per_pixel: 8,
        size: Some(proto::Size2D { x, y }),
        data,
    }
}

fn image32(setup: SpatialCameraSetup, values: &[u32]) -> proto::ImageData {
    let (x, y) = setup.screen();
    debug_assert_eq!(values.len(), x as usize * y as usize);
    proto::ImageData {
        bits_per_pixel: 32,
        size: Some(proto::Size2D { x, y }),
        data: values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::{Reader, fixture, seat_view};
    use vera20k_core::sim::seat_camera::DEFAULT_TACTICAL_SIZE;

    fn setup(width: u32, height: u32) -> SpatialCameraSetup {
        SpatialCameraSetup::new((width, height), (64, 64), DEFAULT_TACTICAL_SIZE)
            .expect("a checked test setup")
    }

    fn value32(image: &proto::ImageData, index: usize) -> u32 {
        let start = index * 4;
        u32::from_le_bytes([
            image.data[start],
            image.data[start + 1],
            image.data[start + 2],
            image.data[start + 3],
        ])
    }

    /// Every bin's public terrain value is the sampled cell's, and the gated
    /// layers are 0 outside current sight: the layer form of the read gate's
    /// cell rule (RFC 0002 section 6, `gate_consistency_test`).
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn screen_layers_follow_the_sampled_cell_and_the_gate() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            fixture::run(&mut scenario, 1);
            let reader = Reader::Seat(0);
            let view = seat_view(&scenario, reader);
            let camera = SeatCamera::default();
            let mut cache = SpatialCache::default();
            let layers = cache.screen_layers(&scenario, &view, &camera, setup(8, 8), None, &[]);
            let sampler = cache.sampler.as_ref().expect("the sampler is built");
            assert_eq!(sampler.len(), 64);
            let terrain = scenario.sim().resolved_terrain().expect("the map loads");
            let height = layers.height_map.as_ref().expect("height_map");
            let land = layers.land_type.as_ref().expect("land_type");
            let buildable = layers.buildable.as_ref().expect("buildable");
            let visibility = layers.visibility_map.as_ref().expect("visibility");
            let resources = layers.resources.as_ref().expect("resources");
            let overlay = layers.overlay.as_ref().expect("overlay");
            let radiation = layers.radiation.as_ref().expect("radiation");
            let pathable = layers.pathable.as_ref().expect("pathable");
            for (index, cell) in sampler.cells().iter().enumerate() {
                let Some((rx, ry)) = *cell else {
                    for image in [height, land, visibility, overlay, pathable] {
                        assert_eq!(image.data[index], 0, "an off-map bin is 0");
                    }
                    assert_eq!(value32(resources, index), 0);
                    assert_eq!(value32(radiation, index), 0);
                    continue;
                };
                let sampled = terrain.cell(rx, ry).expect("a sampled cell is on the map");
                assert_eq!(height.data[index], sampled.level);
                assert_eq!(land.data[index], sampled.land_type);
                assert_eq!(buildable.data[index], u8::from(!sampled.base_build_blocked));
                let in_sight = client_reads::cell_in_sight(&view, rx, ry);
                let explored = read(&view, client_cell_ref(rx, ry), "Revealed")
                    .is_some_and(|value| value != 0);
                assert_eq!(
                    visibility.data[index],
                    if in_sight {
                        2
                    } else if explored {
                        1
                    } else {
                        0
                    }
                );
                if !in_sight {
                    assert_eq!(value32(resources, index), 0);
                    assert_eq!(overlay.data[index], 0);
                    assert_eq!(value32(radiation, index), 0);
                    assert_eq!(pathable.data[index], 0);
                }
            }
        });
    }

    /// The effects layer paints real gap cover, which `cell_in_sight` hides:
    /// `apply_gap_generators_for_test` runs the production gap owner, so the
    /// seat's per-viewer plane (the one `MapState.gap_cover` reads) carries
    /// `FLAG_GAP_COVERED`, the raw effects reader reports those cells, and
    /// the layer must keep them despite the sight gate.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn the_effects_layer_paints_real_gap_cover() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            fixture::run(&mut scenario, 1);
            let houses: Vec<_> = scenario.sim().houses().order().to_vec();
            let house = houses[0];
            let enemy = houses[1];
            // Cover around the enemy base: those cells are outside the
            // seat's own sight, so the hostile gap conceals them (a cell the
            // seat currently sees carries only the hostile-presence flag).
            let (_, enemy_base) =
                vera20k_core::sim::seat_camera::opening_view(scenario.sim(), enemy)
                    .expect("the enemy has an opening view");
            scenario
                .runtime
                .simulation
                .apply_gap_generators_for_test(&[(enemy, enemy_base.0, enemy_base.1, 6)]);
            let terrain = scenario.sim().resolved_terrain().expect("the map loads");
            let covered = terrain
                .iter()
                .map(|cell| (cell.rx, cell.ry))
                .find(|&(rx, ry)| scenario.sim().fog().is_cell_gap_covered(house, rx, ry))
                .expect("the enemy gap covers cells for the seat");

            let effects = crate::raw::effects::effects(&scenario, Reader::Seat(0));
            let gap_cells: Vec<(u16, u16)> = effects
                .iter()
                .filter(|effect| effect.kind == proto::EffectKind::GapGenerator as i32)
                .flat_map(|effect| effect.cells.iter())
                .filter_map(|cell| Some((u16::try_from(cell.x).ok()?, u16::try_from(cell.y).ok()?)))
                .collect();
            assert!(
                gap_cells.contains(&covered),
                "the raw effects reader reports the covered cell"
            );

            let view = seat_view(&scenario, Reader::Seat(0));
            assert!(
                !client_reads::cell_in_sight(&view, covered.0, covered.1),
                "gap cover is not current sight"
            );
            // Look at the enemy base, where the cover lies; every bin whose
            // sampled cell the seat's gap plane conceals must carry the kind.
            let camera = SeatCamera::opening(
                scenario.sim(),
                enemy,
                vera20k_core::sim::seat_camera::CameraView::stock(),
                scenario.sim().playfield_bounds(),
            );
            let mut cache = SpatialCache::default();
            let layers =
                cache.screen_layers(&scenario, &view, &camera, setup(8, 8), None, &effects);
            let sampler = cache.sampler.as_ref().expect("the sampler is built");
            let painted = layers.effects.as_ref().expect("effects");
            let mut painted_bins = 0;
            for (index, cell) in sampler.cells().iter().enumerate() {
                let Some((rx, ry)) = *cell else {
                    continue;
                };
                if scenario.sim().fog().is_cell_gap_covered(house, rx, ry) {
                    assert!(
                        !client_reads::cell_in_sight(&view, rx, ry),
                        "a covered bin is not in current sight"
                    );
                    assert_eq!(
                        painted.data[index],
                        proto::EffectKind::GapGenerator as u8,
                        "covered bin {index} is painted"
                    );
                    painted_bins += 1;
                }
            }
            assert!(painted_bins > 0, "a bin samples real gap cover");
        });
    }

    /// A live terrain write with the camera still must reach the layers: the
    /// cache key moves (the production level writer bumps `cell_revision`), so
    /// the sampled cells and terrain bytes are rebuilt and the height layer
    /// shows the new level.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_terrain_write_with_a_still_camera_changes_the_layers() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            fixture::run(&mut scenario, 1);
            let reader = Reader::Seat(0);
            let camera = SeatCamera::opening(
                scenario.sim(),
                scenario.sim().houses().order()[0],
                vera20k_core::sim::seat_camera::CameraView::stock(),
                scenario.sim().playfield_bounds(),
            );
            let mut cache = SpatialCache::default();
            let before = {
                let view = seat_view(&scenario, reader);
                cache.screen_layers(&scenario, &view, &camera, setup(8, 8), None, &[])
            };
            let sampler = cache.sampler.as_ref().expect("the sampler is built");
            // The first bin that names a real cell.
            let (bin, (rx, ry)) = sampler
                .cells()
                .iter()
                .enumerate()
                .find_map(|(index, cell)| cell.map(|cell| (index, cell)))
                .expect("the opening view names a cell");
            let level = scenario
                .sim()
                .resolved_terrain()
                .and_then(|terrain| terrain.cell(rx, ry))
                .map_or(0, |cell| cell.level);
            let new_level = level.wrapping_add(3);
            scenario
                .runtime
                .simulation
                .set_terrain_cell_level_for_test(rx, ry, new_level);
            let after = {
                let view = seat_view(&scenario, reader);
                cache.screen_layers(&scenario, &view, &camera, setup(8, 8), None, &[])
            };
            let rebuilt = cache.sampler.as_ref().expect("the sampler is rebuilt");
            let height = after.height_map.as_ref().expect("height_map");
            let mut checked = 0;
            for (index, cell) in rebuilt.cells().iter().enumerate() {
                if *cell == Some((rx, ry)) {
                    assert_eq!(height.data[index], new_level);
                    checked += 1;
                }
            }
            assert!(checked > 0, "a bin still samples the written cell");
            let before_height = before.height_map.as_ref().expect("height_map");
            assert_ne!(
                (bin, before_height.data[bin]),
                (bin, new_level),
                "the cache did not serve the pre-write level"
            );
        });
    }

    /// The cached bin → cell map survives a repeat observation and is rebuilt
    /// after the camera moves: the inverse is not re-run per layer or per
    /// unchanged frame.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn screen_layers_cache_the_sampling_across_unchanged_frames() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            fixture::run(&mut scenario, 1);
            let reader = Reader::Seat(0);
            let view = seat_view(&scenario, reader);
            let mut camera = SeatCamera::default();
            let mut cache = SpatialCache::default();
            cache.screen_layers(&scenario, &view, &camera, setup(8, 8), None, &[]);
            let first = cache.sampler.clone().expect("a sampler");
            cache.screen_layers(&scenario, &view, &camera, setup(8, 8), None, &[]);
            assert_eq!(
                cache.sampler.as_ref(),
                Some(&first),
                "the sampler is reused"
            );
            camera.set_position((camera.world_origin().0 + 128.0, camera.world_origin().1));
            cache.screen_layers(&scenario, &view, &camera, setup(8, 8), None, &[]);
            assert_ne!(
                cache.sampler.as_ref(),
                Some(&first),
                "a camera move resamples the bins"
            );
        });
    }

    /// With a building armed, every in-sight bin answers `Placeable` (1 or
    /// 2), and every other bin is 0: the placement layer follows the screen's
    /// own placement owner and the seat's sight.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn the_placement_layer_reads_the_armed_building_in_sight_only() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            fixture::run(&mut scenario, 1);
            let reader = Reader::Seat(0);
            let view = seat_view(&scenario, reader);
            let house = scenario.sim().houses().order()[0];
            let camera = SeatCamera::opening(
                scenario.sim(),
                house,
                vera20k_core::sim::seat_camera::CameraView::stock(),
                scenario.sim().playfield_bounds(),
            );
            let mut cache = SpatialCache::default();
            let armed = scenario
                .sim()
                .interner()
                .get("GAPOWR")
                .expect("the rules intern GAPOWR");
            let layers =
                cache.screen_layers(&scenario, &view, &camera, setup(8, 8), Some(armed), &[]);
            let placement = layers.placement.as_ref().expect("placement");
            let sampler = cache.sampler.as_ref().expect("the sampler is built");
            // The resolved-type read answers exactly the gate's own
            // `Placeable` for the same cell.
            let rules = &scenario.runtime.resources.rules;
            let object = rules.object("GAPOWR").expect("the rules hold GAPOWR");
            let handle = rules.type_handle(&object.id).expect("a type handle").0;
            if let Some(cell) = sampler.cells().iter().flatten().copied().next() {
                assert_eq!(
                    client_reads::placeable_object(&view, cell.0, cell.1, object),
                    client_reads::placeable(&view, cell.0, cell.1, handle)
                );
            }
            let mut in_sight = 0;
            for (index, cell) in sampler.cells().iter().enumerate() {
                let Some((rx, ry)) = *cell else {
                    assert_eq!(placement.data[index], 0);
                    continue;
                };
                if client_reads::cell_in_sight(&view, rx, ry) {
                    in_sight += 1;
                    assert!(
                        matches!(placement.data[index], 1 | 2),
                        "an in-sight bin answers Placeable"
                    );
                } else {
                    assert_eq!(placement.data[index], 0);
                }
            }
            assert!(in_sight > 0, "the seat sees its own base");
        });
    }
}
