//! `ResponseQuery`: the read-only questions of RFC 0002 section 15.
//!
//! Every answer comes from the owner the RFC names. Object-dependent answers
//! are given only for cells the seat's own screen shows
//! (`client_reads::cell_in_sight`); the pathing answer is the section's one
//! exception and reads the live map exactly as the unit's own pathfinder
//! does. A question that names an object or cell the seat cannot read, or a
//! type no rule defines, answers `Unknown` with nothing more said.

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::rules::locomotor_type::MovementZone;
use vera20k_core::rules::object_type::ObjectCategory;
use vera20k_core::rules::ruleset::RuleSet;
use vera20k_core::rules::superweapon_targeting::TargetReject;
use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
use vera20k_core::sim::ext_modules::{client_techno_type_index, house_ref};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::movement::locomotor::MovementLayer;
use vera20k_core::sim::production::{self, BuildDisabledReason, BuildingPlacementError};
use vera20k_core::sim::world::Simulation;
use vera20k_wasm_ext::{
    ENGAGE_ILLEGAL, ENGAGE_NO_DAMAGE, ENGAGE_OK, ENGAGE_OUT_OF_RANGE, Status, property_id,
};

use super::{Reader, seat_view};
use crate::proto;

/// One answer per query, in request order.
pub(crate) fn query(
    scenario: &HeadlessScenario,
    seat: u32,
    request: &proto::RequestQuery,
) -> proto::ResponseQuery {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let house = sim.houses().order().get(seat as usize).copied();
    // The request's `threat` work: candidates summed over its queries.
    let mut threat_budget = MAX_THREAT_PAIRS;
    // The generated radar surface is map-level: build it once per request.
    let mut radar_geometry = super::alerts::RadarGeometryCache::default();
    let results = request
        .queries
        .iter()
        .map(|query| {
            let Some(house) = house else {
                return unknown(UNKNOWN_SEAT);
            };
            let view = seat_view(scenario, Reader::Seat(seat));
            match query.query.as_ref() {
                Some(proto::query::Query::CursorAction(cursor)) => {
                    cursor_action_answer(sim, rules, &view, house, seat, cursor)
                }
                Some(proto::query::Query::Pathing(pathing)) => {
                    pathing_answer(sim, rules, &view, seat, pathing)
                }
                Some(proto::query::Query::Placement(placement)) => {
                    placement_answer(sim, rules, &view, house, placement)
                }
                Some(proto::query::Query::Buildable(_)) => buildable_answer(sim, rules, house),
                Some(proto::query::Query::Engage(engage)) => {
                    engage_answer(sim, rules, &view, seat, engage)
                }
                Some(proto::query::Query::SuperweaponTarget(target)) => {
                    superweapon_target_answer(sim, rules, &view, house, target)
                }
                Some(proto::query::Query::Radar(radar)) => {
                    radar_answer(radar_geometry.geometry(sim), radar)
                }
                Some(proto::query::Query::Abilities(abilities)) => {
                    abilities_answer(sim, rules, &view, seat, house, abilities)
                }
                Some(proto::query::Query::Threat(threat)) => {
                    let Some(left) = threat_budget.checked_sub(threat.candidate_tags.len()) else {
                        return unknown(TOO_MANY_PAIRS);
                    };
                    threat_budget = left;
                    threat_answer(sim, rules, &view, seat, threat)
                }
                None => unknown(UNKNOWN_QUERY),
            }
        })
        .collect();
    proto::ResponseQuery { results }
}

const UNKNOWN_SEAT: &str = "no such seat";
const UNKNOWN_QUERY: &str = "empty query";
const UNKNOWN_OBJECT: &str = "object not readable";
const TOO_MANY_CANDIDATES: &str = "more than 256 candidates";
const TOO_MANY_PAIRS: &str = "more than 4096 threat candidates in one request";
const UNKNOWN_CELL: &str = "cell outside the map";
const UNKNOWN_SIGHT: &str = "cell not in sight";
const UNKNOWN_TYPE: &str = "unknown type";
const UNKNOWN_ZONE: &str = "unknown movement zone";
const UNKNOWN_ZONES: &str = "no zone data";
const UNKNOWN_RADAR: &str = "no generated radar surface";

fn unknown(reason: &str) -> proto::QueryResult {
    proto::QueryResult {
        result: Some(proto::query_result::Result::Unknown(reason.to_owned())),
    }
}

