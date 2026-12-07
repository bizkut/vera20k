//! The context-order entry point: `try_queue_context_order` and the band-box
//! left-release decision (`LeftRelease`, berserk selections) it dispatches on.

use super::finish_order;
use crate::app::PlatformState;
use crate::app::diagnostics::state::DiagnosticsState;
use crate::app::frontend::state::FrontendState;
use crate::app::input::commands::preferred_local_owner;
use crate::app::input::dispatch::{
    is_alt_held, is_ctrl_held, is_shift_held, selected_stable_ids_in_order,
};
use crate::app::input::entity_pick::hover_object_at_point;
use crate::app::match_runtime::sim_host::SimWrite;
use crate::app::match_runtime::state::MatchState;
use crate::app::persistence::PersistenceState;
use crate::app::process_assets::ProcessAssets;
use crate::app::renderer_state::RendererState;
use crate::audio::sfx::SfxPlayer;
use crate::sim::command::CommandEnvelope;

use crate::sim::seat_click::LeftRelease;


#[derive(Debug, Clone, Copy)]
pub(crate) enum ContextOrderTarget {
    ScreenPoint(f32, f32),
    Radar(crate::sim::seat_radar::pick::RadarInputTarget),
}

/// What a click that reached the context order leaves to the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContextClick {
    /// The context dispatch consumed the click, including a refused event.
    Consumed,
    /// The selection's click pick takes the click as the held keys make it:
    /// under Shift, the toggle (action 8, `0x004ABD24`).
    Pick,
    /// DetermineAction answered Select or 0, whose arm of
    /// `DisplayClass::BandBox_LeftUp` clears the selection before it selects
    /// (`0x004ABDD3`, `0x004ABDE1` → `0x004ABE4A`), so Shift toggles nothing.
    Select,
}

/// Attempt to issue a context-sensitive order at the given input target.
///
/// When `select_friendly_clicks` is true, clicks on friendly units/structures
/// fall through to the selection so the caller can treat them as selection
/// clicks instead.
pub(crate) fn try_queue_context_order(
    platform: &PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    sfx_player: &mut Option<SfxPlayer>,
    persistence: &PersistenceState,
    target: ContextOrderTarget,
    select_friendly_clicks: bool,
) -> ContextClick {
    let mut selects = false;
    if queue_context_order(
        platform,
        renderer,
        diag,
        frontend,
        match_state,
        process_assets,
        sfx_player,
        persistence,
        target,
        select_friendly_clicks,
        &mut selects,
    ) {
        ContextClick::Consumed
    } else if selects {
        ContextClick::Select
    } else {
        ContextClick::Pick
    }
}

/// [`try_queue_context_order`]: `true` when the dispatch consumed the click,
/// `false` when the selection takes it, with `selects` set when DetermineAction
/// answered Select or 0 ([`LeftRelease::Select`]).
fn queue_context_order(
    platform: &PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    sfx_player: &mut Option<SfxPlayer>,
    persistence: &PersistenceState,
    target: ContextOrderTarget,
    select_friendly_clicks: bool,
    selects: &mut bool,
) -> bool {
    use crate::sim::seat_click::{ClickMode, ClickModifiers, ClickTarget, resolve_click};

    let Some(owner) = preferred_local_owner(match_state) else { return false };
    let cell = match target {
        ContextOrderTarget::ScreenPoint(x, y) =>
            crate::app::match_runtime::sim_tick::screen_point_to_world_cell(match_state, x, y),
        ContextOrderTarget::Radar(target) => target.cell,
    };
    // The selection and the translucent viewer come from the runtime the
    // presentation last saw, before the write borrow below.
    let translucent_viewer = match_state.sim_runtime.runtime().and_then(|rt| {
        crate::app::presentation::instances::translucent_fog_viewer(
            platform,
            match_state,
            &rt.simulation,
        )
    });
    let selected = selected_stable_ids_in_order(
        match_state.sim_runtime.runtime().map(|rt| &rt.simulation),
        crate::app::state::active_rules(frontend, match_state),
        &match_state.input.selection_order,
        match_state.input.selection_order_pending,
    );
    if match_state.sim_runtime.write_sim(SimWrite::Command).is_none() { return false; }
    let Some(rt) = match_state.sim_runtime.runtime() else { return false };
    let sim = &rt.simulation;
    let rules = &rt.resources.rules;
    let hover_object = match target {
        ContextOrderTarget::ScreenPoint(x, y) => {
            let (world_x, world_y) = crate::app::match_runtime::sim_tick::screen_point_to_world(
                &match_state.input, x, y,
            );
            hover_object_at_point(
                crate::app::input::entity_pick::PresentedWorld {
                    sim,
                    rules: Some(rules),
                    unit_motion: Some(&match_state.match_presentation.unit_motion),
                    translucent_viewer,
                },
                world_x, world_y, &owner, match_state.sandbox_full_visibility,
            )
        }
        // Radar653C6A asks What_Action for the tracker identity returned
        // by656750, never the tactical object at the camera-clamped cell.
        ContextOrderTarget::Radar(target) => target.tracker_hit.and_then(|id| {
            sim.interner().get(&owner)
                .and_then(|house| crate::sim::seat_cursor::hover_object_by_id(sim, id, house))
        }),
    };
    let control = sim.control_projection();
    let owner_id = sim.interner().get(&owner).unwrap_or_default();
    let tick = sim.session().tick();
    let result = resolve_click(
        sim, rules, &control, &selected,
        ClickTarget { cell, object: hover_object, cell_visible: match_state.sandbox_full_visibility },
        ClickModifiers {
            ctrl: is_ctrl_held(&match_state.input),
            shift: is_shift_held(&match_state.input),
            alt: is_alt_held(&match_state.input),
        },
        ClickMode::Tactical {
            owner: owner_id,
            order_mode: match_state.input.queued_order_mode,
            planning: match_state.input.planning.active(),
            formation_locks: &match_state.input.formation_locks,
            select_friendly_clicks,
            full_visibility: match_state.sandbox_full_visibility,
        },
    );
    if result.pick { return false; }
    match result.release {
        LeftRelease::Select => { *selects = true; false }
        LeftRelease::Nothing => true,
        LeftRelease::Dispatch => finish_order(
            platform, renderer, diag, frontend, match_state, process_assets, sfx_player,
            persistence,
            result.commands.into_iter().map(|command| CommandEnvelope::new(owner_id, tick, command)).collect(),
            result.speaker, result.rally_announce, result.planning_cell,
        ) || result.consumed_attack_action,
    }
}
