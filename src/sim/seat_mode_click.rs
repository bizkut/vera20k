//! The tactical click while Repair, Sell or Power mode owns it: what
//! `DisplayClass::DetermineAction @ 0x00692610` answers over the click and
//! the command `DisplayClass::BandBox_LeftUp @ 0x004AB9B0` queues for it.
//!
//! One owner for the windowed client's cursor feedback, its release and a
//! headless seat's `ActionSpatialOrder`: each passes its own pick (the object
//! its player can see under the click), the clicked Cell, the seat's control
//! projection (whose PlayerPtr must own the target) and the viewer whose fog
//! decides a wall Cell. The modes are sticky: a click never leaves them and
//! never changes the selection.
//!
//! ## Dependency rules
//! - Part of sim/; no window, GPU or audio.

use crate::map::entities::EntityCategory;
use crate::rules::overlay_types::OverlayTypeRegistry;
use crate::rules::ruleset::RuleSet;
use crate::sim::command::Command;
use crate::sim::intern::InternedId;
use crate::sim::seat_targeting::TacticalPointerMode;
use crate::sim::world::{ControlProjection, Simulation};

/// What DetermineAction answers over the click in a mode, with the target
/// its release acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModeClick {
    /// Repair mode (`0x006927CD..0x0069280D`): the own repairable building,
    /// if the click is over one (the wrench), else the refusal.
    Repair(Option<u64>),
    /// Sell mode over an own sellable building (`0x006929F2`), or over no
    /// object an own visible wall Cell; `None` is the refusal.
    Sell(Option<Command>),
    /// Ares 3.0 `DisplayClass_ChooseAction_CanSell` (`10057E70`, hook
    /// `0x6929FC`): an own sellable Unit or Aircraft answers SellUnit.
    SellUnit(u64),
    /// Power mode (`0x00692815..0x00692893`): TogglePower over a building
    /// [`power_admits`] takes, else NoTogglePower.
    Power(Option<u64>),
}

impl ModeClick {
    /// Whether the cursor shows the mode's valid action.
    pub fn valid(&self) -> bool {
        match self {
            Self::Repair(target) | Self::Power(target) => target.is_some(),
            Self::Sell(command) => command.is_some(),
            Self::SellUnit(_) => true,
        }
    }

    /// The command the release queues for this answer, as the player's
    /// House: Repair's ToggleRepair, Sell's and SellUnit's SELL event (action
    /// 0xD queues the same one, `0x004ABF2A`) or the wall's, TogglePower's
    /// Off Line (2) for an online building, else On Line (1)
    /// (`0x004ABFB3..0x004AC006`). A refusal queues nothing.
    pub fn command(&self, sim: &Simulation) -> Option<Command> {
        match self {
            Self::Repair(target) => target.map(|entity_id| Command::ToggleRepair { entity_id }),
            Self::Sell(command) => command.clone(),
            Self::SellUnit(entity_id) => Some(Command::SellBuilding {
                entity_id: *entity_id,
            }),
            Self::Power(target) => {
                let entity_id = (*target)?;
                let online = sim.entities().get(entity_id)?.building_online();
                Some(Command::SetBuildingOnLine {
                    entity_id,
                    on: !online,
                })
            }
        }
    }
}

/// The mode click at `cell` with `picked` under it, or `None` when no mode
/// owns the click (`pointer` is [`crate::sim::seat_targeting::SeatTargeting::
/// tactical_pointer_mode`]'s answer). `repair` picks Repair over Sell.
/// `viewer` is the House whose fog decides a wall Cell; `ignore_visibility`
/// is the sandbox's full visibility.
#[allow(clippy::too_many_arguments)]
pub fn mode_click(
    sim: &Simulation,
    rules: &RuleSet,
    overlays: &OverlayTypeRegistry,
    control: &ControlProjection<'_>,
    viewer: Option<InternedId>,
    pointer: TacticalPointerMode<'_>,
    repair: bool,
    picked: Option<u64>,
    cell: (u16, u16),
    ignore_visibility: bool,
) -> Option<ModeClick> {
    match pointer {
        TacticalPointerMode::RepairSell if repair => Some(ModeClick::Repair(
            picked.filter(|&id| repairable_building(sim, rules, control, id)),
        )),
        TacticalPointerMode::RepairSell => {
            if let Some(unit) = picked.filter(|&id| sellable_unit(sim, rules, control, id)) {
                return Some(ModeClick::SellUnit(unit));
            }
            let building = picked
                .filter(|&id| sellable_building(sim, rules, control, id))
                .map(|entity_id| Command::SellBuilding { entity_id });
            Some(ModeClick::Sell(building.or_else(|| {
                picked.is_none().then(|| {
                    sell_wall_command(sim, overlays, control, viewer, cell, ignore_visibility)
                })?
            })))
        }
        TacticalPointerMode::Power => Some(ModeClick::Power(
            picked.filter(|&id| power_admits(sim, rules, control, id)),
        )),
        TacticalPointerMode::SuperWeapon(_) | TacticalPointerMode::Ordinary => None,
    }
}

