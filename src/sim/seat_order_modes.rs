//! The seat's order-mode bytes: Repair, Sell, Power (on/off-line) and Beacon.
//!
//! Moved from the windowed client (RFC 0002 E10, phase 5, section 10 "Order
//! modes"): `app/input/beacon.rs`, `app/input/power_mode.rs` and
//! `ui/sidebar/gadget_flash.rs` held these display bytes and their
//! transitions, bound to the one local house. The transitions now live here,
//! where the windowed client and an API seat both call them. The windowed
//! client keeps the key and button capture, the cursor art, the sounds and the
//! beacon store (`app/match_runtime/beacons.rs`, out of band and not replayed);
//! an API seat keeps its own bytes in the seat book.
//!
//! Native addresses: `DisplayClass::SetRepairMode @ 0x004AC8C0`,
//! `SetSellMode @ 0x004AC660`, `SetTogglePowerMode @ 0x004AC820`,
//! `SetPlaceBeaconMode @ 0x004AC960`; the shared clears are
//! `0x004AC901..0x004AC916`, `0x004AC6A6..0x004AC6BB`,
//! `0x004AC866..0x004AC87B`, `0x004AC9C0..0x004AC9D5`. The bytes are
//! Display `+0x11B0`, `+0x11B1`, `+0x11B2` and `+0x11B4`.
//!
//! Planning Mode has its own owner (`sim::seat_planning`): the native setters
//! above never touch it, and it is not a Display byte.
//!
//! ## Dependency rules
//! - Part of sim/; no window, GPU or audio.

/// Which of the two selection modes Display's setters write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionMode {
    Repair,
    Sell,
}

/// The beacon setter's argument (`DisplayClass::SetPlaceBeaconMode 0x004AC960`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeaconModeRequest {
    /// -1. Native negates RepairMode (`+0x11B0`, read at `0x004AC96B`), not
    /// the beacon byte: the button never turns the mode off while Repair is
    /// clear.
    Toggle,
    /// 0.
    Off,
}

/// The four order-mode bytes, owned by one seat.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SeatOrderModes {
    repair: bool,
    sell: bool,
    power: bool,
    beacon: bool,
}

impl SeatOrderModes {
    /// Display `+0x11B0`.
    pub const fn repair(&self) -> bool {
        self.repair
    }

    /// Display `+0x11B1`.
    pub const fn sell(&self) -> bool {
        self.sell
    }

    /// Display `+0x11B2` (Ares' TogglePower command is its only armer in YR).
    pub const fn power(&self) -> bool {
        self.power
    }

    /// Display `+0x11B4`.
    pub const fn beacon(&self) -> bool {
        self.beacon
    }

    pub fn from_bytes(repair: bool, sell: bool, power: bool, beacon: bool) -> Self {
        Self {
            repair,
            sell,
            power,
            beacon,
        }
    }

    /// `DisplayClass::SetRepairMode 0x004AC8C0` / `SetSellMode 0x004AC660`
    /// with the -1 argument the Repair/Sell buttons pass. A pending placement
    /// TYPE refuses the entire transition. Both toggles clear the competing
    /// mode, the power byte and the beacon byte (`0x004AC901..0x004AC916` /
    /// `0x004AC6A6..0x004AC6BB`), and entry needs House+2F0 (owned-building
    /// tracking). Return whether `UnselectAll48DC90` must run. The independent
    /// Super pointer and PlanMgr `AC4CF4` are not these bytes.
    pub fn toggle_selection_mode(
        &mut self,
        mode: SelectionMode,
        placement_armed: bool,
        owned_buildings: i32,
    ) -> bool {
        if placement_armed {
            return false;
        }
        self.beacon = false;
        self.power = false;
        let enabled = owned_buildings > 0
            && !match mode {
                SelectionMode::Repair => self.repair,
                SelectionMode::Sell => self.sell,
            };
        self.repair = enabled && matches!(mode, SelectionMode::Repair);
        self.sell = enabled && matches!(mode, SelectionMode::Sell);
        enabled
    }

