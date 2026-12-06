//! Per-seat interface modes that arm a later tactical click.
//!
//! RFC 0002 section 10's `ActionUI` rows name the held or toggled keys that
//! turn the next tactical click into a particular order: VERA's Formation
//! Line and Formation Lock, the Ferry key and the Guard Zone key. The
//! windowed client keeps each of these as input policy in its own
//! `MatchInputState` (`app::input::formation_line`, `app::input::ferry`,
//! `app::input::guard_zone`); the click that follows is the order producer.
//! A named API seat needs the same arming state per seat, without a window.
//!
//! The modes themselves emit nothing. The point that completes them is a
//! tactical click, which is the phase 6 spatial action; this owner is the
//! per-seat state those actions will read. Repair, Sell, Power and Beacon
//! modes already live in [`crate::sim::seat_order_modes`], and Formation
//! Locks (the positions a locked selection keeps) in
//! [`crate::sim::seat_formation`].
//!
//! ## Dependency rules
//! - Part of sim/; no window, GPU or audio.

use crate::map::entities::EntityCategory;
use crate::rules::object_type::ObjectType;
use crate::rules::ruleset::RuleSet;
use crate::sim::game_entity::GameEntity;
use crate::sim::intern::InternedId;
use crate::sim::world::{ControlProjection, Simulation};

/// The live transport of a ferry route: the owner's own controllable vehicle
/// or aircraft of a type with `Passengers=`. The windowed Ferry key and the
/// API's `MODE_FERRY` eligibility share this one owner.
pub fn ferry_transport<'a>(
    sim: &'a Simulation,
    control: &ControlProjection<'_>,
    rules: &'a RuleSet,
    id: u64,
    owner: InternedId,
) -> Option<(&'a GameEntity, &'a ObjectType)> {
    let entity = sim.entities().get(id)?;
    if !entity.is_alive()
        || entity.death.is_dying()
        || !control.can_order_from(entity.owner(), owner)
        || !matches!(
            entity.category(),
            EntityCategory::Unit | EntityCategory::Aircraft
        )
        || entity.passenger_role().is_inside_transport()
    {
        return None;
    }
    let object = sim.interner().object_type(entity.type_ref(), rules)?;
    (object.passengers > 0 && sim.local_techno_controllable_with(control, id, rules))
        .then_some((entity, object))
}

/// Whether one selected object arms the Ferry key: a live transport of the
/// seat's, as [`ferry_transport`] admits it.
pub fn ferry_candidate(
    sim: &Simulation,
    control: &ControlProjection<'_>,
    rules: &RuleSet,
    id: u64,
    owner: InternedId,
) -> bool {
    ferry_transport(sim, control, rules, id, owner).is_some()
}

/// Whether one selected object arms the Guard Zone key: a live, armed,
/// orderable mobile unit of the seat's, as the client's Guard candidates
/// admit it.
pub fn guard_candidate(
    sim: &Simulation,
    control: &ControlProjection<'_>,
    rules: &RuleSet,
    id: u64,
    owner: InternedId,
) -> bool {
    if let Some((entity, _)) =
        crate::sim::seat_interface::guard_unit_alive(sim, control, rules, id, owner)
    {
        return crate::sim::seat_interface::guard_unit_orderable_now(
            sim, control, rules, id, entity,
        );
    }
    // `find_selected_guard_candidates` admits a selected factory too
    // (`unit_kind || factory_kind`).
    crate::sim::seat_interface::guard_factory_alive(sim, control, rules, id, owner).is_some()
}

/// One seat's armed input modes. Interface state: never hashed, exchanged or
/// replayed, and carried by a quick save with the seat's book.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SeatInputModes {
    formation_line: bool,
    ferry: bool,
    /// The Planning Mode key held while the Ferry click is armed
    /// (`app::input::ferry::via_key_edge`): clicks add waypoints.
    ferry_waypoint: bool,
    /// The waypoints clicked so far for the armed Ferry click.
    ferry_via: [(u16, u16); crate::sim::seat_ferry::MAX_VIA],
    ferry_via_len: u8,
    guard_zone: bool,
}

