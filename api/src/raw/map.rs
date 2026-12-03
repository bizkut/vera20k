//! The map as the seat sees it now (RFC 0002 section 7, `MapState`), and
//! the buildings it remembers under Fog of War (`snapshots`).
//!
//! Every cell layer is read through the game's read gate with the seat's
//! view. Object-dependent layers are reported only on cells the gate says are
//! in sight now (`client_reads::cell_in_sight`, the same decision a client
//! module's `Overlay`/`Ore` reads get). `terrain_changes` compares the live
//! grid with the frame-0 grid the load kept, and `gap_cover` reads the
//! per-viewer gap plane the screen blacks out.

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::map::resolved_terrain::ResolvedTerrainGrid;
use vera20k_core::sim::ext_modules::client_cell_ref;
use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
use vera20k_core::sim::miner::ResourceType;
use vera20k_core::sim::pathfinding::zone_map::ZoneGrid;
use vera20k_core::sim::tiberium::resource_type_for_tiberium_slot;
use vera20k_core::sim::vision::FoggedDrawKind;
use vera20k_core::sim::world::Simulation;
use vera20k_wasm_ext::NAME_OVERLAY;

use super::observe::{cell_point, read, type_reference};
use super::start::{MOVEMENT_ZONES, frame_zero_terrain};
use super::{CellFrame, Reader};
use crate::proto;

/// The map as this reader sees it now, in `frame`: the seat's fog planes and
/// the overlay, ore and gems, radiation, crates, obstruction, live terrain
/// changes and hostile gap cover of cells in current sight (RFC 0002
/// section 7).
///
/// In sight (2) is `client_reads::cell_in_sight`, the gate's own cell-sight
/// decision (the fog option and sight, not under a hostile gap); explored (1)
/// is the gate's `Revealed` cell property. A spectator with the whole map
/// sees every cell.
pub(super) fn map_state(
    scenario: &HeadlessScenario,
    reader: Reader,
    view: &ClientView<'_>,
    frame: CellFrame,
) -> proto::MapState {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let terrain = sim.resolved_terrain();
    let zero = frame_zero_terrain(scenario);
    let zones = sim.zone_grid();
    // The zone planes are rebuilt on connectivity changes, so one comparison
    // of the retained frame-0 topology with the live one tells every cell
    // whether its zone numbers can differ at all.
    let zones_differ = zones.is_some_and(|zones| !zones.frame_zero_zones_unchanged());
    let seat = match reader {
        Reader::Seat(player_id) => sim.houses().order().get(player_id as usize).copied(),
        Reader::WholeMap => None,
    };
    let len = frame.len();
    let mut visibility = vec![0u8; len];
    let mut ore = vec![0u32; len];
    let mut gems = vec![0u32; len];
    let mut radiation = vec![0u32; len];
    let mut crates = vec![0u8; len];
    let mut gap_cover = vec![0u8; len];
    let mut overlay = vec![0u32; len];
    let mut obstructed = vec![0u8; len];
    let mut terrain_changes = Vec::new();
    for (index, (rx, ry)) in frame.cells().enumerate() {
        let reference = client_cell_ref(rx, ry);
        let in_sight = client_reads::cell_in_sight(view, rx, ry);
        if let Some(house) = seat {
            // The gap plane is per viewer (`FLAG_GAP_COVERED`): the cells a
            // hostile generator blacks out, which the gate already hides
            // objects on.
            gap_cover[index] = u8::from(sim.fog().is_cell_gap_covered(house, rx, ry));
        }
        if in_sight {
            visibility[index] = 2;
            obstructed[index] =
                u8::from(read(view, reference, "Obstructed").is_some_and(|value| value != 0));
            // `CellClass::Get_Tiberium_Value @ 0x00485020`: ore and gems
            // together.
            ore[index] = read(view, reference, "Ore")
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0);
            overlay[index] = read(view, reference, "Overlay")
                .and_then(overlay_index)
                .unwrap_or(0);
            gems[index] = gem_amount(view, rules, reference);
            radiation[index] = radiation_level(sim, rx, ry);
            crates[index] = u8::from(is_crate(view, rules, reference));
            if let Some(change) = terrain_change(terrain, zero, zones, zones_differ, rx, ry) {
                terrain_changes.push(change);
            }
        } else if read(view, reference, "Revealed").is_some_and(|value| value != 0) {
            visibility[index] = 1;
        }
    }
    proto::MapState {
        visibility: Some(frame.grid8(visibility)),
        ore: Some(frame.grid32(&ore)),
        overlay: Some(frame.grid32(&overlay)),
        obstructed: Some(frame.grid8(obstructed)),
        gems: Some(frame.grid32(&gems)),
        radiation: Some(frame.grid32(&radiation)),
        crate_: Some(frame.grid8(crates)),
        terrain_changes,
        gap_cover: Some(frame.grid8(gap_cover)),
    }
}