/// The generated primary radar surface's cell ↔ pixel projection (RFC 0002
/// section 11, moved to `sim::seat_radar`): geometry only, no object and no
/// visibility, and it changes no state.
fn radar_answer(
    surface: Option<vera20k_core::sim::seat_radar::geometry::NativeRadarSurfaceGeometry>,
    query: &proto::QueryRadar,
) -> proto::QueryResult {
    let Some(surface) = surface else {
        return unknown(UNKNOWN_RADAR);
    };
    let (generated_width, generated_height) = surface.generated_size();
    let (aperture_x, aperture_y) = surface.aperture_offset();
    let mut result = proto::RadarResult {
        generated_size: Some(proto::Size2D {
            x: generated_width.max(0) as u32,
            y: generated_height.max(0) as u32,
        }),
        zoom: surface.zoom(),
        aperture_offset: Some(proto::RadarPoint {
            x: aperture_x,
            y: aperture_y,
        }),
        mapped: None,
    };
    match query.ask.as_ref() {
        Some(proto::query_radar::Ask::Cell(cell)) => {
            let (Ok(x), Ok(y)) = (u16::try_from(cell.x), u16::try_from(cell.y)) else {
                return unknown(UNKNOWN_CELL);
            };
            let (x, y) = surface.cell_to_surface_pixel((x, y));
            result.mapped = Some(proto::radar_result::Mapped::Pixel(proto::RadarPoint {
                x,
                y,
            }));
        }
        Some(proto::query_radar::Ask::Pixel(pixel)) => {
            let (x, y) = surface.surface_pixel_to_signed_cell((pixel.x, pixel.y));
            result.mapped = Some(proto::radar_result::Mapped::SignedCell(proto::RadarPoint {
                x: i32::from(x),
                y: i32::from(y),
            }));
        }
        None => return unknown(UNKNOWN_QUERY),
    }
    proto::QueryResult {
        result: Some(proto::query_result::Result::Radar(result)),
    }
}

/// `abilities{unit}` (RFC 0002 section 15): the commands the unit admits now,
/// from the click-resolution predicates. The unit gate is the pathing query's
/// own: the seat must read the unit and it must be the seat's, so a missing,
/// hidden or another player's unit answers one `Unknown` and the question
/// never leaks what the seat cannot see.
fn abilities_answer(
    sim: &Simulation,
    rules: &RuleSet,
    view: &ClientView<'_>,
    seat: u32,
    house: InternedId,
    query: &proto::QueryAbilities,
) -> proto::QueryResult {
    if readable_owner(view, query.unit_tag) != Some(house_ref(seat as usize)) {
        return unknown(UNKNOWN_OBJECT);
    }
    let Some(control) = super::click::control(sim, seat, house) else {
        return unknown(UNKNOWN_SEAT);
    };
    let Some(entity) = sim.entities().get(query.unit_tag) else {
        return unknown(UNKNOWN_OBJECT);
    };
    let Some(abilities) = vera20k_core::sim::seat_abilities::unit_abilities(
        sim,
        rules,
        &control,
        house,
        query.unit_tag,
    ) else {
        return unknown(UNKNOWN_OBJECT);
    };
    let unit_type = sim.interner().resolve(entity.type_ref()).to_owned();
    proto::QueryResult {
        result: Some(proto::query_result::Result::Abilities(
            proto::AbilitiesResult {
                unit_tag: query.unit_tag,
                unit_type,
                abilities: abilities
                    .into_iter()
                    .map(|ability| proto::UnitAbility {
                        command: ability.command,
                        name: super::act::row_name(ability.command).to_owned(),
                        needs_point: ability.needs_point,
                    })
                    .collect(),
            },
        )),
    }
}

fn cursor_action_answer(
    sim: &Simulation,
    rules: &RuleSet,
    view: &ClientView<'_>,
    house: InternedId,
    seat: u32,
    query: &proto::QueryCursorAction,
) -> proto::QueryResult {
    use super::click;
    use vera20k_core::sim::seat_cursor::{self, ActionQuery, CursorAction, OrderMode};
    let selected = match click::selection(sim, house, &query.unit_tags) {
        Ok(selected) => selected,
        Err(reason) => return unknown(reason),
    };
    let (tag, cell) = match query.target.as_ref() {
        Some(proto::query_cursor_action::Target::Cell(cell)) => (None, Some(cell)),
        Some(proto::query_cursor_action::Target::UnitTag(tag)) => {
            (Some(*tag), query.fallback_cell.as_ref())
        }
        None => return unknown(UNKNOWN_QUERY),
    };
    let (cell, hover) = match click::target(sim, view, tag, cell) {
        Ok(click::Target::Cell { cell, .. }) => (cell, None),
        Ok(click::Target::Object(id)) => {
            let Some(cell) = sim.object_coords_cell(id) else {
                return unknown(UNKNOWN_OBJECT);
            };
            let hover = client_reads::cell_in_sight(view, cell.0, cell.1)
                .then(|| seat_cursor::hover_object_by_id(sim, id, house))
                .flatten();
            (cell, hover)
        }
        Err(reason) => return unknown(reason),
    };
    let Some(control) = click::control(sim, seat, house) else {
        return unknown(UNKNOWN_SEAT);
    };
    let keys = query.modifiers.as_ref();
    let ctrl = keys.is_some_and(|keys| keys.ctrl);
    let shift = keys.is_some_and(|keys| keys.shift);
    let alt = keys.is_some_and(|keys| keys.alt);
    let modifier = vera20k_core::sim::seat_interface::resolve_order_modifiers_for_selection(
        sim,
        Some(rules),
        &selected,
        ctrl,
        shift,
        alt,
    );
    let action = if selected.is_empty() {
        let hover = hover.and_then(|hover| hover.techno()).filter(|hover| {
            sim.object_is_selectable_for_viewer(hover.stable_id, rules, Some(house))
                && sim.entities().get(hover.stable_id).is_some_and(|entity| {
                    !seat_cursor::no_selection_refuses_select(entity, Some(sim.fog()), Some(house))
                })
        });
        seat_cursor::no_selection_cursor(hover.as_ref())
    } else {
        let query = ActionQuery {
            sim,
            rules: Some(rules),
            overlays: Some(rules.overlay_registry()),
            control,
            viewer: Some(house),
            selected: &selected,
            modifier,
            force_move_key: alt,
            force_fire_key: ctrl,
            order_mode: OrderMode::Move,
            planning: false,
            mouse_over: true,
            full_visibility: false,
        };
        query.selection_action(cell, hover).0
    };
    proto::QueryResult {
        result: Some(proto::query_result::Result::CursorAction(
            click::cursor_result(action.unwrap_or(CursorAction::Default)),
        )),
    }
}

