//! The map at frame 0 (RFC 0002 section 7, `StartRaw`) and the cell frame
//! every grid uses.
//!
//! `StartRaw` is static map data, so it reads the map's public owners
//! directly (`ResolvedTerrainGrid`, `ZoneGrid`, `TerrainObjectStore`,
//! `MapFile`) rather than the read gate: frame 0 has no visibility to gate,
//! and RFC 0002 section 6 makes the static grids the frame-0 map. Every
//! *per-observation* value still goes through `client_reads` ([`super::observe`]).

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::map::playfield::PlayfieldBounds;
use vera20k_core::map::resolved_terrain::{ResolvedTerrainCell, ResolvedTerrainGrid};
use vera20k_core::map::skirmish_scenarios::{SkirmishScenarioRecord, SkirmishScenarioSource};
use vera20k_core::map::tube_facts::TubeSource;
use vera20k_core::map::waypoints::{MULTIPLAYER_START_WAYPOINTS, skirmish_player_capacity};
use vera20k_core::rules::locomotor_type::{MovementZone, SpeedType};
use vera20k_core::rules::terrain_rules::LandType;

use crate::proto;

use super::CellFrame;

/// The frame-0 terrain: the immutable base grid the load's own resolution
/// produced, before any match write. RFC 0002 section 7 makes `StartRaw` and
/// a `TerrainChange` comparison the map at frame 0, so both read this rather
/// than the live grid (`SimResources::terrain_template`, kept by the app for
/// static rendering and by the headless loader for this reader). A world
/// without one (an old fixture) reads its live grid, which is then frame 0.
pub(super) fn frame_zero_terrain(scenario: &HeadlessScenario) -> Option<&ResolvedTerrainGrid> {
    scenario
        .runtime
        .resources
        .terrain_template
        .as_ref()
        .or_else(|| scenario.sim().resolved_terrain())
}

/// `Passable.<SpeedType>` order (RFC 0001 appendix 7.6): the binary
/// `SpeedType` table at `0x81DA58`, which is also the property order.
const SPEED_TYPES: [(SpeedType, &str); 8] = [
    (SpeedType::Foot, "Foot"),
    (SpeedType::Track, "Track"),
    (SpeedType::Wheel, "Wheel"),
    (SpeedType::Hover, "Hover"),
    (SpeedType::Winged, "Winged"),
    (SpeedType::Float, "Float"),
    (SpeedType::Amphibious, "Amphibious"),
    (SpeedType::FloatBeach, "FloatBeach"),
];

/// `Zone.<MovementZone>` order (RFC 0001 appendix 7.6,
/// `MovementZone::all_ground`): the game's movement-zone rows. The native
/// reader spells row 6 `Subterannean` (`0x00474E40`), so the property name is
/// kept verbatim.
pub(super) const MOVEMENT_ZONES: [(MovementZone, &str); 13] = [
    (MovementZone::Normal, "Normal"),
    (MovementZone::Crusher, "Crusher"),
    (MovementZone::Destroyer, "Destroyer"),
    (MovementZone::AmphibiousDestroyer, "AmphibiousDestroyer"),
    (MovementZone::AmphibiousCrusher, "AmphibiousCrusher"),
    (MovementZone::Amphibious, "Amphibious"),
    (MovementZone::Subterranean, "Subterrannean"),
    (MovementZone::Infantry, "Infantry"),
    (MovementZone::InfantryDestroyer, "InfantryDestroyer"),
    (MovementZone::Fly, "Fly"),
    (MovementZone::Water, "Water"),
    (MovementZone::WaterBeach, "WaterBeach"),
    (MovementZone::CrusherAll, "CrusherAll"),
];