/// The protocol's overlay value: the overlay type index plus one, or 0 for
/// none (RFC 0002 section 7, `MapState.overlay`).
fn overlay_index(reference: i64) -> Option<u32> {
    if reference == 0 {
        return Some(0);
    }
    let (kind, id) = type_reference(reference)?;
    (kind == NAME_OVERLAY).then(|| id.saturating_add(1))
}

/// The overlay type index on `reference`, from the gate's `Overlay` property.
pub(super) fn overlay_type(view: &ClientView<'_>, reference: i64) -> Option<u8> {
    let plus_one = overlay_index(read(view, reference, "Overlay")?)?;
    u8::try_from(plus_one.checked_sub(1)?).ok()
}

/// The gem part of a cell's resource: `CellClass::Get_Tiberium_Value`'s whole
/// value when the cell's `[Tiberiums]` type is the gem slot
/// (`sim::tiberium::resource_type_for_tiberium_slot`, the `[Storage]` slot 1
/// the pip draw reads as gems), 0 otherwise. `MapState.ore` keeps ore and
/// gems together, as the protocol documents.
fn gem_amount(
    view: &ClientView<'_>,
    rules: &vera20k_core::rules::ruleset::RuleSet,
    reference: i64,
) -> u32 {
    let Some(overlay) = overlay_type(view, reference) else {
        return 0;
    };
    let Ok(Some(tiberium)) = rules
        .overlay_registry()
        .tiberium_type_for_overlay(&rules.tiberium_types, overlay)
    else {
        return 0;
    };
    if resource_type_for_tiberium_slot(tiberium) != ResourceType::Gem {
        return 0;
    }
    read(view, reference, "Ore")
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0)
}

/// `CellClass+0x44`'s overlay is a crate (`[OverlayTypes] Crate=yes`), the
/// type `CratePlacement` installs on a crate cell.
fn is_crate(
    view: &ClientView<'_>,
    rules: &vera20k_core::rules::ruleset::RuleSet,
    reference: i64,
) -> bool {
    overlay_type(view, reference)
        .and_then(|overlay| rules.overlay_registry().flags(overlay))
        .is_some_and(|flags| flags.crate_type)
}

/// A cell's radiation level, `RadiationState::cell_level` (`CellClass+0x128`
/// per-cell level). A finite nonnegative level truncates to the protocol's
/// unsigned grid value.
fn radiation_level(sim: &Simulation, rx: u16, ry: u16) -> u32 {
    let level = sim.radiation().cell_level((rx, ry));
    if level.is_finite() && level > 0.0 {
        level as u32
    } else {
        0
    }
}

/// A cell whose live height, land type or zone numbers differ from frame 0
/// (RFC 0002 section 7). `start_raw`'s grids are the frame-0 values; the zone
/// comparison uses the topology `ZoneGrid` kept from the load, because the
/// live rows are rebuilt when connectivity changes.
fn terrain_change(
    terrain: Option<&ResolvedTerrainGrid>,
    zero: Option<&ResolvedTerrainGrid>,
    zones: Option<&ZoneGrid>,
    zones_differ: bool,
    rx: u16,
    ry: u16,
) -> Option<proto::TerrainChange> {
    let live = terrain?.cell(rx, ry)?;
    let frame_zero = zero?.cell(rx, ry)?;
    let height_changed = live.level != frame_zero.level;
    let land_changed = live.land_type != frame_zero.land_type;
    let mut zones_changed = false;
    if zones_differ && let (Some(zones), Some(terrain)) = (zones, terrain) {
        for (movement_zone, _) in MOVEMENT_ZONES {
            let live_zone = zones
                .get_zone_id_native(terrain, (rx, ry), movement_zone, false)
                .unwrap_or(0);
            // A world loaded from a save keeps no load-time topology; it
            // reports no zone change rather than one against nothing.
            if let Some(frame_zero_zone) = zones.frame_zero_zone_id_native((rx, ry), movement_zone)
                && frame_zero_zone != live_zone
            {
                zones_changed = true;
                break;
            }
        }
    }
    if !height_changed && !land_changed && !zones_changed {
        return None;
    }
    let live_zones = match (zones, terrain) {
        (Some(zones), Some(terrain)) => MOVEMENT_ZONES
            .iter()
            .map(|(movement_zone, _)| {
                zones
                    .get_zone_id_native(terrain, (rx, ry), *movement_zone, false)
                    .unwrap_or(0)
            })
            .collect(),
        _ => Vec::new(),
    };
    Some(proto::TerrainChange {
        cell: Some(cell_point(rx, ry)),
        height: i32::from(live.level),
        land_type: u32::from(live.land_type),
        zones: live_zones,
    })
}

