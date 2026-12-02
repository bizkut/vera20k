//! Control groups and team keys: digit-press resolution, group assignment,
//! and the recall, add-team and centre-camera team walks.
//!
//! The decisions are the core seat interface's
//! ([`crate::sim::seat_control_groups`]); this adapter reads the windowed
//! client's group and selection ledgers, commits an assignment as the native
//! `Command::AssignControlGroup`, applies the selection mutation with the
//! client's voices, and owns the camera centre, sounds and key capture.

use super::{
    ORDINARY_SELECTION_ACTION_LINE_POLICY, TEAM_SELECTION_VOICE_POLICY,
    apply_selection_action_line_policy, apply_selection_mutation, selected_stable_ids_in_order,
};
use crate::app::PlatformState;
use crate::app::diagnostics::state::DiagnosticsState;
use crate::app::frontend::state::FrontendState;
use crate::app::input::commands::preferred_command_owner;
use crate::app::match_runtime::sim_host::SimHost;
use crate::app::match_runtime::sim_host::SimWrite;
use crate::app::match_runtime::state::MatchState;
use crate::app::persistence::PersistenceState;
use crate::app::process_assets::ProcessAssets;
use crate::app::renderer_state::RendererState;
use crate::audio::sfx::SfxPlayer;
use crate::sim::command::Command;
use crate::sim::seat_control_groups::{
    self, GroupPressAction, TeamSelection, command_bar_team_press_action,
    control_group_press_action, team_walk_members,
};
use crate::sim::seat_selection::SelectionMutation;

/// Who pressed a control group: a key binding, a command-bar Team button,
/// or a binding with one fixed action.
#[derive(Debug, Clone, Copy)]
pub(super) enum GroupPress {
    Key,
    CommandBar,
    Fixed(GroupPressAction),
}

/// CreateTeamCommand535CC0 passes its one-based parameter to TeamAssign731060;
/// TeamClear7310D0 (command bar6D0990) performs its clear without setting any
/// selected fields. The simulation owns both effects on Techno+214, or in a
/// network game on the local player's slot (`GameEntity::control_group`). Registered
/// digit0 is parameter10, hence raw group9; digits1..9 map to raw0..8.
pub(super) fn schedule_control_group_assignment(
    sim: &mut crate::sim::world::Simulation,
    owner: &str,
    slot: usize,
    entity_ids: Vec<u64>,
) -> Option<u64> {
    let group = crate::sim::seat_control_groups::raw_group_for_slot(slot)?;
    crate::app::input::commands::schedule_command_in_sim(
        sim,
        owner,
        Command::AssignControlGroup { group, entity_ids },
    )
}

pub(super) fn queue_control_group_assignment(
    sim_runtime: &mut SimHost,
    slot: usize,
    entity_ids: Vec<u64>,
) {
    let Some(owner) = preferred_command_owner(sim_runtime) else {
        return;
    };
    let Some(runtime) = sim_runtime.write_sim(SimWrite::Command) else {
        return;
    };
    let _ = schedule_control_group_assignment(&mut runtime.simulation, &owner, slot, entity_ids);
}

