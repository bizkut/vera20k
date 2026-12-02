//! Admission of context-click inputs through the seat's read boundary.

use vera20k_core::sim::ext_modules::client_reads::{self, ClientView};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::world::Simulation;

use crate::proto;

pub(crate) fn control(
    sim: &Simulation,
    seat: u32,
    house: InternedId,
) -> Option<vera20k_core::sim::world::ControlProjection<'_>> {
    let source = if sim.session().has_custom_control_grants() {
        sim.session()
            .network_sources(sim.houses().order().len())
            .find_map(|(source, house_index)| (house_index == seat as usize).then_some(source))
    } else {
        None
    };
    vera20k_core::sim::world::ControlProjection::for_seat(
        sim.session(),
        sim.houses(),
        house,
        source,
    )
}
/// A target after the seat's visibility and map bounds have been checked.
pub(super) enum Target {
    Object(u64),
    Cell { cell: (u16, u16), in_sight: bool },
}

pub(super) fn selection(
    sim: &Simulation,
    house: InternedId,
    tags: &[u64],
) -> Result<Vec<u64>, &'static str> {
    let mut units = Vec::with_capacity(tags.len());
    for &tag in tags {
        if !sim
            .entities()
            .get(tag)
            .is_some_and(|unit| unit.owner() == house)
        {
            return Err("selection contains an object not owned by this seat");
        }
        if !units.contains(&tag) {
            units.push(tag);
        }
    }
    Ok(units)
}

/// Unreadable tags are never looked up in the world: if the caller supplies
/// its last known cell, the request is resolved there just like a cell click.
pub(super) fn target(
    sim: &Simulation,
    view: &ClientView<'_>,
    tag: Option<u64>,
    cell: Option<&proto::CellPoint>,
) -> Result<Target, &'static str> {
    if let Some(tag) = tag {
        if i64::try_from(tag)
            .ok()
            .is_some_and(|id| client_reads::sees_object(view, id))
        {
            return Ok(Target::Object(tag));
        }
    }
    let point = cell.ok_or("target is not readable and has no fallback cell")?;
    let x = u16::try_from(point.x).map_err(|_| "target cell is outside the map")?;
    let y = u16::try_from(point.y).map_err(|_| "target cell is outside the map")?;
    if sim
        .resolved_terrain()
        .is_none_or(|terrain| terrain.cell(x, y).is_none())
    {
        return Err("target cell is outside the map");
    }
    Ok(Target::Cell {
        cell: (x, y),
        in_sight: client_reads::cell_in_sight(view, x, y),
    })
}

pub(super) fn cursor_result(
    action: vera20k_core::sim::seat_cursor::CursorAction,
) -> proto::CursorActionResult {
    use proto::CursorAction as Wire;
    use vera20k_core::sim::seat_cursor::CursorAction as Core;
    let (action, ares_action) = match action {
        Core::Default => (Wire::Default, None),
        Core::Select => (Wire::Select, None),
        Core::Move => (Wire::Move, None),
        Core::AttackMove => (Wire::AttackMove, None),
        Core::GuardArea => (Wire::GuardArea, None),
        Core::FriendlyUnit => (Wire::FriendlyUnit, None),
        Core::FriendlyStructure => (Wire::FriendlyStructure, None),
        Core::EnemyUnit => (Wire::EnemyUnit, None),
        Core::EnemyStructure => (Wire::EnemyStructure, None),
        Core::EnemyOutOfRange => (Wire::EnemyOutOfRange, None),
        Core::Harvest => (Wire::Harvest, None),
        Core::Invalid => (Wire::Invalid, None),
        Core::Deploy => (Wire::Deploy, None),
        Core::NoDeploy => (Wire::NoDeploy, None),
        Core::Enter => (Wire::Enter, None),
        Core::EnterTunnel => (Wire::EnterTunnel, None),
        Core::Grind => (Wire::Grind, None),
        Core::NoEnter => (Wire::NoEnter, None),
        Core::Tote => (Wire::Tote, None),
        Core::Heal => (Wire::Heal, None),
        Core::EngineerDamage => (Wire::EngineerDamage, None),
        Core::RepairAction(true) => (Wire::Repair, None),
        Core::RepairAction(false) => (Wire::NoRepair, None),
        Core::Demolish => (Wire::Demolish, None),
        Core::WeaponDemolish => (Wire::WeaponDemolish, None),
        Core::AirStrike => (Wire::AirStrike, None),
        Core::IvanBomb => (Wire::IvanBomb, None),
        Core::NoIvanBomb => (Wire::NoIvanBomb, None),
        Core::DisarmBomb => (Wire::DisarmBomb, None),
        Core::Detonate => (Wire::Detonate, None),
        Core::AresAction(id) => (Wire::AresAction, Some(u32::from(id))),
    };
    proto::CursorActionResult {
        action: action as i32,
        ares_action,
    }
}
