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
use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
use vera20k_wasm_ext::{
    Area, MAX_SCAN, NAME_ARMOR, NAME_TECHNO_TYPE, NAME_WEAPON, Query, SCOPE_OBJECTS, Status,
    property_id,
};

use crate::proto;

use super::{CellFrame, Reader, effects, map, player, seat_view};

/// Results per `find` page. Lists are completed by paging, never truncated.
const FIND_PAGE: usize = 512;

/// The seat's house and objects, and the map as it sees them.
///
/// `player_common` is present for a seat only; the whole-map reader has no
/// house state. `projectiles` also lists the projectiles in sight. Events
/// and alerts are the session's reports (`raw::reports`), filled in by the
/// caller.
pub(crate) fn observe(
    scenario: &HeadlessScenario,
    reader: Reader,
    frame: CellFrame,
    projectiles: bool,
) -> (Option<proto::PlayerCommon>, proto::ObservationRaw) {
    let view = seat_view(scenario, reader);
    let player_common = match reader {
        Reader::Seat(player_id) => Some(player::player_common(scenario, &view, player_id)),
        Reader::WholeMap => None,
    };
    let player = match reader {
        Reader::Seat(player_id) => Some(player::player_raw(scenario, &view, player_id)),
        Reader::WholeMap => None,
    };
    let units = units(&view, reader);
    let map_state = map::map_state(scenario, reader, &view, frame);
    let snapshots = match reader {
        Reader::Seat(player_id) => map::snapshots(scenario.sim(), player_id),
        Reader::WholeMap => Vec::new(),
    };
    let projectiles = if projectiles {
        effects::projectiles(scenario, reader)
    } else {
        Vec::new()
    };
    (
        player_common,
        proto::ObservationRaw {
            player,
            units,
            map_state: Some(map_state),
            snapshots,
            events: Vec::new(),
            alerts: Vec::new(),
            effects: effects::effects(scenario, reader),
            projectiles,
            control_groups: Vec::new(),
            beacons: Vec::new(),
            ferry_routes: Vec::new(),
            guard_zones: Vec::new(),
        },
    )
}

/// One property of `reference` as this reader may read it; `None` whenever
/// the gate is not `Ok` (hidden, refused, unsupported, gone).
pub(super) fn read(view: &ClientView<'_>, reference: i64, name: &str) -> Option<i64> {
    let prop = property_id(name)?;
    match client_reads::get(view, reference, prop) {
        Ok((value, Status::Ok)) => Some(value),
        _ => None,
    }
}

/// A reported reference's rules ID: `name_of` under the gate.
pub(super) fn type_name(view: &ClientView<'_>, reference: i64) -> Option<String> {
    name_of_kind(view, reference, NAME_TECHNO_TYPE)
}

/// A reported reference's rules ID for name kind `kind` (`name_of` under the
/// gate); the protocol reports a type's string, never its dense ID.
fn name_of_kind(view: &ClientView<'_>, reference: i64, kind: i32) -> Option<String> {
    let (found, id) = type_reference(reference)?;
    if found != kind {
        return None;
    }
    match client_reads::name_of(view, kind, i32::try_from(id).ok()?) {
        Ok((name, Status::Ok)) if !name.is_empty() => Some(name),
        _ => None,
    }
}

/// A type reference's name kind and ID (RFC 0001 "References", kind 1).
pub(super) fn type_reference(reference: i64) -> Option<(i32, u32)> {
    if reference <= 0 || reference >> 48 != 1 {
        return None;
    }
    let payload = reference & ((1 << 48) - 1);
    Some(((payload >> 32) as i32, payload as u32))
}

/// A house reference's index (kind 0, bit 47 over the house array index).
pub(super) fn house_index(reference: i64) -> Option<u32> {
    const HOUSE_REF_BIT: i64 = 1 << 47;
    if reference <= 0 || reference >> 48 != 0 || reference & HOUSE_REF_BIT == 0 {
        return None;
    }
    u32::try_from(reference & !HOUSE_REF_BIT).ok()
}

