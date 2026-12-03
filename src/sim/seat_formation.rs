//! Player-owned formation-lock input data and click destination decisions.
//!
//! Formation lock is a VERA feature; gamemd has none. A plain move click
//! otherwise sends units to the same cell and spreads them
//! (`0x0064CDA0`, `sim::movement::group_destination`).

use std::collections::HashMap;

/// Signed map-cell coordinates used by formation offsets.
pub type Cell = (i32, i32);
/// A locked unit's formation and its place in it: cells from the formation's
/// centre when it was locked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot {
    formation: u32,
    offset: Cell,
}

/// This player's locked formations, by unit.
#[derive(Debug, Default, Clone)]
pub struct FormationLocks {
    next_formation: u32,
    slots: HashMap<u64, Slot>,
}

impl FormationLocks {
    /// A new match: ids of the old one mean nothing.
    pub fn clear(&mut self) {
        self.slots.clear();
    }

    /// Forget units that no longer exist.
    pub fn retain(&mut self, mut alive: impl FnMut(u64) -> bool) {
        self.slots.retain(|&id, _| alive(id));
    }

    /// Every one of `ids` is locked, and into the same formation.
    pub fn is_one_formation(&self, ids: &[u64]) -> bool {
        let mut formations = ids
            .iter()
            .map(|id| self.slots.get(id).map(|slot| slot.formation));
        match formations.next() {
            Some(Some(first)) => formations.all(|formation| formation == Some(first)),
            _ => false,
        }
    }

    /// Lock `units`, each given with the cell it stands on or is heading
    /// for, into one new formation. A unit leaves any formation it was in.
    pub fn lock(&mut self, units: &[(u64, Cell)]) {
        let Some(centre) = centre(units.iter().map(|&(_, cell)| cell)) else {
            return;
        };
        let formation = self.next_formation;
        self.next_formation = self.next_formation.wrapping_add(1);
        for &(id, cell) in units {
            self.slots.insert(
                id,
                Slot {
                    formation,
                    offset: (cell.0 - centre.0, cell.1 - centre.1),
                },
            );
        }
    }

    pub fn unlock(&mut self, ids: &[u64]) {
        for id in ids {
            self.slots.remove(id);
        }
    }

    /// Where each unit goes for a move click on `click`. `units` are the
    /// click's receivers with the cells they stand on.
    ///
    /// `None`, an ordinary click, unless there are two or more and every one
    /// is locked. Each formation keeps its shape. Several formations ordered
    /// together also keep where they stand relative to each other, so two
    /// blocks side by side arrive side by side.
    pub fn move_cells(&self, units: &[(u64, Cell)], click: Cell) -> Option<HashMap<u64, Cell>> {
        if units.len() < 2 {
            return None;
        }
        let mut members: HashMap<u32, Vec<(Slot, Cell)>> = HashMap::new();
        for &(id, cell) in units {
            let slot = *self.slots.get(&id)?;
            members
                .entry(slot.formation)
                .or_default()
                .push((slot, cell));
        }
        let middle = centre(units.iter().map(|&(_, cell)| cell))?;
        // Each formation's centre now, and the centre of its members' places;
        // the second is off zero when only part of a formation is ordered.
        let anchors: HashMap<u32, (Cell, Cell)> = members
            .iter()
            .filter_map(|(&formation, members)| {
                let stands = centre(members.iter().map(|&(_, cell)| cell))?;
                let places = centre(members.iter().map(|&(slot, _)| slot.offset))?;
                Some((formation, (stands, places)))
            })
            .collect();
        units
            .iter()
            .map(|&(id, _)| {
                let slot = self.slots.get(&id)?;
                let &(stands, places) = anchors.get(&slot.formation)?;
                Some((
                    id,
                    (
                        click.0 + (stands.0 - middle.0) + (slot.offset.0 - places.0),
                        click.1 + (stands.1 - middle.1) + (slot.offset.1 - places.1),
                    ),
                ))
            })
            .collect()
    }
}

