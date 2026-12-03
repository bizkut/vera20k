//! Focused tests for the client half of the Ctrl+D smart command: the
//! decision must reach the core seat query with the viewer's own control
//! projection. These build a minimal rules INI so they need no gitignored
//! retail game data.

use super::detection_orders;
use crate::map::entities::EntityCategory;
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::Health;
use crate::sim::combat::TargetKind;
use crate::sim::command::Command;
use crate::sim::game_entity::GameEntity;
use crate::sim::house_state::HouseState;
use crate::sim::passenger::{PassengerCargo, PassengerRole};
use crate::sim::world::Simulation;

/// A minimal rules corpus: an Occupier rifleman and a bio reactor whose
/// `Passengers=` decides how many soldiers it can still take.
fn scene() -> (Simulation, RuleSet) {
    let ini = IniFile::from_str(
        "[General]\n\
         [InfantryTypes]\n\
         0=OCC\n\
         [BuildingTypes]\n\
         0=REACT\n\
         [OCC]\nOccupier=yes\nStrength=100\n\
         [REACT]\nInfantryAbsorb=yes\nPassengers=5\nStrength=1000\n",
    );
    let rules = RuleSet::from_ini(&ini).expect("minimal rules");
    let mut sim = Simulation::with_seed(77);
    sim.intern_rule_type_ids(&rules);
    sim.resolve_type_handles(&rules);
    let owner = sim.intern("Americans");
    sim.houses_mut_for_test()
        .register(HouseState::new(owner, 0, None, true, 10_000, 10));
    sim.session_mut_for_test()
        .set_current_house_for_test(Some(owner));
    (sim, rules)
}

fn add(
    sim: &mut Simulation,
    rules: &RuleSet,
    id: u64,
    name: &str,
    category: EntityCategory,
    cell: (u16, u16),
) {
    let object = rules
        .object(name)
        .unwrap_or_else(|| panic!("missing type {name}"));
    let owner = sim.intern("Americans");
    let mut entity = GameEntity::new_at_frame_zero_for_test(
        id,
        cell.0,
        cell.1,
        128,
        128,
        owner,
        Health::new(object.strength),
        sim.intern(name),
        category,
        0,
        5,
        false,
    );
    entity
        .seldom
        .type_facts
        .set_foundation_for_test(object.foundation.clone());
    sim.entities_mut_for_test().insert(entity);
}

fn fill_reactor(sim: &mut Simulation, id: u64, count: usize) {
    let mut cargo = PassengerCargo::new(5, 0.0);
    let ids: Vec<(u64, f64)> = (0..count).map(|i| (900 + i as u64, 1.0)).collect();
    cargo.board_forced_chain(&ids);
    *sim.entities_mut_for_test()
        .get_mut_for_test(id)
        .unwrap()
        .passenger_role_mut_for_test() = PassengerRole::transport(cargo);
}

#[test]
fn occupier_near_a_reactor_emits_an_enter_order() {
    let (mut sim, rules) = scene();
    add(
        &mut sim,
        &rules,
        1,
        "OCC",
        EntityCategory::Infantry,
        (4, 10),
    );
    add(
        &mut sim,
        &rules,
        10,
        "REACT",
        EntityCategory::Structure,
        (4, 10),
    );

    let orders = detection_orders(&sim, &rules, &[1]);
    assert!(
        matches!(
            orders.as_slice(),
            [Command::MegaMission {
                entity_id: 1,
                destination: Some(TargetKind::Entity(10)),
                ..
            }]
        ),
        "the seat query must plan the Enter mission: {orders:?}"
    );
}

#[test]
fn full_reactor_emits_nothing() {
    let (mut sim, rules) = scene();
    add(
        &mut sim,
        &rules,
        1,
        "OCC",
        EntityCategory::Infantry,
        (4, 10),
    );
    add(
        &mut sim,
        &rules,
        10,
        "REACT",
        EntityCategory::Structure,
        (4, 10),
    );
    fill_reactor(&mut sim, 10, 5);

    let orders = detection_orders(&sim, &rules, &[1]);
    assert!(orders.is_empty(), "a full reactor takes no soldier");
}