/// A cell reference's packed cell (kind 2, `x << 16 | y`).
pub(super) fn cell_reference(reference: i64) -> Option<proto::CellPoint> {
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
pub(super) fn object_tag(reference: i64) -> Option<u64> {
    const OBJECT_LIMIT: i64 = 1 << 46;
    (reference > 0 && reference < OBJECT_LIMIT).then_some(reference as u64)
}

pub(super) fn cell_point(x: u16, y: u16) -> proto::CellPoint {
    proto::CellPoint {
        x: u32::from(x),
        y: u32::from(y),
    }
}

pub(super) fn clamp_i32(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

/// `Relation` (RFC 0001 appendix 8.3 enum 9) as the protocol's `Alliance`.
pub(super) fn alliance(relation: i64) -> Option<i32> {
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
pub(super) fn owner_alliance(view: &ClientView<'_>, owner_reference: i64) -> i32 {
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
    let query = Query {
        scope: SCOPE_OBJECTS,
        area: Area::Map,
        type_ref: 0,
        owner: 0,
        viewpoint: 0,
        after: 0,
        clauses: Vec::new(),
        max_scan: MAX_SCAN,
    };
    let mut reads = UnitReads::new();
    let mut units: Vec<proto::Unit> = find_all(view, &query)
        .iter()
        .filter_map(|&reference| unit(view, reference, seat, &mut reads))
        .collect();
    let Some(seat) = seat else {
        return units;
    };
    // The own links report one another (RFC 0002 section 7 `passengers` and
    // `mind_controlling`): each own object already carries its gated
    // `Transport` and `MindControlledBy` link, so one pass over the seat's
    // own objects files them under the object they name. That is the same
    // relation a client module finds with a `Transport = t` clause, without
    // a scan per carrier.
    let index: std::collections::HashMap<u64, usize> = units
        .iter()
        .enumerate()
        .map(|(index, unit)| (unit.tag, index))
        .collect();
    let mut passengers = vec![Vec::new(); units.len()];
    let mut controlling = vec![Vec::new(); units.len()];
    for unit in &units {
        if unit.owner != seat {
            continue;
        }
        if let Some(transport) = unit.transport
            && let Some(&carrier) = index.get(&transport)
            && units[carrier].owner == seat
            && let (Some(health), Some(health_max)) = (unit.health, unit.health_max)
        {
            passengers[carrier].push(proto::Passenger {
                tag: unit.tag,
                unit_type: unit.unit_type.clone(),
                health,
                health_max,
            });
        }
        if let Some(controller) = unit.mind_controlled_by
            && let Some(&owner) = index.get(&controller)
            && units[owner].owner == seat
        {
            controlling[owner].push(unit.tag);
        }
    }
    for (position, unit) in units.iter_mut().enumerate() {
        unit.passengers = std::mem::take(&mut passengers[position]);
        unit.mind_controlling = std::mem::take(&mut controlling[position]);
    }
    units
}

/// Every reference a `find` query returns under this reader's gate, by
/// creation order (which is tag order). Lists are completed by paging, never
/// truncated.
fn find_all(view: &ClientView<'_>, query: &Query) -> Vec<i64> {
    let mut references = Vec::new();
    let mut after = 0i64;
    loop {
        let mut page_query = query.clone();
        page_query.after = after;
        let Ok((page, Status::Ok)) = client_reads::find(view, &page_query, FIND_PAGE) else {
            break;
        };
        references.extend(page.found.iter().map(|&(_, reference)| reference));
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
    references
}

/// The properties a whole-object read asks the gate for, each with an index
/// into the answers, so names and answers cannot drift apart.
macro_rules! object_properties {
    ($names:ident, $index:ident { $($field:ident = $name:literal,)* }) => {
        #[derive(Clone, Copy)]
        enum $index { $($field,)* }
        const $names: &[&str] = &[$($name,)*];
    };
}

// `seen` properties (RFC 0001 appendix 7.1), asked of every readable object.
object_properties!(SEEN_NAMES, Seen {
    Type = "Type",
    Owner = "Owner",
    Category = "Category",
    X = "X",
    Y = "Y",
    Z = "Z",
    Cell = "Cell",
    Health = "Health",
    Strength = "Strength",
    HealthPercent = "HealthPercent",
    UnderConstruction = "UnderConstruction",
    DoorOpen = "DoorOpen",
    Animating = "Animating",
});

// `own` properties (RFC 0001 appendix 7.1, client column `own`): another
// house's object answers `Refused` to each, so a reader does not ask.
object_properties!(OWN_NAMES, Own {
    Facing = "Facing",
    TurretFacing = "TurretFacing",
    Rank = "Rank",
    Experience = "Experience",
    Mission = "Mission",
    Target = "Target",
    Destination = "Destination",
    WeaponReady = "WeaponReady",
    Ammo = "Ammo",
    Storage = "Storage",
    Transport = "Transport",
    PassengerCount = "PassengerCount",
    TransportSpaceLeft = "TransportSpaceLeft",
    Cloaked = "Cloaked",
    Moving = "Moving",
    Deployed = "Deployed",
    Online = "Online",
    Parasite = "Parasite",
    DisguiseType = "DisguiseType",
    DisguiseOwner = "DisguiseOwner",
    Layer = "Layer",
    Armor = "Armor",
    SubCell = "SubCell",
    BuildProgress = "BuildProgress",
    QueuedMission = "QueuedMission",
    SuspendedMission = "SuspendedMission",
    ArchiveTarget = "ArchiveTarget",
    WeaponCooldownFrames = "WeaponCooldownFrames",
    Weapon = "Weapon",
    SecondaryWeaponType = "SecondaryWeaponType",
    SightRange = "SightRange",
    SensorRange = "SensorRange",
    DetectsCloak = "DetectsCloak",
    DetectsDisguise = "DetectsDisguise",
    RallyPoint = "RallyPoint",
    PrimaryFactory = "PrimaryFactory",
    Repairing = "Repairing",
    Selling = "Selling",
    MindControlledBy = "MindControlledBy",
    SpawnCount = "SpawnCount",
    SlaveCount = "SlaveCount",
    IronCurtainFrames = "IronCurtainFrames",
    EmpFrames = "EmpFrames",
    BerserkFrames = "BerserkFrames",
    Temporal = "Temporal",
    ForceShieldFrames = "ForceShieldFrames",
    HarvestState = "HarvestState",
    Dock = "Dock",
});

/// One observation's object reads: the property IDs, resolved once, the
/// answer buffers reused for every object, and each house's alliance.
struct UnitReads {
    seen_ids: Vec<i32>,
    own_ids: Vec<i32>,
    seen: Vec<(i64, Status)>,
    own: Vec<(i64, Status)>,
    alliances: Vec<(i64, i32)>,
}

impl UnitReads {
    fn new() -> Self {
        // A name outside the table reads as no property: the gate answers
        // it `Unsupported`, and the field stays absent.
        let ids = |names: &[&str]| -> Vec<i32> {
            names
                .iter()
                .map(|name| property_id(name).unwrap_or(i32::MAX))
                .collect()
        };
        Self {
            seen_ids: ids(SEEN_NAMES),
            own_ids: ids(OWN_NAMES),
            seen: Vec::with_capacity(SEEN_NAMES.len()),
            own: Vec::with_capacity(OWN_NAMES.len()),
            alliances: Vec::new(),
        }
    }

    /// The reader's stance toward the house `owner_reference`, read once
    /// per house.
    fn alliance(&mut self, view: &ClientView<'_>, owner_reference: i64) -> i32 {
        if let Some(&(_, alliance)) = self
            .alliances
            .iter()
            .find(|(house, _)| *house == owner_reference)
        {
            return alliance;
        }
        let alliance = owner_alliance(view, owner_reference);
        self.alliances.push((owner_reference, alliance));
        alliance
    }
}

/// An answer when the gate read it `Ok`.
fn answer(answers: &[(i64, Status)], index: usize) -> Option<i64> {
    match answers.get(index) {
        Some(&(value, Status::Ok)) => Some(value),
        _ => None,
    }
}

/// One object as this reader may read it, in one gate read for the `seen`
/// properties and one for the `own` ones. Every field is set only when its
/// gate answer is `Ok`; own-only fields are asked only of the seat's own
/// objects, so hidden properties are not merely discarded but never asked
/// for.
fn unit(
    view: &ClientView<'_>,
    reference: i64,
    seat: Option<u32>,
    reads: &mut UnitReads,
) -> Option<proto::Unit> {
    let tag = object_tag(reference)?;
    client_reads::get_many(view, reference, &reads.seen_ids, &mut reads.seen).ok()?;
    let seen = |field: Seen| answer(&reads.seen, field as usize);
    let flag = |value: Option<i64>| value.map(|value| value != 0);
    let unit_type = type_name(view, seen(Seen::Type)?)?;
    let owner_reference = seen(Seen::Owner)?;
    let owner = house_index(owner_reference)?;
    let category = match seen(Seen::Category)? {
        0 => proto::UnitCategory::Infantry,
        1 => proto::UnitCategory::Vehicle,
        2 => proto::UnitCategory::Aircraft,
        3 => proto::UnitCategory::Building,
        _ => return None,
    };
    let pos = match (seen(Seen::X), seen(Seen::Y), seen(Seen::Z)) {
        (Some(x), Some(y), Some(z)) => Some(proto::Point {
            x: clamp_i32(x),
            y: clamp_i32(y),
            z: clamp_i32(z),
        }),
        _ => None,
    };
    let mut unit = proto::Unit {
        tag,
        unit_type,
        owner,
        category: category as i32,
        pos,
        cell: seen(Seen::Cell).and_then(cell_reference),
        health: seen(Seen::Health).map(clamp_i32),
        health_max: seen(Seen::Strength).map(clamp_i32),
        health_percent: seen(Seen::HealthPercent).map(clamp_i32),
        under_construction: flag(seen(Seen::UnderConstruction)),
        door_open: flag(seen(Seen::DoorOpen)),
        animating: flag(seen(Seen::Animating)),
        ..proto::Unit::default()
    };
    unit.alliance = reads.alliance(view, owner_reference);
    // A disguise worn as the seat's own house passes `own` here; the gate
    // still refuses the reads, because it compares the real owner.
    if seat != Some(owner) {
        return Some(unit);
    }
    client_reads::get_many(view, reference, &reads.own_ids, &mut reads.own).ok()?;
    let own = |field: Own| answer(&reads.own, field as usize);
    let number = |field: Own| own(field).map(clamp_i32);
    unit.facing = number(Own::Facing);
    unit.turret_facing = number(Own::TurretFacing);
    unit.rank = number(Own::Rank);
    unit.experience = number(Own::Experience);
    unit.mission = number(Own::Mission);
    unit.target = target(view, own(Own::Target));
    unit.destination = target(view, own(Own::Destination));
    unit.weapon_ready = flag(own(Own::WeaponReady));
    unit.ammo = number(Own::Ammo);
    unit.storage = number(Own::Storage);
    unit.transport = linked(view, own(Own::Transport));
    unit.passenger_count = number(Own::PassengerCount);
    unit.transport_space_left = number(Own::TransportSpaceLeft);
    unit.cloaked = flag(own(Own::Cloaked));
    unit.moving = flag(own(Own::Moving));
    unit.deployed = flag(own(Own::Deployed));
    unit.online = flag(own(Own::Online));
    unit.parasite = linked(view, own(Own::Parasite));
    unit.disguise_type = own(Own::DisguiseType).and_then(|value| type_name(view, value));
    unit.disguise_owner = own(Own::DisguiseOwner).and_then(house_index);
    unit.layer = number(Own::Layer);
    // `Armor` reads the armor's ID; name kind 8 resolves it (appendix 8.1),
    // the retail eleven then an Ares `[ArmorTypes]` catalog.
    unit.armor = own(Own::Armor)
        .and_then(|value| i32::try_from(value).ok())
        .and_then(|id| match client_reads::name_of(view, NAME_ARMOR, id) {
            Ok((name, Status::Ok)) if !name.is_empty() => Some(name),
            _ => None,
        });
    unit.sub_cell = number(Own::SubCell);
    unit.build_progress = number(Own::BuildProgress);
    unit.queued_mission = number(Own::QueuedMission);
    unit.suspended_mission = number(Own::SuspendedMission);
    unit.archive_target = target(view, own(Own::ArchiveTarget));
    unit.weapon_cooldown_frames = number(Own::WeaponCooldownFrames);
    unit.weapon = own(Own::Weapon).and_then(|value| name_of_kind(view, value, NAME_WEAPON));
    unit.secondary_weapon =
        own(Own::SecondaryWeaponType).and_then(|value| name_of_kind(view, value, NAME_WEAPON));
    unit.sight_range = number(Own::SightRange);
    unit.sensor_range = number(Own::SensorRange);
    unit.detects_cloak = flag(own(Own::DetectsCloak));
    unit.detects_disguise = flag(own(Own::DetectsDisguise));
    unit.rally_point = target(view, own(Own::RallyPoint));
    unit.primary_factory = flag(own(Own::PrimaryFactory));
    unit.repairing = flag(own(Own::Repairing));
    unit.selling = flag(own(Own::Selling));
    unit.mind_controlled_by = linked(view, own(Own::MindControlledBy));
    unit.spawn_count = number(Own::SpawnCount);
    unit.slave_count = number(Own::SlaveCount);
    unit.iron_curtain_frames = number(Own::IronCurtainFrames);
    unit.emp_frames = number(Own::EmpFrames);
    unit.berserk_frames = number(Own::BerserkFrames);
    unit.temporal = flag(own(Own::Temporal));
    unit.force_shield_frames = number(Own::ForceShieldFrames);
    unit.harvest_state = number(Own::HarvestState);
    unit.dock = linked(view, own(Own::Dock));
    Some(unit)
}

/// An own object's link to another object, reported only when the seat can
/// read that object now (RFC 0002 section 6, "References out of sight"): an
/// enemy controller or parasite out of sight gives no tag.
fn linked(view: &ClientView<'_>, value: Option<i64>) -> Option<u64> {
    let value = value?;
    let tag = object_tag(value)?;
    client_reads::sees_object(view, value).then_some(tag)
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

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
    use vera20k_core::sim::ext_modules::house_ref;
    use vera20k_wasm_ext::{
        Area, Clause, ClauseSubject, MAX_SCAN, NAME_ARMOR, NAME_TECHNO_TYPE, NAME_WEAPON, Op,
        Query, SCOPE_OBJECTS, Status, property_id,
    };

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

    /// The objects whose `property` reads `tag`, by a `find` the test writes
    /// itself (`Transport = t`, `MindControlledBy = c`), by tag.
    fn linked(view: &ClientView<'_>, property: &str, tag: u64) -> Vec<u64> {
        let prop = property_id(property).expect("a property");
        let query = Query {
            scope: SCOPE_OBJECTS,
            area: Area::Map,
            type_ref: 0,
            owner: 0,
            viewpoint: 0,
            after: 0,
            clauses: vec![Clause {
                subject: ClauseSubject::Property(prop),
                op: Op::Eq,
                value: i64::try_from(tag).expect("a tag fits an i64"),
            }],
            max_scan: MAX_SCAN,
        };
        let (page, status) = client_reads::find(view, &query, 512).expect("a valid query");
        assert_eq!(status, Status::Ok);
        page.found
            .iter()
            .filter_map(|&(_, reference)| super::object_tag(reference))
            .collect()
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
    const OWN_ONLY: [&str; 48] = [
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
        "SubCell",
        "BuildProgress",
        "QueuedMission",
        "SuspendedMission",
        "ArchiveTarget",
        "WeaponCooldownFrames",
        "Weapon",
        "SecondaryWeaponType",
        "SightRange",
        "SensorRange",
        "DetectsCloak",
        "DetectsDisguise",
        "RallyPoint",
        "PrimaryFactory",
        "Repairing",
        "Selling",
        "MindControlledBy",
        "SpawnCount",
        "SlaveCount",
        "IronCurtainFrames",
        "EmpFrames",
        "BerserkFrames",
        "Temporal",
        "ForceShieldFrames",
        "HarvestState",
        "Dock",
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
            let (common, raw) = observe(&scenario, Reader::Seat(0), frame, false);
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
                        ("SubCell", unit.sub_cell.map(i64::from)),
                        ("BuildProgress", unit.build_progress.map(i64::from)),
                        ("QueuedMission", unit.queued_mission.map(i64::from)),
                        ("SuspendedMission", unit.suspended_mission.map(i64::from)),
                        (
                            "WeaponCooldownFrames",
                            unit.weapon_cooldown_frames.map(i64::from),
                        ),
                        ("SightRange", unit.sight_range.map(i64::from)),
                        ("SensorRange", unit.sensor_range.map(i64::from)),
                        ("SpawnCount", unit.spawn_count.map(i64::from)),
                        ("SlaveCount", unit.slave_count.map(i64::from)),
                        ("IronCurtainFrames", unit.iron_curtain_frames.map(i64::from)),
                        ("EmpFrames", unit.emp_frames.map(i64::from)),
                        ("BerserkFrames", unit.berserk_frames.map(i64::from)),
                        ("ForceShieldFrames", unit.force_shield_frames.map(i64::from)),
                        ("HarvestState", unit.harvest_state.map(i64::from)),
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
                        ("DetectsCloak", unit.detects_cloak),
                        ("DetectsDisguise", unit.detects_disguise),
                        ("PrimaryFactory", unit.primary_factory),
                        ("Repairing", unit.repairing),
                        ("Selling", unit.selling),
                        ("Temporal", unit.temporal),
                    ] {
                        assert_eq!(
                            reported,
                            gate(&view, reference, name).map(|value| value != 0),
                            "{name} of {}",
                            unit.tag
                        );
                    }
                    let link = |name: &str| {
                        gate(&view, reference, name)
                            .filter(|&value| client_reads::sees_object(&view, value))
                            .and_then(super::object_tag)
                    };
                    assert_eq!(unit.transport, link("Transport"));
                    assert_eq!(unit.parasite, link("Parasite"));
                    for (name, reported) in [
                        ("Target", &unit.target),
                        ("Destination", &unit.destination),
                        ("ArchiveTarget", &unit.archive_target),
                        ("RallyPoint", &unit.rally_point),
                    ] {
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
                    assert_eq!(
                        unit.armor,
                        gate(&view, reference, "Armor")
                            .and_then(|value| i32::try_from(value).ok())
                            .and_then(|id| match client_reads::name_of(&view, NAME_ARMOR, id) {
                                Ok((name, Status::Ok)) if !name.is_empty() => Some(name),
                                _ => None,
                            }),
                        "Armor of {}",
                        unit.tag
                    );
                    for (name, reported) in [
                        ("Weapon", &unit.weapon),
                        ("SecondaryWeaponType", &unit.secondary_weapon),
                    ] {
                        let expected = gate(&view, reference, name).and_then(|value| {
                            let (kind, id) = super::type_reference(value)?;
                            assert_eq!(kind, NAME_WEAPON, "{name} of {}", unit.tag);
                            match client_reads::name_of(&view, NAME_WEAPON, i32::try_from(id).ok()?)
                            {
                                Ok((name, Status::Ok)) if !name.is_empty() => Some(name),
                                _ => None,
                            }
                        });
                        assert_eq!(reported, &expected, "{name} of {}", unit.tag);
                    }
                    assert_eq!(
                        unit.mind_controlled_by,
                        link("MindControlledBy"),
                        "mind_controlled_by of {}",
                        unit.tag
                    );
                    assert_eq!(unit.dock, link("Dock"), "dock of {}", unit.tag);
                    let expected_passengers = linked(&view, "Transport", unit.tag);
                    assert_eq!(
                        unit.passengers
                            .iter()
                            .map(|passenger| passenger.tag)
                            .collect::<Vec<_>>(),
                        expected_passengers,
                        "passengers of {}",
                        unit.tag
                    );
                    for passenger in &unit.passengers {
                        let reference = i64::try_from(passenger.tag).expect("a tag fits an i64");
                        assert_eq!(
                            Some(passenger.unit_type.as_str()),
                            gate(&view, reference, "Type")
                                .and_then(|value| super::type_name(&view, value))
                                .as_deref(),
                            "passenger type of {}",
                            unit.tag
                        );
                        assert_eq!(
                            Some(i64::from(passenger.health)),
                            gate(&view, reference, "Health")
                                .map(clamp_i32)
                                .map(i64::from),
                            "passenger health of {}",
                            unit.tag
                        );
                        assert_eq!(
                            Some(i64::from(passenger.health_max)),
                            gate(&view, reference, "Strength")
                                .map(clamp_i32)
                                .map(i64::from),
                            "passenger health_max of {}",
                            unit.tag
                        );
                    }
                    assert_eq!(
                        unit.mind_controlling,
                        linked(&view, "MindControlledBy", unit.tag),
                        "mind_controlling of {}",
                        unit.tag
                    );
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
                            && unit.armor.is_none()
                            && unit.sub_cell.is_none()
                            && unit.build_progress.is_none()
                            && unit.queued_mission.is_none()
                            && unit.suspended_mission.is_none()
                            && unit.archive_target.is_none()
                            && unit.weapon_cooldown_frames.is_none()
                            && unit.passengers.is_empty()
                            && unit.weapon.is_none()
                            && unit.secondary_weapon.is_none()
                            && unit.sight_range.is_none()
                            && unit.sensor_range.is_none()
                            && unit.detects_cloak.is_none()
                            && unit.detects_disguise.is_none()
                            && unit.rally_point.is_none()
                            && unit.primary_factory.is_none()
                            && unit.repairing.is_none()
                            && unit.selling.is_none()
                            && unit.mind_controlled_by.is_none()
                            && unit.mind_controlling.is_empty()
                            && unit.spawn_count.is_none()
                            && unit.slave_count.is_none()
                            && unit.iron_curtain_frames.is_none()
                            && unit.emp_frames.is_none()
                            && unit.berserk_frames.is_none()
                            && unit.temporal.is_none()
                            && unit.force_shield_frames.is_none()
                            && unit.harvest_state.is_none()
                            && unit.dock.is_none(),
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
            let (seat_common, seat) = observe(&scenario, Reader::Seat(0), frame, false);
            let (whole_common, whole) = observe(&scenario, Reader::WholeMap, frame, false);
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

    /// `scale_test` (RFC 0002 section 26): the cost of one seat observation
    /// and of one frame's event pass with 20,000 infantry on the map, beside
    /// the cost of the frame itself. It prints the timings; the budgets are
    /// phase 3's (section 26), so nothing is asserted about them yet.
    #[test]
    #[ignore = "slow; requires the retail install: set RA2_DIR to the game folder"]
    fn scale_test() {
        use std::time::Instant;

        use vera20k_core::headless_scenario::SIM_TICK_MS;
        use vera20k_core::sim::ext_modules::ClientOutbox;

        use crate::raw::events::{EventState, frame_events};

        const PER_HOUSE: usize = 10_000;
        const ROUNDS: u32 = 5;
        fixture::on_game_stack(|| {
            let mut scenario = fixture::alamo();
            fixture::run(&mut scenario, 1);
            let houses: Vec<_> = scenario.sim().houses().order().to_vec();
            let width = scenario
                .sim()
                .resolved_terrain()
                .map_or(0, |terrain| terrain.width());
            let middle = width / 2;
            let runtime = &mut scenario.runtime;
            let rules = &runtime.resources.rules;
            let mut spawned = [0usize; 2];
            for (side, (infantry, house)) in [("E1", houses[0]), ("E2", houses[1])]
                .into_iter()
                .enumerate()
            {
                let columns = if side == 0 { 0..middle } else { middle..width };
                // Off-map cells refuse the spawn; 512 rows cover any map.
                'cells: for y in 0..512u16 {
                    for x in columns.clone() {
                        // An infantry cell holds up to five soldiers.
                        for _ in 0..5 {
                            if spawned[side] == PER_HOUSE {
                                break 'cells;
                            }
                            match runtime
                                .simulation
                                .spawn_object(infantry, house, x, y, 0, rules)
                            {
                                Some(_) => spawned[side] += 1,
                                None => break,
                            }
                        }
                    }
                }
            }
            assert_eq!(spawned, [PER_HOUSE, PER_HOUSE], "the map holds the units");
            fixture::run(&mut scenario, 1);
            let frame = start::cell_frame(&scenario);

            let started = Instant::now();
            for _ in 0..ROUNDS {
                scenario
                    .runtime
                    .advance_frame_for_tooling(&[], SIM_TICK_MS)
                    .expect("the frame finishes");
            }
            let per_frame = started.elapsed() / ROUNDS;

            let started = Instant::now();
            let mut listed = 0;
            for _ in 0..ROUNDS {
                let (_, raw) = observe(&scenario, Reader::Seat(0), frame, false);
                listed = raw.units.len();
            }
            let per_observation = started.elapsed() / ROUNDS;

            let mut state = EventState::default();
            let outbox = ClientOutbox::default();
            let started = Instant::now();
            for round in 0..ROUNDS {
                frame_events(&mut state, &scenario, 0, &outbox, u64::from(round));
            }
            let per_event_pass = started.elapsed() / ROUNDS;

            println!(
                "scale_test: {} objects, {listed} listed for the seat; frame {per_frame:?}, \
                 observation {per_observation:?}, event pass {per_event_pass:?}",
                scenario.sim().entities().len()
            );
            assert!(listed >= PER_HOUSE, "the seat lists at least its own units");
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
            let (left_common, left_raw) = observe(&left, Reader::Seat(0), left_frame, false);
            let (right_common, right_raw) = observe(&right, Reader::Seat(0), right_frame, false);
            assert_eq!(left_common, right_common);
            assert_eq!(left_raw, right_raw);

            let (spectator_common, spectator) = observe(&left, Reader::WholeMap, left_frame, false);
            assert!(spectator_common.is_none());
            assert!(spectator.player.is_none());
            let (again_common, again_raw) = observe(&left, Reader::Seat(0), left_frame, false);
            assert_eq!(
                left_common, again_common,
                "a privileged read changes nothing"
            );
            assert_eq!(left_raw, again_raw, "a privileged read changes nothing");
        });
    }
}
