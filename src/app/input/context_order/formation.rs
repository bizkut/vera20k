//! VERA formation orders: the formation line drag, formation lock toggling and
//! the locked units' move cells.

use super::finish_order;
use crate::app::PlatformState;
use crate::app::diagnostics::state::DiagnosticsState;
use crate::app::frontend::state::FrontendState;
use crate::app::input::commands::preferred_local_owner;
use crate::app::input::dispatch::selected_stable_ids_in_order;
use crate::app::match_runtime::state::MatchState;
use crate::app::persistence::PersistenceState;
use crate::app::process_assets::ProcessAssets;
use crate::app::renderer_state::RendererState;
use crate::audio::sfx::SfxPlayer;
use crate::sim::seat_formation::standing_cell;


/// How many of the selection's units a VERA formation line or block would
/// order: one dot each.
pub(crate) fn formation_unit_count(frontend: &FrontendState, match_state: &MatchState) -> usize {
    let Some(rt) = match_state.sim_runtime.runtime() else {
        return 0;
    };
    let current_objects = selected_stable_ids_in_order(
        Some(&rt.simulation),
        crate::app::state::active_rules(frontend, match_state),
        &match_state.input.selection_order,
        match_state.input.selection_order_pending,
    );
    crate::sim::seat_formation::formation_units(
        &rt.simulation,
        &rt.simulation.control_projection(),
        &current_objects,
        standing_cell,
        rt.resources.rules.ares(),
    )
    .len()
}

/// VERA formation line, not gamemd: queue the orders the seat interface
/// gives the selection for the drawn `path`
/// ([`crate::sim::seat_formation_line::formation_line_orders`]); the first
/// receiver flashes and speaks, as for one click. Returns `false`, having
/// ordered nothing, in Planning Mode and when fewer than two units can take
/// a point; the release is then an ordinary click.
pub(crate) fn queue_formation_line(
    platform: &PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    sfx_player: &mut Option<SfxPlayer>,
    persistence: &PersistenceState,
    path: &crate::sim::seat_formation_line::FormationPath,
) -> bool {
    let Some(owner) = preferred_local_owner(match_state) else {
        return false;
    };
    let selected = selected_stable_ids_in_order(
        match_state.sim_runtime.runtime().map(|rt| &rt.simulation),
        crate::app::state::active_rules(frontend, match_state),
        &match_state.input.selection_order,
        match_state.input.selection_order_pending,
    );
    let Some(rt) = match_state.sim_runtime.runtime() else {
        return false;
    };
    let sim = &rt.simulation;
    let Some(orders) = crate::sim::seat_formation_line::formation_line_orders(
        sim,
        &rt.resources.rules,
        &sim.control_projection(),
        sim.interner().get(&owner).unwrap_or_default(),
        sim.session().tick(),
        &selected,
        path,
        match_state.input.queued_order_mode,
        match_state.input.planning.active(),
    ) else {
        return false;
    };
    finish_order(
        platform,
        renderer,
        diag,
        frontend,
        match_state,
        process_assets,
        sfx_player,
        persistence,
        orders.commands,
        orders.receivers.first().copied(),
        false,
        None,
    )
}


/// VERA formation lock (`input::formation_lock`), not gamemd: lock the
/// selection's units into one formation, each at the cell it stands on or is
/// heading for; pressed on units that are one locked formation already, it
/// unlocks them. Says which happened in the message list. Fewer than two
/// units cannot be locked.
pub(crate) fn toggle_formation_lock(
    platform: &PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    sfx_player: &mut Option<SfxPlayer>,
    persistence: &PersistenceState,
) {
    let current_objects = selected_stable_ids_in_order(
        match_state.sim_runtime.runtime().map(|rt| &rt.simulation),
        crate::app::state::active_rules(frontend, match_state),
        &match_state.input.selection_order,
        match_state.input.selection_order_pending,
    );
    let Some(rt) = match_state.sim_runtime.runtime() else {
        return;
    };
    let sim = &rt.simulation;
    let ares = rt.resources.rules.ares();
    let Some((locked, count)) = crate::sim::seat_formation::toggle_formation_lock(
        sim,
        &sim.control_projection(),
        &current_objects,
        &mut match_state.input.formation_locks,
        ares,
    ) else {
        return;
    };
    crate::app::input::messages::post_formation_lock(
        platform,
        renderer,
        diag,
        frontend,
        match_state,
        process_assets,
        sfx_player,
        persistence,
        locked,
        count,
    );
}