/// A reference this seat can read and the house it belongs to, or `None`.
fn readable_owner(view: &ClientView<'_>, tag: u64) -> Option<i64> {
    let owner = property_id("Owner")?;
    match client_reads::get(view, tag as i64, owner) {
        Ok((value, Status::Ok)) => Some(value),
        _ => None,
    }
}

/// The movement zone and layer a seat's own read gives for `tag`.
fn unit_zone_and_layer(
    rules: &RuleSet,
    view: &ClientView<'_>,
    tag: u64,
) -> Option<(MovementZone, MovementLayer)> {
    let type_prop = property_id("Type")?;
    let (type_ref, status) = client_reads::get(view, tag as i64, type_prop).ok()?;
    if status != Status::Ok {
        return None;
    }
    let index = client_techno_type_index(type_ref)?;
    let object = rules.all_objects().nth(index as usize)?;
    if object.movement_zone == MovementZone::Invalid {
        return None;
    }
    let layer_prop = property_id("Layer")?;
    let (layer, status) = client_reads::get(view, tag as i64, layer_prop).ok()?;
    if status != Status::Ok {
        return None;
    }
    Some((object.movement_zone, movement_layer(layer)?))
}

/// The displayed layer's In_Which_Layer number (`0x006D4B50` callers and
/// `ObjectClass::In_Which_Layer`) as the pathfinder's own layer: 0
/// underground, 1 the bridge deck, 2 ground, 3 and 4 above the ground, which
/// take the air row.
fn movement_layer(index: i64) -> Option<MovementLayer> {
    Some(match index {
        0 => MovementLayer::Underground,
        1 => MovementLayer::Bridge,
        2 => MovementLayer::Ground,
        3 | 4 => MovementLayer::Air,
        _ => return None,
    })
}

/// A unit's cell from its readable lepton position.
fn unit_cell(view: &ClientView<'_>, tag: u64) -> Option<(u16, u16)> {
    let (x, status) = client_reads::get(view, tag as i64, property_id("X")?).ok()?;
    if status != Status::Ok {
        return None;
    }
    let (y, status) = client_reads::get(view, tag as i64, property_id("Y")?).ok()?;
    if status != Status::Ok {
        return None;
    }
    Some((
        u16::try_from(i32::try_from(x).ok()?.div_euclid(256)).ok()?,
        u16::try_from(i32::try_from(y).ok()?.div_euclid(256)).ok()?,
    ))
}

fn movement_zone_named(name: &str) -> Option<MovementZone> {
    MovementZone::all_ground()
        .iter()
        .copied()
        .find(|zone| zone.name().eq_ignore_ascii_case(name))
}

fn pathing_answer(
    sim: &Simulation,
    rules: &RuleSet,
    view: &ClientView<'_>,
    seat: u32,
    query: &proto::QueryPathing,
) -> proto::QueryResult {
    let Some(to) = query.to.as_ref().and_then(cell_point) else {
        return unknown(UNKNOWN_CELL);
    };
    let Some(terrain) = sim.resolved_terrain() else {
        return unknown(UNKNOWN_ZONES);
    };
    if terrain.cell(to.0, to.1).is_none() {
        return unknown(UNKNOWN_CELL);
    }
    let (from, from_layer, zone, unit) = match query.from.as_ref() {
        Some(proto::query_pathing::From::UnitTag(tag)) => {
            let tag = *tag;
            if readable_owner(view, tag) != Some(house_ref(seat as usize)) {
                return unknown(UNKNOWN_OBJECT);
            }
            let Some((zone, layer)) = unit_zone_and_layer(rules, view, tag) else {
                return unknown(UNKNOWN_OBJECT);
            };
            let Some(cell) = unit_cell(view, tag) else {
                return unknown(UNKNOWN_OBJECT);
            };
            (cell, layer, zone, Some(tag))
        }
        Some(proto::query_pathing::From::Cell(cell)) => {
            let Some(cell) = cell_point(cell) else {
                return unknown(UNKNOWN_CELL);
            };
            if terrain.cell(cell.0, cell.1).is_none() {
                return unknown(UNKNOWN_CELL);
            }
            let Some(zone) = movement_zone_named(&query.movement_zone) else {
                return unknown(UNKNOWN_ZONE);
            };
            (cell, MovementLayer::Ground, zone, None)
        }
        None => return unknown(UNKNOWN_CELL),
    };
    let Some(zones) = sim.zone_grid() else {
        return unknown(UNKNOWN_ZONES);
    };
    let reachable = zones.can_reach(zone, from, from_layer, to, MovementLayer::Ground);
    // The path is the section's one answer from the live map beyond sight:
    // it is what ordering the unit there would reveal.
    let path_length_cells = if query.path_length {
        unit.and_then(|tag| sim.path_length_for(rules, tag, to))
    } else {
        None
    };
    proto::QueryResult {
        result: Some(proto::query_result::Result::Pathing(proto::PathingResult {
            reachable,
            path_length_cells,
        })),
    }
}