/// The middle of `cells`, rounded to a cell; `None` for no cells.
fn centre(cells: impl Iterator<Item = Cell>) -> Option<Cell> {
    let (mut x, mut y, mut count) = (0i64, 0i64, 0i64);
    for cell in cells {
        x += i64::from(cell.0);
        y += i64::from(cell.1);
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let mean = |sum: i64| (sum * 2 + count).div_euclid(count * 2);
    Some((i32::try_from(mean(x)).ok()?, i32::try_from(mean(y)).ok()?))
}
/// The cell a unit stands on.
pub fn standing_cell(entity: &crate::sim::game_entity::GameEntity) -> (i32, i32) {
    (
        i32::from(entity.position.rx()),
        i32::from(entity.position.ry()),
    )
}

/// The cell a unit is heading for, its last queued destination first; the
/// cell it stands on when it has none or is heading for an object.
pub fn heading_cell(entity: &crate::sim::game_entity::GameEntity) -> Cell {
    let heading = entity
        .navigation
        .nav_queue()
        .last()
        .copied()
        .or(entity.navigation.nav_com());
    match heading {
        Some(crate::sim::components::NavTargetRef::Cell { rx, ry }) => {
            (i32::from(rx), i32::from(ry))
        }
        _ => standing_cell(entity),
    }
}

/// The selection's units that take a place in a VERA formation, in selection
/// order: the click's receivers but buildings, each with the cell from
/// `place`. The windowed client's formation line, lock and the API's
/// `MODE_FORMATION_LOCK` share this one owner.
pub fn formation_units(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    current_objects: &[u64],
    place: impl Fn(&crate::sim::game_entity::GameEntity) -> Cell,
    ares: bool,
) -> Vec<(u64, Cell)> {
    sim.click_order_receivers(current_objects, ares)
        .into_iter()
        .filter(|&id| crate::sim::seat_interface::context_order_receiver(sim, control, id))
        .filter_map(|id| {
            let entity = sim.entities().get(id)?;
            (entity.category() != crate::map::entities::EntityCategory::Structure)
                .then(|| (id, place(entity)))
        })
        .collect()
}

/// VERA formation lock (`input::formation_lock`), not gamemd: lock the
/// selection's units into one formation, each at the cell it stands on or is
/// heading for; pressed on units that are one locked formation already, it
/// unlocks them. `None` when fewer than two units can take a place, where the
/// key does nothing. The windowed client and the API share this decision.
pub fn toggle_formation_lock(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    current_objects: &[u64],
    locks: &mut FormationLocks,
    ares: bool,
) -> Option<(bool, usize)> {
    let units = formation_units(sim, control, current_objects, heading_cell, ares);
    let ids: Vec<u64> = units.iter().map(|&(id, _)| id).collect();
    locks.retain(|id| sim.entities().get(id).is_some());
    if locks.is_one_formation(&ids) {
        locks.unlock(&ids);
        Some((false, ids.len()))
    } else if units.len() >= 2 {
        locks.lock(&units);
        Some((true, units.len()))
    } else {
        None
    }
}

/// The unlock half of [`toggle_formation_lock`] for an explicit `off`: forget
/// the selection's formation places and return how many units held one.
pub fn unlock_formation(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
    current_objects: &[u64],
    locks: &mut FormationLocks,
    ares: bool,
) -> usize {
    let units = formation_units(sim, control, current_objects, heading_cell, ares);
    let ids: Vec<u64> = units.iter().map(|&(id, _)| id).collect();
    locks.retain(|id| sim.entities().get(id).is_some());
    locks.unlock(&ids);
    ids.len()
}
/// A locked unit's place as a map cell: one off the map's low edges becomes the
/// edge cell, for [`crate::sim::world::Simulation::clamped_click_cell`] to
/// bring into the playfield.
fn clamp_to_cell(cell: (i32, i32)) -> (u16, u16) {
    let edge = |value: i32| value.clamp(0, i32::from(i16::MAX)) as u16;
    (edge(cell.0), edge(cell.1))
}
/// VERA formation lock: each receiver's own cell for a plain move click on
/// `click`, or `None` for an ordinary click
/// ([`FormationLocks::move_cells`]).
pub fn locked_move_cells(
    sim: &crate::sim::world::Simulation,
    locks: &FormationLocks,
    receivers: &[u64],
    click: (u16, u16),
) -> Option<std::collections::HashMap<u64, (u16, u16)>> {
    let units: Vec<(u64, (i32, i32))> = receivers
        .iter()
        .map(|&id| Some((id, standing_cell(sim.entities().get(id)?))))
        .collect::<Option<_>>()?;
    let cells = locks.move_cells(&units, (i32::from(click.0), i32::from(click.1)))?;
    Some(
        cells
            .into_iter()
            .map(|(id, cell)| (id, sim.clamped_click_cell(clamp_to_cell(cell))))
            .collect(),
    )
}
