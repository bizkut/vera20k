//! Windowed context-order adapter: picking, scheduling, audio and formation input.
//! Tactical decisions are shared with other seats through the simulation.

#[cfg(test)]
use crate::sim::seat_cursor::HoverObject;
#[cfg(test)]
use crate::sim::seat_cursor::HoverTargetKindWithId;
#[cfg(test)]
use crate::sim::seat_cursor::HoverTargetKind;
#[cfg(test)]
use crate::sim::seat_cursor::OrderMode;
#[cfg(test)]
use crate::map::entities::EntityCategory;
#[cfg(test)]
use crate::sim::combat::TargetKind;
#[cfg(test)]
use crate::sim::command::Command;
#[cfg(test)]
use crate::sim::command::CommandEnvelope;
#[cfg(test)]
use crate::sim::intern::InternedId;
use crate::sim::seat_interface::{context_order_receiver, move_click_command, push_move_flash};
#[cfg(test)]
use crate::sim::seat_interface::*;
#[cfg(test)]
use crate::sim::seat_click::{berserk_selection_click, head_release, HeadRelease, LeftRelease};
#[cfg(test)]
use crate::sim::seat_click_attack::{attack_branch_orders, unit_repair_branch_orders};

mod formation;
mod orders;
mod queue;

pub(crate) use formation::{formation_unit_count, queue_formation_line, toggle_formation_lock};
use orders::finish_order;
#[cfg(test)]
use orders::{command_actor_id, order_voice_key, restore_selection_dispatch_order, retain_context_orders};
pub(crate) use queue::{ContextClick, ContextOrderTarget, try_queue_context_order};

#[cfg(all(test, tests_app_input_a_c))]
#[path = "building_redeploy_tests.rs"]
mod building_redeploy_tests;

#[cfg(all(test, tests_app_input_a_c))]
mod tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "context_order_selection_tests.rs"]
mod selection_dispatch_tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "context_order_move_flash_tests.rs"]
mod move_flash_tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "context_order_retail_bridge_tests.rs"]
mod retail_bridge_tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "context_order_retail_engineer_tests.rs"]
mod retail_engineer_tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "context_order_retail_garrison_tests.rs"]
mod retail_garrison_tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "context_order_retail_entry_tests.rs"]
mod retail_entry_tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "disguise_cursor_tests.rs"]
mod disguise_cursor_tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "context_order_retail_terrain_tests.rs"]
mod retail_terrain_tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "context_order_retail_inactive_unit_tests.rs"]
mod retail_inactive_unit_tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "context_order_retail_self_deploy_tests.rs"]
mod retail_self_deploy_tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "building_bunker_self_click_tests.rs"]
mod building_bunker_self_click_tests;

#[cfg(all(
    test,
    any(
        tests_app_input_a_c,
        tests_app_presentation_instances,
        tests_app_presentation_render
    )
))]
#[path = "context_order_retail_ifv_repair_tests.rs"]
pub(in crate::app) mod retail_ifv_repair_tests;

#[cfg(all(test, tests_app_input_a_c))]
mod stationary_attack_dispatch_tests {
    use super::*;
    use crate::map::resolved_terrain::ResolvedTerrainGrid;
    use crate::rules::overlay_types::OverlayTypeRegistry;
    use crate::rules::{ini_parser::IniFile, ruleset::RuleSet};
    use crate::sim::docking::bunker_link::BunkerLink;
    use crate::sim::world::Simulation;