    /// `SetRepairMode(0)`/`SetSellMode(0)`: a pending placement refuses both.
    /// Only these two bytes clear; the beacon byte has its own owner and Power
    /// its own setter.
    pub fn disable_selection_modes(&mut self, placement_armed: bool) {
        if !placement_armed {
            self.repair = false;
            self.sell = false;
        }
    }

    /// `DisplayClass::SetTogglePowerMode @ 0x004AC820`: `toggle` is the -1
    /// argument (the opposite of the current byte), otherwise 0. Nothing
    /// changes when the requested state equals the byte or a placement type
    /// is set (`+0x11A8`). A change clears the Repair, Sell, Waypoint and
    /// Beacon bytes (`0x004AC866..0x004AC87B`); entry needs House+2F0 above
    /// zero, else the mode stays off. Return whether `UnselectAll48DC90` must
    /// run (`0x004AC89B`, entry only).
    pub fn set_power_mode(
        &mut self,
        toggle: bool,
        placement_armed: bool,
        owned_buildings: i32,
    ) -> bool {
        let target = toggle && !self.power;
        if target == self.power || placement_armed {
            return false;
        }
        self.repair = false;
        self.sell = false;
        self.beacon = false;
        self.power = target && owned_buildings > 0;
        self.power
    }

    /// `DisplayClass::SetPlaceBeaconMode @ 0x004AC960`. Nothing changes when
    /// the requested state equals the beacon byte or a building placement is
    /// pending (`+0x11A8`). Entry needs a free slot (`CanPlaceBeacon`,
    /// `0x004AC9AD`); otherwise the mode stays off, but Sell and Repair are
    /// still cleared (`0x004AC9C0..0x004AC9D5`). A change clears the power
    /// byte (`0x004AC9C7`). Returns whether the caller must unselect
    /// (`0x004AC9EA`) — that is, whether the mode was entered.
    pub fn set_beacon_mode(
        &mut self,
        request: BeaconModeRequest,
        placement_armed: bool,
        can_place: bool,
    ) -> Option<bool> {
        let target = match request {
            BeaconModeRequest::Toggle => !self.repair,
            BeaconModeRequest::Off => false,
        };
        if target == self.beacon || placement_armed {
            return None;
        }
        self.repair = false;
        self.sell = false;
        self.power = false;
        self.beacon = target && can_place;
        Some(self.beacon)
    }

    /// `SetRepairMode(0)` and `SetSellMode(0)`, then the direct Power, Planning
    /// and Beacon clears (`+0x11B2..+0x11B4`) that
    /// `Begin_Building_Placement` (`0x004FB883..0x004FB8A2`),
    /// `SelectClass::Action` (`0x006AAF6D..0x006AAF8B`) and TAction46's lock
    /// (`0x006DEDB2..0x006DEDD0`, `0x006E268A..0x006E26A6`) share. Only the
    /// first two are refused while a placement type is set; TAction46 nulls
    /// it first. Planning Mode is a separate owner and stays as it is.
    pub fn disable_cursor_modes(&mut self) {
        self.disable_selection_modes(false);
        self.power = false;
        self.beacon = false;
    }
}

/// `House+2F0` (owned-building tracking) above zero for `house`: the entry
/// gate of the Repair, Sell and Power setters. A named seat reads its own
/// house; the windowed client's projection also admits a controlled house
/// ([`has_manageable_building`]).
pub fn house_has_manageable_building(
    sim: &crate::sim::world::Simulation,
    house: crate::sim::intern::InternedId,
) -> bool {
    sim.houses()
        .get(&house)
        .is_some_and(|house| house.tracking().buildings() > 0)
}

