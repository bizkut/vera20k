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
//!
//! The object bundles (ground, bridge deck, air) draw the seat's raw units,
//! the list the gate already built for `ObservationRaw.units`, at their
//! screen anchors in one pass over those units; building foundations fill
//! the ground bins no anchor won ([`object_bundles`]).

use std::collections::{BTreeMap, HashMap, HashSet};

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::map::entities::EntityCategory;
use vera20k_core::rules::locomotor_type::SpeedType;
use vera20k_core::rules::object_type::ObjectCategory;
use vera20k_core::rules::ruleset::RuleSet;
use vera20k_core::sim::ext_modules::client_cell_ref;
use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::movement::locomotor::MovementLayer;
use vera20k_core::sim::seat_camera::SeatCamera;
use vera20k_core::sim::seat_pick;
use vera20k_core::sim::seat_spatial::{ScreenSampler, SpatialCameraSetup, SpatialProjection};
use vera20k_core::sim::visual_position;
use vera20k_core::sim::world::Simulation;
use vera20k_core::sim::world::display_layers::DisplayLayer;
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
        selected: &[u64],
        units: &[proto::Unit],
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
        dynamic_layers(
            scenario,
            view,
            sim,
            camera,
            sampler,
            terrain_bytes,
            armed,
            effects,
            selected,
            units,
        )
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
    camera: &SeatCamera,
    sampler: &ScreenSampler,
    terrain_bytes: &TerrainBytes,
    armed: Option<InternedId>,
    effects: &[proto::Effect],
    selected: &[u64],
    units: &[proto::Unit],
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
    let [ground_objects, bridge_objects, air_objects] =
        object_bundles(scenario, camera, sampler, units, selected);

    proto::SpatialScreenLayers {
        height_map: Some(image8(setup.screen(), terrain_bytes.height.clone())),
        visibility_map: Some(image8(setup.screen(), visibility)),
        land_type: Some(image8(setup.screen(), terrain_bytes.land_type.clone())),
        resources: Some(image32(setup.screen(), &resources)),
        overlay: Some(image8(setup.screen(), overlay)),
        radiation: Some(image32(setup.screen(), &radiation)),
        effects: Some(image8(setup.screen(), effects)),
        buildable: Some(image8(setup.screen(), terrain_bytes.buildable.clone())),
        pathable: Some(image8(setup.screen(), pathable)),
        placement: Some(image8(setup.screen(), placement)),
        ground_objects: Some(ground_objects),
        bridge_objects: Some(bridge_objects),
        air_objects: Some(air_objects),
    }
}

/// The bundles' order in [`object_bundles`]' answer.
const GROUND: usize = 0;
const BRIDGE: usize = 1;
const AIR: usize = 2;

/// One drawn object's layer values, resolved once from its raw unit. Each is
/// the raw unit's own gated field, so a layer never shows what
/// `ObservationRaw.units` does not; 0 is none (or not readable).
#[derive(Debug, Clone, Copy, Default)]
struct ObjectValues {
    /// The rules' type handle + 1 (the worn type for a disguise).
    unit_type: u32,
    /// The owner's house index + 1 (the worn house for a disguise).
    player_id: u8,
    player_relative: u8,
    unit_category: u8,
    hit_points: u32,
    /// `HealthPercent`, 0 to 100.
    hit_points_ratio: u8,
    /// Own objects: 1 rookie, 2 veteran, 3 elite.
    rank: u8,
    /// Own objects: 1 iron curtain, 2 EMP, 3 berserk, the first that holds.
    timed_state: u8,
    selected: u8,
    /// Own objects only (the gate's `Cloaked` is `own`).
    cloaked: u8,
    /// Own buildings: 0 to 100.
    build_progress: u8,
    /// Buildings: the working animation (`Animating`).
    active: u8,
    /// Own buildings: on-line (`Online`).
    powered: u8,
}

impl ObjectValues {
    fn of(unit: &proto::Unit, rules: &RuleSet, selected: bool) -> Self {
        let byte = |value: i32| value.clamp(0, i32::from(u8::MAX)) as u8;
        let ticking = |frames: Option<i32>| frames.is_some_and(|frames| frames > 0);
        Self {
            unit_type: rules
                .type_handle(&unit.unit_type)
                .map_or(0, |handle| handle.0 + 1),
            player_id: u8::try_from(unit.owner.saturating_add(1)).unwrap_or(u8::MAX),
            player_relative: byte(unit.alliance),
            unit_category: byte(unit.category),
            hit_points: unit.health.map_or(0, |health| health.max(0) as u32),
            hit_points_ratio: unit.health_percent.map_or(0, byte),
            rank: unit.rank.map_or(0, |rank| byte(rank.saturating_add(1))),
            timed_state: if ticking(unit.iron_curtain_frames) {
                1
            } else if ticking(unit.emp_frames) {
                2
            } else if ticking(unit.berserk_frames) {
                3
            } else {
                0
            },
            selected: u8::from(selected),
            cloaked: u8::from(unit.cloaked == Some(true)),
            build_progress: unit
                .build_progress
                .map_or(0, |progress| byte(progress.min(100))),
            active: u8::from(unit.animating == Some(true)),
            powered: u8::from(unit.online == Some(true)),
        }
    }
}