fn placement_answer(
    sim: &Simulation,
    rules: &RuleSet,
    view: &ClientView<'_>,
    house: InternedId,
    query: &proto::QueryPlacement,
) -> proto::QueryResult {
    let Some(object) = rules.object(&query.r#type) else {
        return unknown(UNKNOWN_TYPE);
    };
    if object.category != ObjectCategory::Building {
        return unknown(UNKNOWN_TYPE);
    }
    let owner = sim.interner().resolve(house);
    let mut cells = Vec::with_capacity(query.cells.len());
    for anchor in &query.cells {
        let Some((rx, ry)) = cell_point(anchor) else {
            return unknown(UNKNOWN_CELL);
        };
        if !client_reads::cell_in_sight(view, rx, ry) {
            return unknown(UNKNOWN_SIGHT);
        }
        let Some(preview) = production::placement_preview_for_owner_with_overlays(
            sim,
            rules,
            Some(house),
            owner,
            &query.r#type,
            rx,
            ry,
            Some(rules.overlay_registry()),
        ) else {
            return unknown(UNKNOWN_TYPE);
        };
        // The foundation's own contents are what the cursor colors, so each
        // of its cells needs the seat's sight too.
        if preview
            .cells
            .iter()
            .any(|cell| !client_reads::cell_in_sight(view, cell.coord.0, cell.coord.1))
        {
            return unknown(UNKNOWN_SIGHT);
        }
        cells.push(proto::PlacementCell {
            anchor: Some(proto::CellPoint {
                x: u32::from(rx),
                y: u32::from(ry),
            }),
            valid: preview.valid,
            in_build_area: preview.in_build_area,
            reason: preview
                .reason
                .as_ref()
                .map(placement_error)
                .unwrap_or_default(),
            foundation: preview
                .cells
                .iter()
                .map(|cell| proto::FoundationCell {
                    cell: Some(proto::CellPoint {
                        x: u32::from(cell.coord.0),
                        y: u32::from(cell.coord.1),
                    }),
                    valid: cell.valid,
                })
                .collect(),
        });
    }
    proto::QueryResult {
        result: Some(proto::query_result::Result::Placement(
            proto::PlacementResult { cells },
        )),
    }
}

fn buildable_answer(sim: &Simulation, rules: &RuleSet, house: InternedId) -> proto::QueryResult {
    let owner = sim.interner().resolve(house);
    let options = production::build_options_for_owner(sim, rules, owner)
        .into_iter()
        .map(|option| proto::BuildOption {
            r#type: sim.interner().resolve(option.type_id).to_owned(),
            enabled: option.enabled,
            cost: option.cost,
            at_build_limit: option.at_build_limit,
            reason: option
                .reason
                .as_ref()
                .map(build_disabled)
                .unwrap_or_default(),
            factory_kind: option.queue_category.label().to_owned(),
        })
        .collect();
    proto::QueryResult {
        result: Some(proto::query_result::Result::Buildable(
            proto::BuildableResult { options },
        )),
    }
}

fn engage_answer(
    sim: &Simulation,
    rules: &RuleSet,
    view: &ClientView<'_>,
    seat: u32,
    query: &proto::QueryEngage,
) -> proto::QueryResult {
    let Some(owner) = readable_owner(view, query.shooter_tag) else {
        return unknown(UNKNOWN_OBJECT);
    };
    if owner != house_ref(seat as usize) {
        return unknown(UNKNOWN_OBJECT);
    }
    if readable_owner(view, query.target_tag).is_none() {
        return unknown(UNKNOWN_OBJECT);
    }
    let code = match sim.engage_check_for(rules, query.shooter_tag, query.target_tag) {
        ENGAGE_OK => proto::EngageCode::Ok,
        ENGAGE_ILLEGAL => proto::EngageCode::Illegal,
        ENGAGE_OUT_OF_RANGE => proto::EngageCode::OutOfRange,
        ENGAGE_NO_DAMAGE => proto::EngageCode::NoDamage,
        _ => proto::EngageCode::Unspecified,
    };
    proto::QueryResult {
        result: Some(proto::query_result::Result::Engage(proto::EngageResult {
            code: code as i32,
        })),
    }
}

/// Candidates one `threat` query may name: its work bound.
const MAX_THREAT_CANDIDATES: usize = 256;
/// Candidates the `threat` queries of one request may name in all; a
/// query past it answers `Unknown`.
const MAX_THREAT_PAIRS: usize = 4096;

