//! Sidebar input: wheel notches, build-strip scrolling, cameo presses and
//! sidebar actions, plus the local production-queue and EVA helpers they use.

use super::{
    centre_placement_on_factory, is_alt_held, is_ctrl_held, open_pause_menu, press_super_weapon,
    queue_deploy_undeploy_for_selected, queue_selection_snapshot_command,
};
use crate::app::PlatformState;
use crate::app::audio_runtime::AppAudioRuntime;
use crate::app::diagnostics::state::DiagnosticsState;
use crate::app::frontend::state::FrontendState;
use crate::app::input::commands::{preferred_command_owner, schedule_command};
use crate::app::match_audio::MatchAudioState;
use crate::app::match_runtime::state::MatchState;
use crate::app::persistence::PersistenceState;
use crate::app::presentation::sidebar_render::current_sidebar_view;
use crate::app::process_assets::ProcessAssets;
use crate::app::renderer_state::RendererState;
use crate::audio::sfx::SfxPlayer;
use crate::sim::seat_sidebar::click;
use crate::ui::game_screen::GameScreen;
use crate::ui::sidebar::SidebarAction;

/// The sidebar command one wheel notch resolves to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WheelAction {
    /// Scroll the active build strip up one row.
    SidebarUp,
    /// Scroll the active build strip down one row.
    SidebarDown,
}

/// Resolve a wheel notch to its sidebar command.
///
/// gamemd's window procedure intercepts every wheel message and executes the
/// command named `SidebarDown` when the delta is negative and `SidebarUp`
/// otherwise — a zero delta goes up, because the test is a signed less-than.
/// Magnitude is not a multiplier: one message is one command is one row.
pub(crate) fn wheel_action(delta_lines: f32) -> WheelAction {
    if delta_lines < 0.0 {
        WheelAction::SidebarDown
    } else {
        WheelAction::SidebarUp
    }
}

/// The sidebar command a Winit wheel event issues, if any.
///
/// Winit also forwards touchpad phase boundaries and horizontal-only events.
/// Their zero vertical delta is no wheel notch, so it must not reach the
/// native sign mapping (which would interpret zero as SidebarUp).
/// winit 0.30.13, macOS View::scroll_wheel:
/// https://github.com/rust-windowing/winit/blob/v0.30.13/src/platform_impl/macos/view.rs#L663-L701
pub(crate) fn wheel_notch(delta_lines: f32) -> Option<WheelAction> {
    (delta_lines != 0.0).then(|| wheel_action(delta_lines))
}

/// SidebarUp / SidebarDown (the wheel and their hotkeys): one row on the
/// active build strip.
///
/// SidebarClass::Scroll `0x006A6A00` queues the row in the strip's
/// PendingScroll; StripClass::AI moves it on the next Sidebar Action, like
/// the scroll arrows. The cursor position is deliberately not consulted. The
/// retail binding is a window message routed straight to a command, not a
/// hit-tested gadget, so the wheel scrolls the sidebar from anywhere on the
/// screen — and there is no world zoom in gamemd for the wheel to reach instead.
pub(crate) fn sidebar_scroll_command(
    platform: &PlatformState,
    renderer: &RendererState,
    screen: &GameScreen,
    match_state: &mut MatchState,
    persistence: &PersistenceState,
    action: WheelAction,
) {
    if crate::app::input::campaign_input::is_locked(match_state) {
        return;
    }
    let Some(visible_rows) = current_sidebar_view(&match_state.match_presentation)
        .map(|view| view.layout.side2_tile_count)
    else {
        return;
    };
    // VERA: over a grid of build pictures the side's layout added, the wheel
    // scrolls that grid, a row a notch; anywhere else it scrolls the
    // sidebar's own strip as the original does.
    let (x, y) = crate::app::state::sidebar_frame(
        platform,
        persistence,
        renderer,
        screen,
        &match_state.match_presentation.sidebar_layout_spec,
    )
    .point_to_layout(match_state.input.cursor_x, match_state.input.cursor_y);
    let over = current_sidebar_view(&match_state.match_presentation).and_then(|view| {
        view.added_grids
            .iter()
            .find(|grid| grid.rect.contains(x, y))
            .copied()
    });
    if let Some(grid) = over {
        let scroll = &mut match_state.match_presentation.added_grid_scroll;
        if scroll.len() <= grid.part {
            scroll.resize(grid.part + 1, 0);
        }
        scroll[grid.part] = if action == WheelAction::SidebarDown {
            (grid.scroll_rows + 1).min(grid.max_scroll_rows)
        } else {
            grid.scroll_rows.saturating_sub(1)
        };
        return;
    }
    let presentation = &mut match_state.match_presentation;
    presentation.sidebar_projection.model.queue_scroll(
        presentation.sidebar_projection.model.active_tab(),
        action == WheelAction::SidebarDown,
        visible_rows,
        1,
    );
}