// RESIDUAL (no retail map starts with a building owned by a PlayerControl
// house other than the player's): DetermineAction's repair
// (`0x006927EE`) and sell (`0x006929E5`) tests ask `HouseClass::IsHumanPlayer @
// 0x0050B6F0`, which in a campaign also passes for a PlayerControl house; VERA
// takes only the player's own buildings.
fn own_building(sim: &Simulation, control: &ControlProjection<'_>, stable_id: u64) -> bool {
    let (Some(player), Some(entity)) =
        (control.local_command_house(), sim.entities().get(stable_id))
    else {
        return false;
    };
    entity.category() == EntityCategory::Structure
        && control.can_manage_from(entity.owner(), player)
}

/// The repair cursor's target: an own building (`IsHumanPlayer`,
/// `0x006927CD..0x0069280D`) whose `Can_Repair` passes
/// (`production::can_repair_building`).
fn repairable_building(
    sim: &Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    stable_id: u64,
) -> bool {
    own_building(sim, control, stable_id)
        && crate::sim::production::can_repair_building(
            sim.entities(),
            sim.interner(),
            rules,
            stable_id,
        )
}

/// The sell cursor's building: an own building whose `CanSell` passes
/// (`0x006929F2`, `production::can_sell_building`).
fn sellable_building(
    sim: &Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    stable_id: u64,
) -> bool {
    own_building(sim, control, stable_id)
        && crate::sim::production::can_sell_building(sim, rules, stable_id)
}

/// Ares' SellUnit target: once `0x006929F2` found the object's owner the
/// player, its CanBeSold (`production::foot_can_be_sold`), while Ares plays.
fn sellable_unit(
    sim: &Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    stable_id: u64,
) -> bool {
    let (Some(player), Some(entity)) =
        (control.local_command_house(), sim.entities().get(stable_id))
    else {
        return false;
    };
    rules.ares()
        && control.can_manage_from(entity.owner(), player)
        && crate::sim::production::foot_can_be_sold(
            sim.entities(),
            sim.interner(),
            sim.resolved_terrain(),
            rules,
            stable_id,
        )
}

/// Sell mode over no object: the SellWall event for a wall overlay on a Cell
/// the viewer sees, other than the empty Cell (0,0), whose wall owner passes
/// `HouseClass::IsHumanPlayer @ 0x0050B6F0` for the player.
fn sell_wall_command(
    sim: &Simulation,
    overlays: &OverlayTypeRegistry,
    control: &ControlProjection<'_>,
    viewer: Option<InternedId>,
    (rx, ry): (u16, u16),
    ignore_visibility: bool,
) -> Option<Command> {
    if (rx, ry) == (0, 0) {
        return None;
    }
    if crate::sim::seat_pick::cell_visibility_for_local_owner(
        Some(viewer?),
        Some(sim.fog()),
        rx,
        ry,
        ignore_visibility,
        sim.resolved_terrain(),
    ) != crate::sim::seat_pick::CellVisibilityState::Visible
    {
        return None;
    }
    let grid = sim.overlay_grid()?;
    if rx >= grid.width() || ry >= grid.height() {
        return None;
    }
    let cell = grid.cell(rx, ry);
    let overlay_id = cell.overlay_id?;
    if !overlays.flags(overlay_id).is_some_and(|flags| flags.wall) {
        return None;
    }
    control
        .can_manage(cell.wall_owner?)
        .then_some(Command::SellWallAtCell {
            x: rx as i16,
            y: ry as i16,
        })
}