impl SeatInputModes {
    /// Formation Line's held key (`app::input::formation_line`, VERA): while
    /// it is down a left drag draws the line the release turns into Moves.
    pub const fn formation_line(&self) -> bool {
        self.formation_line
    }

    pub fn set_formation_line(&mut self, on: bool) {
        self.formation_line = on;
    }

    /// The Ferry key (`app::input::ferry`, VERA): the next left click names
    /// the transports' drop spot.
    pub const fn ferry(&self) -> bool {
        self.ferry
    }

    /// Arm or drop the Ferry click; dropping it also lets go of the
    /// waypoint key and its waypoints (`FerryState::disarm`).
    pub fn set_ferry(&mut self, on: bool) {
        self.ferry = on;
        if !on {
            self.ferry_waypoint = false;
            self.ferry_via_len = 0;
        }
    }

    /// The waypoint key held while the Ferry click is armed: the click adds
    /// a waypoint (`FerryState::waypoint_click`).
    pub const fn ferry_waypoint(&self) -> bool {
        self.ferry && self.ferry_waypoint
    }

    /// The Planning Mode key's edge for the Ferry click; it marks clicks
    /// only while the click is armed. Whether it changed.
    pub fn set_ferry_waypoint(&mut self, held: bool) -> bool {
        let held = held && self.ferry;
        let changed = self.ferry_waypoint != held;
        self.ferry_waypoint = held;
        changed
    }

    /// The waypoints clicked so far for the armed Ferry click.
    pub fn ferry_via(&self) -> &[(u16, u16)] {
        &self.ferry_via[..usize::from(self.ferry_via_len)]
    }

    /// A taken waypoint click: the cell joins the route, up to
    /// [`crate::sim::seat_ferry::MAX_VIA`].
    pub fn push_ferry_via(&mut self, cell: (u16, u16)) {
        let len = usize::from(self.ferry_via_len);
        if len < self.ferry_via.len() {
            self.ferry_via[len] = cell;
            self.ferry_via_len += 1;
        }
    }

    /// The Guard Zone key (`app::input::guard_zone`, VERA): the next left
    /// click names the circle.
    pub const fn guard_zone(&self) -> bool {
        self.guard_zone
    }

    pub fn set_guard_zone(&mut self, on: bool) {
        self.guard_zone = on;
    }

    /// A new scenario or a quick load starts with no mode armed.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use super::*;

    #[test]
    fn each_mode_arms_and_clears_independently() {
        let mut modes = SeatInputModes::default();
        assert!(!modes.formation_line() && !modes.ferry() && !modes.guard_zone());
        modes.set_ferry(true);
        assert!(modes.ferry() && !modes.guard_zone() && !modes.formation_line());
        modes.set_guard_zone(true);
        modes.set_formation_line(true);
        modes.set_ferry(false);
        assert!(modes.guard_zone() && modes.formation_line() && !modes.ferry());
        modes.reset();
        assert!(!modes.formation_line() && !modes.ferry() && !modes.guard_zone());
    }

    /// The waypoint key marks clicks only while the Ferry click is armed,
    /// and dropping the click drops the key and its waypoints.
    #[test]
    fn ferry_waypoints_live_with_the_armed_click() {
        let mut modes = SeatInputModes::default();
        assert!(!modes.set_ferry_waypoint(true) && !modes.ferry_waypoint());
        modes.set_ferry(true);
        assert!(modes.set_ferry_waypoint(true) && modes.ferry_waypoint());
        for cell in 0..10 {
            modes.push_ferry_via((cell, 1));
        }
        assert_eq!(modes.ferry_via().len(), crate::sim::seat_ferry::MAX_VIA);
        modes.set_ferry(false);
        assert!(!modes.ferry_waypoint() && modes.ferry_via().is_empty());
        modes.set_ferry(true);
        assert!(!modes.ferry_waypoint(), "the key was let go with the click");
    }
}