/// The buildings the seat remembers under Fog of War: the viewer's frozen
/// records (`vision::fog_objects`, the native `FoggedObjectClass` drawings).
/// The record's source object id is dropped; a snapshot is no object.
pub(super) fn snapshots(sim: &Simulation, player_id: u32) -> Vec<proto::Snapshot> {
    let Some(&viewer) = sim.houses().order().get(player_id as usize) else {
        return Vec::new();
    };
    let mut snapshots: Vec<proto::Snapshot> = sim
        .fog()
        .fogged_objects()
        .values()
        .filter(|record| record.viewer == viewer)
        .filter_map(|record| {
            let drawing = record.drawing.as_ref()?;
            let type_ref = drawing
                .records
                .iter()
                .find(|draw| draw.kind == FoggedDrawKind::Building)?
                .type_ref;
            let type_name = sim.interner().try_resolve(type_ref)?;
            if type_name.is_empty() {
                return None;
            }
            let owner = sim.houses().index_of(drawing.owner)? as u32;
            let &(rx, ry) = record.occupied_cells.first()?;
            Some(proto::Snapshot {
                unit_type: type_name.to_owned(),
                owner,
                cell: Some(cell_point(rx, ry)),
            })
        })
        .collect();
    snapshots.sort_by(|a, b| {
        let cell =
            |snapshot: &proto::Snapshot| snapshot.cell.map_or((0, 0), |cell| (cell.x, cell.y));
        (a.owner, cell(a), a.unit_type.as_str()).cmp(&(b.owner, cell(b), b.unit_type.as_str()))
    });
    snapshots
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::fixture;
    use crate::raw::observe::read;
    use crate::raw::{Reader, seat_view, start::cell_frame};

    use super::{ResourceType, resource_type_for_tiberium_slot};

    fn offset(frame: CellFrame, rx: u16, ry: u16) -> usize {
        usize::from(ry - frame.origin_y) * usize::from(frame.width)
            + usize::from(rx - frame.origin_x)
    }

    fn value8(image: &proto::ImageData, frame: CellFrame, rx: u16, ry: u16) -> u8 {
        image.data[offset(frame, rx, ry)]
    }

    fn value32(image: &proto::ImageData, frame: CellFrame, rx: u16, ry: u16) -> u32 {
        let at = offset(frame, rx, ry) * 4;
        u32::from_le_bytes([
            image.data[at],
            image.data[at + 1],
            image.data[at + 2],
            image.data[at + 3],
        ])
    }

    /// `MapState.gems` splits the gem part out of `ore`: on a cell whose
    /// `[Tiberiums]` type is the ore slot, `gems` is 0 and `ore` is the
    /// gate's whole value, so `gems + ore` is still the old ore layer; a gem
    /// cell carries its whole value in `gems` and the same total in `ore`.
    /// A cell outside the seat's sight reports 0. Fails without the new
    /// layer (the field does not exist) and against a split that drops or
    /// doubles a value.
    #[test]
    #[ignore = "requires the retail install: RA2_DIR with XMP29U2.MAP"]
    fn map_state_splits_gems_from_ore_on_a_seen_field() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let frame = cell_frame(&scenario);
            let rules = &scenario.runtime.resources.rules;
            let seat_gate = seat_view(&scenario, Reader::Seat(0));
            let whole_gate = seat_view(&scenario, Reader::WholeMap);
            let seat = map_state(&scenario, Reader::Seat(0), &seat_gate, frame);
            let whole = map_state(&scenario, Reader::WholeMap, &whole_gate, frame);
            let seat_visibility = seat.visibility.as_ref().expect("visibility");
            let whole_ore = whole.ore.as_ref().expect("ore");
            let whole_gems = whole.gems.as_ref().expect("gems");
            let seat_ore = seat.ore.as_ref().expect("ore");
            let seat_gems = seat.gems.as_ref().expect("gems");

            let tiberium = |reference| {
                super::overlay_type(&whole_gate, reference).and_then(|overlay| {
                    rules
                        .overlay_registry()
                        .tiberium_type_for_overlay(&rules.tiberium_types, overlay)
                        .ok()
                        .flatten()
                })
            };
            let mut seen_ore = false;
            for (rx, ry) in frame.cells() {
                let reference = vera20k_core::sim::ext_modules::client_cell_ref(rx, ry);
                match tiberium(reference).map(resource_type_for_tiberium_slot) {
                    Some(ResourceType::Ore) => {
                        let total = value32(whole_ore, frame, rx, ry);
                        assert_eq!(value32(whole_gems, frame, rx, ry), 0);
                        assert_eq!(
                            read(&whole_gate, reference, "Ore"),
                            Some(i64::from(total)),
                            "the whole value is the old ore layer"
                        );
                        if value8(seat_visibility, frame, rx, ry) == 2 {
                            seen_ore = true;
                            assert_eq!(value32(seat_ore, frame, rx, ry), total);
                            assert_eq!(value32(seat_gems, frame, rx, ry), 0);
                        } else {
                            assert_eq!(value32(seat_ore, frame, rx, ry), 0);
                            assert_eq!(value32(seat_gems, frame, rx, ry), 0);
                        }
                    }
                    Some(ResourceType::Gem) => {
                        let total = value32(whole_ore, frame, rx, ry);
                        assert_eq!(value32(whole_gems, frame, rx, ry), total);
                    }
                    None => {
                        assert_eq!(value32(whole_gems, frame, rx, ry), 0);
                    }
                }
            }
            assert!(seen_ore, "the seat's sight covers an ore field");
        });
    }

    /// The whole-map view and the seat's own view report the same radiation
    /// and crate values on cells both can see, and no object-dependent value
    /// at all where only the whole-map view sees. Fails if a layer leaks the
    /// spectator's map into a seat's observation.
    #[test]
    #[ignore = "requires the retail install: RA2_DIR with XMP29U2.MAP"]
    fn map_state_dynamic_layers_follow_sight() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let frame = cell_frame(&scenario);
            let seat_gate = seat_view(&scenario, Reader::Seat(0));
            let whole_gate = seat_view(&scenario, Reader::WholeMap);
            let seat = map_state(&scenario, Reader::Seat(0), &seat_gate, frame);
            let whole = map_state(&scenario, Reader::WholeMap, &whole_gate, frame);
            let seat_visibility = seat.visibility.as_ref().expect("visibility");
            let whole_visibility = whole.visibility.as_ref().expect("visibility");
            let seat_radiation = seat.radiation.as_ref().expect("radiation");
            let whole_radiation = whole.radiation.as_ref().expect("radiation");
            let seat_crate = seat.crate_.as_ref().expect("crate");
            let whole_crate = whole.crate_.as_ref().expect("crate");

            for (rx, ry) in frame.cells() {
                let seat_sees = value8(seat_visibility, frame, rx, ry) == 2;
                let whole_sees = value8(whole_visibility, frame, rx, ry) == 2;
                if !seat_sees {
                    assert_eq!(value32(seat_radiation, frame, rx, ry), 0);
                    assert_eq!(value8(seat_crate, frame, rx, ry), 0);
                }
                if seat_sees && whole_sees {
                    assert_eq!(
                        value32(seat_radiation, frame, rx, ry),
                        value32(whole_radiation, frame, rx, ry),
                        "radiation at ({rx}, {ry})"
                    );
                    assert_eq!(
                        value8(seat_crate, frame, rx, ry),
                        value8(whole_crate, frame, rx, ry),
                        "crate at ({rx}, {ry})"
                    );
                }
            }
        });
    }
}
