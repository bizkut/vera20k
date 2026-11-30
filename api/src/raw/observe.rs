//! What the seat sees each observation (RFC 0002 sections 6 and 7,
//! `ObservationRaw` and `PlayerCommon`).
//!
//! Every object, house and cell value comes through the game's read gate
//! (`sim::ext_modules::client_reads`) with the seat's view, so the API and a
//! client module can never disagree: an unreadable value is absent, never
//! guessed. Only the seat's own sidebar projections (production, build
//! options, ready buildings, superweapons, timers) and the type counts come
//! from the engine's public owners, as RFC 0002 section 7 assigns them.
//!
//! `Reader::WholeMap` is the spectator view: no player state, and every
//! object and cell the gate shows a spectator with `sees_whole_map`.

use vera20k_core::headless_scenario::HeadlessScenario;
use vera20k_core::map::entities::EntityCategory;
use vera20k_core::rules::ruleset::SideIdx;
use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
use vera20k_core::sim::ext_modules::{client_cell_ref, house_ref};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::production::{
    BuildDisabledReason, BuildQueueState, ProductionCategory, build_options_for_owner,
    queue_view_for_owner, ready_buildings_for_owner,
};
use vera20k_core::sim::superweapon::{
    SuperTimerView, ares_timer_visible, super_timer_views, superweapon_views_for_owner,
};
use vera20k_core::sim::vision::FoggedDrawKind;
use vera20k_core::sim::world::Simulation;
use vera20k_wasm_ext::{
    Area, FACTORY_KINDS, MAX_SCAN, NAME_COUNTRY, NAME_OVERLAY, NAME_TECHNO_TYPE, Query,
    SCOPE_OBJECTS, Status, property_id,
};

use crate::proto;

use super::{CellFrame, Reader, seat_view};

/// Results per `find` page. Lists are completed by paging, never truncated.
const FIND_PAGE: usize = 512;

/// RFC 0001 appendix 8.1 name kind 8 (`Armor`); `name_of` answers
/// `Unsupported` for it today, so `Unit::armor` is absent (reported).
const NAME_ARMOR: i32 = 8;

/// The seat's house and objects, and the map as it sees them.
///
/// `player_common` is present for a seat only; the whole-map reader has no
/// house state.
pub(crate) fn observe(
    scenario: &HeadlessScenario,
    reader: Reader,
    frame: CellFrame,
) -> (Option<proto::PlayerCommon>, proto::ObservationRaw) {
    let view = seat_view(scenario, reader);
    let player_common = match reader {
        Reader::Seat(player_id) => Some(player_common(scenario, &view, player_id)),
        Reader::WholeMap => None,
    };
    let player = match reader {
        Reader::Seat(player_id) => Some(player_raw(scenario, &view, player_id)),
        Reader::WholeMap => None,
    };
    let units = units(&view, reader);
    let map_state = map_state(scenario, reader, &view, frame);
    let snapshots = match reader {
        Reader::Seat(player_id) => snapshots(scenario.sim(), player_id),
        Reader::WholeMap => Vec::new(),
    };
    (
        player_common,
        proto::ObservationRaw {
            player,
            units,
            map_state: Some(map_state),
            snapshots,
        },
    )
}

/// One property of `reference` as this reader may read it; `None` whenever
/// the gate is not `Ok` (hidden, refused, unsupported, gone).
fn read(view: &ClientView<'_>, reference: i64, name: &str) -> Option<i64> {
    let prop = property_id(name)?;
    match client_reads::get(view, reference, prop) {
        Ok((value, Status::Ok)) => Some(value),
        _ => None,
    }
}

/// A reported reference's rules ID: `name_of` under the gate.
fn type_name(view: &ClientView<'_>, reference: i64) -> Option<String> {
    let (kind, id) = type_reference(reference)?;
    if kind != NAME_TECHNO_TYPE {
        return None;
    }
    match client_reads::name_of(view, NAME_TECHNO_TYPE, i32::try_from(id).ok()?) {
        Ok((name, Status::Ok)) if !name.is_empty() => Some(name),
        _ => None,
    }
}

/// A type reference's name kind and ID (RFC 0001 "References", kind 1).
fn type_reference(reference: i64) -> Option<(i32, u32)> {
    if reference <= 0 || reference >> 48 != 1 {
        return None;
    }
    let payload = reference & ((1 << 48) - 1);
    Some(((payload >> 32) as i32, payload as u32))
}

/// A house reference's index (kind 0, bit 47 over the house array index).
fn house_index(reference: i64) -> Option<u32> {
    const HOUSE_REF_BIT: i64 = 1 << 47;
    if reference <= 0 || reference >> 48 != 0 || reference & HOUSE_REF_BIT == 0 {
        return None;
    }
    u32::try_from(reference & !HOUSE_REF_BIT).ok()
}