/// The grids' cell frame: the bounding box of the map's playable cells.
///
/// The playable cells are the ones `MapClass::In_Bounds @ 0x00568300`
/// admits: with `W` the `[Map] Size=` width and `H` its height, a cell
/// `(x, y)` exists when `W < x + y <= W + 2H`, `x - y < W` and `y - x < W`
/// (`map::playfield::SizeDiamond`; `MapClass::Resize @ 0x00565C10` allocates
/// exactly these, and `NativeAllocatedCellCursor::reset` starts the walk at
/// `(1, W)`). That set spans `1 ..= W + H - 1` in both coordinates, so the
/// frame's origin is `(1, 1)` and its size `(W + H - 1, W + H - 1)`. A cell
/// inside the frame but outside the diamond is reported `in_map = 0`.
pub(crate) fn cell_frame(scenario: &HeadlessScenario) -> CellFrame {
    let sim = scenario.sim();
    let Some((width, height)) = sim.map_size_diamond() else {
        return CellFrame {
            origin_x: 0,
            origin_y: 0,
            width: 0,
            height: 0,
        };
    };
    // `Size=` values reach here as signed words straight from the INI; a
    // malformed header leaves no playable cell rather than a huge grid.
    if width <= 0 || height <= 0 {
        return CellFrame {
            origin_x: 0,
            origin_y: 0,
            width: 0,
            height: 0,
        };
    }
    let span = i64::from(width) + i64::from(height) - 1;
    // The allocated cell array bounds every real cell (its width is the
    // largest coordinate plus one), so a malformed `Size=` cannot ask for a
    // frame larger than the map's cells. The span keeps `origin + column`
    // inside `u16`.
    let mut span = span.clamp(0, i64::from(u16::MAX - 1));
    if let Some(terrain) = sim.resolved_terrain() {
        let extent = i64::from(terrain.width().max(terrain.height())) - 1;
        span = span.min(extent).max(0);
    }
    let span = u16::try_from(span).unwrap_or(0);
    CellFrame {
        origin_x: 1,
        origin_y: 1,
        width: span,
        height: span,
    }
}