/// The object a bundle's bin shows: its pick score, tag and drawn index.
#[derive(Debug, Clone, Copy)]
struct Winner {
    score: i32,
    tag: u64,
    object: usize,
}

/// One bundle's bins: the object each shows and the anchors each holds.
struct BundleBins {
    winners: Vec<Option<Winner>>,
    density: Vec<u8>,
}

impl BundleBins {
    fn new(len: usize) -> Self {
        Self {
            winners: vec![None; len],
            density: vec![0; len],
        }
    }
}

/// The object layers (RFC 0002 section 11): ground, bridge deck and air, in
/// that order. The objects are exactly the seat's raw units (`units`, read
/// through the gate), minus those not drawn: in limbo, carried, or
/// underground. Each object's bundle is its display layer
/// (`Simulation::entity_display_layer`, the `In_Which_Layer` owner): air and
/// top are air; ground and surface are the bridge deck when the object
/// stands on one (`on_bridge`), else ground. Its anchor
/// (`visual_position::screen_position`, the pick's) falls in one bin
/// (`SpatialProjection::screen_world_point_bin`); where several anchors of a
/// bundle share a bin, the lowest pick score (`seat_pick::pick_distance` to
/// the bin's sample point) wins, and an equal score goes to the lower tag.
/// A ground bin no anchor won shows the readable building whose footprint
/// (the occupancy list's building) holds the bin's sampled cell, as the
/// pick's cell fallback follows its anchor pass. Density counts anchors only.
fn object_bundles(
    scenario: &HeadlessScenario,
    camera: &SeatCamera,
    sampler: &ScreenSampler,
    units: &[proto::Unit],
    selected: &[u64],
) -> [proto::SpatialObjectBundle; 3] {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let setup = sampler.setup();
    let projection = SpatialProjection::new(setup, camera);
    let width = setup.screen().0 as usize;
    let selected: HashSet<u64> = selected.iter().copied().collect();
    let mut objects: Vec<ObjectValues> = Vec::new();
    let mut buildings: HashMap<u64, usize> = HashMap::new();
    let mut bins: [BundleBins; 3] = std::array::from_fn(|_| BundleBins::new(sampler.len()));
    for unit in units {
        let Some(entity) = sim.entities().get(unit.tag) else {
            continue;
        };
        // Off the map: in a factory, a transport or a launcher (limbo), or
        // carried.
        if entity.in_limbo() || entity.passenger_role().is_inside_transport() {
            continue;
        }
        let bundle = match sim.entity_display_layer(unit.tag, rules) {
            Some(DisplayLayer::AIR | DisplayLayer::TOP) => AIR,
            Some(DisplayLayer::GROUND | DisplayLayer::SURFACE) if entity.on_bridge() => BRIDGE,
            Some(DisplayLayer::GROUND | DisplayLayer::SURFACE) => GROUND,
            // Underground (a tunnelling unit between cells), or no layer.
            _ => continue,
        };
        let object = objects.len();
        objects.push(ObjectValues::of(unit, rules, selected.contains(&unit.tag)));
        if entity.category() == EntityCategory::Structure {
            buildings.insert(unit.tag, object);
        }
        let (x, y) = visual_position::screen_position(entity);
        let Some((i, j)) = projection.screen_world_point_bin(x, y) else {
            continue;
        };
        let Some((sample_x, sample_y)) = projection.screen_bin_world_sample(i, j) else {
            continue;
        };
        let score = seat_pick::pick_distance(x - sample_x, y - sample_y);
        let bin = i as usize * width + j as usize;
        let bins = &mut bins[bundle];
        bins.density[bin] = bins.density[bin].saturating_add(1);
        if bins.winners[bin].is_none_or(|best| (score, unit.tag) < (best.score, best.tag)) {
            bins.winners[bin] = Some(Winner {
                score,
                tag: unit.tag,
                object,
            });
        }
    }
    if !buildings.is_empty() {
        let occupancy = sim.occupancy();
        let ground = &mut bins[GROUND];
        for (winner, cell) in ground.winners.iter_mut().zip(sampler.cells()) {
            if winner.is_some() {
                continue;
            }
            let Some((rx, ry)) = *cell else {
                continue;
            };
            if let Some(id) = occupancy.first_building_on_layer(rx, ry, MovementLayer::Ground)
                && let Some(&object) = buildings.get(&id)
            {
                *winner = Some(Winner {
                    score: i32::MAX,
                    tag: id,
                    object,
                });
            }
        }
    }
    let [ground, bridge, air] = bins;
    [
        bundle_images(setup, &objects, ground, true),
        bundle_images(setup, &objects, bridge, false),
        bundle_images(setup, &objects, air, false),
    ]
}