/// Whether the seat reads `tag` as what it is: the owner and type its read
/// gate gives equal the object's own. A disguised object reads otherwise
/// (`client_reads`' disguise branch), and the scan would see through it.
fn reads_as_itself(sim: &Simulation, rules: &RuleSet, view: &ClientView<'_>, tag: u64) -> bool {
    let Some(entity) = sim.entities().get(tag) else {
        return false;
    };
    let owner = sim.houses().index_of(entity.owner()).map(house_ref);
    let name = sim.interner().resolve(entity.type_ref());
    let type_index = rules
        .all_objects()
        .position(|object| object.id == name)
        .and_then(|index| u32::try_from(index).ok());
    let read_type =
        property_id("Type").and_then(|prop| match client_reads::get(view, tag as i64, prop) {
            Ok((value, Status::Ok)) => client_techno_type_index(value),
            _ => None,
        });
    owner.is_some()
        && readable_owner(view, tag) == owner
        && type_index.is_some()
        && read_type == type_index
}

/// The shooter's own Hunt scan over the candidates
/// (`Simulation::threat_scores_for`). The shooter must be the seat's; a
/// candidate the seat cannot read answers `Unknown` and is not scored. A
/// candidate the seat reads as something else (a disguise) answers as the
/// seat sees it would: `Refused`, unscored, so the answer tells nothing the
/// disguise hides.
fn threat_answer(
    sim: &Simulation,
    rules: &RuleSet,
    view: &ClientView<'_>,
    seat: u32,
    query: &proto::QueryThreat,
) -> proto::QueryResult {
    if readable_owner(view, query.shooter_tag) != Some(house_ref(seat as usize))
        || !reads_as_itself(sim, rules, view, query.shooter_tag)
    {
        return unknown(UNKNOWN_OBJECT);
    }
    if query.candidate_tags.len() > MAX_THREAT_CANDIDATES {
        return unknown(TOO_MANY_CANDIDATES);
    }
    let readable = |tag: u64| readable_owner(view, tag).is_some();
    let scored: Vec<u64> = query
        .candidate_tags
        .iter()
        .copied()
        .filter(|&tag| readable(tag) && reads_as_itself(sim, rules, view, tag))
        .collect();
    let mut verdicts = sim
        .threat_scores_for(rules, query.shooter_tag, &scored)
        .into_iter();
    let candidates = query
        .candidate_tags
        .iter()
        .map(|&tag| {
            if !readable(tag) {
                return proto::ThreatCandidate {
                    tag,
                    verdict: proto::ThreatVerdict::Unknown as i32,
                    ..Default::default()
                };
            }
            if !reads_as_itself(sim, rules, view, tag) {
                return proto::ThreatCandidate {
                    tag,
                    verdict: proto::ThreatVerdict::Refused as i32,
                    ..Default::default()
                };
            }
            match verdicts.next().flatten() {
                Some(threat) => proto::ThreatCandidate {
                    tag,
                    verdict: if threat.score.is_some() {
                        proto::ThreatVerdict::Admitted
                    } else {
                        proto::ThreatVerdict::Refused
                    } as i32,
                    score: threat.score.unwrap_or(0),
                    weapon_slot: threat.weapon_index,
                },
                None => proto::ThreatCandidate {
                    tag,
                    verdict: proto::ThreatVerdict::Unknown as i32,
                    ..Default::default()
                },
            }
        })
        .collect();
    proto::QueryResult {
        result: Some(proto::query_result::Result::Threat(proto::ThreatResult {
            candidates,
        })),
    }
}

fn superweapon_target_answer(
    sim: &Simulation,
    rules: &RuleSet,
    view: &ClientView<'_>,
    house: InternedId,
    query: &proto::QuerySuperWeaponTarget,
) -> proto::QueryResult {
    let Some((rx, ry)) = query.cell.as_ref().and_then(cell_point) else {
        return unknown(UNKNOWN_CELL);
    };
    let Some(terrain) = sim.resolved_terrain() else {
        return unknown(UNKNOWN_CELL);
    };
    if terrain.cell(rx, ry).is_none() {
        return unknown(UNKNOWN_CELL);
    }
    if !client_reads::cell_in_sight(view, rx, ry) {
        return unknown(UNKNOWN_SIGHT);
    }
    if rules.super_weapon(&query.r#type).is_none() {
        return unknown(UNKNOWN_TYPE);
    }
    let Some(super_weapon) = sim.interner().get(&query.r#type) else {
        return unknown(UNKNOWN_TYPE);
    };
    let result = match sim.super_weapon_target_check(rules, house, super_weapon, (rx, ry), false) {
        Ok(()) => proto::SuperWeaponTargetResult {
            legal: true,
            reason: String::new(),
        },
        Err(reject) => proto::SuperWeaponTargetResult {
            legal: false,
            reason: target_reject(&reject).to_owned(),
        },
    };
    proto::QueryResult {
        result: Some(proto::query_result::Result::SuperweaponTarget(result)),
    }
}

fn cell_point(cell: &proto::CellPoint) -> Option<(u16, u16)> {
    Some((u16::try_from(cell.x).ok()?, u16::try_from(cell.y).ok()?))
}

