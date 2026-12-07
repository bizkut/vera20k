//! Native `TechnoClass` / `BuildingClass` radar-registration visibility and
//! the tracked-object update (RFC 0002 E10, phase 5).
//!
//! Moved from `render/radar/visibility.rs` and the fact-builder half of
//! `render/radar/tracker.rs`: the per-viewer registration predicate, the
//! `RenderCellPixel` pixel eligibility test and the object update the radar
//! tracker consumes. They read the named player, that player's shroud/sensor
//! plane, the map's playfield bounds and the object's simulation facts only;
//! the client supplies its captured presentation facts through
//! [`RadarSubject`]. Drawing, colours and the retained tracker cache stay in
//! the client. No canonical `NativeCellQuery` is taken: callers pass an
//! isolated query or none.
//!
//! ## Dependency rules
//! - Part of sim/; reads simulation state only. No window, GPU or audio.

use crate::map::entities::EntityCategory;
use crate::rules::object_type::Ability;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::veterancy::has_weapon_ability;
use crate::sim::intern::InternedId;
use crate::sim::vision::FogState;
use crate::sim::world::ControlProjection;

use super::geometry::{NativeRadarSurfaceGeometry, world_to_minimap_pixel};

/// What the radar reads of one object: the entity fields plus the map-backed
/// facts its presentation record captures.
///
/// The client implements it for `ObjectRecord` from the frame it already
/// captured (`sim::seat_radar::RadarFacts`); a headless seat or the core tests
/// can implement it from a `GameEntity` and the live map. The predicate is
/// the same code either way.
pub trait RadarSubject {
    fn stable_id(&self) -> u64;
    fn owner(&self) -> InternedId;
    fn type_ref(&self) -> InternedId;
    fn category(&self) -> EntityCategory;
    fn position(&self) -> &crate::sim::components::Position;
    fn lifecycle(&self) -> &crate::sim::world::ObjectLifecycle;
    fn cloak_state(&self) -> i32;
    fn sinking(&self) -> bool;
    fn building_cloak_stage(&self) -> u8;
    fn veterancy(&self) -> &crate::sim::combat::veterancy::Veterancy;
    /// `ObjectClass::GetCoords` (`ground_pose::object_center_xy`).
    fn center_xy(&self) -> [i32; 2];
    /// `sim::visual_position::screen_position`.
    fn screen_position(&self) -> (f32, f32);
    fn on_bridge(&self) -> bool;
    /// `ground_pose::object_world_z_leptons` without the map.
    fn world_z_leptons_off_map(&self) -> i32;
    /// `TechnoClass::IdleAnimDispatch`'s FootClass `+0x684` prefilter.
    fn radar_enemy_sensed_prefilter(&self) -> bool;
    /// A Structure's foundation extent; `None` for a mobile.
    fn radar_foundation(&self) -> Option<(u32, u32)>;
    /// `ground_pose::object_location` (Location `+0x9C`) on the map.
    fn radar_location(&self) -> crate::sim::components::DriveCoord;
    /// `ground_pose::entity_navigation_cell_identity` (GetCell, vt+0x1C4).
    fn radar_navigation_cell(&self) -> Option<crate::map::cell_index::NativeCellIdentity>;
}