    #[test]
    fn bunker_attack_batch_preserves_mobile_order_and_select_fallback() {
        let rules = RuleSet::from_ini(&IniFile::from_str(
            r#"
[VehicleTypes]
0=TANK
[TANK]
Strength=300
Primary=GUN
Speed=6
SpeedType=Track
MovementZone=Normal
Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}
[GUN]
Damage=60
Range=5
Projectile=SHOT
Warhead=AP
[SHOT]
AG=yes
Inviso=yes
SubjectToElevation=no
[Warheads]
0=AP
[AP]
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
"#,
        ))
        .unwrap();
        let mut sim = Simulation::new();
        sim.resolve_type_handles(&rules);
        let stationary = sim
            .spawn_object("TANK", "Americans", 2, 2, 0, &rules)
            .unwrap();
        let mobile = sim
            .spawn_object("TANK", "Americans", 2, 4, 0, &rules)
            .unwrap();
        let friend = sim
            .spawn_object("TANK", "Americans", 20, 2, 0, &rules)
            .unwrap();
        let enemy = sim
            .spawn_object("TANK", "Soviets", 20, 4, 0, &rules)
            .unwrap();
        sim.session_mut_for_test().set_game_mode(
            crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true),
        );
        let house = Some(sim.entities().get(stationary).unwrap().owner());
        sim.session_mut_for_test().set_current_house_for_test(house);
        sim.entity_mut_for_test(stationary)
            .unwrap()
            .bunker
            .set_bunker_link_for_test(BunkerLink::Installed(99));
        sim.install_resolved_terrain_for_new_map(ResolvedTerrainGrid::from_cells(
            32,
            32,
            (0..32)
                .flat_map(|y| {
                    (0..32).map(move |x| crate::map::resolved_terrain::test_flat_cell(x, y))
                })
                .collect(),
        ));
        let registry = OverlayTypeRegistry::empty();
        let mixed = attack_branch_orders(
            &sim,
            &sim.control_projection(),
            &rules,
            &[stationary, mobile],
            &[stationary, mobile],
            TargetKind::Cell(20, 2),
            true,
            OrderMode::Move,
            &registry,
        );
        assert!(mixed.consumed);
        assert!(!mixed.select_fallback);
        assert_eq!(mixed.receivers, [mobile].into_iter().collect());
        assert_eq!(
            crate::sim::seat_interface::ordinary_cell_move_goal(
                &sim,
                &rules,
                house.unwrap(),
                stationary,
                (20, 2),
                false,
            ),
            None,
            "the remaining stationary receiver cannot commit a Cell move"
        );
        assert_eq!(mixed.commands.len(), 1);
        assert!(
            matches!(mixed.commands[0], Command::ForceAttackCell { attacker_id, .. } if attacker_id==mobile)
        );
        let none = attack_branch_orders(
            &sim,
            &sim.control_projection(),
            &rules,
            &[stationary],
            &[stationary],
            TargetKind::Entity(enemy),
            true,
            OrderMode::Move,
            &registry,
        );
        assert!(none.commands.is_empty());
        assert!(
            none.consumed && !none.select_fallback,
            "Action0 consumes without selection or a hidden attack event"
        );
        let select = attack_branch_orders(
            &sim,
            &sim.control_projection(),
            &rules,
            &[stationary],
            &[stationary],
            TargetKind::Entity(friend),
            true,
            OrderMode::Move,
            &registry,
        );
        assert!(select.commands.is_empty());
        assert!(
            !select.consumed && select.select_fallback,
            "Action7 leaves the click for ordinary selection"
        );
        let near = attack_branch_orders(
            &sim,
            &sim.control_projection(),
            &rules,
            &[stationary],
            &[stationary],
            TargetKind::Cell(4, 2),
            true,
            OrderMode::Move,
            &registry,
        );
        assert_eq!(near.commands.len(), 1);
        assert!(
            matches!(near.commands[0], Command::ForceAttackCell { attacker_id, .. } if attacker_id==stationary)
        );
    }
}

#[cfg(all(test, tests_app_input_a_c))]
#[path = "allied_object_action_tests.rs"]
mod allied_object_action_tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "context_order_cursor_contract_tests.rs"]
mod cursor_contract_tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "engineer_special_entry_tests.rs"]
mod engineer_special_entry_tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "foot_unarmed_ctrl_tests.rs"]
mod foot_unarmed_ctrl_tests;

#[cfg(all(test, tests_app_input_a_c))]
#[path = "infantry_healer_cell_tests.rs"]
mod infantry_healer_cell_tests;
