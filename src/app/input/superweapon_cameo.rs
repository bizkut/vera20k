//! SelectAction6AAE6D..6AAFB8: Super clicks, before SPECIAL_PLACE executes.
//! The decision is the core seat interface's
//! ([`crate::sim::seat_targeting::SeatTargeting::press_super_weapon`]); this
//! adapter applies it to the local player's pointer and Display bytes.
//! Chrono Warp's second click is selected by Launch, not this path.

use super::state::MatchInputState;
use crate::sim::seat_targeting::SuperWeaponClick;
use crate::sim::superweapon::SuperWeaponView;
use crate::ui::sidebar::gadget_flash::SidebarGadgetState;

/// Mutate local pointer modes only after the live Super admits the click.
/// Right6AAE94 clears only the selected Super; it preserves building placement.
/// Accepted targeted clicks clear placement and repair/sell6AAF46..6AAF9D.
pub(crate) fn press(
    input: &mut MatchInputState,
    gadgets: &mut SidebarGadgetState,
    view: Option<&SuperWeaponView>,
    action: Option<&str>,
    right: bool,
) -> SuperWeaponClick {
    let click = input.targeting.press_super_weapon(view, action, right);
    if click == SuperWeaponClick::Target {
        gadgets.disable_cursor_modes();
    }
    click
}

#[cfg(all(test, tests_app_input_d_z))]
#[path = "superweapon_cameo_tests.rs"]
mod tests;