/// The map at frame 0, in `frame`.
pub(crate) fn start_raw(scenario: &HeadlessScenario, frame: CellFrame) -> proto::StartRaw {
    let sim = scenario.sim();
    let terrain = frame_zero_terrain(scenario);
    let live_zones = sim.zone_grid();
    let rules = &scenario.runtime.resources.rules;
    let header = &scenario.map.header;

    let len = frame.len();
    let mut in_map = Vec::with_capacity(len);
    let mut terrain_height = Vec::with_capacity(len);
    let mut land_type = Vec::with_capacity(len);
    let mut ramp = Vec::with_capacity(len);
    let mut buildable = Vec::with_capacity(len);
    let mut passable: Vec<Vec<u8>> = SPEED_TYPES
        .iter()
        .map(|_| Vec::with_capacity(len))
        .collect();
    let mut zone_grids: Vec<Vec<u32>> = MOVEMENT_ZONES
        .iter()
        .map(|_| Vec::with_capacity(len))
        .collect();

    for (rx, ry) in frame.cells() {
        // `MapClass::In_Bounds @ 0x00568300`.
        in_map.push(u8::from(sim.map_cell_in_bounds((rx as i16, ry as i16))));
        let cell = terrain.and_then(|terrain| terrain.cell(rx, ry));
        terrain_height.push(cell.map_or(0, |cell| cell.level));
        land_type.push(cell.map_or(0, |cell| cell.land_type));
        // `ResolvedTerrainCell::slope_type` is the TMP slope number the
        // renderer indexes (1-16; 0 is flat), RFC 0002 section 7's `ramp`.
        ramp.push(cell.map_or(0, |cell| cell.slope_type));
        // `ResolvedTerrainCell::base_build_blocked` is the land row's
        // `Buildable=` result plus ramps (TMP metadata `build_blocked`), the
        // terrain before objects, overlays and the build area.
        buildable.push(u8::from(cell.is_some_and(|cell| !cell.base_build_blocked)));
        for (grid, (speed, _)) in passable.iter_mut().zip(SPEED_TYPES) {
            // The owner behind the `Passable.<SpeedType>` cell property
            // (RFC 0001 appendix 7.6, `client_reads`' `cell_property`): the
            // land row's cost for that SpeedType, passable when the native
            // reader holds a nonzero cost (0 is impassable, an unbound row is
            // the zero row). `ResolvedTerrainGrid::land_speed_costs` projects
            // exactly these `TerrainRules` rows (`land_speed_cost_profiles`).
            grid.push(u8::from(cell.is_some_and(|cell| {
                LandType::from_index(cell.land_type)
                    .and_then(|land| rules.terrain_rules.row(land).cost_for_speed_type(speed))
                    .is_some_and(|cost| !cost.is_zero())
            })));
        }
        // `MapClass::GetZoneID @ 0x0056D230` with the bridge check off, as
        // the `Zone.<MovementZone>` cell property reads it.
        for (grid, (zone, _)) in zone_grids.iter_mut().zip(MOVEMENT_ZONES) {
            grid.push(match (terrain, live_zones) {
                (Some(terrain), Some(zones)) => zones
                    .get_zone_id_native(terrain, (rx, ry), zone, false)
                    .unwrap_or(0),
                _ => 0,
            });
        }
    }

    let passable = passable
        .into_iter()
        .zip(SPEED_TYPES)
        .map(|(grid, (_, name))| proto::SpeedTypeGrid {
            speed_type: name.to_owned(),
            grid: Some(frame.grid8(grid)),
        })
        .collect();
    let zones = zone_grids
        .into_iter()
        .zip(MOVEMENT_ZONES)
        .map(|(grid, (_, name))| proto::ZoneGrid {
            movement_zone: name.to_owned(),
            grid: Some(frame.grid32(&grid)),
        })
        .collect();

    // `[Basic] Name`, `Author`, the map's player limits and game modes: the
    // Skirmish map record's own readers (`SkirmishScenarioRecord::
    // concrete_from_ini`, `SessionClass::ParseMultiplayerMapHeader @
    // 0x006994F0` for the loose-map header). The source and file name only
    // classify the row, which this reader does not use. Stock PKT rows keep
    // their bounds in the PKT section, not the payload, so a payload without
    // `[Basic] MaxPlayers=` seats as many starts as it authors.
    let record = SkirmishScenarioRecord::concrete_from_ini(
        0,
        SkirmishScenarioSource::Synthetic,
        "",
        &scenario.map.ini,
    );
    let max_players = record
        .max_players
        .map(u32::from)
        .or_else(|| {
            u32::try_from(skirmish_player_capacity(&scenario.map.ini))
                .ok()
                .filter(|capacity| *capacity != 0)
        })
        .unwrap_or(0);
    let min_players = record.min_players.map(u32::from).unwrap_or(0);
    // `MapClass::Set_Clipped_LocalSize @ 0x00567230` normalizes the raw
    // `[Map] LocalSize=` against the map's Size, so the reported rectangle is
    // the part the screen scrolls over and lies inside `map_size`.
    let local = PlayfieldBounds::from_map_header(header);
    let clamp = |value: i32| u32::try_from(value.max(0)).unwrap_or(0);

    proto::StartRaw {
        map_size: Some(proto::Size2D {
            x: header.width,
            y: header.height,
        }),
        origin: Some(proto::CellPoint {
            x: u32::from(frame.origin_x),
            y: u32::from(frame.origin_y),
        }),
        grid_size: Some(frame.size()),
        in_map: Some(frame.grid8(in_map)),
        terrain_height: Some(frame.grid8(terrain_height)),
        land_type: Some(frame.grid8(land_type)),
        buildable: Some(frame.grid8(buildable)),
        passable,
        zones,
        start_locations: start_locations(scenario),
        waypoints: waypoints(scenario),
        terrain_objects: terrain_objects(scenario),
        theater: header.theater.clone(),
        local_size: Some(proto::Rect {
            x: clamp(local.off_fc),
            y: clamp(local.off_100),
            width: clamp(local.off_104),
            height: clamp(local.off_108),
        }),
        ramp: Some(frame.grid8(ramp)),
        bridges: bridges(scenario, frame),
        tunnels: tunnels(scenario),
        map_name: record.display_name,
        author: record.author.unwrap_or_default(),
        min_players,
        max_players,
        modes: record.game_modes,
    }
}

/// Bridge deck cells and their deck level at frame 0 (RFC 0002 section 7):
/// `ResolvedTerrainCell::has_bridge_deck`, whose level is the second surface
/// over the cell (`bridge_deck_level_if_any`, the high bridge's level + 4 or
/// the low bridge's own level).
fn bridges(scenario: &HeadlessScenario, frame: CellFrame) -> Vec<proto::BridgeDeck> {
    let Some(terrain) = frame_zero_terrain(scenario) else {
        return Vec::new();
    };
    let mut bridges = Vec::new();
    for (rx, ry) in frame.cells() {
        let Some(level) = terrain
            .cell(rx, ry)
            .and_then(ResolvedTerrainCell::bridge_deck_level_if_any)
        else {
            continue;
        };
        bridges.push(proto::BridgeDeck {
            cell: Some(proto::CellPoint {
                x: u32::from(rx),
                y: u32::from(ry),
            }),
            level: i32::from(level),
        });
    }
    bridges
}