/// The local player's queue of record, in queue order (empty without a sim).
pub(crate) fn local_queue_view(
    frontend: &FrontendState,
    match_state: &MatchState,
) -> Vec<crate::sim::production::QueueItemView> {
    let Some(owner) = preferred_command_owner(&match_state.sim_runtime) else {
        return Vec::new();
    };
    match (
        match_state.sim_runtime.runtime().map(|rt| &rt.simulation),
        crate::app::state::active_rules(frontend, match_state),
    ) {
        (Some(sim), Some(rules)) => {
            crate::sim::production::queue_view_for_owner(sim, rules, &owner)
        }
        _ => Vec::new(),
    }
}

/// Speak an app-local EVA line (`VoxClass::PlayEVA(name, -1)` inside a click
/// handler): the entry's own `Type=`/`Priority=` route it.
pub(crate) fn push_local_eva(match_audio: &mut MatchAudioState, event: &str) {
    match_audio
        .sound_events
        .push(crate::audio::events::GameSoundEvent::Eva {
            event: event.to_string(),
            type_override: None,
        });
}

/// A press on a build cameo: `SelectClass::Action @ 0x006AAD00`'s decision
/// (`crate::sim::seat_sidebar::click::cameo_click`) against the local player's queue, then its
/// `GUIBuildSound`, EVA line and event.
///
/// `shift` also feeds VERA's own Shift repeat, off unless the player ticks
/// Shift-Click Batch Queue in Options. It is not a native input:
/// gamemd reads the modifier for the right button only (`0x006AAD66`), so an
/// unshifted or right-button press is byte-for-byte the ported decision. The
/// sound and the EVA line are spoken once per click regardless of the repeat.
/// When Ares plays in the game (`RuleSet::ares`) Shift repeats without the
/// option, five copies ([`crate::sim::seat_sidebar::click::produce_copies`]).
fn sidebar_cameo_press(
    platform: &PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    sfx_player: &mut Option<SfxPlayer>,
    persistence: &PersistenceState,
    type_id: &str,
    press: crate::sim::seat_sidebar::click::CameoPress,
    at_build_limit: bool,
    shift: bool,
) {
    use crate::sim::seat_sidebar::{CameoClickOptions, click};
    let _ = at_build_limit;
    let Some(category) = crate::app::state::active_rules(frontend, match_state)
        .and_then(|rules| rules.object(type_id))
        .map(crate::sim::production::category_for_object)
    else {
        return;
    };
    let Some(owner_name) = preferred_command_owner(&match_state.sim_runtime) else {
        return;
    };
    let profile = &persistence.options_profile;
    let vera_keys = profile.shift_queue;
    let ctrl_repeat = vera_keys
        && press == click::CameoPress::Left
        && is_ctrl_held(&match_state.input)
        && super::build_repeat::repeats(category);
    // A second Ctrl+left on the same type ends VERA's repeat and issues no
    // cameo event (the first press already queued its copy).
    if ctrl_repeat && match_state.input.build_repeat.is_repeating(type_id) {
        match_state.input.build_repeat.stop(type_id);
        crate::app::App::play_shell_rules_sound(
            frontend,
            match_state,
            process_assets,
            sfx_player,
            |rules| rules.general.gui_build_sound.as_deref(),
        );
        return;
    }
    let options = CameoClickOptions {
        building_production_queue: crate::app::state::active_rules(frontend, match_state)
            .is_some_and(|rules| rules.general.building_production_queue),
        shift_queue: vera_keys,
        shift_queue_count: profile.shift_queue_count,
        ares: crate::app::state::active_rules(frontend, match_state)
            .is_some_and(|rules| rules.ares()),
        shift,
        front: vera_keys
            && press == click::CameoPress::Left
            && is_alt_held(&match_state.input)
            && !click::is_structure_strip(category),
    };
    let outcome = {
        let Some(runtime) = match_state.sim_runtime.runtime() else {
            return;
        };
        let sim = &runtime.simulation;
        let rules = &runtime.resources.rules;
        let (Some(owner), Some(type_iid)) =
            (sim.interner().get(&owner_name), sim.interner().get(type_id))
        else {
            return;
        };
        match match_state
            .match_presentation
            .sidebar_projection
            .model
            .press_cameo_type(sim, rules, owner, type_iid, press, options)
        {
            Ok(outcome) => outcome,
            Err(_) => return,
        }
    };
    let click = outcome.click;
    // VERA's endless build toggles on the native decision the core owner
    // produced.
    let repeat = &mut match_state.input.build_repeat;
    match click.order {
        Some(click::CameoOrder::Produce) if ctrl_repeat => {
            repeat.toggle(type_id);
        }
        Some(click::CameoOrder::Abandon { .. }) => {
            repeat.stop(type_id);
        }
        _ if click.then_abandon.is_some() => {
            repeat.stop(type_id);
        }
        _ => {}
    }
    if click.clear_building_placement {
        match_state.input.cancel_building_placement();
    }
    if click.sound {
        crate::app::App::play_shell_rules_sound(
            frontend,
            match_state,
            process_assets,
            sfx_player,
            |rules| rules.general.gui_build_sound.as_deref(),
        );
    }
    if let Some(line) = click.eva {
        push_local_eva(&mut match_state.match_audio, line);
        crate::app::input::messages::post_eva_production_start(
            platform,
            renderer,
            diag,
            frontend,
            match_state,
            process_assets,
            sfx_player,
            persistence,
            line,
            type_id,
        );
        if line == click::EVA_CANCELED && click::cancel_names_clicked_type(click.order) {
            crate::app::input::messages::post_eva_cancel(
                platform,
                renderer,
                diag,
                frontend,
                match_state,
                process_assets,
                sfx_player,
                persistence,
                type_id,
                click::is_structure_strip(category),
            );
        }
    }
    // The core owner built the client's own native records (PRODUCE,
    // SUSPEND, ABANDON, PLACE); schedule them in order.
    for command in outcome.commands {
        schedule_command(
            platform,
            renderer,
            diag,
            frontend,
            match_state,
            process_assets,
            sfx_player,
            persistence,
            &owner_name,
            command,
        );
    }
    if outcome.place_refused {
        push_local_eva(&mut match_state.match_audio, click::EVA_UNABLE_TO_COMPLY);
        return;
    }
    if let Some(arm) = outcome.place_building {
        let held_type = {
            let Some(runtime) = match_state.sim_runtime.runtime() else {
                return;
            };
            runtime
                .simulation
                .interner()
                .try_resolve(arm.type_id)
                .unwrap_or_default()
                .to_owned()
        };
        let Some(owner_id) = match_state
            .sim_runtime
            .runtime()
            .and_then(|runtime| runtime.simulation.interner().get(&owner_name))
        else {
            return;
        };
        if match_state
            .input
            .begin_building_placement(&held_type, arm.held, owner_id)
        {
            centre_placement_on_factory(
                platform,
                renderer,
                frontend,
                match_state,
                persistence,
                arm.builder,
            );
            queue_selection_snapshot_command(
                platform,
                renderer,
                diag,
                frontend,
                match_state,
                process_assets,
                sfx_player,
                persistence,
                Vec::new(),
                false,
            );
            match_state
                .match_presentation
                .sidebar_gadget_state
                .disable_cursor_modes();
        }
    }
}