fn placement_error(reason: &BuildingPlacementError) -> String {
    match reason {
        BuildingPlacementError::NotReady => "not_ready",
        BuildingPlacementError::NotBuilding => "not_building",
        BuildingPlacementError::BlockedTerrain => "blocked_terrain",
        BuildingPlacementError::OverlapsStructure => "overlaps_structure",
        BuildingPlacementError::OutOfBuildArea => "out_of_build_area",
    }
    .to_owned()
}

fn build_disabled(reason: &BuildDisabledReason) -> String {
    match reason {
        BuildDisabledReason::NoFactory => "no_factory",
        BuildDisabledReason::CannotBuild => "cannot_build",
        BuildDisabledReason::NoReadyFactory => "no_ready_factory",
        BuildDisabledReason::AtBuildLimit => "at_build_limit",
    }
    .to_owned()
}

fn target_reject(reject: &TargetReject) -> &'static str {
    match reject {
        TargetReject::InstanceNotFound => "instance_not_found",
        TargetReject::InvalidPayload => "invalid_payload",
        TargetReject::TargetRequired => "target_required",
        TargetReject::TargetOutOfBounds => "target_out_of_bounds",
        TargetReject::TargetRequiresLand => "target_requires_land",
        TargetReject::TargetRequiresWater => "target_requires_water",
        TargetReject::TargetContentMismatch => "target_content_mismatch",
        TargetReject::TargetHouseMismatch => "target_house_mismatch",
        TargetReject::TargetShrouded => "target_shrouded",
        TargetReject::InvalidRangeConfiguration => "invalid_range_configuration",
        TargetReject::NoEligibleLaunchSite => "no_eligible_launch_site",
        TargetReject::NoEligibleDesignator => "no_eligible_designator",
        TargetReject::InhibitorInRange => "inhibitor_in_range",
    }
}

#[cfg(test)]
mod tests {
    use super::query;
    use crate::proto;
    use crate::raw::{Reader, fixture, seat_view};
    use vera20k_core::headless_scenario::{HeadlessScenario, SIM_TICK_MS};
    use vera20k_core::map::entities::EntityCategory;
    use vera20k_core::sim::command::{Command, CommandEnvelope};
    use vera20k_core::sim::ext_modules::client_reads;
    use vera20k_core::sim::intern::InternedId;
    use vera20k_core::sim::production;
    use vera20k_core::sim::world::{FrameEffects, TickLane};

    fn seat_house(scenario: &HeadlessScenario) -> InternedId {
        scenario
            .sim()
            .houses()
            .order()
            .first()
            .copied()
            .expect("the seat's house is registered first")
    }

    fn seat_owner(scenario: &HeadlessScenario) -> String {
        let sim = scenario.sim();
        sim.interner().resolve(seat_house(scenario)).to_owned()
    }

    /// The seat's first own object that is not a structure: the match's MCV.
    fn seat_unit(scenario: &HeadlessScenario) -> (u64, u16, u16) {
        let sim = scenario.sim();
        let house = seat_house(scenario);
        sim.entities()
            .iter_sorted()
            .find(|(_, entity)| {
                entity.owner() == house && entity.category() != EntityCategory::Structure
            })
            .map(|(id, entity)| (id, entity.position.rx(), entity.position.ry()))
            .expect("the seat starts with a mobile unit")
    }

    fn wrapping(queries: Vec<proto::Query>) -> proto::RequestQuery {
        proto::RequestQuery { queries }
    }

    fn result(response: &proto::ResponseQuery) -> &proto::query_result::Result {
        response
            .results
            .first()
            .and_then(|result| result.result.as_ref())
            .expect("one answer")
    }