/// Each authored `[Tubes]` entry's entry and exit cell at frame 0
/// (`MapClass::ReadTubesINI @ 0x007283C0`; `ResolvedTerrainGrid::tube_facts`).
/// Automatic low-bridge shells carry no path and are not map tunnels.
fn tunnels(scenario: &HeadlessScenario) -> Vec<proto::Tunnel> {
    let Some(terrain) = frame_zero_terrain(scenario) else {
        return Vec::new();
    };
    terrain
        .tube_facts()
        .iter()
        .filter(|tube| tube.source == TubeSource::ExplicitMap)
        .map(|tube| proto::Tunnel {
            entry: Some(proto::CellPoint {
                x: u32::from(tube.entry.0),
                y: u32::from(tube.entry.1),
            }),
            exit: Some(proto::CellPoint {
                x: u32::from(tube.exit.0),
                y: u32::from(tube.exit.1),
            }),
        })
        .collect()
}

/// The map's multiplayer start waypoints, in index order.
///
/// Retail Skirmish maps author slots `0 ..= n - 1` (`MULTIPLAYER_START_WAYPOINTS`;
/// `skirmish_player_capacity` reads the same eight keys), so an entry's
/// position is its start index. A slot the map leaves unset is absent.
fn start_locations(scenario: &HeadlessScenario) -> Vec<proto::CellPoint> {
    let mut starts: Vec<_> = scenario
        .map
        .waypoints
        .iter()
        .filter(|&(index, _)| MULTIPLAYER_START_WAYPOINTS.contains(index))
        .collect();
    starts.sort_by_key(|(index, _)| **index);
    starts
        .into_iter()
        .map(|(_, waypoint)| proto::CellPoint {
            x: u32::from(waypoint.rx),
            y: u32::from(waypoint.ry),
        })
        .collect()
}

/// The map's `[Waypoints]` table at frame 0, in index order.
fn waypoints(scenario: &HeadlessScenario) -> Vec<proto::Waypoint> {
    let mut waypoints: Vec<_> = scenario.map.waypoints.values().collect();
    waypoints.sort_by_key(|waypoint| waypoint.index);
    waypoints
        .into_iter()
        .map(|waypoint| proto::Waypoint {
            index: waypoint.index,
            cell: Some(proto::CellPoint {
                x: u32::from(waypoint.rx),
                y: u32::from(waypoint.ry),
            }),
        })
        .collect()
}

/// Trees, ore mines and the other placed terrain objects at frame 0, by
/// stable id (`TerrainObjectStore`).
fn terrain_objects(scenario: &HeadlessScenario) -> Vec<proto::TerrainObject> {
    let sim = scenario.sim();
    sim.terrain_objects()
        .objects()
        .values()
        .filter_map(|object| {
            let type_name = sim.interner().try_resolve(object.type_ref())?;
            if type_name.is_empty() {
                return None;
            }
            let (rx, ry) = object.cell();
            Some(proto::TerrainObject {
                r#type: type_name.to_owned(),
                cell: Some(proto::CellPoint {
                    x: u32::from(rx),
                    y: u32::from(ry),
                }),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::fixture;

    /// `XMP29U2.MAP` ("The Alamo") is a two-player Skirmish map with a
    /// `LocalSize=` inside its `Size=`. Fails without the new `StartRaw`
    /// fields, and with an
    /// unnormalized or unclamped `LocalSize`.
    #[test]
    #[ignore = "requires the retail install: RA2_DIR with XMP29U2.MAP"]
    fn start_raw_describes_the_alamo_map() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let frame = cell_frame(&scenario);
            let start = start_raw(&scenario, frame);

            assert_eq!(start.max_players, 2, "The Alamo seats two players");
            let size = start.map_size.expect("map size");
            let local = start.local_size.expect("local size");
            assert!(local.x + local.width <= size.x, "{local:?} inside {size:?}");
            assert!(
                local.y + local.height <= size.y,
                "{local:?} inside {size:?}"
            );
            assert_eq!(
                start.grid_size.expect("grid size").x,
                u32::from(frame.width)
            );
            assert!(
                start
                    .ramp
                    .as_ref()
                    .is_some_and(|ramp| ramp.data.len() == frame.len()),
                "one ramp value per cell"
            );
        });
    }
}
