//! AutoLoad transport planning entry point for the client's tests. The
//! decision moved to [`crate::sim::seat_smart_command::transport_orders`] so
//! the smart command's Transport mode and an API seat share one owner; the
//! client's own key now asks that owner directly, and this wrapper keeps the
//! tests' existing call surface with the viewer's control gate.
//!
//! The hotkey emits only ordinary Enter missions — the same command a click on
//! a carrier produces (Foot `ClickedAction` `0x004D74E0` ->
//! `EventClass__BuildMegaMissionEnvelope` `0x004C6860`), so every client
//! replays exactly the same orders. Admission is the engine's own:
//! [`crate::sim::passenger::can_enter_transport`] and
//! [`crate::sim::passenger::PassengerCargo::size_fits_transport`]
//! (`UnitClass::Receive_Radio @ 0x00737430`, message 0x0F). Nothing here
//! mutates simulation state.

#[cfg(test)]
use crate::rules::ruleset::RuleSet;
#[cfg(test)]
use crate::sim::command::Command;
#[cfg(test)]
use crate::sim::world::Simulation;

/// Standard Enter orders for one AutoLoad press, in assignment order.
#[cfg(test)]
pub(crate) fn autoload_orders(sim: &Simulation, rules: &RuleSet, selected: &[u64]) -> Vec<Command> {
    crate::sim::seat_smart_command::transport_orders(
        sim,
        rules,
        &sim.control_projection(),
        selected,
    )
}

#[cfg(all(test, tests_app_input_a_c))]
#[path = "autoload_tests.rs"]
mod tests;