/// A borrowed subject reads as the subject.
impl<T: RadarSubject + ?Sized> RadarSubject for &T {
    fn stable_id(&self) -> u64 {
        (**self).stable_id()
    }
    fn owner(&self) -> InternedId {
        (**self).owner()
    }
    fn type_ref(&self) -> InternedId {
        (**self).type_ref()
    }
    fn category(&self) -> EntityCategory {
        (**self).category()
    }
    fn position(&self) -> &crate::sim::components::Position {
        (**self).position()
    }
    fn lifecycle(&self) -> &crate::sim::world::ObjectLifecycle {
        (**self).lifecycle()
    }
    fn cloak_state(&self) -> i32 {
        (**self).cloak_state()
    }
    fn sinking(&self) -> bool {
        (**self).sinking()
    }
    fn building_cloak_stage(&self) -> u8 {
        (**self).building_cloak_stage()
    }
    fn veterancy(&self) -> &crate::sim::combat::veterancy::Veterancy {
        (**self).veterancy()
    }
    fn center_xy(&self) -> [i32; 2] {
        (**self).center_xy()
    }
    fn screen_position(&self) -> (f32, f32) {
        (**self).screen_position()
    }
    fn on_bridge(&self) -> bool {
        (**self).on_bridge()
    }
    fn world_z_leptons_off_map(&self) -> i32 {
        (**self).world_z_leptons_off_map()
    }
    fn radar_enemy_sensed_prefilter(&self) -> bool {
        (**self).radar_enemy_sensed_prefilter()
    }
    fn radar_foundation(&self) -> Option<(u32, u32)> {
        (**self).radar_foundation()
    }
    fn radar_location(&self) -> crate::sim::components::DriveCoord {
        (**self).radar_location()
    }
    fn radar_navigation_cell(&self) -> Option<crate::map::cell_index::NativeCellIdentity> {
        (**self).radar_navigation_cell()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RadarProjectionFacts {
    pub native_surface: Option<NativeRadarSurfaceGeometry>,
    pub world_origin_x: f32,
    pub world_origin_y: f32,
    pub world_width: f32,
    pub world_height: f32,
    pub map_offset_x: f32,
    pub map_offset_y: f32,
    pub map_pixel_w: f32,
    pub map_pixel_h: f32,
}

impl RadarProjectionFacts {
    /// The facts for a radar with a generated surface, whose projection is
    /// the surface's alone: the mapless fallback's fields stay unused.
    pub fn generated(surface: NativeRadarSurfaceGeometry) -> Self {
        Self {
            native_surface: Some(surface),
            world_origin_x: 0.0,
            world_origin_y: 0.0,
            world_width: 0.0,
            world_height: 0.0,
            map_offset_x: 0.0,
            map_offset_y: 0.0,
            map_pixel_w: 0.0,
            map_pixel_h: 0.0,
        }
    }

    pub fn cell_axis_scale(self) -> f32 {
        if let Some(surface) = self.native_surface {
            return surface.zoom();
        }
        // Mapless/headless adapter retained for tests without MapClass data.
        let x_scale =
            self.map_pixel_w / self.world_width.max(1.0) * (crate::map::terrain::TILE_WIDTH * 0.5);
        let y_scale = self.map_pixel_h / self.world_height.max(1.0)
            * (crate::map::terrain::TILE_HEIGHT * 0.5);
        x_scale.abs().min(y_scale.abs()).max(f32::EPSILON)
    }

    /// The mapless fallback's cell under pixel `(x, y)`. A generated surface
    /// answers from its own table
    /// (`render::radar::terrain::NativeRadarTerrainSurface::visibility_cell`).
    pub fn mapless_pixel_to_cell(self, x: i32, y: i32) -> Option<(u16, u16)> {
        debug_assert!(self.native_surface.is_none());
        let normalized_x = (x as f32 - self.map_offset_x) / self.map_pixel_w.max(1.0);
        let normalized_y = (y as f32 - self.map_offset_y) / self.map_pixel_h.max(1.0);
        let screen_x = self.world_origin_x + normalized_x * self.world_width;
        let screen_y = self.world_origin_y + normalized_y * self.world_height;
        // Inverse of iso_to_screen: sx=(rx-ry)*TILE_WIDTH/2 and
        // sy=(rx+ry)*TILE_HEIGHT/2.
        let rx = screen_x / crate::map::terrain::TILE_WIDTH
            + screen_y / crate::map::terrain::TILE_HEIGHT;
        let ry = screen_y / crate::map::terrain::TILE_HEIGHT
            - screen_x / crate::map::terrain::TILE_WIDTH;
        let rx = rx.round() as i32;
        let ry = ry.round() as i32;
        (rx >= 0 && ry >= 0 && rx <= i32::from(u16::MAX) && ry <= i32::from(u16::MAX))
            .then_some((rx as u16, ry as u16))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RadarObjectUpdate {
    pub stable_id: u64,
    pub owner: InternedId,
    pub origin: (i32, i32),
    pub event_source_cell: Option<(u16, u16)>,
    pub enemy_sensed_prefilter: bool,
    /// Ares `SensorArray.Warn=`: TechnoClass_RadarTrackingUpdate_
    /// AnnounceDetected10016E60 (hook70DA95) skips the type-5 event of a
    /// type that does not warn. True unless the game's Ares switch read the
    /// key.
    pub sensor_array_warn: bool,
    pub foundation: Option<(u32, u32)>,
    pub radar_scale: f32,
    pub discovery_observed: bool,
    pub visibility: RadarRegistrationVisibilityFacts,
    pub local_front: bool,
    /// Present with the native radar surface.
    pub surface_edge: Option<RadarSurfaceEdge>,
}

/// TechnoClass+0x4A0's off-surface step (`0x0070DADC..0x0070DB64`): the
/// generated surface's size (`pRadarSurface` GetRect, vt+0x78) and, when the
/// object's cell (GetCell, vt+0x1C4) is in the playfield
/// (`MapClass::Is_Cell_In_Playfield @ 0x00578540`, mode 1), its Location
/// re-projected with clamping (`FUN_006557F0`, clamp 1). Builders fill it when
/// the fresh pixel lies off the surface, and always for Buildings, whose
/// cached pixel the tracker may test instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadarSurfaceEdge {
    pub size: (i32, i32),
    pub in_playfield_origin: Option<(i32, i32)>,
}

impl RadarSurfaceEdge {
    pub fn contains(self, pixel: (i32, i32)) -> bool {
        (0..self.size.0).contains(&pixel.0) && (0..self.size.1).contains(&pixel.1)
    }
}

/// RenderCellPixel's test of one tracked object. `pixel_cell` is the cell its
/// inverse (`0x00655CB8..0x00655D03`) names for the entry's pixel.
pub fn radar_pixel_candidate_eligible(
    entity: &impl RadarSubject,
    houses: &crate::sim::houses::Houses,
    local_owner: Option<InternedId>,
    fog: &FogState,
    alliances: &crate::sim::house_diplomacy::HouseAlliances,
    full_visibility: bool,
    control: &ControlProjection<'_>,
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
    pixel_cell: Option<(u16, u16)>,
    cells: Option<&crate::map::resolved_terrain::NativeCellQuery<'_>>,
) -> bool {
    let object = rules
        .zip(interner)
        .and_then(|(rules, interner)| interner.object_type(entity.type_ref(), rules));

    if let Some(local_owner) = local_owner {
        if !full_visibility {
            let (rx, ry) = pixel_cell.unwrap_or((entity.position().rx(), entity.position().ry()));
            let owner_is_human = control.native_player_on(entity.owner(), Some(local_owner));
            if radar_cell_shrouded(fog, cells, local_owner, (rx, ry)) && !owner_is_human {
                return false;
            }
        }
        // RenderCellPixel @ 0x00655DFF tests RadarInvisible before the later
        // Insignificant/RadarVisible branch. RadarVisible cannot rescue a
        // hostile RadarInvisible object.
        // `PlayerPtr->Is_Ally_ByObject(object)` (`0x00655E09`), asked only of
        // a RadarInvisible object: nothing else in this test reads it.
        if object.is_some_and(|object| object.radar_invisible)
            && entity.owner() != local_owner
            && !interner
                .is_some_and(|interner| alliances.is_allied(interner, local_owner, entity.owner()))
        {
            return false;
        }
    }

    if object.is_some_and(|object| object.insignificant && !object.radar_visible)
        && !houses
            .get(&entity.owner())
            .is_some_and(|house| !house.multiplay_passive())
    {
        return false;
    }

    // Negative native evidence: this live pixel gate does not read gap cover,
    // current cloak state, Invisible=, or sensor state.
    true
}

fn radar_packed_cell_from_leptons(x: i32, y: i32) -> (i32, i32) {
    // Coord2Cell uses signed division and then narrows to signed words.
    (
        i32::from((x / crate::util::lepton::LEPTONS_PER_CELL_I32) as i16),
        i32::from((y / crate::util::lepton::LEPTONS_PER_CELL_I32) as i16),
    )
}

fn radar_fog_cell_from_leptons(x: i32, y: i32) -> Option<(u16, u16)> {
    let (x, y) = radar_packed_cell_from_leptons(x, y);
    (x >= 0 && y >= 0).then_some((x as u16, y as u16))
}

pub fn enemy_sensed_prefilter(entity: &crate::sim::game_entity::GameEntity) -> bool {
    if entity.category() == EntityCategory::Structure {
        true
    } else if entity.category() == EntityCategory::Aircraft {
        entity.ammo().is_none_or(|ammo| (ammo.current() as i8) < 0)
    } else {
        entity.active_tube().is_none()
    }
}

fn radar_fresh_mode_one_membership(
    entity: &impl RadarSubject,
    playfield_bounds: Option<crate::map::playfield::PlayfieldBounds>,
    resolved_terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
) -> bool {
    let Some(bounds) = playfield_bounds else {
        // Presentation-only/headless fixtures without an installed MapClass
        // authority preserve their historical admission behavior.
        return true;
    };
    let Some(resolved_terrain) = resolved_terrain else {
        // A configured LocalSize without its CellClass level/slope authority
        // cannot be replaced by a rectangular or geometry-only approximation.
        return false;
    };
    // ObjectClass virtual `GetCoords`.
    let [x, y] = entity.center_xy();
    crate::sim::cell_rect::cell_is_in_playfield_leptons(
        (x, y, 0),
        Some(bounds),
        Some(resolved_terrain),
    )
}

fn radar_get_height_leptons(
    entity: &impl RadarSubject,
    resolved_terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
) -> i32 {
    // ObjectClass virtual `GetCoords`.
    let [x, y] = entity.center_xy();
    let (rx, ry) = radar_packed_cell_from_leptons(x, y);
    let ground = resolved_terrain
        .and_then(|terrain| {
            (rx >= 0 && ry >= 0)
                .then(|| terrain.cell(rx as u16, ry as u16))
                .flatten()
        })
        .and_then(|cell| {
            crate::util::lepton::ground_height_leptons(cell.level, cell.slope_type, x, y).ok()
        })
        .unwrap_or_else(|| {
            i32::from(entity.position().z() as i8)
                .wrapping_mul(crate::util::lepton::GROUND_LEVEL_HEIGHT_LEPTONS)
        });
    // `object_world_z_leptons(entity, None)`.
    let surface = if entity.on_bridge() {
        resolved_terrain
            .and_then(|terrain| terrain.corrected_high_bridge_deck_level((rx as u16, ry as u16)))
            .map_or_else(
                || ground.wrapping_add(crate::util::lepton::BRIDGE_DECK_HEIGHT_LEPTONS),
                |deck| i32::from(deck) * crate::util::lepton::GROUND_LEVEL_HEIGHT_LEPTONS,
            )
    } else {
        ground
    };
    entity.world_z_leptons_off_map().wrapping_sub(surface)
}

/// `MapClass::IsShrouded @ 0x00586360` for `viewer` at `point`
/// ([`crate::sim::vision::point_is_shrouded`]), which raises the point by
/// its height before testing the shroud lattice. A fixture without terrain
/// tests the flat cell.
fn radar_point_shrouded(
    fog: &FogState,
    cells: Option<&crate::map::resolved_terrain::NativeCellQuery<'_>>,
    viewer: InternedId,
    point: crate::sim::components::DriveCoord,
) -> bool {
    match cells {
        Some(cells) => crate::sim::vision::point_is_shrouded(fog, cells, viewer, point),
        None => radar_fog_cell_from_leptons(point.x, point.y)
            .is_none_or(|(rx, ry)| !fog.is_cell_revealed(viewer, rx, ry)),
    }
}

/// RenderCellPixel's shroud test (`0x00655D06..0x00655D5B`): IsShrouded
/// at a radar Cell's centre raised to its floor (`0x00578080`), which is
/// [`crate::sim::vision::cell_is_shrouded`]. A fixture without terrain
/// tests the flat cell.
pub fn radar_cell_shrouded(
    fog: &FogState,
    cells: Option<&crate::map::resolved_terrain::NativeCellQuery<'_>>,
    viewer: InternedId,
    cell: (u16, u16),
) -> bool {
    match cells {
        Some(cells) => crate::sim::vision::cell_is_shrouded(fog, cells, viewer, cell),
        None => !fog.is_cell_revealed(viewer, cell.0, cell.1),
    }
}

/// `0x00457117..0x0045714B`: IsShrouded at the Location (`+0x9C`), then at
/// the Location plus `(dimension - 1)` cells along each foundation axis
/// (`0x0045EC90` width, `0x0045ECA0` height), at the Location's Z.
fn radar_building_both_corners_shrouded(
    fog: &FogState,
    cells: Option<&crate::map::resolved_terrain::NativeCellQuery<'_>>,
    local_owner: InternedId,
    location: crate::sim::components::DriveCoord,
    foundation: (u32, u32),
) -> bool {
    let far = crate::sim::components::DriveCoord {
        x: location
            .x
            .wrapping_add((foundation.0 as i32).wrapping_sub(1).wrapping_mul(256)),
        y: location
            .y
            .wrapping_add((foundation.1 as i32).wrapping_sub(1).wrapping_mul(256)),
        z: location.z,
    };
    radar_point_shrouded(fog, cells, local_owner, location)
        && radar_point_shrouded(fog, cells, local_owner, far)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadarVisibilityResult {
    pub visible: bool,
    pub out_code: u8,
}

impl RadarVisibilityResult {
    const HIDDEN: Self = Self {
        visible: false,
        out_code: 0,
    };
    const VISIBLE: Self = Self {
        visible: true,
        out_code: 0,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadarMobileVisibilityFacts {
    pub type_invisible: bool,
    pub sinking: bool,
    pub object_alive: bool,
    pub in_limbo: bool,
    pub owner_is_human_player: bool,
    pub fresh_in_playfield: bool,
    pub shrouded: bool,
    pub cloak_state: i32,
    pub has_sensor: bool,
    /// The current player's house asks (`PlayerPtr->IsAlliedWith(Owner)`,
    /// `0x0070D394`, `HouseClass::IsAlliedWith @ 0x004F9A50`).
    pub allied_with_current_player: bool,
    pub height_leptons: i32,
    pub veteran_radar_invisible: bool,
}

/// Mobile virtual +0x324 @ 0x0070D1D0, in native branch order. Its Fog of
/// War arm (`0x0070D350..0x0070D384`: scenario flag `0x1000` and a fogged
/// Location) never applies: the fog test it calls, `0x005865E0`, is
/// `xor al, al; ret 4` in YR, so no fact stands for it here.
pub fn radar_mobile_registration_visibility(
    facts: RadarMobileVisibilityFacts,
    discovered: bool,
) -> RadarVisibilityResult {
    if facts.type_invisible || facts.sinking || !facts.object_alive || facts.in_limbo {
        return RadarVisibilityResult::HIDDEN;
    }
    if facts.owner_is_human_player {
        return RadarVisibilityResult {
            visible: discovered,
            out_code: 0,
        };
    }
    if !facts.fresh_in_playfield {
        return RadarVisibilityResult::HIDDEN;
    }
    let needs_sensor = facts.cloak_state == 2
        || facts.height_leptons < -20
        || facts.veteran_radar_invisible
        || facts.shrouded;
    if !needs_sensor {
        return RadarVisibilityResult::VISIBLE;
    }
    if !facts.has_sensor {
        return RadarVisibilityResult::HIDDEN;
    }
    let out_code =
        if !facts.allied_with_current_player && !facts.veteran_radar_invisible && !facts.shrouded {
            if facts.height_leptons < -20 { 2 } else { 1 }
        } else {
            0
        };
    RadarVisibilityResult {
        visible: true,
        out_code,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadarBuildingVisibilityFacts {
    pub type_invisible: bool,
    pub in_limbo: bool,
    pub owner_is_human_player: bool,
    pub fresh_in_playfield: bool,
    pub both_corners_shrouded: bool,
    pub cloak_state: i32,
    /// BuildingClass+0x6ED, the fade stage.
    pub building_cloak_stage: u8,
    /// BuildingClass+0x6E7, the FogOfWar freeze flag set by the fogged-object
    /// constructor (`0x004D10D5`): `freeze_building_in_fog` and `clean_fog`
    /// keep it as `FogState::is_object_fogged` for the local player.
    pub fogged: bool,
    pub has_sensor: bool,
    /// The current player's house asks (`PlayerPtr->IsAlliedWith(Owner)`,
    /// `0x00457196`, `HouseClass::IsAlliedWith @ 0x004F9A50`).
    pub allied_with_current_player: bool,
}

/// Building override +0x324 @ 0x00457020, distinct from the mobile body.
pub fn radar_building_registration_visibility(
    facts: RadarBuildingVisibilityFacts,
    discovered: bool,
) -> RadarVisibilityResult {
    if facts.type_invisible || facts.in_limbo {
        return RadarVisibilityResult::HIDDEN;
    }
    if facts.owner_is_human_player {
        return RadarVisibilityResult {
            visible: discovered,
            out_code: 0,
        };
    }
    if !facts.fresh_in_playfield {
        return RadarVisibilityResult::HIDDEN;
    }
    if facts.cloak_state != 2
        && facts.building_cloak_stage != 15
        && !facts.fogged
        && !facts.both_corners_shrouded
    {
        return RadarVisibilityResult::VISIBLE;
    }
    if !facts.has_sensor {
        return RadarVisibilityResult::HIDDEN;
    }
    let out_code = u8::from(
        !facts.allied_with_current_player && !facts.fogged && !facts.both_corners_shrouded,
    );
    RadarVisibilityResult {
        visible: true,
        out_code,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadarRegistrationVisibilityFacts {
    Mobile(RadarMobileVisibilityFacts),
    Building(RadarBuildingVisibilityFacts),
}

impl RadarRegistrationVisibilityFacts {
    pub fn evaluate(self, discovered: bool) -> RadarVisibilityResult {
        match self {
            Self::Mobile(facts) => radar_mobile_registration_visibility(facts, discovered),
            Self::Building(facts) => radar_building_registration_visibility(facts, discovered),
        }
    }
}

fn raised_cells_are_real(
    point: crate::sim::components::DriveCoord,
    terrain: &crate::map::resolved_terrain::ResolvedTerrainGrid,
) -> bool {
    let level = point.z / crate::util::lepton::GROUND_LEVEL_HEIGHT_LEPTONS;
    let shift = level / 2 + i32::from(level & 1 != 0);
    let x = ((point.x / 256) as i16).wrapping_sub(shift as i16);
    let y = ((point.y / 256) as i16).wrapping_sub(shift as i16);
    terrain.native_fixed_cell_index(x, y).is_some()
        && (level & 1 == 0
            || terrain
                .native_fixed_cell_index(x.wrapping_add(1), y.wrapping_add(1))
                .is_some())
}

/// Whether `build_radar_object_update` cannot read or stamp the fallback Cell
/// for `entity`. Such updates may run side by side; every other update keeps
/// the pass's original serial query and its retained Dummy state.
pub fn radar_object_update_is_dummy_free(
    entity: &impl RadarSubject,
    local_owner: Option<InternedId>,
    full_visibility: bool,
    projection: RadarProjectionFacts,
    playfield_bounds: Option<crate::map::playfield::PlayfieldBounds>,
    resolved_terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
) -> bool {
    let Some(terrain) = resolved_terrain else {
        return true;
    };
    if playfield_bounds.is_some() {
        let [x, y] = entity.center_xy();
        let (rx, ry) = radar_packed_cell_from_leptons(x, y);
        if terrain
            .native_fixed_cell_index(rx as i16, ry as i16)
            .is_none()
        {
            return false;
        }
    }
    if projection.native_surface.is_some()
        && entity.radar_navigation_cell() == Some(crate::map::cell_index::NativeCellIdentity::Dummy)
    {
        return false;
    }
    if !full_visibility && local_owner.is_some() {
        let location = entity.radar_location();
        if !raised_cells_are_real(location, terrain) {
            return false;
        }
        if let Some((width, height)) = entity.radar_foundation() {
            let far = crate::sim::components::DriveCoord {
                x: location
                    .x
                    .wrapping_add((width as i32).wrapping_sub(1).wrapping_mul(256)),
                y: location
                    .y
                    .wrapping_add((height as i32).wrapping_sub(1).wrapping_mul(256)),
                z: location.z,
            };
            if !raised_cells_are_real(far, terrain) {
                return false;
            }
        }
    }
    true
}

pub fn build_radar_object_update(
    entity: &impl RadarSubject,
    local_owner: Option<InternedId>,
    fog: &FogState,
    alliances: &crate::sim::house_diplomacy::HouseAlliances,
    full_visibility: bool,
    control: &ControlProjection<'_>,
    rules: Option<&RuleSet>,
    interner: Option<&crate::sim::intern::StringInterner>,
    projection: RadarProjectionFacts,
    playfield_bounds: Option<crate::map::playfield::PlayfieldBounds>,
    cells: Option<&crate::map::resolved_terrain::NativeCellQuery<'_>>,
) -> RadarObjectUpdate {
    let resolved_terrain = cells.map(crate::map::resolved_terrain::NativeCellQuery::terrain);
    let object = rules
        .zip(interner)
        .and_then(|(rules, interner)| interner.object_type(entity.type_ref(), rules));
    let [raw_x, raw_y] = crate::sim::movement::ground_pose::position_world_xy(entity.position());
    let origin = projection.native_surface.map_or_else(
        || {
            let (screen_x, screen_y) = entity.screen_position();
            let screen_y = screen_y - crate::map::terrain::TILE_HEIGHT / 2.0;
            let (x, y) = world_to_minimap_pixel(
                screen_x,
                screen_y,
                projection.world_origin_x,
                projection.world_origin_y,
                projection.world_width,
                projection.world_height,
                projection.map_offset_x,
                projection.map_offset_y,
                projection.map_pixel_w,
                projection.map_pixel_h,
            );
            (x as i32, y as i32)
        },
        // TechnoClass+0x4A0 passes clamp=0 to FUN_006557F0.
        |surface| surface.world_to_surface_pixel(raw_x, raw_y, false),
    );
    let foundation = entity.radar_foundation();
    let owner_is_human_player = local_owner
        .is_none_or(|local_owner| control.native_player_on(entity.owner(), Some(local_owner)));
    let [coord_x, coord_y] = entity.center_xy();
    let current_cell = radar_fog_cell_from_leptons(coord_x, coord_y);
    // The type-5 call at `0x0070DA95..0x0070DAD7` converts raw Object+0x9C,
    // not BuildingClass's centre-adjusted +0x324 coordinate.
    let event_source_cell = radar_fog_cell_from_leptons(raw_x, raw_y);
    // `TechnoClass::IdleAnimDispatch @ 0x0070DA79..0x0070DAD7` rejects a
    // FootClass object while its signed `+0x684` byte is nonnegative. For
    // Unit/Infantry that byte is the active TubeClass index; Aircraft uses the
    // same inherited byte as its finite current-ammo value. Buildings do not
    // carry the FootClass flag and bypass this prefilter.
    let enemy_sensed_prefilter = entity.radar_enemy_sensed_prefilter();
    let discovery_observed = full_visibility
        || local_owner.is_none()
        || local_owner.is_some_and(|local_owner| {
            current_cell.is_some_and(|(rx, ry)| fog.is_cell_revealed(local_owner, rx, ry))
        });
    // Both bodies test the Location (`+0x9C`), not GetCoords: mobile
    // `0x0070D30E..0x0070D34B`, Building `0x00457117..0x0045714B`.
    let location = entity.radar_location();
    let shrouded = !full_visibility
        && local_owner
            .is_some_and(|local_owner| radar_point_shrouded(fog, cells, local_owner, location));
    let both_corners_shrouded = !full_visibility
        && local_owner.is_some_and(|local_owner| {
            foundation.is_some_and(|foundation| {
                radar_building_both_corners_shrouded(fog, cells, local_owner, location, foundation)
            })
        });
    let has_sensor = full_visibility
        || local_owner.is_none()
        || local_owner.is_some_and(|local_owner| {
            current_cell.is_some_and(|(rx, ry)| fog.has_sensor_for_house(local_owner, rx, ry))
        });
    let allied_with_current_player = full_visibility
        || local_owner.is_none()
        || local_owner.is_some_and(|local_owner| {
            entity.owner() == local_owner
                || interner.is_some_and(|interner| {
                    alliances.is_allied(interner, local_owner, entity.owner())
                })
        });
    let effective_type_invisible =
        object.is_some_and(|object| object.invisible || object.invisible_in_game);
    let fresh_in_playfield =
        radar_fresh_mode_one_membership(entity, playfield_bounds, resolved_terrain);
    let cloak_state = entity.cloak_state();
    let veteran_radar_invisible = object.is_some_and(|object| {
        has_weapon_ability(
            entity.veterancy().rank_kind(),
            object,
            Ability::RadarInvisible,
        )
    });
    let visibility = if foundation.is_some() {
        RadarRegistrationVisibilityFacts::Building(RadarBuildingVisibilityFacts {
            type_invisible: effective_type_invisible,
            in_limbo: entity.lifecycle().in_limbo(),
            owner_is_human_player,
            fresh_in_playfield,
            both_corners_shrouded,
            cloak_state,
            building_cloak_stage: entity.building_cloak_stage(),
            fogged: !full_visibility
                && local_owner.is_some_and(|local| fog.is_object_fogged(local, entity.stable_id())),
            has_sensor,
            allied_with_current_player,
        })
    } else {
        RadarRegistrationVisibilityFacts::Mobile(RadarMobileVisibilityFacts {
            type_invisible: effective_type_invisible,
            sinking: entity.sinking(),
            object_alive: entity.lifecycle().object_alive(),
            in_limbo: entity.lifecycle().in_limbo(),
            owner_is_human_player,
            fresh_in_playfield,
            shrouded,
            cloak_state,
            has_sensor,
            allied_with_current_player,
            height_leptons: radar_get_height_leptons(entity, resolved_terrain),
            veteran_radar_invisible,
        })
    };

    RadarObjectUpdate {
        stable_id: entity.stable_id(),
        owner: entity.owner(),
        origin,
        event_source_cell,
        enemy_sensed_prefilter,
        sensor_array_warn: object.is_none_or(|object| object.sensor_array_warn()),
        foundation,
        radar_scale: projection.cell_axis_scale(),
        discovery_observed,
        visibility,
        // AddObjectToTracker @ 0x00655560 compares directly to g_PlayerPtr,
        // narrower than IsHumanPlayer's single-player shroud exception.
        local_front: local_owner == Some(entity.owner()),
        surface_edge: projection.native_surface.map(|surface| {
            let mut edge = RadarSurfaceEdge {
                size: surface.generated_size(),
                in_playfield_origin: None,
            };
            if (!edge.contains(origin) || foundation.is_some())
                && radar_edge_cell_in_playfield(entity, cells, playfield_bounds)
            {
                edge.in_playfield_origin = Some(surface.world_to_surface_pixel(raw_x, raw_y, true));
            }
            edge
        }),
    }
}

/// `0x0070DB0A..0x0070DB21`: `MapClass::Is_Cell_In_Playfield @ 0x00578540`
/// (mode 1) on the object's GetCell (vt+0x1C4,
/// [`crate::sim::movement::ground_pose::entity_navigation_cell_identity`]). Without
/// the map the object stays off the radar, as it did before this step.
fn radar_edge_cell_in_playfield(
    entity: &impl RadarSubject,
    cells: Option<&crate::map::resolved_terrain::NativeCellQuery<'_>>,
    bounds: Option<crate::map::playfield::PlayfieldBounds>,
) -> bool {
    cells.is_some_and(|cells| {
        entity.radar_navigation_cell().is_some_and(|cell| {
            crate::sim::cell_rect::retained_cell_is_in_playfield(cell, bounds, cells)
        })
    })
}

#[cfg(all(test, tests_sim_p_s))]
pub(crate) fn parity_corpus() {
    tests::parity_corpus();
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use super::*;
    use crate::sim::scenario_session::ScenarioGameMode;

    fn test_radar_session(mode: ScenarioGameMode) -> crate::sim::scenario_session::ScenarioSession {
        let mut session = crate::sim::scenario_session::ScenarioSession::from_descriptor(
            &crate::sim::scenario_session::ScenarioDescriptor::default(),
        );
        session.set_game_mode(mode);
        session
    }

    /// A `GameEntity` with the map-backed radar facts captured eagerly, the
    /// core stand-in for the client's `ObjectRecord`.
    struct TestSubject<'a> {
        entity: &'a crate::sim::game_entity::GameEntity,
        foundation: Option<(u32, u32)>,
        location: crate::sim::components::DriveCoord,
        navigation_cell: Option<crate::map::cell_index::NativeCellIdentity>,
        screen: (f32, f32),
    }

    impl<'a> TestSubject<'a> {
        fn of(
            entity: &'a crate::sim::game_entity::GameEntity,
            terrain: Option<&crate::map::resolved_terrain::ResolvedTerrainGrid>,
        ) -> Self {
            let navigation_cell = terrain.and_then(|terrain| {
                let cells = crate::map::resolved_terrain::NativeCellQuery::isolated(terrain);
                crate::sim::movement::ground_pose::entity_navigation_cell_identity(
                    entity, &cells, None,
                )
                .ok()
            });
            Self {
                entity,
                foundation: (entity.category() == EntityCategory::Structure).then(|| {
                    let (width, height) = entity.seldom.type_facts.foundation().dimensions();
                    (u32::from(width), u32::from(height))
                }),
                location: crate::sim::movement::ground_pose::object_location(entity, terrain),
                navigation_cell,
                screen: crate::sim::visual_position::screen_position(entity),
            }
        }
    }

    impl crate::sim::seat_radar::visibility::RadarSubject for TestSubject<'_> {
        fn stable_id(&self) -> u64 {
            self.entity.stable_id()
        }
        fn owner(&self) -> InternedId {
            self.entity.owner()
        }
        fn type_ref(&self) -> InternedId {
            self.entity.type_ref()
        }
        fn category(&self) -> EntityCategory {
            self.entity.category()
        }
        fn position(&self) -> &crate::sim::components::Position {
            &self.entity.position
        }
        fn lifecycle(&self) -> &crate::sim::world::ObjectLifecycle {
            &self.entity.lifecycle
        }
        fn cloak_state(&self) -> i32 {
            self.entity.cloak().map_or(0, |cloak| cloak.state())
        }
        fn sinking(&self) -> bool {
            self.entity.sinking.is_active()
        }
        fn building_cloak_stage(&self) -> u8 {
            self.entity.building_cloak_stage()
        }
        fn veterancy(&self) -> &crate::sim::combat::veterancy::Veterancy {
            &self.entity.veterancy
        }
        fn center_xy(&self) -> [i32; 2] {
            crate::sim::movement::ground_pose::object_center_xy(self.entity)
        }
        fn screen_position(&self) -> (f32, f32) {
            self.screen
        }
        fn on_bridge(&self) -> bool {
            self.entity.on_bridge()
        }
        fn world_z_leptons_off_map(&self) -> i32 {
            crate::sim::movement::ground_pose::object_world_z_leptons(self.entity, None)
        }
        fn radar_enemy_sensed_prefilter(&self) -> bool {
            enemy_sensed_prefilter(self.entity)
        }
        fn radar_foundation(&self) -> Option<(u32, u32)> {
            self.foundation
        }
        fn radar_location(&self) -> crate::sim::components::DriveCoord {
            self.location
        }
        fn radar_navigation_cell(&self) -> Option<crate::map::cell_index::NativeCellIdentity> {
            self.navigation_cell
        }
    }

    use crate::map::resolved_terrain::{ResolvedTerrainCell, ResolvedTerrainGrid};
    use crate::map::tube_facts::TubeId;
    use crate::sim::ammo::TechnoAmmo;
    use crate::sim::components::DriveCoord;
    use crate::sim::movement::tube_movement::LowBridgeTubeMovementState;

    fn mobile() -> RadarMobileVisibilityFacts {
        RadarMobileVisibilityFacts {
            type_invisible: false,
            sinking: false,
            object_alive: true,
            in_limbo: false,
            owner_is_human_player: false,
            fresh_in_playfield: true,
            shrouded: false,
            cloak_state: 0,
            has_sensor: false,
            allied_with_current_player: false,
            height_leptons: 0,
            veteran_radar_invisible: false,
        }
    }

    fn building() -> RadarBuildingVisibilityFacts {
        RadarBuildingVisibilityFacts {
            type_invisible: false,
            in_limbo: false,
            owner_is_human_player: false,
            fresh_in_playfield: true,
            both_corners_shrouded: false,
            cloak_state: 0,
            building_cloak_stage: 0,
            fogged: false,
            has_sensor: false,
            allied_with_current_player: false,
        }
    }

    #[test]
    fn enemy_sensed_prefilter_maps_native_foot_signed_684() {
        let mut entity =
            crate::sim::game_entity::GameEntity::test_default(1, "MTNK", "Soviet", 4, 5);
        assert!(enemy_sensed_prefilter(&entity));
        entity.low_bridge_tube_state = Some(LowBridgeTubeMovementState::for_test(
            TubeId(2),
            0,
            DriveCoord { x: 0, y: 0, z: 0 },
        ));
        assert!(!enemy_sensed_prefilter(&entity));

        entity.set_category_for_test(EntityCategory::Aircraft);
        entity.low_bridge_tube_state = None;
        entity.install_ammo_for_test(Some(TechnoAmmo::new(3)));
        assert!(!enemy_sensed_prefilter(&entity));
        entity.install_ammo_for_test(None);
        assert!(
            enemy_sensed_prefilter(&entity),
            "Ammo=-1 keeps the signed byte negative"
        );

        entity.set_category_for_test(EntityCategory::Structure);
        entity.install_ammo_for_test(Some(TechnoAmmo::new(3)));
        assert!(
            enemy_sensed_prefilter(&entity),
            "Building lacks AbstractFlags IsFoot"
        );
    }

    fn flat_cell(rx: u16, ry: u16) -> ResolvedTerrainCell {
        ResolvedTerrainCell {
            speed_costs: crate::map::resolved_terrain::TEST_OPEN_SPEED_COSTS,
            base_speed_costs: crate::map::resolved_terrain::TEST_OPEN_SPEED_COSTS,
            ..crate::map::resolved_terrain::test_smudge_cell(rx, ry)
        }
    }

    pub(super) fn flat_terrain(side: u16) -> ResolvedTerrainGrid {
        crate::map::resolved_terrain::test_grid(side, side, flat_cell)
    }

    pub(super) fn visibility_projection() -> RadarProjectionFacts {
        RadarProjectionFacts {
            native_surface: None,
            world_origin_x: 0.0,
            world_origin_y: 0.0,
            world_width: 1.0,
            world_height: 1.0,
            map_offset_x: 0.0,
            map_offset_y: 0.0,
            map_pixel_w: 1.0,
            map_pixel_h: 1.0,
        }
    }

    #[test]
    fn radar_visibility_mobile_ctor_gates_precede_human_discovery() {
        for facts in [
            RadarMobileVisibilityFacts {
                type_invisible: true,
                owner_is_human_player: true,
                ..mobile()
            },
            RadarMobileVisibilityFacts {
                sinking: true,
                owner_is_human_player: true,
                ..mobile()
            },
            RadarMobileVisibilityFacts {
                object_alive: false,
                owner_is_human_player: true,
                ..mobile()
            },
            RadarMobileVisibilityFacts {
                in_limbo: true,
                owner_is_human_player: true,
                ..mobile()
            },
        ] {
            assert_eq!(
                radar_mobile_registration_visibility(facts, true),
                RadarVisibilityResult::HIDDEN
            );
        }
    }

    #[test]
    fn radar_visibility_human_owner_returns_cached_discovery_before_fresh_queries() {
        let facts = RadarMobileVisibilityFacts {
            owner_is_human_player: true,
            fresh_in_playfield: false,
            shrouded: true,
            cloak_state: 2,
            has_sensor: false,
            ..mobile()
        };
        assert!(!radar_mobile_registration_visibility(facts, false).visible);
        assert_eq!(
            radar_mobile_registration_visibility(facts, true),
            RadarVisibilityResult::VISIBLE
        );
    }

    #[test]
    fn radar_visibility_mobile_cloak_sensor_alliance_and_height_match_outcode() {
        let cloaked = RadarMobileVisibilityFacts {
            cloak_state: 2,
            ..mobile()
        };
        assert_eq!(
            radar_mobile_registration_visibility(cloaked, false),
            RadarVisibilityResult::HIDDEN
        );
        assert_eq!(
            radar_mobile_registration_visibility(
                RadarMobileVisibilityFacts {
                    has_sensor: true,
                    ..cloaked
                },
                false,
            ),
            RadarVisibilityResult {
                visible: true,
                out_code: 1,
            }
        );
        assert_eq!(
            radar_mobile_registration_visibility(
                RadarMobileVisibilityFacts {
                    has_sensor: true,
                    allied_with_current_player: true,
                    ..cloaked
                },
                false,
            )
            .out_code,
            0
        );
        assert_eq!(
            radar_mobile_registration_visibility(
                RadarMobileVisibilityFacts {
                    height_leptons: -21,
                    has_sensor: true,
                    ..mobile()
                },
                false,
            )
            .out_code,
            2
        );
        assert!(
            radar_mobile_registration_visibility(
                RadarMobileVisibilityFacts {
                    height_leptons: -20,
                    ..mobile()
                },
                false,
            )
            .visible
        );
    }

    #[test]
    fn radar_visibility_building_two_corner_and_cloak_contract_is_distinct() {
        let both_shrouded = RadarBuildingVisibilityFacts {
            both_corners_shrouded: true,
            ..building()
        };
        assert!(!radar_building_registration_visibility(both_shrouded, false).visible);
        assert_eq!(
            radar_building_registration_visibility(
                RadarBuildingVisibilityFacts {
                    has_sensor: true,
                    ..both_shrouded
                },
                false,
            ),
            RadarVisibilityResult::VISIBLE
        );
        assert_eq!(
            radar_building_registration_visibility(
                RadarBuildingVisibilityFacts {
                    cloak_state: 2,
                    has_sensor: true,
                    ..building()
                },
                false,
            )
            .out_code,
            1
        );
        // A visible far corner admits the building, while a mobile in shroud
        // at that same origin still requires a sensor.
        assert!(radar_building_registration_visibility(building(), false).visible);
        assert!(
            !radar_mobile_registration_visibility(
                RadarMobileVisibilityFacts {
                    shrouded: true,
                    ..mobile()
                },
                false,
            )
            .visible
        );
    }

    #[test]
    fn radar_visibility_building_human_and_type_lifecycle_order() {
        let human = RadarBuildingVisibilityFacts {
            owner_is_human_player: true,
            fresh_in_playfield: false,
            both_corners_shrouded: true,
            ..building()
        };
        assert!(radar_building_registration_visibility(human, true).visible);
        assert!(!radar_building_registration_visibility(human, false).visible);
        assert!(
            !radar_building_registration_visibility(
                RadarBuildingVisibilityFacts {
                    type_invisible: true,
                    ..human
                },
                true,
            )
            .visible
        );
        assert!(
            !radar_building_registration_visibility(
                RadarBuildingVisibilityFacts {
                    in_limbo: true,
                    ..human
                },
                true,
            )
            .visible
        );
    }

    #[test]
    fn radar_visibility_fresh_mode_one_ignores_stale_stored_membership() {
        let bounds = crate::map::playfield::PlayfieldBounds {
            base: 16,
            off_fc: 2,
            off_100: 2,
            off_104: 12,
            off_108: 8,
        };
        let terrain = flat_terrain(32);
        let mut entity =
            crate::sim::game_entity::GameEntity::test_default(1, "DOT", "Enemy", 12, 10);
        entity.set_in_playfield(false);
        assert!(radar_fresh_mode_one_membership(
            &TestSubject::of(&entity, None),
            Some(bounds),
            Some(&terrain),
        ));
        entity.set_in_playfield(true);
        entity.position.set_rx_for_test(2);
        entity.position.set_ry_for_test(2);
        assert!(!radar_fresh_mode_one_membership(
            &TestSubject::of(&entity, None),
            Some(bounds),
            Some(&terrain),
        ));
        assert!(!radar_fresh_mode_one_membership(
            &TestSubject::of(&entity, None),
            Some(bounds),
            None,
        ));
    }

    /// `0x0070D30E..0x0070D34B` and `0x00457117..0x0045714B` ask
    /// `MapClass::IsShrouded @ 0x00586360` at the Location, which raises the
    /// point by its height. On level-4 ground an enemy at (10, 10) is tested
    /// at (8, 8), and a 2x2 building's far corner (11, 11) at (9, 9).
    #[test]
    fn radar_shroud_is_tested_at_the_height_raised_location() {
        let local = crate::sim::intern::test_intern("Local");
        let terrain =
            crate::map::resolved_terrain::test_grid(32, 32, |rx, ry| ResolvedTerrainCell {
                level: 4,
                ..flat_cell(rx, ry)
            });
        let cells = crate::map::resolved_terrain::NativeCellQuery::isolated(&terrain);
        let visible = |entity: &crate::sim::game_entity::GameEntity, revealed: &[(u16, u16)]| {
            let mut fog = FogState::default();
            for &(rx, ry) in revealed {
                fog.mark_visible_for_owner(local, rx, ry);
            }
            build_radar_object_update(
                &TestSubject::of(entity, Some(&terrain)),
                Some(local),
                &fog,
                &Default::default(),
                false,
                &ControlProjection::for_native_view(
                    &test_radar_session(ScenarioGameMode::Skirmish),
                    &crate::sim::houses::Houses::default(),
                ),
                None,
                None,
                visibility_projection(),
                None,
                Some(&cells),
            )
            .visibility
            .evaluate(false)
            .visible
        };

        let mut unit = crate::sim::game_entity::GameEntity::test_default(1, "DOT", "Enemy", 10, 10);
        // Standing on its ground: GetHeight (`vt+0x1C8`) is zero.
        unit.position.set_z_for_test(4);
        unit.lifecycle.set_in_limbo_for_test(false);
        assert!(
            !visible(&unit, &[(10, 10)]),
            "mapping its own cell leaves a raised unit shrouded"
        );
        assert!(visible(&unit, &[(8, 8)]));

        let mut building =
            crate::sim::game_entity::GameEntity::test_default(2, "BLDG", "Enemy", 10, 10);
        building.set_category_for_test(EntityCategory::Structure);
        building
            .seldom
            .type_facts
            .set_foundation_for_test("2x2".to_string().into());
        building.lifecycle.set_in_limbo_for_test(false);
        assert!(!visible(&building, &[(10, 10), (11, 11)]));
        assert!(visible(&building, &[(9, 9)]), "the raised far corner");
    }

    /// Refactor parity, not a native golden: a focused boundary subset of the
    /// fact combinations the pre-move client predicates answered, recorded
    /// before the move. Rows cover each branch of both registration
    /// predicates: constructor gates, human discovery, cloak/sensor/alliance,
    /// the height boundary and the building's corners.
    #[test]
    fn moved_registration_predicates_match_the_pre_move_client() {
        let corpus: serde_json::Value =
            serde_json::from_str(include_str!("../seat_radar_visibility_parity.json")).unwrap();
        let rows = corpus["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 33);
        for row in rows {
            let boolean = |index: usize| row[index].as_bool().unwrap();
            let integer = |index: usize| row[index].as_i64().unwrap() as i32;
            let expected = RadarVisibilityResult {
                visible: boolean(row.as_array().unwrap().len() - 2),
                out_code: integer(row.as_array().unwrap().len() - 1) as u8,
            };
            let discovered = boolean(row.as_array().unwrap().len() - 3);
            let actual = if integer(0) == 0 {
                radar_mobile_registration_visibility(
                    RadarMobileVisibilityFacts {
                        type_invisible: boolean(1),
                        sinking: boolean(2),
                        object_alive: boolean(3),
                        in_limbo: boolean(4),
                        owner_is_human_player: boolean(5),
                        fresh_in_playfield: boolean(6),
                        shrouded: boolean(7),
                        cloak_state: integer(8),
                        has_sensor: boolean(9),
                        allied_with_current_player: boolean(10),
                        height_leptons: integer(11),
                        veteran_radar_invisible: boolean(12),
                    },
                    discovered,
                )
            } else {
                radar_building_registration_visibility(
                    RadarBuildingVisibilityFacts {
                        type_invisible: boolean(1),
                        in_limbo: boolean(2),
                        owner_is_human_player: boolean(3),
                        fresh_in_playfield: boolean(4),
                        both_corners_shrouded: boolean(5),
                        cloak_state: integer(6),
                        building_cloak_stage: integer(7) as u8,
                        fogged: boolean(8),
                        has_sensor: boolean(9),
                        allied_with_current_player: boolean(10),
                    },
                    discovered,
                )
            };
            assert_eq!(actual, expected, "{row}");
        }
    }
    /// Refactor-parity corpus runs for the `seat_interface_parity` suite.
    pub(super) fn parity_corpus() {
        moved_registration_predicates_match_the_pre_move_client();
    }

}