    #[test]
    #[ignore = "requires the retail install: RA2_DIR with XMP29U2.MAP"]
    fn cursor_action_on_own_unit_does_not_change_state() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (unit, _, _) = seat_unit(&scenario);
            let before = scenario.sim().state_hash();
            let request = wrapping(vec![proto::Query {
                query: Some(proto::query::Query::CursorAction(
                    proto::QueryCursorAction {
                        unit_tags: vec![unit],
                        target: Some(proto::query_cursor_action::Target::UnitTag(unit)),
                        modifiers: None,
                        fallback_cell: None,
                    },
                )),
            }]);
            let response = query(&scenario, 0, &request);
            assert!(
                matches!(
                    result(&response),
                    proto::query_result::Result::CursorAction(_)
                ),
                "an own unit gives a cursor action: {response:?}"
            );
            assert_eq!(scenario.sim().state_hash(), before);
        });
    }

    #[test]
    #[ignore = "requires the retail install: RA2_DIR with XMP29U2.MAP"]
    fn unreadable_target_uses_only_the_supplied_fallback_cell() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (unit, x, y) = seat_unit(&scenario);
            let cell = proto::CellPoint {
                x: x.into(),
                y: y.into(),
            };
            let build = |target, fallback_cell| proto::Query {
                query: Some(proto::query::Query::CursorAction(
                    proto::QueryCursorAction {
                        unit_tags: vec![unit],
                        target: Some(target),
                        modifiers: None,
                        fallback_cell,
                    },
                )),
            };
            let response = query(
                &scenario,
                0,
                &wrapping(vec![
                    build(proto::query_cursor_action::Target::Cell(cell.clone()), None),
                    build(
                        proto::query_cursor_action::Target::UnitTag(u64::MAX),
                        Some(cell),
                    ),
                ]),
            );
            assert!(matches!(
                response.results[0].result,
                Some(proto::query_result::Result::CursorAction(_))
            ));
            assert_eq!(response.results[0], response.results[1]);
        });
    }

    /// A ready GAPOWR places beside a deployed construction yard and not on
    /// it: the preview owner's own answer, gated to the seat's sight.
    #[test]
    #[ignore = "requires the retail install: RA2_DIR with XMP29U2.MAP"]
    fn placement_beside_a_construction_yard_is_valid_and_on_it_is_not() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            let owner = seat_owner(&scenario);

            // Deploy the seat's MCV: the placement owner needs a base to
            // stand beside, and the yard stands once it has unpacked.
            let (mcv, _, _) = seat_unit(&scenario);
            let tick = scenario.sim().session().tick() + 1;
            let deploy = CommandEnvelope::new(
                seat_house(&scenario),
                tick,
                Command::DeployMcv { entity_id: mcv },
            );
            scenario
                .runtime
                .advance_frame(
                    &[deploy],
                    SIM_TICK_MS,
                    TickLane::Ordinary,
                    &mut FrameEffects::default(),
                )
                .expect("the frame finishes");
            let house = seat_house(&scenario);
            let mut yard = None;
            for _ in 0..600 {
                let sim = scenario.sim();
                yard = sim
                    .entities()
                    .values_sorted()
                    .find(|entity| {
                        entity.owner() == house
                            && sim.interner().resolve(entity.type_ref()) == "GACNST"
                    })
                    .map(|entity| (entity.position.rx(), entity.position.ry()));
                if yard.is_some() {
                    break;
                }
                fixture::run(&mut scenario, 1);
            }
            let yard = yard.expect("the seat's MCV deploys into a construction yard");

            // The preview needs the building ready in the seat's strip: queue
            // it at the yard and run frames until the factory completes it.
            {
                let sim = &mut scenario.runtime.simulation;
                let rules = &scenario.runtime.resources.rules;
                let mut effects = FrameEffects::default();
                production::enqueue_by_type(
                    sim,
                    rules,
                    owner.as_str(),
                    "GAPOWR",
                    &mut effects,
                    true,
                )
                .expect("the yard builds a power plant");
            }
            let mut ready = false;
            for _ in 0..6000 {
                {
                    let sim = scenario.sim();
                    let rules = &scenario.runtime.resources.rules;
                    ready = production::ready_buildings_for_owner(
                        sim.interner(),
                        sim.production(),
                        rules,
                        &owner,
                    )
                    .iter()
                    .any(|building| {
                        sim.interner()
                            .resolve(building.type_id)
                            .eq_ignore_ascii_case("GAPOWR")
                    });
                }
                if ready {
                    break;
                }
                scenario
                    .runtime
                    .advance_frame_for_tooling(&[], SIM_TICK_MS)
                    .expect("the frame finishes");
            }
            assert!(ready, "the power plant completes within the frame budget");

            let mut anchors = vec![proto::CellPoint {
                x: u32::from(yard.0),
                y: u32::from(yard.1),
            }];
            // Cells are in the map's diamond frame; the owner answers for a
            // cell off the map itself. The yard is 4x4 from its anchor.
            for (dx, dy) in [(5, 0), (0, 5), (5, 5), (-3, 0), (0, -3), (6, 1), (1, 6)] {
                anchors.push(proto::CellPoint {
                    x: u32::from(yard.0).saturating_add_signed(dx),
                    y: u32::from(yard.1).saturating_add_signed(dy),
                });
            }
            let request = wrapping(vec![proto::Query {
                query: Some(proto::query::Query::Placement(proto::QueryPlacement {
                    r#type: "GAPOWR".to_owned(),
                    cells: anchors,
                })),
            }]);
            let response = query(&scenario, 0, &request);
            let proto::query_result::Result::Placement(placement) = result(&response) else {
                panic!("a placement answer: {:?}", response);
            };
            assert!(
                !placement.cells[0].valid,
                "the yard's own cells refuse the second building"
            );
            assert!(
                placement.cells[1..].iter().any(|cell| cell.valid),
                "some anchor beside the yard is valid: {:?}",
                placement.cells
            );
        });
    }

    /// The seat's MCV reaches the cell it stands on, by the live map's zone
    /// owner.
    #[test]
    #[ignore = "requires the retail install: RA2_DIR with XMP29U2.MAP"]
    fn pathing_from_the_seats_mcv_to_its_own_cell_is_reachable() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let (unit, rx, ry) = seat_unit(&scenario);
            let request = wrapping(vec![proto::Query {
                query: Some(proto::query::Query::Pathing(proto::QueryPathing {
                    from: Some(proto::query_pathing::From::UnitTag(unit)),
                    to: Some(proto::CellPoint {
                        x: u32::from(rx),
                        y: u32::from(ry),
                    }),
                    movement_zone: String::new(),
                    path_length: false,
                })),
            }]);
            let response = query(&scenario, 0, &request);
            let proto::query_result::Result::Pathing(pathing) = result(&response) else {
                panic!("a pathing answer: {:?}", response);
            };
            assert!(pathing.reachable, "the MCV reaches its own cell");
        });
    }

    /// An enemy under the seat's shroud cannot be named in an engage query:
    /// the gate hides it, so the answer says nothing about it.
    #[test]
    #[ignore = "requires the retail install: RA2_DIR with XMP29U2.MAP"]
    fn engage_naming_a_shrouded_enemy_answers_unknown() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let sim = scenario.sim();
            let house = seat_house(&scenario);
            let (shooter, _, _) = seat_unit(&scenario);
            let enemy = sim
                .houses()
                .order()
                .iter()
                .find(|&&other| other != house)
                .and_then(|&other| {
                    sim.entities()
                        .iter_sorted()
                        .find(|(_, entity)| entity.owner() == other)
                        .map(|(id, entity)| (id, entity.position.rx(), entity.position.ry()))
                })
                .expect("the match has an opponent with an object");
            let view = seat_view(&scenario, Reader::Seat(0));
            assert!(
                !client_reads::cell_in_sight(&view, enemy.1, enemy.2),
                "the opponent's start is under the seat's shroud"
            );
            let request = wrapping(vec![proto::Query {
                query: Some(proto::query::Query::Engage(proto::QueryEngage {
                    shooter_tag: shooter,
                    target_tag: enemy.0,
                })),
            }]);
            let response = query(&scenario, 0, &request);
            assert!(
                matches!(result(&response), proto::query_result::Result::Unknown(_)),
                "a hidden target answers unknown: {:?}",
                response
            );
        });
    }
    /// `radar` answers the moved projection in both directions, reports only
    /// geometry, and changes no state.
    #[test]
    #[ignore = "requires the retail install: a stock map"]
    fn radar_query_round_trips_the_generated_surface() {
        fixture::on_game_stack(|| {
            let scenario = fixture::alamo();
            let sim = scenario.sim();
            let before = sim.state_hash();
            let geometry =
                vera20k_core::sim::seat_radar::geometry::NativeRadarSurfaceGeometry::from_playfield(
                    sim.resolved_terrain().expect("resolved terrain"),
                    sim.playfield_bounds().expect("playfield bounds"),
                )
                .expect("a generated surface");
            let cell = (40u16, 30u16);
            let (pixel_x, pixel_y) = geometry.cell_to_surface_pixel(cell);
            let (signed_x, signed_y) = geometry.surface_pixel_to_signed_cell((pixel_x, pixel_y));
            let request = wrapping(vec![
                proto::Query {
                    query: Some(proto::query::Query::Radar(proto::QueryRadar {
                        ask: Some(proto::query_radar::Ask::Cell(proto::CellPoint {
                            x: u32::from(cell.0),
                            y: u32::from(cell.1),
                        })),
                    })),
                },
                proto::Query {
                    query: Some(proto::query::Query::Radar(proto::QueryRadar {
                        ask: Some(proto::query_radar::Ask::Pixel(proto::RadarPoint {
                            x: pixel_x,
                            y: pixel_y,
                        })),
                    })),
                },
                proto::Query {
                    query: Some(proto::query::Query::Radar(proto::QueryRadar {
                        ask: Some(proto::query_radar::Ask::Cell(proto::CellPoint {
                            x: 70_000,
                            y: u32::from(cell.1),
                        })),
                    })),
                },
            ]);
            let response = query(&scenario, 0, &request);
            let (generated_width, generated_height) = geometry.generated_size();
            let (aperture_x, aperture_y) = geometry.aperture_offset();
            let expected_size = Some(proto::Size2D {
                x: generated_width.max(0) as u32,
                y: generated_height.max(0) as u32,
            });
            let expected_aperture = Some(proto::RadarPoint {
                x: aperture_x,
                y: aperture_y,
            });
            let first = match response
                .results
                .first()
                .and_then(|result| result.result.as_ref())
            {
                Some(proto::query_result::Result::Radar(result)) => result,
                other => panic!("a radar answer: {other:?}"),
            };
            assert_eq!(first.generated_size, expected_size);
            assert_eq!(first.aperture_offset, expected_aperture);
            assert_eq!(first.zoom, geometry.zoom());
            assert_eq!(
                first.mapped,
                Some(proto::radar_result::Mapped::Pixel(proto::RadarPoint {
                    x: pixel_x,
                    y: pixel_y,
                }))
            );
            let second = match response
                .results
                .get(1)
                .and_then(|result| result.result.as_ref())
            {
                Some(proto::query_result::Result::Radar(result)) => result,
                other => panic!("a radar answer: {other:?}"),
            };
            assert_eq!(
                second.mapped,
                Some(proto::radar_result::Mapped::SignedCell(proto::RadarPoint {
                    x: i32::from(signed_x),
                    y: i32::from(signed_y),
                }))
            );
            assert_eq!(
                response
                    .results
                    .get(2)
                    .and_then(|result| result.result.clone()),
                Some(proto::query_result::Result::Unknown(
                    super::UNKNOWN_CELL.to_owned()
                )),
                "a cell past u16 is unknown, never wrapped onto another cell"
            );
            assert_eq!(sim.state_hash(), before, "the query changes nothing");
        });
    }
}