/// DetermineAction's power arm: whether it answers TogglePower (0x21) rather
/// than NoTogglePower (0x22). The stock arm (`0x00692815..0x00692893`) takes a
/// Building (vt+0x2C) of the player (vt+0x3C, IsHumanPlayer `0x0050B6F0`)
/// that may be selected (vt+0x138), is no 1x1 undeployer (vt+0x80), and whose
/// type has `TogglePower=` and a positive drain or `Powered=` (YRpp
/// `CanTogglePower`). Ares 3.0 DisplayClass_ChooseAction_TogglePower
/// (`1005C790`, hook `0x0069281E`, resuming at `0x0069289B`) also refuses one
/// warping out (vt+0x1D4) or under EMP (vt+0x37C). The owner test is the
/// player's, as for the Repair and Sell arms.
pub fn power_admits(
    sim: &Simulation,
    rules: &RuleSet,
    control: &ControlProjection<'_>,
    stable_id: u64,
) -> bool {
    let (Some(player), Some(building)) =
        (control.local_command_house(), sim.entities().get(stable_id))
    else {
        return false;
    };
    let Some(object) = sim.interner().object_type(building.type_ref(), rules) else {
        return false;
    };
    building.category() == EntityCategory::Structure
        && control.can_manage_from(building.owner(), player)
        && sim.object_is_selectable(stable_id, rules)
        && !object.is_1x1_with_undeploy()
        && !(rules.ares() && (building.is_warped_out() || building.is_under_emp()))
        && object.can_toggle_power()
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    //! Power mode's target test: DetermineAction's power arm (`0x00692815`) and
    //! Ares 3.0's replacement (`1005C790`, hook `0x0069281E`).

    use super::power_admits;
    use crate::rules::ruleset::RuleSet;
    use crate::sim::world::Simulation;

    fn scene(ares: bool) -> (Simulation, RuleSet) {
        let _way = crate::rules::ares_switch::read_ares_way(ares);
        let rules = RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(
            "[General]\nTogglePowerAllowed=yes\n\
             [BuildingTypes]\n0=DRAIN\n1=POWERED\n2=PLANT\n3=FIXED\n\
             [DRAIN]\nStrength=750\nPower=-50\n\
             [POWERED]\nStrength=750\nPowered=yes\n\
             [PLANT]\nStrength=750\nPower=100\n\
             [FIXED]\nStrength=750\nPower=-50\nTogglePower=no\n",
        ))
        .unwrap();
        assert_eq!(rules.ares(), ares);
        let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 7);
        let player = sim.interner().get("Americans").unwrap();
        sim.session_mut_for_test()
            .set_current_house_for_test(Some(player));
        (sim, rules)
    }

    /// `CanTogglePower` (`0x0069286F..0x00692893`) and the owner test: a drain
    /// or `Powered=`, with `TogglePower=`, on the player's own building.
    #[test]
    fn power_mode_takes_the_players_consumers_and_powered_buildings() {
        let (mut sim, rules) = scene(true);
        let mut admitted = |type_id: &str, owner: &str, x: u16| {
            let id = sim.spawn_object(type_id, owner, x, 8, 0, &rules).unwrap();
            power_admits(&sim, &rules, &sim.control_projection(), id)
        };
        assert!(admitted("DRAIN", "Americans", 4));
        assert!(admitted("POWERED", "Americans", 8));
        assert!(!admitted("PLANT", "Americans", 12), "no drain, not Powered");
        assert!(!admitted("FIXED", "Americans", 16), "TogglePower=no");
        assert!(!admitted("DRAIN", "Russians", 20), "another House's");
    }

    /// Ares' arm alone refuses a building under EMP (vt+0x37C).
    #[test]
    fn only_ares_refuses_a_building_under_emp() {
        for ares in [false, true] {
            let (mut sim, rules) = scene(ares);
            let id = sim
                .spawn_object("DRAIN", "Americans", 8, 8, 0, &rules)
                .unwrap();
            sim.entity_mut_for_test(id)
                .unwrap()
                .set_emp_remaining_for_test(30);
            assert_eq!(
                power_admits(&sim, &rules, &sim.control_projection(), id),
                !ares,
                "ares {ares}"
            );
        }
    }
}
