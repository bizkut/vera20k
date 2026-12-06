//! The beacon placement mode and the beacon clicks.
//!
//! The PlaceBeacon key (`BeaconPlacementCommandClass::Execute 0x005370A0`)
//! and the command bar's Beacon button (`TabClass::Action 0x006D0742`) both
//! reach `Enter_Beacon_Placement_Mode 0x00731A30`, which toggles Display's
//! beacon mode (`DisplayClass::SetPlaceBeaconMode 0x004AC960`, `+0x11B4`).
//! With nothing selected DetermineAction answers 0x3C in that mode and 0x3D
//! over a beacon (`0x006927B4..0x006927C5`, `0x006929AF..0x006929B8`); the
//! release (`BandBox_LeftUp 0x004AB9B0`) places a beacon at 0x3C
//! (`0x004AC033..0x004AC0B9`) and selects one at 0x3D
//! (`0x004ABE88..0x004ABED7`). Right-click (`DisplayClass::RightUp
//! 0x004AAE47`) and the team keys (`0x00731205`, `0x007313DE`, `0x007314FD`)
//! turn the mode off. The beacons themselves belong to
//! [`crate::app::match_runtime::beacons`].
//!
//! RESIDUAL: DetermineAction answers 0x3D only when the hovered object
//! passes its owner/cloak and type `+0xC9A` gates (`0x00692677..0x006926D9`);
//! VERA answers it over any beacon. Trigger: an unselected player hovers a
//! beacon cell holding a cloaked enemy or such a type. Effect: the click
//! selects the beacon instead of nothing. Frequency: rare.
//!
//! ## Dependency rules
//! - Part of the app layer — may depend on everything.

use crate::app::PlatformState;
use crate::app::diagnostics::state::DiagnosticsState;
use crate::app::frontend::state::FrontendState;
use crate::app::match_runtime::beacons::{self, BeaconTarget};
use crate::app::match_runtime::sim_host::SimHost;
use crate::app::match_runtime::state::MatchState;
use crate::app::persistence::PersistenceState;
use crate::app::presentation::state::MatchPresentationState;
use crate::app::process_assets::ProcessAssets;
use crate::app::renderer_state::RendererState;
use crate::audio::sfx::SfxPlayer;

/// The beacon setter's argument (`DisplayClass::SetPlaceBeaconMode
/// 0x004AC960`). The transition is the core seat interface's
/// (`sim::seat_order_modes`) so an API seat toggles the same bytes.
pub(crate) use crate::sim::seat_order_modes::BeaconModeRequest;

/// The live owner of the core transition: Display's bytes are
/// the sidebar gadget state's, and entry runs Unselect_All (`0x004AC9EA`).
/// A change also clears the power byte (`0x004AC9C7`). The cursor rows reset
/// by vt+0x48/+0x50 follow from the bytes.
pub(crate) fn set_place_beacon_mode(
    platform: &PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    sfx_player: &mut Option<SfxPlayer>,
    persistence: &PersistenceState,
    request: BeaconModeRequest,
) {
    let can_place = beacons::local_house_index(&match_state.sim_runtime)
        .is_some_and(|house| match_state.match_presentation.beacons.can_place(house));
    let entered = match_state
        .match_presentation
        .sidebar_gadget_state
        .set_beacon_mode(
            request,
            match_state.input.targeting.armed_building_type().is_some(),
            can_place,
        );
    if entered == Some(true) {
        crate::app::input::dispatch::unselect_all(
            platform,
            renderer,
            diag,
            frontend,
            match_state,
            process_assets,
            sfx_player,
            persistence,
        );
    }
}

/// `BeaconPlacementCommandClass::Execute 0x005370A0`: the key refuses
/// GameMode 0 and 5.
pub(crate) fn execute_command(
    platform: &PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    sfx_player: &mut Option<SfxPlayer>,
    persistence: &PersistenceState,
) {
    if beacons::feedback_mode(match_state.session_mode()) {
        enter_placement_mode(
            platform,
            renderer,
            diag,
            frontend,
            match_state,
            process_assets,
            sfx_player,
            persistence,
        );
    }
}

/// `Enter_Beacon_Placement_Mode 0x00731A30`, the button's whole action:
/// refused once the local player is out (`[0x00A8B538]`).
pub(crate) fn enter_placement_mode(
    platform: &PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    sfx_player: &mut Option<SfxPlayer>,
    persistence: &PersistenceState,
) {
    let defeated = match_state
        .sim_runtime
        .runtime()
        .is_none_or(|runtime| runtime.simulation.local_player_defeated());
    if !defeated {
        set_place_beacon_mode(
            platform,
            renderer,
            diag,
            frontend,
            match_state,
            process_assets,
            sfx_player,
            persistence,
            BeaconModeRequest::Toggle,
        );
    }
}

/// Whether DetermineAction's no-selection arm answers a beacon action.
pub(crate) fn mode_active(presentation: &MatchPresentationState) -> bool {
    presentation.sidebar_gadget_state.place_beacon_mode_on
}