pub(super) fn handle_control_group_command(
    platform: &PlatformState,
    renderer: &mut RendererState,
    diag: &DiagnosticsState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    sfx_player: &mut Option<SfxPlayer>,
    persistence: &PersistenceState,
    group_idx: usize,
    press: GroupPress,
) {
    if group_idx >= 10 {
        return;
    }
    let sim = match_state.sim_runtime.runtime().map(|rt| &rt.simulation);
    let group = sim
        .map(|sim| sim.projected_control_groups()[group_idx].clone())
        .unwrap_or_default();
    let selected = selected_stable_ids_in_order(
        sim,
        crate::app::state::active_rules(frontend, match_state),
        &match_state.input.selection_order,
        match_state.input.selection_order_pending,
    );
    let last_press = match_state
        .input
        .last_control_group_press
        .map(|(slot, at)| (slot, at.elapsed()));
    let action = match press {
        GroupPress::Fixed(action) => action,
        GroupPress::CommandBar => {
            let walked_group = walk(sim, &group);
            let walked_selected = walk(sim, &selected);
            command_bar_team_press_action(&walked_group, &walked_selected)
        }
        GroupPress::Key => {
            let walked_group = walk(sim, &group);
            let walked_selected = walk(sim, &selected);
            control_group_press_action(
                crate::sim::seat_control_groups::GroupModifiers::default(),
                group_idx,
                &walked_group,
                &walked_selected,
                last_press,
            )
            .expect("a bare team-select binding always resolves")
        }
    };

    if action != GroupPressAction::Assign {
        // Recall731205, CenterCamera7313DE and AddTeam7314FD each START by
        // turning off every armed map mode on DisplayClass 0x87F7E8:
        // SetTogglePowerMode(0) 0x4AC820 (0x7311D3, 0x7313AC, 0x7314CB; only
        // Ares' TogglePower command arms it), SetWaypointMode
        // (0,0) 0x4AC700 — its +0x11B3 byte is never armed in YR, the only
        // write of 1 (0x004AC7A7) only ever runs with 0, see cursor.rs —
        // SetRepairMode(0) 0x4AC8C0 and SetSellMode(0) 0x4AC660, then
        // SetPlaceBeaconMode(0) 0x4AC960. The mode owners refuse these under
        // a pending placement themselves. The PlanMgr
        // planning mode is a separate owner these Display setters do not
        // cancel. TeamAssign 731060 is not evidenced to clear any mode, so
        // Assign keeps every armed mode as it is.
        crate::app::input::power_mode::disable(match_state);
        match_state
            .match_presentation
            .sidebar_gadget_state
            .disable_selection_modes(match_state.input.armed_building_type().is_some());
        // NPatch (NPExt item 89, #2940): Recall, Center and AddTeam also
        // drop the bare Super pointer, so its reference ring does not stay
        // attached after an ordinary team key.
        if crate::app::state::active_rules(frontend, match_state)
            .is_some_and(|rules| rules.npatch_fixes())
            && match_state.input.armed_super_weapon_type().is_some()
        {
            match_state.input.targeting_mode = None;
            match_state.input.building_placement_preview = None;
        }
        crate::app::input::beacon::set_place_beacon_mode(
            platform,
            renderer,
            diag,
            frontend,
            match_state,
            process_assets,
            sfx_player,
            persistence,
            crate::app::input::beacon::BeaconModeRequest::Off,
        );
    }
    let sim = match_state.sim_runtime.runtime().map(|rt| &rt.simulation);
    match action {
        GroupPressAction::Assign => {
            queue_control_group_assignment(&mut match_state.sim_runtime, group_idx, selected);
        }
        GroupPressAction::Center => {
            // Alt+digit and Recall's double tap both run CenterCamera, which
            // centres on the resulting selection (`MapClass::CenterMap
            // 0x004AE290` at `0x0073149E`), extra kept units included.
            if let Some(selection) = sim.and_then(|sim| {
                seat_control_groups::team_selection(
                    sim,
                    &sim.control_projection(),
                    action,
                    &group,
                    &selected,
                )
            }) {
                queue_team_selection(
                    platform,
                    renderer,
                    diag,
                    frontend,
                    match_state,
                    process_assets,
                    sfx_player,
                    persistence,
                    selection,
                );
            }
            crate::app::input::camera::center_view_on_selection(
                platform,
                renderer,
                frontend,
                match_state,
                persistence,
            );
        }
        GroupPressAction::AddToSelection => {
            if let Some(selection) = sim.and_then(|sim| {
                seat_control_groups::team_selection(
                    sim,
                    &sim.control_projection(),
                    action,
                    &group,
                    &selected,
                )
            }) {
                queue_team_selection(
                    platform,
                    renderer,
                    diag,
                    frontend,
                    match_state,
                    process_assets,
                    sfx_player,
                    persistence,
                    selection,
                );
            }
        }
        GroupPressAction::Recall => {
            // A recall on an empty group still clears the selection: the
            // deselect-all runs before the select loop, unconditionally.
            match_state.input.last_control_group_press =
                Some((group_idx, crate::util::time::Instant::now()));
            if let Some(selection) = sim.and_then(|sim| {
                seat_control_groups::team_selection(
                    sim,
                    &sim.control_projection(),
                    action,
                    &group,
                    &selected,
                )
            }) {
                queue_team_selection(
                    platform,
                    renderer,
                    diag,
                    frontend,
                    match_state,
                    process_assets,
                    sfx_player,
                    persistence,
                    selection,
                );
            }
            apply_selection_action_line_policy(match_state, ORDINARY_SELECTION_ACTION_LINE_POLICY);
        }
    }
}

/// The team walk over a client group list, empty when the match has no
/// simulation yet.
fn walk(sim: Option<&crate::sim::world::Simulation>, group: &[u64]) -> Vec<u64> {
    sim.map(|sim| team_walk_members(sim, &sim.control_projection(), group))
        .unwrap_or_default()
}

/// One team walk's Selects (Recall, AddTeam, CenterCamera), with their
/// latch rule.
fn queue_team_selection(
    platform: &PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    sfx_player: &mut Option<SfxPlayer>,
    persistence: &PersistenceState,
    selection: TeamSelection,
) {
    apply_selection_mutation(
        platform,
        renderer,
        diag,
        frontend,
        match_state,
        process_assets,
        sfx_player,
        persistence,
        SelectionMutation {
            clear: selection.clear,
            select: selection.select,
            ..Default::default()
        },
        TEAM_SELECTION_VOICE_POLICY,
    );
}