/// One bundle's images from its winners. `ground` adds the building layers
/// only the ground bundle carries.
fn bundle_images(
    setup: SpatialCameraSetup,
    objects: &[ObjectValues],
    bins: BundleBins,
    ground: bool,
) -> proto::SpatialObjectBundle {
    let len = bins.winners.len();
    let mut unit_type = Vec::with_capacity(len);
    let mut player_id = Vec::with_capacity(len);
    let mut player_relative = Vec::with_capacity(len);
    let mut unit_category = Vec::with_capacity(len);
    let mut hit_points = Vec::with_capacity(len);
    let mut hit_points_ratio = Vec::with_capacity(len);
    let mut rank = Vec::with_capacity(len);
    let mut timed_state = Vec::with_capacity(len);
    let mut selected = Vec::with_capacity(len);
    let mut cloaked = Vec::with_capacity(len);
    let building = if ground { len } else { 0 };
    let mut build_progress = Vec::with_capacity(building);
    let mut active = Vec::with_capacity(building);
    let mut powered = Vec::with_capacity(building);
    for winner in &bins.winners {
        let values = winner.map_or_else(ObjectValues::default, |winner| objects[winner.object]);
        unit_type.push(values.unit_type);
        player_id.push(values.player_id);
        player_relative.push(values.player_relative);
        unit_category.push(values.unit_category);
        hit_points.push(values.hit_points);
        hit_points_ratio.push(values.hit_points_ratio);
        rank.push(values.rank);
        timed_state.push(values.timed_state);
        selected.push(values.selected);
        cloaked.push(values.cloaked);
        if ground {
            build_progress.push(values.build_progress);
            active.push(values.active);
            powered.push(values.powered);
        }
    }
    proto::SpatialObjectBundle {
        unit_type: Some(image32(setup.screen(), &unit_type)),
        player_id: Some(image8(setup.screen(), player_id)),
        player_relative: Some(image8(setup.screen(), player_relative)),
        unit_category: Some(image8(setup.screen(), unit_category)),
        unit_hit_points: Some(image32(setup.screen(), &hit_points)),
        unit_hit_points_ratio: Some(image8(setup.screen(), hit_points_ratio)),
        rank: Some(image8(setup.screen(), rank)),
        timed_state: Some(image8(setup.screen(), timed_state)),
        selected: Some(image8(setup.screen(), selected)),
        cloaked: Some(image8(setup.screen(), cloaked)),
        unit_density: Some(image8(setup.screen(), bins.density)),
        build_progress: ground.then(|| image8(setup.screen(), build_progress)),
        active: ground.then(|| image8(setup.screen(), active)),
        powered: ground.then(|| image8(setup.screen(), powered)),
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
pub(super) fn passable_property(speed: SpeedType) -> Option<i32> {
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
pub(super) fn read_in(view: &ClientView<'_>, reference: i64, prop: i32) -> Option<i64> {
    match client_reads::get(view, reference, prop) {
        Ok((value, vera20k_wasm_ext::Status::Ok)) => Some(value),
        _ => None,
    }
}

/// An 8-bit layer of `size` layer pixels, row-major.
pub(super) fn image8(size: (u32, u32), data: Vec<u8>) -> proto::ImageData {
    let (x, y) = size;
    debug_assert_eq!(data.len(), x as usize * y as usize);
    proto::ImageData {
        bits_per_pixel: 8,
        size: Some(proto::Size2D { x, y }),
        data,
    }
}

/// A 32-bit layer of `size` layer pixels, row-major, little-endian.
pub(super) fn image32(size: (u32, u32), values: &[u32]) -> proto::ImageData {
    let (x, y) = size;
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
            let layers =
                cache.screen_layers(&scenario, &view, &camera, setup(8, 8), None, &[], &[], &[]);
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
            let layers = cache.screen_layers(
                &scenario,
                &view,
                &camera,
                setup(8, 8),
                None,
                &effects,
                &[],
                &[],
            );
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
            // The first observation builds the cache the write must invalidate.
            {
                let view = seat_view(&scenario, reader);
                cache.screen_layers(&scenario, &view, &camera, setup(8, 8), None, &[], &[], &[]);
            }
            let sampler = cache.sampler.as_ref().expect("the sampler is built");
            // The first bin that names a real cell.
            let (_, (rx, ry)) = sampler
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
                cache.screen_layers(&scenario, &view, &camera, setup(8, 8), None, &[], &[], &[])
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
            cache.screen_layers(&scenario, &view, &camera, setup(8, 8), None, &[], &[], &[]);
            let first = cache.sampler.clone().expect("a sampler");
            cache.screen_layers(&scenario, &view, &camera, setup(8, 8), None, &[], &[], &[]);
            assert_eq!(
                cache.sampler.as_ref(),
                Some(&first),
                "the sampler is reused"
            );
            camera.set_position((camera.world_origin().0 + 128.0, camera.world_origin().1));
            cache.screen_layers(&scenario, &view, &camera, setup(8, 8), None, &[], &[], &[]);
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
            let layers = cache.screen_layers(
                &scenario,
                &view,
                &camera,
                setup(8, 8),
                Some(armed),
                &[],
                &[],
                &[],
            );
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

    /// The Alamo one frame in, the camera on the seat's base, for the object
    /// layers. Spawns keep two cells from each other and from every object
    /// already on the map, so each anchor has its bin to itself.
    struct ObjectScene {
        scenario: HeadlessScenario,
        camera: SeatCamera,
        seat: InternedId,
        enemy: InternedId,
        base: (u16, u16),
        spawned: Vec<(u16, u16)>,
    }

    const OBJECT_GRID: u32 = 64;

    impl ObjectScene {
        fn new() -> Self {
            let mut scenario = fixture::alamo();
            fixture::run(&mut scenario, 1);
            let houses: Vec<_> = scenario.sim().houses().order().to_vec();
            let (seat, enemy) = (houses[0], houses[1]);
            let (_, base) = vera20k_core::sim::seat_camera::opening_view(scenario.sim(), seat)
                .expect("the seat has an opening view");
            let camera = SeatCamera::opening(
                scenario.sim(),
                seat,
                vera20k_core::sim::seat_camera::CameraView::stock(),
                scenario.sim().playfield_bounds(),
            );
            Self {
                scenario,
                camera,
                seat,
                enemy,
                base,
                spawned: Vec::new(),
            }
        }

        fn setup(&self) -> SpatialCameraSetup {
            setup(OBJECT_GRID, OBJECT_GRID)
        }

        /// Spawn `kind` for `house` on the nearest free cell around the base
        /// whose anchor is on the screen.
        fn spawn(&mut self, kind: &str, house: InternedId) -> u64 {
            for radius in 2..10i32 {
                for dy in -radius..=radius {
                    for dx in -radius..=radius {
                        if dx.abs().max(dy.abs()) != radius {
                            continue;
                        }
                        let (Ok(x), Ok(y)) = (
                            u16::try_from(i32::from(self.base.0) + dx),
                            u16::try_from(i32::from(self.base.1) + dy),
                        ) else {
                            continue;
                        };
                        let near = |(cx, cy): (u16, u16)| {
                            (i32::from(cx) - i32::from(x))
                                .abs()
                                .max((i32::from(cy) - i32::from(y)).abs())
                                < 2
                        };
                        let sim = self.scenario.sim();
                        if self.spawned.iter().copied().any(near)
                            || sim
                                .entities()
                                .values()
                                .any(|entity| near((entity.position.rx(), entity.position.ry())))
                        {
                            continue;
                        }
                        let runtime = &mut self.scenario.runtime;
                        let Some(tag) = runtime.simulation.spawn_object(
                            kind,
                            house,
                            x,
                            y,
                            0,
                            &runtime.resources.rules,
                        ) else {
                            continue;
                        };
                        self.spawned.push((x, y));
                        if self.bin(tag).is_some() {
                            return tag;
                        }
                    }
                }
            }
            panic!("no free cell on the screen for {kind}");
        }

        fn entity_mut(&mut self, tag: u64) -> &mut vera20k_core::sim::game_entity::GameEntity {
            self.scenario
                .runtime
                .simulation
                .entity_mut_for_test(tag)
                .expect("a spawned object")
        }

        fn projection(&self) -> SpatialProjection {
            SpatialProjection::new(self.setup(), &self.camera)
        }

        /// The layer index of the bin `tag`'s anchor falls in.
        fn bin(&self, tag: u64) -> Option<usize> {
            let entity = self.scenario.sim().entities().get(tag)?;
            let (x, y) = visual_position::screen_position(entity);
            let (i, j) = self.projection().screen_world_point_bin(x, y)?;
            Some(i as usize * OBJECT_GRID as usize + j as usize)
        }

        /// The pick score of `tag`'s anchor in bin `bin`.
        fn score(&self, tag: u64, bin: usize) -> i32 {
            let entity = self.scenario.sim().entities().get(tag).expect("an object");
            let (x, y) = visual_position::screen_position(entity);
            let (i, j) = (bin / OBJECT_GRID as usize, bin % OBJECT_GRID as usize);
            let (sx, sy) = self
                .projection()
                .screen_bin_world_sample(i as u32, j as u32)
                .expect("a bin on the grid");
            seat_pick::pick_distance(x - sx, y - sy)
        }

        /// The layer value of type `kind`: its rules handle + 1.
        fn type_value(&self, kind: &str) -> u32 {
            self.scenario
                .runtime
                .resources
                .rules
                .type_handle(kind)
                .unwrap_or_else(|| panic!("the rules hold {kind}"))
                .0
                + 1
        }

        /// The seat's layers beside its raw units and the sampled cells.
        fn layers(
            &self,
            selected: &[u64],
        ) -> (
            proto::SpatialScreenLayers,
            Vec<proto::Unit>,
            Vec<Option<(u16, u16)>>,
        ) {
            let frame = crate::raw::start::cell_frame(&self.scenario);
            let (_, raw) =
                crate::raw::observe::observe(&self.scenario, Reader::Seat(0), frame, false);
            let view = seat_view(&self.scenario, Reader::Seat(0));
            let mut cache = SpatialCache::default();
            let layers = cache.screen_layers(
                &self.scenario,
                &view,
                &self.camera,
                self.setup(),
                None,
                &[],
                selected,
                &raw.units,
            );
            let cells = cache
                .sampler
                .expect("the sampler is built")
                .cells()
                .to_vec();
            (layers, raw.units, cells)
        }
    }

    fn bundles(layers: &proto::SpatialScreenLayers) -> [&proto::SpatialObjectBundle; 3] {
        [
            layers.ground_objects.as_ref().expect("ground_objects"),
            layers.bridge_objects.as_ref().expect("bridge_objects"),
            layers.air_objects.as_ref().expect("air_objects"),
        ]
    }

    fn unit_type_at(bundle: &proto::SpatialObjectBundle, bin: usize) -> u32 {
        value32(bundle.unit_type.as_ref().expect("unit_type"), bin)
    }

    fn byte_at(image: &Option<proto::ImageData>, bin: usize) -> u8 {
        image.as_ref().expect("a layer").data[bin]
    }

    /// The bundles draw exactly the seat's raw units: an enemy under shroud
    /// is not drawn although the whole map holds it, and a disguised enemy
    /// shows as the type and house it wears, as `ObservationRaw` reports it.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn the_object_layers_draw_exactly_the_seats_raw_units() {
        fixture::on_game_stack(|| {
            let mut scene = ObjectScene::new();
            let spy = scene.spawn("SPY", scene.enemy);
            let worn = scene.scenario.sim().interner().get("E1").expect("E1");
            let seat = scene.seat;
            scene
                .entity_mut(spy)
                .seldom
                .disguise
                .get_or_insert_with(|| vera20k_core::sim::cloak_disguise::DisguiseRuntime::new(0))
                .acquire(0, Some(worn), Some(seat));
            let (layers, units, _) = scene.layers(&[]);
            let raw_spy = units
                .iter()
                .find(|unit| unit.tag == spy)
                .expect("the seat sees the spy near its base");
            assert_eq!(raw_spy.unit_type, "E1", "the raw unit wears the disguise");
            assert_eq!(raw_spy.owner, 0, "and the seat's house");
            let bin = scene.bin(spy).expect("the spy is on the screen");
            let [ground, bridge, air] = bundles(&layers);
            assert_eq!(unit_type_at(ground, bin), scene.type_value("E1"));
            assert_eq!(byte_at(&ground.player_id, bin), 1);
            assert_eq!(
                byte_at(&ground.player_relative, bin),
                raw_spy.alliance as u8
            );
            assert_eq!(
                byte_at(&ground.unit_category, bin),
                proto::UnitCategory::Infantry as u8
            );
            // Every drawn bin names a raw unit of that type.
            let raw_types: HashSet<u32> = units
                .iter()
                .map(|unit| scene.type_value(&unit.unit_type))
                .collect();
            for bundle in [ground, bridge, air] {
                for index in 0..(OBJECT_GRID * OBJECT_GRID) as usize {
                    let value = unit_type_at(bundle, index);
                    assert!(value == 0 || raw_types.contains(&value), "bin {index}");
                }
            }

            // Over the enemy's base, under the seat's shroud: the whole map
            // holds the enemy's objects there, the seat reads none of them,
            // and no bundle draws them.
            scene.camera = SeatCamera::opening(
                scene.scenario.sim(),
                scene.enemy,
                vera20k_core::sim::seat_camera::CameraView::stock(),
                scene.scenario.sim().playfield_bounds(),
            );
            let (layers, units, _) = scene.layers(&[]);
            let enemy = scene.enemy;
            let hidden: Vec<u64> = scene
                .scenario
                .sim()
                .entities()
                .values()
                .filter(|entity| entity.owner() == enemy && !entity.in_limbo())
                .map(|entity| entity.stable_id())
                .filter(|&tag| scene.bin(tag).is_some())
                .collect();
            assert!(!hidden.is_empty(), "the enemy's base is on the screen");
            for &tag in &hidden {
                assert!(
                    units.iter().all(|unit| unit.tag != tag),
                    "the seat does not read {tag}"
                );
                let bin = scene.bin(tag).expect("on the screen");
                for bundle in bundles(&layers) {
                    assert_eq!(unit_type_at(bundle, bin), 0, "{tag} is not drawn");
                    assert_eq!(byte_at(&bundle.unit_density, bin), 0);
                }
            }
        });
    }

    /// `selected` marks the seat's selection and `cloaked` the seat's own
    /// cloaked object, each in its own bin only.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn selected_and_own_cloaked_objects_mark_their_bins() {
        fixture::on_game_stack(|| {
            let mut scene = ObjectScene::new();
            let seat = scene.seat;
            let chosen = scene.spawn("MTNK", seat);
            let hidden = scene.spawn("MTNK", seat);
            let mut cloak = vera20k_core::sim::cloak_disguise::CloakRuntime::new(0);
            cloak.set_state_for_test(2);
            scene
                .entity_mut(hidden)
                .set_cloak_for_test(Some(Box::new(cloak)));
            let (layers, units, _) = scene.layers(&[chosen]);
            let raw = |tag: u64| units.iter().find(|unit| unit.tag == tag).expect("own");
            assert_eq!(raw(hidden).cloaked, Some(true));
            assert_eq!(raw(chosen).cloaked, Some(false));
            let ground = bundles(&layers)[GROUND];
            let (chosen_bin, hidden_bin) = (
                scene.bin(chosen).expect("on the screen"),
                scene.bin(hidden).expect("on the screen"),
            );
            assert_eq!(byte_at(&ground.selected, chosen_bin), 1);
            assert_eq!(byte_at(&ground.selected, hidden_bin), 0);
            assert_eq!(byte_at(&ground.cloaked, chosen_bin), 0);
            assert_eq!(byte_at(&ground.cloaked, hidden_bin), 1);
            assert_eq!(unit_type_at(ground, hidden_bin), scene.type_value("MTNK"));
        });
    }

    /// Two anchors in one bin: the lower pick score wins, even for the
    /// higher tag, and an equal score goes to the lower tag. Density counts
    /// both.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn the_nearest_anchor_wins_a_bin_and_a_tie_goes_to_the_lower_tag() {
        use vera20k_core::sim::movement::ground_pose::position_world_coord;
        fixture::on_game_stack(|| {
            let mut scene = ObjectScene::new();
            let seat = scene.seat;
            let first = scene.spawn("MTNK", seat);
            let second = scene.spawn("FV", seat);
            assert!(first < second);
            let at_first = scene
                .scenario
                .sim()
                .entities()
                .get(first)
                .expect("first")
                .position;
            scene.entity_mut(second).position = at_first;
            let bin = scene.bin(first).expect("on the screen");
            assert_eq!(scene.bin(second), Some(bin));
            assert_eq!(scene.score(first, bin), scene.score(second, bin));
            let (layers, _, _) = scene.layers(&[]);
            let ground = bundles(&layers)[GROUND];
            assert_eq!(
                unit_type_at(ground, bin),
                scene.type_value("MTNK"),
                "a tie goes to the lower tag"
            );
            assert_eq!(byte_at(&ground.unit_density, bin), 2);

            // Move the higher tag nearer the sample point, inside the bin.
            let origin = position_world_coord(&at_first);
            let nearer = [(16, 0), (-16, 0), (0, 16), (0, -16), (16, 16), (-16, -16)]
                .into_iter()
                .find(|&(dx, dy)| {
                    let mut coord = origin;
                    coord.x += dx;
                    coord.y += dy;
                    scene.entity_mut(second).position.put_location(coord);
                    scene.bin(second) == Some(bin)
                        && scene.score(second, bin) < scene.score(first, bin)
                });
            assert!(nearer.is_some(), "a nearer spot in the bin");
            let (layers, _, _) = scene.layers(&[]);
            let ground = bundles(&layers)[GROUND];
            assert_eq!(
                unit_type_at(ground, bin),
                scene.type_value("FV"),
                "the nearer anchor wins"
            );
        });
    }

    /// An object's bundle is its display layer: a landed aircraft is on the
    /// ground, a flying one in the air, and a unit on a bridge deck on the
    /// deck.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn each_object_is_drawn_in_the_bundle_of_its_display_layer() {
        use vera20k_core::sim::movement::ground_pose::position_world_coord;
        use vera20k_core::sim::world::display_layers::DisplayLayer;
        fixture::on_game_stack(|| {
            let mut scene = ObjectScene::new();
            let seat = scene.seat;
            let landed = scene.spawn("ORCA", seat);
            let flying = scene.spawn("ORCA", seat);
            let on_deck = scene.spawn("MTNK", seat);
            let mut coord = position_world_coord(
                &scene
                    .scenario
                    .sim()
                    .entities()
                    .get(flying)
                    .expect("flying")
                    .position,
            );
            coord.z += 600;
            scene.entity_mut(flying).position.put_location(coord);
            scene.entity_mut(on_deck).set_on_bridge(true);
            let rules = &scene.scenario.runtime.resources.rules;
            let sim = scene.scenario.sim();
            assert_eq!(
                sim.entity_display_layer(landed, rules),
                Some(DisplayLayer::GROUND)
            );
            assert!(matches!(
                sim.entity_display_layer(flying, rules),
                Some(DisplayLayer::AIR | DisplayLayer::TOP)
            ));
            assert_eq!(
                sim.entity_display_layer(on_deck, rules),
                Some(DisplayLayer::GROUND)
            );
            let (layers, _, _) = scene.layers(&[]);
            let all = bundles(&layers);
            for (tag, kind, expected) in [
                (landed, "ORCA", GROUND),
                (flying, "ORCA", AIR),
                (on_deck, "MTNK", BRIDGE),
            ] {
                let bin = scene.bin(tag).expect("on the screen");
                for (index, bundle) in all.iter().enumerate() {
                    let shown = unit_type_at(bundle, bin);
                    if index == expected {
                        assert_eq!(shown, scene.type_value(kind), "{tag} in bundle {index}");
                    } else {
                        assert_eq!(shown, 0, "{tag} not in bundle {index}");
                    }
                }
            }
        });
    }

    /// A building fills the ground bins whose sampled cell is in its
    /// foundation, and an anchor in such a bin wins it; density counts only
    /// anchors.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn a_foundation_fills_its_bins_and_an_anchor_wins_over_it() {
        use vera20k_core::sim::components::DriveCoord;
        fixture::on_game_stack(|| {
            let mut scene = ObjectScene::new();
            let seat = scene.seat;
            let plant = scene.spawn("GAPOWR", seat);
            let soldier = scene.spawn("E1", seat);
            let (_, _, cells) = scene.layers(&[]);
            let footprint = |scene: &ObjectScene, cell: Option<(u16, u16)>| {
                cell.is_some_and(|cell| {
                    scene
                        .scenario
                        .sim()
                        .entities()
                        .get(plant)
                        .expect("the plant")
                        .footprint_contains_cell(cell)
                })
            };
            let plant_bin = scene.bin(plant).expect("on the screen");
            // Stand the soldier in a foundation bin other than the plant's
            // own anchor bin.
            let z = vera20k_core::sim::movement::ground_pose::position_world_coord(
                &scene
                    .scenario
                    .sim()
                    .entities()
                    .get(plant)
                    .expect("plant")
                    .position,
            )
            .z;
            let mut moved = None;
            'cells: for (bin, cell) in cells.iter().enumerate() {
                if bin == plant_bin || !footprint(&scene, *cell) {
                    continue;
                }
                let (rx, ry) = cell.expect("a footprint cell");
                let coord = DriveCoord::cell(rx, ry, z);
                scene.entity_mut(soldier).position.put_location(coord);
                if let Some(soldier_bin) = scene.bin(soldier)
                    && soldier_bin != plant_bin
                    && footprint(&scene, cells[soldier_bin])
                {
                    moved = Some(soldier_bin);
                    break 'cells;
                }
            }
            let soldier_bin = moved.expect("the soldier stands in a foundation bin");
            let (layers, _, cells) = scene.layers(&[]);
            let ground = bundles(&layers)[GROUND];
            let mut filled = 0;
            for (bin, cell) in cells.iter().enumerate() {
                if bin == plant_bin || bin == soldier_bin || !footprint(&scene, *cell) {
                    continue;
                }
                assert_eq!(
                    unit_type_at(ground, bin),
                    scene.type_value("GAPOWR"),
                    "bin {bin}"
                );
                assert_eq!(
                    byte_at(&ground.unit_density, bin),
                    0,
                    "no anchor in bin {bin}"
                );
                filled += 1;
            }
            assert!(filled > 0, "the foundation covers bins beyond its anchor");
            assert_eq!(unit_type_at(ground, plant_bin), scene.type_value("GAPOWR"));
            assert_eq!(
                unit_type_at(ground, soldier_bin),
                scene.type_value("E1"),
                "the anchor wins over the foundation"
            );
            assert_eq!(byte_at(&ground.unit_density, soldier_bin), 1);
        });
    }

    /// An object in limbo or carried in a transport is a raw unit of the
    /// seat's but is not on the map, so no bundle draws it.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn objects_in_limbo_or_carried_are_not_drawn() {
        fixture::on_game_stack(|| {
            let mut scene = ObjectScene::new();
            let seat = scene.seat;
            let stored = scene.spawn("MTNK", seat);
            let carrier = scene.spawn("FV", seat);
            let passenger = scene.spawn("E1", seat);
            scene
                .entity_mut(stored)
                .lifecycle
                .set_in_limbo_for_test(true);
            scene.entity_mut(passenger).set_passenger_role_for_test(
                vera20k_core::sim::passenger::PassengerRole::inside_for_test(carrier, false),
            );
            let (layers, units, _) = scene.layers(&[]);
            for tag in [stored, passenger] {
                assert!(
                    units.iter().any(|unit| unit.tag == tag),
                    "{tag} is the seat's raw unit"
                );
                let bin = scene.bin(tag).expect("its anchor is on the screen");
                for bundle in bundles(&layers) {
                    assert_eq!(unit_type_at(bundle, bin), 0, "{tag} is not drawn");
                    assert_eq!(byte_at(&bundle.unit_density, bin), 0);
                }
            }
            let carrier_bin = scene.bin(carrier).expect("on the screen");
            assert_eq!(
                unit_type_at(bundles(&layers)[GROUND], carrier_bin),
                scene.type_value("FV")
            );
        });
    }

    /// `unit_type` is the rules handle + 1, so the type with handle 0 is 1
    /// and an empty bin is 0 in every layer.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn unit_type_zero_is_no_object() {
        fixture::on_game_stack(|| {
            let mut scene = ObjectScene::new();
            let seat = scene.seat;
            let first_type = scene
                .scenario
                .runtime
                .resources
                .rules
                .object_by_handle(vera20k_core::rules::ruleset::TypeHandle(0))
                .id
                .clone();
            let tag = scene.spawn(&first_type, seat);
            let (layers, _, _) = scene.layers(&[]);
            let bin = scene.bin(tag).expect("on the screen");
            let shown: u32 = bundles(&layers)
                .iter()
                .map(|bundle| unit_type_at(bundle, bin))
                .sum();
            assert_eq!(shown, 1, "{first_type} has handle 0 and shows as 1");
            let empty = (0..(OBJECT_GRID * OBJECT_GRID) as usize)
                .find(|&bin| {
                    bundles(&layers)
                        .iter()
                        .all(|bundle| byte_at(&bundle.unit_density, bin) == 0)
                        && unit_type_at(bundles(&layers)[GROUND], bin) == 0
                })
                .expect("an empty bin");
            for bundle in bundles(&layers) {
                assert_eq!(unit_type_at(bundle, empty), 0);
                for image in [
                    &bundle.player_id,
                    &bundle.player_relative,
                    &bundle.unit_category,
                    &bundle.unit_hit_points_ratio,
                    &bundle.selected,
                ] {
                    assert_eq!(byte_at(image, empty), 0);
                }
                assert_eq!(
                    value32(bundle.unit_hit_points.as_ref().expect("hp"), empty),
                    0
                );
            }
        });
    }
}
