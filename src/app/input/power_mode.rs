//! Power mode (Display `+0x11B2`): the cursor that switches the player's own
//! buildings off and on. YR never arms it; Ares 3.0's TogglePower command
//! does. The mode byte is the sidebar gadget state's
//! ([`crate::ui::sidebar::gadget_flash::SidebarGadgetState::set_power_mode`]);
//! the switch itself is the existing On/Off Line event
//! (`Command::SetBuildingOnLine`).

use crate::app::PlatformState;
use crate::app::diagnostics::state::DiagnosticsState;
use crate::app::frontend::state::FrontendState;
use crate::app::match_runtime::state::MatchState;
use crate::app::persistence::PersistenceState;
use crate::app::process_assets::ProcessAssets;
use crate::app::renderer_state::RendererState;
use crate::audio::sfx::SfxPlayer;

/// Ares 3.0 `TogglePowerCommandClass::Execute` (Ares.dll `100025C0`,
/// registered by CommandClassCallback_Register, hook `0x533058`,
/// `10002A80`): with RulesExt `TogglePowerAllowed` (`+0x1C`) set it calls
/// `SetTogglePowerMode(-1)`; entry unselects (`0x004AC89B`). The command
/// exists only while Ares plays.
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
    if !crate::app::state::active_rules(frontend, match_state)
        .is_some_and(|rules| rules.ares() && rules.ares_toggle_power_allowed())
    {
        return;
    }
    let has_building = match_state
        .sim_runtime
        .runtime()
        .is_some_and(|runtime| super::dispatch::local_has_manageable_building(&runtime.simulation));
    let placement_armed = match_state.input.targeting.armed_building_type().is_some();
    if match_state
        .match_presentation
        .sidebar_gadget_state
        .set_power_mode(true, placement_armed, i32::from(has_building))
    {
        super::dispatch::unselect_all(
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

/// `SetTogglePowerMode(0)`, which Cancel (`0x004AADDE`), the team keys
/// (`0x007311D3`, `0x007313AC`, `0x007314CB`) and Next/Previous Object
/// (`0x00536617`, `0x00536A87`) call before their other mode clears.
pub(crate) fn disable(match_state: &mut MatchState) {
    let placement_armed = match_state.input.targeting.armed_building_type().is_some();
    match_state
        .match_presentation
        .sidebar_gadget_state
        .set_power_mode(false, placement_armed, 0);
}