/// The coordinate both clicks and DetermineAction build from the Cell: its
/// centre and level (`Level * 104`, `0x004AC05A..0x004AC09A`).
fn cell_coord(sim_runtime: &SimHost, cell: (u16, u16)) -> [i32; 3] {
    let level = sim_runtime
        .runtime()
        .and_then(|runtime| runtime.simulation.resolved_terrain())
        .and_then(|terrain| terrain.cell(cell.0, cell.1))
        .map_or(0, |cell| i32::from(cell.level as i8));
    [
        i32::from(cell.0 as i16) * 256 + 128,
        i32::from(cell.1 as i16) * 256 + 128,
        level * crate::util::lepton::GROUND_LEVEL_HEIGHT_LEPTONS,
    ]
}

/// DetermineAction's 0x3D test (`0x00431090` at `0x006927BC`).
pub(crate) fn beacon_at_cell(match_state: &MatchState, cell: (u16, u16)) -> bool {
    match_state
        .match_presentation
        .beacons
        .find_at(cell_coord(&match_state.sim_runtime, cell))
        .is_some()
}

/// BandBox_LeftUp's action 0x3C: PlaceBeacon for PlayerPtr unless the
/// player is out, then the mode is left whatever happened.
pub(crate) fn place_at_cell(
    platform: &PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    sfx_player: &mut Option<SfxPlayer>,
    persistence: &PersistenceState,
    cell: (u16, u16),
) {
    let defeated = match_state
        .sim_runtime
        .runtime()
        .is_none_or(|runtime| runtime.simulation.local_player_defeated());
    if !defeated && let Some(house) = beacons::local_house_index(&match_state.sim_runtime) {
        let coord = cell_coord(&match_state.sim_runtime, cell);
        beacons::place_beacon(
            platform,
            renderer,
            diag,
            frontend,
            match_state,
            process_assets,
            sfx_player,
            persistence,
            house,
            coord,
            None,
        );
    }
    set_place_beacon_mode(
        platform,
        renderer,
        diag,
        frontend,
        match_state,
        process_assets,
        sfx_player,
        persistence,
        BeaconModeRequest::Off,
    );
}

/// BandBox_LeftUp's action 0x3D: `SelectBeacon 0x00430F70` at the Cell.
pub(crate) fn select_at_cell(
    platform: &PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    sfx_player: &mut Option<SfxPlayer>,
    persistence: &PersistenceState,
    cell: (u16, u16),
) {
    let coord = cell_coord(&match_state.sim_runtime, cell);
    if let Some((house, slot)) = match_state.match_presentation.beacons.find_at(coord) {
        crate::app::input::dispatch::unselect_all(
            platform,
            renderer,
            diag,
            frontend,
            match_state,
            process_assets,
            sfx_player,
            persistence,
        );
        match_state
            .match_presentation
            .beacons
            .set_selected(house, slot);
    }
}

/// `DeleteCommand 0x00731A10`'s beacon arm: with no planning node to delete,
/// `DeleteBeacon(-1, -1)` (`0x00731A24`).
pub(crate) fn delete_selected(match_state: &mut MatchState) {
    beacons::delete_beacon(match_state, BeaconTarget::Selected);
}

#[cfg(all(test, tests_app_input_a_c))]
mod tests {
    use super::*;
    use crate::app::match_runtime::beacons::feedback_mode;
    use crate::app::match_runtime::session::SessionMode;

    #[test]
    fn the_key_admits_network_modes_and_the_toggle_reads_repair_mode() {
        assert!(feedback_mode(SessionMode::Lan) && feedback_mode(SessionMode::Wol));
        assert!(!feedback_mode(SessionMode::Skirmish) && !feedback_mode(SessionMode::Campaign));
    }

    #[test]
    fn the_gadget_adapter_writes_the_core_transition() {
        use crate::ui::sidebar::gadget_flash::SidebarGadgetState;
        let mut gadgets = SidebarGadgetState::new();
        gadgets.sell_mode_on = true;
        assert_eq!(
            gadgets.set_beacon_mode(BeaconModeRequest::Toggle, false, true),
            Some(true),
            "entry clears Sell and clears the power byte"
        );
        assert!(gadgets.place_beacon_mode_on && !gadgets.sell_mode_on && !gadgets.power_mode_on);
        assert_eq!(
            gadgets.set_beacon_mode(BeaconModeRequest::Toggle, false, true),
            None,
            "a second press leaves the mode on"
        );
        assert_eq!(
            gadgets.set_beacon_mode(BeaconModeRequest::Toggle, true, true),
            None,
            "a pending placement refuses the whole transition"
        );
        assert_eq!(
            gadgets.set_beacon_mode(BeaconModeRequest::Off, false, true),
            Some(false)
        );
        assert!(!gadgets.place_beacon_mode_on);
    }
}