/// A cell reference's packed cell (kind 2, `x << 16 | y`).
fn cell_reference(reference: i64) -> Option<proto::CellPoint> {
    if reference <= 0 || reference >> 48 != 2 {
        return None;
    }
    Some(proto::CellPoint {
        x: ((reference >> 16) & 0xFFFF) as u32,
        y: (reference & 0xFFFF) as u32,
    })
}

/// An object reference's tag (kind 0, a creation serial below the house and
/// superweapon bits).
fn object_tag(reference: i64) -> Option<u64> {
    const OBJECT_LIMIT: i64 = 1 << 46;
    (reference > 0 && reference < OBJECT_LIMIT).then_some(reference as u64)
}

fn cell_point(x: u16, y: u16) -> proto::CellPoint {
    proto::CellPoint {
        x: u32::from(x),
        y: u32::from(y),
    }
}

fn clamp_i32(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

/// `Relation` (RFC 0001 appendix 8.3 enum 9) as the protocol's `Alliance`.
fn alliance(relation: i64) -> Option<i32> {
    Some(match relation {
        0 => proto::Alliance::Self_ as i32,
        1 => proto::Alliance::Ally as i32,
        2 => proto::Alliance::Enemy as i32,
        3 => proto::Alliance::Neutral as i32,
        _ => return None,
    })
}

/// The reader's stance toward the house `owner_reference` names.
///
/// `Relation` is `own` on an object (RFC 0001 appendix 7.1), so another
/// house's object cannot answer it; the house property is public and gives
/// the same answer for the owner, which is what `Unit::alliance` means.
fn owner_alliance(view: &ClientView<'_>, owner_reference: i64) -> i32 {
    read(view, owner_reference, "Relation")
        .and_then(alliance)
        .unwrap_or(proto::Alliance::Unspecified as i32)
}

/// Every object the reader can read, by tag (`find` over `Objects`).
fn units(view: &ClientView<'_>, reader: Reader) -> Vec<proto::Unit> {
    let seat = match reader {
        Reader::Seat(player_id) => Some(player_id),
        Reader::WholeMap => None,
    };
    let mut units = Vec::new();
    let mut after = 0i64;
    loop {
        let query = Query {
            scope: SCOPE_OBJECTS,
            area: Area::Map,
            type_ref: 0,
            owner: 0,
            viewpoint: 0,
            after,
            clauses: Vec::new(),
            max_scan: MAX_SCAN,
        };
        let Ok((page, Status::Ok)) = client_reads::find(view, &query, FIND_PAGE) else {
            break;
        };
        for &(_, reference) in &page.found {
            if let Some(unit) = unit(view, reference, seat) {
                units.push(unit);
            }
        }
        let next = match page.resume {
            Some(resume) => resume,
            None if page.found.len() == FIND_PAGE => match page.found.last() {
                Some(&(key, _)) => key.saturating_add(1),
                None => break,
            },
            None => break,
        };
        if next <= after {
            break;
        }
        after = next;
    }
    units
}

/// One object as this reader may read it. Every field is set only when its
/// gate read is `Ok`; own-only fields are requested only for the seat's own
/// objects, so hidden properties are not merely discarded but never asked
/// for (the gate would refuse them, and each read re-decodes the reference).
fn unit(view: &ClientView<'_>, reference: i64, seat: Option<u32>) -> Option<proto::Unit> {
    let tag = object_tag(reference)?;
    // Identity: `Type`, `Owner`, `Category` are `seen` (RFC 0001 appendix 7.1).
    let unit_type = type_name(view, read(view, reference, "Type")?)?;
    let owner_reference = read(view, reference, "Owner")?;
    let owner = house_index(owner_reference)?;
    let category = read(view, reference, "Category")?;
    let category = match category {
        0 => proto::UnitCategory::Infantry,
        1 => proto::UnitCategory::Vehicle,
        2 => proto::UnitCategory::Aircraft,
        3 => proto::UnitCategory::Building,
        _ => return None,
    };
    let own = seat == Some(owner);
    let mut unit = proto::Unit {
        tag,
        unit_type,
        owner,
        category: category as i32,
        alliance: owner_alliance(view, owner_reference),
        ..proto::Unit::default()
    };
    // Seen fields, for any readable object.
    unit.pos = position(view, reference);
    unit.cell = read(view, reference, "Cell").and_then(cell_reference);
    unit.health = read(view, reference, "Health").map(clamp_i32);
    unit.health_max = read(view, reference, "Strength").map(clamp_i32);
    unit.health_percent = read(view, reference, "HealthPercent").map(clamp_i32);
    unit.under_construction = read(view, reference, "UnderConstruction").map(|value| value != 0);
    unit.door_open = read(view, reference, "DoorOpen").map(|value| value != 0);
    unit.animating = read(view, reference, "Animating").map(|value| value != 0);
    // Own-only fields (RFC 0001 appendix 7.1, client column `own`): another
    // house's object answers `Refused` to each, so a reader does not ask. A
    // disguise worn as the seat's own house passes `own` here; the gate
    // still refuses the reads, because it compares the real owner.
    if own {
        unit.facing = read(view, reference, "Facing").map(clamp_i32);
        unit.turret_facing = read(view, reference, "TurretFacing").map(clamp_i32);
        unit.rank = read(view, reference, "Rank").map(clamp_i32);
        unit.experience = read(view, reference, "Experience").map(clamp_i32);
        unit.mission = read(view, reference, "Mission").map(clamp_i32);
        unit.target = target(view, read(view, reference, "Target"));
        unit.destination = target(view, read(view, reference, "Destination"));
        unit.weapon_ready = read(view, reference, "WeaponReady").map(|value| value != 0);
        unit.ammo = read(view, reference, "Ammo").map(clamp_i32);
        unit.storage = read(view, reference, "Storage").map(clamp_i32);
        unit.transport = read(view, reference, "Transport").and_then(object_tag);
        unit.passenger_count = read(view, reference, "PassengerCount").map(clamp_i32);
        unit.transport_space_left = read(view, reference, "TransportSpaceLeft").map(clamp_i32);
        unit.cloaked = read(view, reference, "Cloaked").map(|value| value != 0);
        unit.moving = read(view, reference, "Moving").map(|value| value != 0);
        unit.deployed = read(view, reference, "Deployed").map(|value| value != 0);
        unit.online = read(view, reference, "Online").map(|value| value != 0);
        unit.parasite = read(view, reference, "Parasite").and_then(object_tag);
        unit.disguise_type =
            read(view, reference, "DisguiseType").and_then(|value| type_name(view, value));
        unit.disguise_owner = read(view, reference, "DisguiseOwner").and_then(house_index);
        unit.layer = read(view, reference, "Layer").map(clamp_i32);
        // `Armor` reads the armor's ID; no name kind resolves it today, so
        // the protocol's string stays absent rather than guessing.
        unit.armor = read(view, reference, "Armor")
            .and_then(|value| i32::try_from(value).ok())
            .and_then(|id| match client_reads::name_of(view, NAME_ARMOR, id) {
                Ok((name, Status::Ok)) if !name.is_empty() => Some(name),
                _ => None,
            });
    }
    Some(unit)
}

/// `X`, `Y` and `Z` in leptons, when all three read.
fn position(view: &ClientView<'_>, reference: i64) -> Option<proto::Point> {
    Some(proto::Point {
        x: clamp_i32(read(view, reference, "X")?),
        y: clamp_i32(read(view, reference, "Y")?),
        z: clamp_i32(read(view, reference, "Z")?),
    })
}

/// A target or destination: an object, a cell, or present but unreadable
/// (RFC 0002 section 6, "References out of sight"). `None` is no target.
fn target(view: &ClientView<'_>, value: Option<i64>) -> Option<proto::Target> {
    use proto::target::Target;
    let value = value?;
    if value == 0 {
        return None;
    }
    let target = match (value >> 48, object_tag(value), cell_reference(value)) {
        (0, Some(tag), _) if client_reads::sees_object(view, value) => Target::Tag(tag),
        (0, Some(_), _) => Target::Unreadable(true),
        (2, _, Some(cell)) => Target::Cell(cell),
        _ => Target::Unreadable(true),
    };
    Some(proto::Target {
        target: Some(target),
    })
}

/// The seat's house: what its sidebar and the in-game Diplomacy screen show.
fn player_common(
    scenario: &HeadlessScenario,
    view: &ClientView<'_>,
    player_id: u32,
) -> proto::PlayerCommon {
    let house = house_ref(player_id as usize);
    let value = |name: &str| read(view, house, name).unwrap_or(0);
    let country = read(view, house, "Country")
        .and_then(|reference| {
            let (kind, id) = type_reference(reference)?;
            if kind != NAME_COUNTRY {
                return None;
            }
            match client_reads::name_of(view, NAME_COUNTRY, i32::try_from(id).ok()?) {
                Ok((name, Status::Ok)) if !name.is_empty() => Some(name),
                _ => None,
            }
        })
        .unwrap_or_default();
    // The gate has no `Side`, `Kills` or `Losses` reader yet (RFC 0001
    // appendix 7.5 marks them `later`). They are the seat's own house's, which
    // its sidebar art and Diplomacy screen show, so they come from the house's
    // owner: `HouseClass::Side` (`+0x0C`, via the country's `Side=`) and the
    // score counters `MatchStatistics::{kills, losses}`.
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let state = sim
        .houses()
        .order()
        .get(player_id as usize)
        .and_then(|id| sim.houses().get(id));
    let side = state
        .and_then(|state| u8::try_from(state.side_index()).ok())
        .and_then(|index| rules.side_name(SideIdx(index)))
        .unwrap_or_default()
        .to_owned();
    let (kills, losses) = state.map_or((0, 0), |state| {
        (state.stats().kills(), state.stats().losses())
    });
    proto::PlayerCommon {
        player_id,
        credits: clamp_i32(value("Money")),
        power_output: clamp_i32(value("PowerOutput")),
        power_drain: clamp_i32(value("PowerDrain")),
        low_power: value("LowPower") != 0,
        tech_level: clamp_i32(value("TechLevel")),
        kills: i32::try_from(kills).unwrap_or(i32::MAX),
        losses: i32::try_from(losses).unwrap_or(i32::MAX),
        country,
        side,
    }
}

/// The seat's own sidebar and score projections, from the engine's public
/// owners (production views, build options, ready buildings, superweapons,
/// timers, relations) and `HouseTracking`'s type counts.
fn player_raw(
    scenario: &HeadlessScenario,
    view: &ClientView<'_>,
    player_id: u32,
) -> proto::PlayerRaw {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let house_value = house_ref(player_id as usize);
    let house = sim.houses().order().get(player_id as usize).copied();
    let owner = house.map_or("", |id| sim.interner().try_resolve(id).unwrap_or_default());
    let timers = superweapon_timers(scenario);

    let production = production(scenario, view, house_value, owner);
    let build_options = build_options_for_owner(sim, rules, owner)
        .into_iter()
        .filter_map(|option| {
            let type_name = sim.interner().try_resolve(option.type_id)?;
            Some(proto::BuildOption {
                r#type: type_name.to_owned(),
                enabled: option.enabled,
                cost: option.cost,
                at_build_limit: option.at_build_limit,
                reason: disabled_reason(option.reason),
                factory_kind: factory_kind(option.queue_category)
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect();
    let ready_buildings = ready_buildings_for_owner(sim.interner(), sim.production(), rules, owner)
        .into_iter()
        .filter_map(|ready| sim.interner().try_resolve(ready.type_id).map(str::to_owned))
        .collect();
    let superweapons = house
        .map(|id| superweapon_views_for_owner(sim, rules, &id))
        .unwrap_or_default()
        .into_iter()
        .map(|superweapon| {
            let recharge_frames = timers
                .iter()
                .find(|timer| {
                    Some(timer.owner()) == house && timer.sw_type() == superweapon.type_id
                })
                .map_or(0, |timer| timer.recharge_frames());
            proto::SuperWeaponState {
                r#type: superweapon.display_name,
                ready: superweapon.is_ready,
                charge_percent: clamp_i32((superweapon.progress * 100.0).round() as i64),
                recharge_frames,
                suspended: !superweapon.is_online,
            }
        })
        .collect();
    let relations = (0..sim.houses().order().len())
        .filter_map(|index| {
            let alliance = alliance(read(view, house_ref(index), "Relation")?)?;
            Some(proto::Relation {
                player_id: index as u32,
                alliance,
            })
        })
        .collect();
    let type_counts = house.map_or_else(Vec::new, |house| type_counts(scenario, house));
    proto::PlayerRaw {
        production,
        build_options,
        ready_buildings,
        superweapons,
        superweapon_timers: timers
            .into_iter()
            .filter_map(|timer| {
                Some(proto::SuperWeaponTimer {
                    player_id: sim.houses().index_of(timer.owner())? as u32,
                    r#type: sim.interner().try_resolve(timer.sw_type())?.to_owned(),
                    frames_left: timer.frames_left(),
                })
            })
            .collect(),
        relations,
        type_counts,
    }
}

/// One row for each `Factory.<Kind>` in the game's kind order: the type in
/// production, its progress and ready flag through the gate, and the queued
/// types behind it from `queue_view_for_owner`.
fn production(
    scenario: &HeadlessScenario,
    view: &ClientView<'_>,
    house: i64,
    owner: &str,
) -> Vec<proto::Production> {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let queued = queue_view_for_owner(sim, rules, owner);
    FACTORY_KINDS
        .into_iter()
        .map(|kind| {
            let property = |field: &str| read(view, house, &format!("Factory.{kind}.{field}"));
            let type_name = property("Type")
                .and_then(|reference| type_name(view, reference))
                .unwrap_or_default();
            let queued = queued
                .iter()
                .filter(|item| factory_kind(item.queue_category) == Some(kind))
                .filter(|item| matches!(item.state, BuildQueueState::Queued))
                .filter_map(|item| sim.interner().try_resolve(item.type_id).map(str::to_owned))
                .collect();
            proto::Production {
                factory_kind: kind.to_owned(),
                r#type: type_name,
                progress_percent: clamp_i32(property("Progress").unwrap_or(0)),
                ready: property("Ready").is_some_and(|value| value != 0),
                queued,
            }
        })
        .collect()
}

/// The protocol's factory kind name for a production category; `Ship` is
/// RFC 0001's `Naval` slot (`FACTORY_KINDS`).
fn factory_kind(category: ProductionCategory) -> Option<&'static str> {
    Some(match category {
        ProductionCategory::Building => FACTORY_KINDS[0],
        ProductionCategory::Defense => FACTORY_KINDS[1],
        ProductionCategory::Infantry => FACTORY_KINDS[2],
        ProductionCategory::Vehicle => FACTORY_KINDS[3],
        ProductionCategory::Ship => FACTORY_KINDS[4],
        ProductionCategory::Aircraft => FACTORY_KINDS[5],
    })
}

fn disabled_reason(reason: Option<BuildDisabledReason>) -> String {
    match reason {
        None => String::new(),
        Some(BuildDisabledReason::NoFactory) => "NoFactory".to_owned(),
        Some(BuildDisabledReason::CannotBuild) => "CannotBuild".to_owned(),
        Some(BuildDisabledReason::NoReadyFactory) => "NoReadyFactory".to_owned(),
        Some(BuildDisabledReason::AtBuildLimit) => "AtBuildLimit".to_owned(),
    }
}

/// The seat's own objects by type, as `HouseTracking` counts them
/// (`HouseClass+0x5500`, `+0x5514`, `+0x5528`, `+0x553C`).
fn type_counts(scenario: &HeadlessScenario, house: InternedId) -> Vec<proto::TypeCount> {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let Some(state) = sim.houses().get(&house) else {
        return Vec::new();
    };
    let tracking = state.tracking();
    let mut counts = Vec::new();
    for object in rules.all_objects() {
        let Some(type_id) = sim.interner().get(&object.id) else {
            continue;
        };
        let category = match object.category {
            vera20k_core::rules::object_type::ObjectCategory::Infantry => EntityCategory::Infantry,
            vera20k_core::rules::object_type::ObjectCategory::Vehicle => EntityCategory::Unit,
            vera20k_core::rules::object_type::ObjectCategory::Aircraft => EntityCategory::Aircraft,
            vera20k_core::rules::object_type::ObjectCategory::Building => EntityCategory::Structure,
        };
        let count = tracking.owned_count(category, type_id);
        if count != 0 {
            counts.push(proto::TypeCount {
                r#type: object.id.clone(),
                count,
            });
        }
    }
    counts
}

/// The on-screen superweapon timers the seat sees: `super_timer_views`,
/// filtered as the timer dock filters them (Ares `SW.TimerVisibility` when
/// the rules are read the Ares way, and a campaign type still at its full
/// recharge).
fn superweapon_timers(scenario: &HeadlessScenario) -> Vec<SuperTimerView> {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let campaign = !sim.session().game_mode_nonzero();
    super_timer_views(sim, rules)
        .into_iter()
        .filter(|timer| {
            !(campaign && timer.on_hold() && timer.frames_left() == timer.recharge_frames())
        })
        .filter(|timer| {
            !rules.ares_form()
                || ares_timer_visible(
                    sim.interner(),
                    sim.session(),
                    sim.house_alliances(),
                    rules,
                    *timer,
                )
        })
        .collect()
}

/// The map as this reader sees it now, in `frame`: the seat's fog planes and
/// the overlay, ore and obstruction of cells in current sight (RFC 0002
/// section 7).
///
/// In sight (2) is `FogState::shows_objects_to` with `current_sight_only`,
/// the plane owner the gate's own cell-sight decision reads; explored (1) is
/// the gate's `Revealed` cell property, its `shows_objects_to` with the
/// current-sight flag off. A spectator with the whole map sees every cell.
fn map_state(
    scenario: &HeadlessScenario,
    reader: Reader,
    view: &ClientView<'_>,
    frame: CellFrame,
) -> proto::MapState {
    let sim = scenario.sim();
    let terrain = sim.resolved_terrain();
    let seat = match reader {
        Reader::Seat(player_id) => sim.houses().order().get(player_id as usize).copied(),
        Reader::WholeMap => None,
    };
    let len = frame.len();
    let mut visibility = vec![0u8; len];
    let mut ore = vec![0u32; len];
    let mut overlay = vec![0u32; len];
    let mut obstructed = vec![0u8; len];
    for (index, (rx, ry)) in frame.cells().enumerate() {
        let reference = client_cell_ref(rx, ry);
        let in_sight = match reader {
            // The spectator's gate admits every cell of the map.
            Reader::WholeMap => read(view, reference, "Obstructed").is_some(),
            Reader::Seat(_) => {
                seat.is_some_and(|house| sim.fog().shows_objects_to(house, rx, ry, true, terrain))
            }
        };
        if in_sight {
            visibility[index] = 2;
            obstructed[index] =
                u8::from(read(view, reference, "Obstructed").is_some_and(|value| value != 0));
            ore[index] = read(view, reference, "Ore")
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0);
            overlay[index] = read(view, reference, "Overlay")
                .and_then(overlay_index)
                .unwrap_or(0);
        } else if read(view, reference, "Revealed").is_some_and(|value| value != 0) {
            visibility[index] = 1;
        }
    }
    proto::MapState {
        visibility: Some(frame.grid8(visibility)),
        ore: Some(frame.grid32(&ore)),
        overlay: Some(frame.grid32(&overlay)),
        obstructed: Some(frame.grid8(obstructed)),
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

/// The buildings the seat remembers under Fog of War: the viewer's frozen
/// records (`vision::fog_objects`, the native `FoggedObjectClass` drawings).
/// The record's source object id is dropped; a snapshot is no object.
fn snapshots(sim: &Simulation, player_id: u32) -> Vec<proto::Snapshot> {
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
    use std::collections::HashSet;

    use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
    use vera20k_core::sim::ext_modules::house_ref;
    use vera20k_wasm_ext::{NAME_TECHNO_TYPE, Status, property_id};

    use crate::proto;
    use crate::raw::{Reader, fixture, seat_view, start};

    use super::*;

    /// The test's own gate read: `gate_consistency_test` compares the
    /// reported value with `client_reads::get` itself (RFC 0002 QA plan).
    fn gate(view: &ClientView<'_>, reference: i64, name: &str) -> Option<i64> {
        let prop = property_id(name)?;
        match client_reads::get(view, reference, prop) {
            Ok((value, Status::Ok)) => Some(value),
            _ => None,
        }
    }

    /// `Relation` (RFC 0001 appendix 8.3 enum 9) as the protocol encodes it,
    /// written out here so the test does not reuse the implementation's map.
    fn alliance(relation: i64) -> i32 {
        match relation {
            0 => proto::Alliance::Self_ as i32,
            1 => proto::Alliance::Ally as i32,
            2 => proto::Alliance::Enemy as i32,
            3 => proto::Alliance::Neutral as i32,
            _ => proto::Alliance::Unspecified as i32,
        }
    }

    /// Appendix 7.1's `own` object properties the raw interface reports.
    const OWN_ONLY: [&str; 22] = [
        "Facing",
        "TurretFacing",
        "Rank",
        "Experience",
        "Mission",
        "Target",
        "Destination",
        "WeaponReady",
        "Ammo",
        "Storage",
        "Transport",
        "PassengerCount",
        "TransportSpaceLeft",
        "Cloaked",
        "Moving",
        "Deployed",
        "Online",
        "Parasite",
        "DisguiseType",
        "DisguiseOwner",
        "Layer",
        "Armor",
    ];

    /// Every field an observation reports for the seat equals
    /// `client_reads::get` for the seat's view at frame 300, and no own-only
    /// property is read for another house's object.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn gate_consistency() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            fixture::run(&mut scenario, 300);
            let frame = start::cell_frame(&scenario);
            let (common, raw) = observe(&scenario, Reader::Seat(0), frame);
            let view = seat_view(&scenario, Reader::Seat(0));
            let common = common.expect("a seat reads its house");
            assert_eq!(common.player_id, 0);
            let house = house_ref(0);
            let house_value = |name: &str| gate(&view, house, name).map(clamp_i32).unwrap_or(0);
            assert_eq!(common.credits, house_value("Money"));
            assert_eq!(common.power_output, house_value("PowerOutput"));
            assert_eq!(common.power_drain, house_value("PowerDrain"));
            assert_eq!(common.tech_level, house_value("TechLevel"));
            assert!(!raw.units.is_empty(), "the seat reads its own objects");

            for unit in &raw.units {
                let reference = i64::try_from(unit.tag).expect("a tag fits an i64");
                assert!(
                    client_reads::sees_object(&view, reference),
                    "{} is listed but not seen",
                    unit.tag
                );
                let type_reference = gate(&view, reference, "Type").expect("Type is seen");
                let (kind, id) = super::type_reference(type_reference).expect("a type reference");
                assert_eq!(kind, NAME_TECHNO_TYPE);
                let id = i32::try_from(id).expect("a TechnoType id fits an i32");
                let (name, status) =
                    client_reads::name_of(&view, NAME_TECHNO_TYPE, id).expect("a valid id");
                assert_eq!(status, Status::Ok);
                assert_eq!(unit.unit_type, name);
                let owner_reference = gate(&view, reference, "Owner").expect("Owner is seen");
                assert_eq!(Some(unit.owner), super::house_index(owner_reference));
                let category = gate(&view, reference, "Category").expect("Category is seen");
                assert_eq!(unit.category, clamp_i32(category + 1));
                let relation =
                    gate(&view, owner_reference, "Relation").expect("Relation on the house");
                assert_eq!(unit.alliance, alliance(relation));

                for (name, reported) in [
                    ("Health", unit.health.map(i64::from)),
                    ("Strength", unit.health_max.map(i64::from)),
                    ("HealthPercent", unit.health_percent.map(i64::from)),
                ] {
                    assert_eq!(
                        reported,
                        gate(&view, reference, name).map(clamp_i32).map(i64::from),
                        "{name} of {}",
                        unit.tag
                    );
                }
                for (name, reported) in [
                    ("UnderConstruction", unit.under_construction),
                    ("DoorOpen", unit.door_open),
                    ("Animating", unit.animating),
                ] {
                    assert_eq!(
                        reported,
                        gate(&view, reference, name).map(|value| value != 0),
                        "{name} of {}",
                        unit.tag
                    );
                }
                let position = match (
                    gate(&view, reference, "X").map(clamp_i32),
                    gate(&view, reference, "Y").map(clamp_i32),
                    gate(&view, reference, "Z").map(clamp_i32),
                ) {
                    (Some(x), Some(y), Some(z)) => Some(proto::Point { x, y, z }),
                    _ => None,
                };
                assert_eq!(unit.pos, position, "pos of {}", unit.tag);
                assert_eq!(
                    unit.cell,
                    gate(&view, reference, "Cell").and_then(super::cell_reference)
                );

                if unit.owner == common.player_id {
                    for (name, reported) in [
                        ("Facing", unit.facing.map(i64::from)),
                        ("TurretFacing", unit.turret_facing.map(i64::from)),
                        ("Rank", unit.rank.map(i64::from)),
                        ("Experience", unit.experience.map(i64::from)),
                        ("Mission", unit.mission.map(i64::from)),
                        ("Ammo", unit.ammo.map(i64::from)),
                        ("Storage", unit.storage.map(i64::from)),
                        ("PassengerCount", unit.passenger_count.map(i64::from)),
                        (
                            "TransportSpaceLeft",
                            unit.transport_space_left.map(i64::from),
                        ),
                        ("Layer", unit.layer.map(i64::from)),
                    ] {
                        assert_eq!(
                            reported,
                            gate(&view, reference, name).map(clamp_i32).map(i64::from),
                            "{name} of {}",
                            unit.tag
                        );
                    }
                    for (name, reported) in [
                        ("WeaponReady", unit.weapon_ready),
                        ("Cloaked", unit.cloaked),
                        ("Moving", unit.moving),
                        ("Deployed", unit.deployed),
                        ("Online", unit.online),
                    ] {
                        assert_eq!(
                            reported,
                            gate(&view, reference, name).map(|value| value != 0),
                            "{name} of {}",
                            unit.tag
                        );
                    }
                    assert_eq!(
                        unit.transport,
                        gate(&view, reference, "Transport").and_then(super::object_tag)
                    );
                    assert_eq!(
                        unit.parasite,
                        gate(&view, reference, "Parasite").and_then(super::object_tag)
                    );
                    for (name, reported) in
                        [("Target", &unit.target), ("Destination", &unit.destination)]
                    {
                        let value = gate(&view, reference, name);
                        match (reported, value) {
                            (None, None) => {}
                            (None, Some(value)) => {
                                assert_eq!(value, 0, "{name} of {}", unit.tag);
                            }
                            (Some(target), Some(value)) => match target.target {
                                Some(proto::target::Target::Tag(tag)) => {
                                    assert_eq!(
                                        Some(tag),
                                        super::object_tag(value),
                                        "{name} of {}",
                                        unit.tag
                                    );
                                    assert!(client_reads::sees_object(&view, value));
                                }
                                Some(proto::target::Target::Cell(cell)) => {
                                    assert_eq!(
                                        Some(cell),
                                        super::cell_reference(value),
                                        "{name} of {}",
                                        unit.tag
                                    );
                                }
                                Some(proto::target::Target::Unreadable(_)) => {
                                    assert!(
                                        value > 0 && !client_reads::sees_object(&view, value),
                                        "{name} of {}",
                                        unit.tag
                                    );
                                }
                                None => panic!("a Target holds a kind"),
                            },
                            (Some(_), None) => {
                                panic!("{name} of {} reported without a gate value", unit.tag)
                            }
                        }
                    }
                } else {
                    for name in OWN_ONLY {
                        assert_eq!(
                            gate(&view, reference, name),
                            None,
                            "own-only {name} read on another house's object"
                        );
                    }
                    assert!(
                        unit.facing.is_none()
                            && unit.turret_facing.is_none()
                            && unit.rank.is_none()
                            && unit.experience.is_none()
                            && unit.mission.is_none()
                            && unit.target.is_none()
                            && unit.destination.is_none()
                            && unit.weapon_ready.is_none()
                            && unit.ammo.is_none()
                            && unit.storage.is_none()
                            && unit.transport.is_none()
                            && unit.passenger_count.is_none()
                            && unit.transport_space_left.is_none()
                            && unit.cloaked.is_none()
                            && unit.moving.is_none()
                            && unit.deployed.is_none()
                            && unit.online.is_none()
                            && unit.parasite.is_none()
                            && unit.disguise_type.is_none()
                            && unit.disguise_owner.is_none()
                            && unit.layer.is_none()
                            && unit.armor.is_none(),
                        "an enemy unit carries an own-only field ({})",
                        unit.tag
                    );
                }
            }
        });
    }

    /// At an early frame no hidden object is in the seat's units, and every
    /// unit the seat lists is one `client_reads::sees_object` admits; the
    /// whole-map view lists the hidden ones and has no player state.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn visibility() {
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            fixture::run(&mut scenario, 1);
            let frame = start::cell_frame(&scenario);
            let (seat_common, seat) = observe(&scenario, Reader::Seat(0), frame);
            let (whole_common, whole) = observe(&scenario, Reader::WholeMap, frame);
            assert!(seat_common.is_some(), "a seat has a PlayerCommon");
            assert!(whole_common.is_none(), "the whole map has no player state");
            assert!(seat.player.is_some());
            assert!(whole.player.is_none());
            let view = seat_view(&scenario, Reader::Seat(0));
            let listed: HashSet<u64> = seat.units.iter().map(|unit| unit.tag).collect();
            for unit in &seat.units {
                let reference = i64::try_from(unit.tag).expect("a tag fits an i64");
                assert!(
                    client_reads::sees_object(&view, reference),
                    "{} is listed but hidden",
                    unit.tag
                );
            }
            let hidden: Vec<&proto::Unit> = whole
                .units
                .iter()
                .filter(|unit| {
                    let reference = i64::try_from(unit.tag).unwrap_or(i64::MAX);
                    !client_reads::sees_object(&view, reference)
                })
                .collect();
            assert!(
                !hidden.is_empty(),
                "the enemy's start is under shroud at frame 1"
            );
            for unit in hidden {
                assert!(
                    !listed.contains(&unit.tag),
                    "{} is hidden from the seat but listed",
                    unit.tag
                );
            }
            assert!(
                whole.units.len() > seat.units.len(),
                "the whole map lists what the seat does not"
            );
        });
    }

    /// Two matches with the same map, launch and seed give equal seat
    /// observations, and a whole-map observation between two seat
    /// observations changes nothing. A match that differs from another only
    /// in state the seat cannot see cannot be built with the public engine
    /// API: it needs the phase-3 debug write path (`RequestDebug`'s
    /// `create_unit`/`kill_unit`, RFC 0002 section 16), which changes a
    /// match as a recorded service input. Until then this pins what the
    /// public API reaches: a second world's hidden internals (fog planes,
    /// store order, interner) do not leak into the seat's observation.
    #[test]
    #[ignore = "requires the retail install: set RA2_DIR to the game folder"]
    fn paired_world() {
        fixture::on_game_stack(|| {
            let mut left = fixture::alamo();
            let mut right = fixture::alamo();
            fixture::run(&mut left, 60);
            fixture::run(&mut right, 60);
            let left_frame = start::cell_frame(&left);
            let right_frame = start::cell_frame(&right);
            assert_eq!(left_frame, right_frame, "one map, one frame");
            let (left_common, left_raw) = observe(&left, Reader::Seat(0), left_frame);
            let (right_common, right_raw) = observe(&right, Reader::Seat(0), right_frame);
            assert_eq!(left_common, right_common);
            assert_eq!(left_raw, right_raw);

            let (spectator_common, spectator) = observe(&left, Reader::WholeMap, left_frame);
            assert!(spectator_common.is_none());
            assert!(spectator.player.is_none());
            let (again_common, again_raw) = observe(&left, Reader::Seat(0), left_frame);
            assert_eq!(
                left_common, again_common,
                "a privileged read changes nothing"
            );
            assert_eq!(left_raw, again_raw, "a privileged read changes nothing");
        });
    }
}