/// The windowed client's `local_has_manageable_building` (`app/input/dispatch/
/// sidebar.rs`): with custom control grants any managed house with tracked
/// buildings counts, otherwise the local command house's own.
pub fn has_manageable_building(
    sim: &crate::sim::world::Simulation,
    control: &crate::sim::world::ControlProjection<'_>,
) -> bool {
    let tracked_buildings = |owner| {
        sim.houses()
            .get(&owner)
            .is_some_and(|house| house.tracking().buildings() > 0)
    };
    if sim.session().has_custom_control_grants() {
        sim.houses()
            .order()
            .iter()
            .copied()
            .any(|owner| control.can_manage(owner) && tracked_buildings(owner))
    } else {
        control.local_command_house().is_some_and(tracked_buildings)
    }
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use super::*;

    const OFF: SeatOrderModes = SeatOrderModes {
        repair: false,
        sell: false,
        power: false,
        beacon: false,
    };

    #[test]
    fn selection_modes_refuse_placement_and_require_owned_buildings() {
        let mut modes = SeatOrderModes {
            repair: true,
            ..OFF
        };
        assert!(!modes.toggle_selection_mode(SelectionMode::Sell, true, 1));
        assert!(modes.repair() && !modes.sell());
        assert!(!modes.toggle_selection_mode(SelectionMode::Repair, true, 1));
        assert!(
            modes.repair(),
            "pending type also refuses switching a mode off"
        );
        assert!(!modes.toggle_selection_mode(SelectionMode::Sell, false, 0));
        assert!(!modes.repair() && !modes.sell());
        assert!(modes.toggle_selection_mode(SelectionMode::Repair, false, 1));
        assert!(modes.repair() && !modes.sell());
        assert!(modes.toggle_selection_mode(SelectionMode::Sell, false, 1));
        assert!(!modes.repair() && modes.sell());
        assert!(!modes.toggle_selection_mode(SelectionMode::Sell, false, 1));
        assert!(!modes.repair() && !modes.sell());
    }

    #[test]
    fn a_selection_mode_clears_the_beacon_and_power_bytes() {
        let mut modes = SeatOrderModes {
            power: true,
            beacon: true,
            ..OFF
        };
        assert!(modes.toggle_selection_mode(SelectionMode::Repair, false, 1));
        assert!(!modes.power() && !modes.beacon() && modes.repair());
    }

    #[test]
    fn power_mode_clears_the_other_bytes_and_needs_a_building() {
        let mut modes = SeatOrderModes {
            repair: true,
            beacon: true,
            ..OFF
        };
        assert!(!modes.set_power_mode(true, true, 1), "placement refuses");
        assert!(!modes.set_power_mode(true, false, 0), "no building");
        assert!(!modes.power() && !modes.repair() && !modes.beacon());
        assert!(modes.set_power_mode(true, false, 1));
        assert!(modes.power());
        assert!(!modes.set_power_mode(true, false, 1), "already on");
        assert!(!modes.set_power_mode(false, false, 1));
        assert!(!modes.power());
    }

    #[test]
    fn beacon_toggle_reads_repair_and_clears_power() {
        let mut modes = SeatOrderModes {
            sell: true,
            power: true,
            ..OFF
        };
        assert_eq!(
            modes.set_beacon_mode(BeaconModeRequest::Toggle, false, true),
            Some(true),
            "entry clears Sell and Power"
        );
        assert!(modes.beacon() && !modes.sell() && !modes.power());
        assert_eq!(
            modes.set_beacon_mode(BeaconModeRequest::Toggle, false, true),
            None,
            "a second press leaves the mode on"
        );
        let mut repair_on = SeatOrderModes {
            repair: true,
            ..OFF
        };
        assert_eq!(
            repair_on.set_beacon_mode(BeaconModeRequest::Toggle, false, true),
            None,
            "with Repair on the toggle asks for off, which it already is"
        );
        assert_eq!(
            modes.set_beacon_mode(BeaconModeRequest::Off, false, true),
            Some(false)
        );
        assert!(!modes.beacon());
    }

    #[test]
    fn a_full_beacon_slot_leaves_the_mode_off_but_clears_the_selection_modes() {
        let mut modes = SeatOrderModes { sell: true, ..OFF };
        assert_eq!(
            modes.set_beacon_mode(BeaconModeRequest::Toggle, false, false),
            Some(false)
        );
        assert!(!modes.beacon() && !modes.sell());
        assert_eq!(
            modes.set_beacon_mode(BeaconModeRequest::Toggle, true, true),
            None,
            "a pending placement refuses the whole transition"
        );
    }

    #[test]
    fn disabling_cursor_modes_keeps_planning_and_clears_the_display_bytes() {
        let mut modes = SeatOrderModes {
            repair: true,
            sell: true,
            power: true,
            beacon: true,
        };
        modes.disable_cursor_modes();
        assert_eq!(modes, OFF);
    }
}
