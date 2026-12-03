//! Ctrl+D smart command, client half. The targetless decision lives in
//! [`crate::sim::seat_smart_command`] so an API seat asks the same question;
//! this module reads the viewer's selection, applies the single-player input
//! policy, schedules the returned orders and posts the feedback line.

use crate::app::PlatformState;
use crate::app::diagnostics::state::DiagnosticsState;
use crate::app::frontend::state::FrontendState;
use crate::app::input::commands::{preferred_local_owner_name, schedule_command};
use crate::app::input::dispatch::selected_stable_ids_in_order;
use crate::app::match_runtime::state::MatchState;
use crate::app::persistence::PersistenceState;
use crate::app::process_assets::ProcessAssets;
use crate::app::renderer_state::RendererState;
use crate::audio::sfx::SfxPlayer;
use crate::rules::ruleset::RuleSet;
use crate::sim::command::Command;
use crate::sim::world::Simulation;

/// Resolve the smart command for `selected` under the local viewer's gate.
fn detection_orders(sim: &Simulation, rules: &RuleSet, selected: &[u64]) -> Vec<Command> {
    crate::sim::seat_smart_command::selection_orders(
        sim,
        rules,
        &sim.control_projection(),
        selected,
    )
}

/// The Ctrl+D press. Single-player only; resolves one mode from the whole
/// selection and schedules its orders with the shared unified feedback line.
pub(crate) fn hotkey_pressed(
    platform: &PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    sfx_player: &mut Option<SfxPlayer>,
    persistence: &PersistenceState,
) {
    if !match_state.session_mode().is_single_player() {
        return;
    }
    let Some(owner) = preferred_local_owner_name(match_state) else {
        return;
    };
    let orders = {
        let Some(runtime) = match_state.sim_runtime.runtime() else {
            return;
        };
        let sim = &runtime.simulation;
        let rules = &runtime.resources.rules;
        let selected = selected_stable_ids_in_order(
            Some(sim),
            Some(rules),
            &match_state.input.selection_order,
            match_state.input.selection_order_pending,
        );
        detection_orders(sim, rules, &selected)
    };
    if orders.is_empty() {
        return;
    }
    let count = orders.len();
    for order in orders {
        schedule_command(
            platform,
            renderer,
            diag,
            frontend,
            match_state,
            process_assets,
            sfx_player,
            persistence,
            &owner,
            order,
        );
    }
    crate::app::input::messages::post_eva_auto_loaded(
        platform,
        renderer,
        diag,
        frontend,
        match_state,
        process_assets,
        sfx_player,
        persistence,
        count,
    );
    log::info!("Smart command: issued {count} orders");
}

#[cfg(all(test, tests_app_input_d_z))]
#[path = "smart_command_tests.rs"]
mod tests;
