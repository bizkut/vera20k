//! VeraX AutoLoad planner tests through production admission: range,
//! capacity and the carrier/passenger exclusion.

use super::autoload_orders;
use crate::map::entities::EntityCategory;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::Health;
use crate::sim::combat::TargetKind;
use crate::sim::command::Command;
use crate::sim::game_entity::GameEntity;
use crate::sim::house_state::HouseState;
use crate::sim::world::Simulation;

/// `None` without retail data (`RA2_DIR`); the fixture prints SKIPPED.
fn scene() -> Option<(Simulation, RuleSet)> {
    // Authored Size allows the retail LCRF to board another selected hull.
    // Keep the real startup, mode and map reader passes for everything else.
    let patch = crate::rules::ini_parser::IniFile::from_str("[LCRF]\nSize=1\n");
    let rules = crate::rules::retail_ini_fixture::retail_battle_rules_for_map_with_patch(
        "Hills.mmx",
        &patch,
    )?
    .rules;
    let mut sim = Simulation::with_seed(31);
    sim.intern_rule_type_ids(&rules);
    sim.resolve_type_handles(&rules);
    let owner = sim.intern("Americans");
    sim.houses_mut_for_test()
        .register(HouseState::new(owner, 0, None, true, 10_000, 10));
    sim.session_mut_for_test()
        .set_current_house_for_test(Some(owner));
    Some((sim, rules))
}

fn add(sim: &mut Simulation, rules: &RuleSet, id: u64, name: &str, x: u16) {
    let object = rules.object(name).unwrap();
    let owner = sim.intern("Americans");
    let type_ref = sim.intern(name);
    let category = if name == "E1" {
        EntityCategory::Infantry
    } else {
        EntityCategory::Unit
    };
    let entity = GameEntity::new_at_frame_zero_for_test(
        id,
        x,
        10,
        128,
        128,
        owner,
        Health::new(object.strength),
        type_ref,
        category,
        0,
        5,
        false,
    );
    sim.entities_mut_for_test().insert(entity);
}

fn pairs(sim: &Simulation, rules: &RuleSet, selected: &[u64]) -> Vec<(u64, u64)> {
    autoload_orders(sim, rules, selected)
        .into_iter()
        .map(|command| {
            let Command::MegaMission {
                entity_id,
                destination: Some(TargetKind::Entity(carrier)),
                ..
            } = command
            else {
                panic!("AutoLoad must emit ordinary targeted missions");
            };
            (entity_id, carrier)
        })
        .collect()
}

#[test]
#[ignore = "slow; CI runs it"]
fn production_assignments_keep_each_passenger_within_range() {
    let Some((mut sim, rules)) = scene() else {
        return;
    };
    add(&mut sim, &rules, 1, "E1", 10);
    add(&mut sim, &rules, 2, "E1", 10);
    add(&mut sim, &rules, 10, "LCRF", 11);
    add(&mut sim, &rules, 11, "LCRF", 50);
    assert_eq!(pairs(&sim, &rules, &[1, 2, 10, 11]), [(1, 10), (2, 10)]);
}

#[test]
#[ignore = "slow; CI runs it"]
fn production_admission_runs_before_reserving_capacity() {
    let Some((mut sim, rules)) = scene() else {
        return;
    };
    add(&mut sim, &rules, 1, "E1", 10);
    add(&mut sim, &rules, 2, "E1", 10);
    add(&mut sim, &rules, 10, "FV", 11);
    let enemy = sim.intern("Russians");
    sim.entity_mut_for_test(1)
        .unwrap()
        .set_owner_for_test(enemy);
    assert_eq!(pairs(&sim, &rules, &[1, 2, 10]), [(2, 10)]);

    // A nearer enemy carrier must not hide an eligible friendly one.
    add(&mut sim, &rules, 11, "FV", 10);
    sim.entity_mut_for_test(11)
        .unwrap()
        .set_owner_for_test(enemy);
    assert_eq!(pairs(&sim, &rules, &[2, 11, 10]), [(2, 10)]);
}

#[test]
#[ignore = "slow; CI runs it"]
fn production_carrier_already_ordered_aboard_receives_no_passengers() {
    let Some((mut sim, rules)) = scene() else {
        return;
    };
    add(&mut sim, &rules, 10, "LCRF", 10);
    add(&mut sim, &rules, 11, "LCRF", 12);
    add(&mut sim, &rules, 1, "E1", 10);
    assert!(sim.can_enter_transport(&rules, 10, 11));
    assert_eq!(pairs(&sim, &rules, &[10, 11, 1]), [(10, 11), (1, 11)]);
}
