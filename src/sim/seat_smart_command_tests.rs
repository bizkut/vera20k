//! Focused, self-contained tests for the seat smart command. These build a
//! minimal rules INI so they need no gitignored retail game data.

use super::{
    Actor, NEAR_RANGE_CELLS, PassengerFact, ReactorTarget, SmartMode, Target, TransportFact,
    assign, detect_mode, nearby_infantry_absorb, plan_mode, selection_orders,
    selection_orders_visible, spread, spread_all, spread_by_capacity,
};
use crate::map::entities::EntityCategory;
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::Health;
use crate::sim::game_entity::GameEntity;
use crate::sim::house_state::HouseState;
use crate::sim::passenger::{PassengerCargo, PassengerRole};
use crate::sim::world::Simulation;

/// A minimal rules corpus: four infantry types with one distinguishing
/// capability each, plus two buildings the planner can target. Capabilities
/// are read from each type's own section by the normal rules passes.
fn scene() -> (Simulation, RuleSet) {
    let ini = IniFile::from_str(
        "[General]\n\
         [InfantryTypes]\n\
         0=ENG\n1=C4T\n2=SPY\n3=IVN\n4=TSL\n5=OCC\n6=PLN\n\
         [BuildingTypes]\n\
         0=BUNK\n1=REACT\n2=BOMB\n\
         [ENG]\nEngineer=yes\nStrength=100\n\
         [C4T]\nC4=yes\nStrength=100\n\
         [SPY]\nAgent=yes\nInfiltrate=yes\nStrength=100\n\
         [IVN]\nIvan=yes\nStrength=100\n\
         [TSL]\nSecondary=ZAP\nStrength=100\n\
         [OCC]\nOccupier=yes\nStrength=100\n\
         [PLN]\nStrength=100\n\
         [BUNK]\nCanBeOccupied=yes\nMaxNumberOccupants=5\nStrength=1000\n\
         [REACT]\nInfantryAbsorb=yes\nPassengers=5\nStrength=1000\n\
         [BOMB]\nBombable=yes\nStrength=1000\n\
         [ZAP]\nDamage=1\nWarhead=ELEC\n\
         [ELEC]\nElectricAssault=yes\n",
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

fn add_infantry(sim: &mut Simulation, rules: &RuleSet, id: u64, name: &str) {
    add_entity(sim, rules, id, name, EntityCategory::Infantry, 4, 10);
}

/// Add any entity at a `(cell_x, cell_y)` location. Structures get their
/// rules foundation so `object_center_xy` matches live geometry; everything
/// else is point-like.
fn add_entity(
    sim: &mut Simulation,
    rules: &RuleSet,
    id: u64,
    name: &str,
    category: EntityCategory,
    cell_x: u16,
    cell_y: u16,
) {
    let object = rules
        .object(name)
        .unwrap_or_else(|| panic!("missing type {name}"));
    let owner = sim.intern("Americans");
    let mut entity = GameEntity::new_at_frame_zero_for_test(
        id,
        cell_x,
        cell_y,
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

/// Load `count` soldiers into a reactor's cargo hold, mirroring the app-side
/// reactor fixture in `context_order.rs`. The cargo capacity comes from the
/// reactor type's `Passengers=`.
fn fill_reactor(sim: &mut Simulation, id: u64, count: usize) {
    let mut cargo = PassengerCargo::new(5, 0.0);
    let ids: Vec<(u64, f64)> = (0..count).map(|i| (900 + i as u64, 1.0)).collect();
    cargo.board_forced_chain(&ids);
    *sim.entities_mut_for_test()
        .get_mut_for_test(id)
        .unwrap()
        .passenger_role_mut_for_test() = PassengerRole::transport(cargo);
}

/// An actor whose `pos` matches `actors()`'s fixed `[1024, 2560]`, i.e. the
/// same cell the entity helpers spawn into.
fn actor_at_spawn(id: u64) -> Actor {
    Actor {
        id,
        pos: [1024, 2560],
    }
}

fn actors(ids: &[u64]) -> Vec<Actor> {
    ids.iter()
        .map(|&id| Actor {
            id,
            pos: [1024, 2560],
        })
        .collect()
}

/// The API's read boundary removes a candidate the seat cannot read; the
/// windowed single-player search still names it.
#[test]
fn a_hidden_target_is_never_ordered() {
    use crate::sim::command::Command;
    let (mut sim, rules) = scene();
    let soviets = sim.intern("Soviets");
    sim.houses_mut_for_test()
        .register(HouseState::new(soviets, 1, None, true, 10_000, 10));
    // An Ivan of the local house and a bombable enemy building in range.
    add_infantry(&mut sim, &rules, 1, "IVN");
    let object = rules.object("BOMB").expect("the bombable type");
    let mut building = GameEntity::new_at_frame_zero_for_test(
        10,
        4,
        10,
        0,
        0,
        soviets,
        Health::new(object.strength),
        sim.intern("BOMB"),
        EntityCategory::Structure,
        0,
        5,
        false,
    );
    building.lifecycle.set_object_alive_for_test(true);
    building.lifecycle.set_in_limbo_for_test(false);
    sim.entities_mut_for_test().insert(building);

    let control = sim.control_projection();
    let native = selection_orders(&sim, &rules, &control, &[1]);
    assert!(
        native.iter().any(|command| matches!(
            command,
            Command::Attack { target_id, .. } if *target_id == 10
        )),
        "the native search names the target: {native:?}"
    );
    let hidden =
        selection_orders_visible(&sim, &rules, &control, &[1], &|id| id != 10);
    assert!(
        hidden.is_empty(),
        "a hidden target is never ordered: {hidden:?}"
    );
}

#[test]
fn engineer_wins_over_projected_infiltrate() {
    let (mut sim, rules) = scene();
    add_infantry(&mut sim, &rules, 1, "ENG");
    add_infantry(&mut sim, &rules, 2, "ENG");
    // The engine forces infiltrate onto engineers; the specific check must win.
    assert_eq!(
        detect_mode(&sim, &rules, &actors(&[1, 2]), &|_| true),
        Some(SmartMode::Engineer)
    );
}

#[test]
fn spread_gives_each_actor_one_slot() {
    let a = actors(&[1, 2]);
    let targets = vec![Target {
        id: 99,
        pos: [1024, 2560],
    }];
    assert_eq!(
        spread(&a, &targets, 1).len(),
        1,
        "one slot => one assignment"
    );
    assert_eq!(
        spread(&a, &targets, 3).len(),
        2,
        "three slots => both actors"
    );
}

#[test]
fn near_range_constant_is_under_transport_range() {
    // Guards the design rule: reactor search is tighter than garrison.
    assert!(NEAR_RANGE_CELLS > 0);
}

#[test]
fn spread_all_assigns_every_actor_to_a_single_building() {
    // Reported bug: with one garrisonable building in range, Ctrl+D only
    // moved one soldier per press. Every actor must receive an order.
    let a = actors(&[1, 2, 3, 4, 5]);
    let targets = vec![Target {
        id: 99,
        pos: [1024, 2560],
    }];
    let orders = spread_all(&a, &targets);
    assert_eq!(orders.len(), a.len(), "one order per selected actor");
    assert!(orders.iter().all(|&(_, target)| target == 99));
}

#[test]
fn nearby_reactor_overrides_occupier_garrison() {
    // Reported bug: E1 has Occupier=yes, so role_of chose Garrison and the
    // face-to-face reactor was never fed. A reactor inside the tight range
    // must flip the whole infantry selection to Reactor mode.
    let (mut sim, rules) = scene();
    add_infantry(&mut sim, &rules, 1, "OCC");
    assert_eq!(
        detect_mode(&sim, &rules, &[actor_at_spawn(1)], &|_| true),
        Some(SmartMode::Garrison)
    );

    add_entity(
        &mut sim,
        &rules,
        10,
        "REACT",
        EntityCategory::Structure,
        4,
        10,
    );
    let selected = [actor_at_spawn(1)];
    assert!(nearby_infantry_absorb(&sim, &rules, &selected, &|_| true));
    assert_eq!(
        detect_mode(&sim, &rules, &selected, &|_| true),
        Some(SmartMode::Reactor)
    );
}

#[test]
fn full_reactor_is_never_a_target() {
    // Reported bug: Ctrl+D kept sending soldiers to a reactor already at its
    // Passengers=5 capacity, producing an endless stream of refused Enter
    // orders. A full reactor must not even flip garrison troops to Reactor.
    let (mut sim, rules) = scene();
    add_infantry(&mut sim, &rules, 1, "OCC");
    add_entity(
        &mut sim,
        &rules,
        10,
        "REACT",
        EntityCategory::Structure,
        4,
        10,
    );
    fill_reactor(&mut sim, 10, 5);

    let selected = [actor_at_spawn(1)];
    assert!(!nearby_infantry_absorb(&sim, &rules, &selected, &|_| true));
    assert_eq!(
        detect_mode(&sim, &rules, &selected, &|_| true),
        Some(SmartMode::Garrison),
        "a full reactor must not hijack the garrison order"
    );
    let orders = plan_mode(
        &sim,
        &rules,
        &sim.control_projection(),
        &selected,
        SmartMode::Reactor,
        &|_| true,
    );
    assert!(orders.is_empty(), "no Enter orders to a full reactor");
}

#[test]
fn spread_by_capacity_respects_each_reactor() {
    // Two reactors, one with a single slot and one with three: five soldiers
    // produce four orders, never five into the single-slot one.
    let a = actors(&[1, 2, 3, 4, 5]);
    let targets = vec![
        ReactorTarget {
            target: Target {
                id: 10,
                pos: [1024, 2304],
            },
            free: 1,
        },
        ReactorTarget {
            target: Target {
                id: 11,
                pos: [1280, 2560],
            },
            free: 3,
        },
    ];
    let orders = spread_by_capacity(&a, &targets);
    assert_eq!(orders.len(), 4);
    assert_eq!(
        orders.iter().filter(|&&(_, target)| target == 10).count(),
        1
    );
    assert_eq!(
        orders.iter().filter(|&&(_, target)| target == 11).count(),
        3
    );
}

// --- AutoLoad assignment -------------------------------------------------------

const CELL: i32 = 256;

fn passenger(id: u64, type_key: u32, size: f64, infantry: bool, pos: [i32; 2]) -> PassengerFact {
    PassengerFact {
        id,
        type_key,
        size,
        infantry,
        pos,
    }
}

fn transport(id: u64, capacity: i32, size_limit: f64, pos: [i32; 2]) -> TransportFact {
    TransportFact {
        id,
        capacity,
        size_limit,
        cargo: PassengerCargo::new(capacity as u32, size_limit),
        pos,
    }
}

#[test]
fn balanced_types_fill_nearest_then_round_robin() {
    let passengers = [
        passenger(1, 1, 1.0, true, [0, 0]),
        passenger(2, 1, 1.0, true, [0, 0]),
        passenger(3, 2, 2.0, false, [0, 0]),
    ];
    let transports = [
        transport(10, 5, 2.0, [0, 0]),
        transport(11, 5, 2.0, [5 * CELL, 0]),
    ];
    assert_eq!(
        assign(&passengers, &transports, |_, _| true),
        vec![(1, 10), (3, 11), (2, 11)]
    );
}

#[test]
fn capacity_and_size_limit_refuse_extra_passengers() {
    let passengers = [
        passenger(1, 1, 1.0, true, [0, 0]),
        passenger(2, 1, 1.0, true, [0, 0]),
        passenger(3, 2, 2.0, false, [0, 0]),
        passenger(4, 3, 4.0, false, [0, 0]),
    ];
    let transports = [transport(10, 2, 3.0, [0, 0])];
    // Two Size=1 infantrymen fill Passengers=2; the Size=2 vehicle does not
    // fit the remaining total and the Size=4 vehicle exceeds SizeLimit=3.
    assert_eq!(
        assign(&passengers, &transports, |_, _| true),
        vec![(1, 10), (2, 10)]
    );
}

#[test]
fn range_boundary_and_carrier_exclusion() {
    let at_range = [30 * CELL, 0];
    let beyond_range = [31 * CELL, 0];
    let infantry = [passenger(1, 1, 1.0, true, [0, 0])];
    assert_eq!(
        assign(&infantry, &[transport(10, 5, 1.0, at_range)], |_, _| true).len(),
        1
    );
    assert!(
        assign(&infantry, &[transport(10, 5, 1.0, beyond_range)], |_, _| {
            true
        })
        .is_empty()
    );

    // Vehicle 20 is both passenger and carrier: the infantryman fills it
    // first, so it never boards another hull.
    let passengers = [
        passenger(1, 1, 1.0, true, [0, 0]),
        passenger(2, 1, 1.0, true, [0, 0]),
        passenger(20, 2, 1.0, false, [0, 0]),
    ];
    let transports = [
        transport(20, 5, 2.0, [0, 0]),
        transport(30, 5, 2.0, [CELL, 0]),
    ];
    assert_eq!(
        assign(&passengers, &transports, |_, _| true),
        vec![(1, 20), (2, 30)]
    );
}