pub(crate) fn apply_sidebar_action(
    platform: &mut PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &mut FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    audio: &mut AppAudioRuntime,
    persistence: &mut PersistenceState,
    action: SidebarAction,
) {
    apply_sidebar_action_inner(
        platform,
        renderer,
        diag,
        frontend,
        match_state,
        process_assets,
        audio,
        persistence,
        action,
    );
    super::commands::reconcile_paid_super_weapon_cursor(match_state);
}

fn apply_sidebar_action_inner(
    platform: &mut PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &mut FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    audio: &mut AppAudioRuntime,
    persistence: &mut PersistenceState,
    action: SidebarAction,
) {
    if crate::app::input::campaign_input::is_locked(match_state) {
        return;
    }
    match action {
        SidebarAction::None => {}
        // `RadarClass::AI @ 0x00653850`: input 0x80F3 (OPTBTN) writes
        // in-scenario state 1, the options menu; 0x80F2 (DIPLOBTN) goes
        // through the diplomacy owner's state 8/9 choice.
        SidebarAction::OpenPauseMenu => open_pause_menu(
            platform,
            renderer,
            frontend,
            match_state,
            process_assets,
            audio,
            persistence,
        ),
        SidebarAction::OpenDiplomacy => crate::app::input::diplomacy::open(
            platform,
            renderer,
            frontend,
            match_state,
            process_assets,
            audio,
            persistence,
            crate::app::input::diplomacy::DiplomacyRequest::SidebarButton,
        ),
        SidebarAction::SelectTab(tab) => {
            // Retained strips own their rows; changing tabs only selects a strip.
            match_state
                .match_presentation
                .sidebar_projection
                .model
                .set_active_tab(tab);
        }
        SidebarAction::CameoPress {
            type_id,
            right,
            shift,
            at_build_limit,
        } => {
            let press = if right {
                click::CameoPress::Right { shift }
            } else {
                click::CameoPress::Left
            };
            sidebar_cameo_press(
                platform,
                renderer,
                diag,
                frontend,
                match_state,
                process_assets,
                &mut audio.sfx_player,
                persistence,
                &type_id,
                press,
                at_build_limit,
                shift,
            );
        }
        SidebarAction::SuperWeaponPress { section, right } => {
            press_super_weapon(
                platform,
                renderer,
                diag,
                frontend,
                match_state,
                process_assets,
                &mut audio.sfx_player,
                persistence,
                &section,
                right,
                true,
            );
        }
        SidebarAction::ToggleRepairMode | SidebarAction::ToggleSellMode => {
            use crate::ui::sidebar::gadget_flash::SelectionMode;
            let mode = if matches!(action, SidebarAction::ToggleRepairMode) {
                SelectionMode::Repair
            } else {
                SelectionMode::Sell
            };
            let has_building = match_state
                .sim_runtime
                .runtime()
                .is_some_and(|runtime| local_has_manageable_building(&runtime.simulation));
            let placement_armed = match_state.input.armed_building_type().is_some();
            if match_state
                .match_presentation
                .sidebar_gadget_state
                .toggle_selection_mode(mode, placement_armed, i32::from(has_building))
            {
                // NPatch (NPExt item 89, #2940): either selection-mode toggle
                // also drops the bare Super pointer.
                if crate::app::state::active_rules(frontend, match_state)
                    .is_some_and(|rules| rules.npatch_fixes())
                    && match_state.input.armed_super_weapon_type().is_some()
                {
                    match_state.input.targeting_mode = None;
                    match_state.input.building_placement_preview = None;
                }
                queue_selection_snapshot_command(
                    platform,
                    renderer,
                    diag,
                    frontend,
                    match_state,
                    process_assets,
                    &mut audio.sfx_player,
                    persistence,
                    Vec::new(),
                    false,
                );
            }
        }
        SidebarAction::Deploy => {
            queue_deploy_undeploy_for_selected(
                platform,
                renderer,
                diag,
                frontend,
                match_state,
                process_assets,
                &mut audio.sfx_player,
                persistence,
            );
        }
    }
}

/// The Repair and Sell modes need a building the issuing seat can manage.
pub(in crate::app::input) fn local_has_manageable_building(
    sim: &crate::sim::world::Simulation,
) -> bool {
    // The entry gate of Display's Repair, Sell and Power setters, shared with
    // the core seat interface (`sim::seat_order_modes`).
    crate::sim::seat_order_modes::has_manageable_building(sim, &sim.control_projection())
}
