//! Ferry input tests: a previous world's routes, and delegated control.

use crate::sim::combat::TargetKind;
use crate::sim::command::Command;
use crate::sim::mission::MissionType;
use crate::sim::seat_ferry::{FerryRoute, FerryRoutes};
use crate::sim::world::Simulation;

fn route_for(
    sim: &Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    owner: crate::sim::intern::InternedId,
    transport: u64,
    clicked: (u16, u16),
    now: u64,
) -> Option<FerryRoute> {
    crate::sim::seat_ferry::route_for(
        sim,
        &sim.control_projection(),
        rules,
        owner,
        transport,
        clicked,
        now,
    )
}

#[test]
fn a_previous_worlds_ferry_cannot_board_units_in_a_fresh_world() {
    // Without retail data (RA2_DIR) the fixture prints SKIPPED; each scene
    // then loads its own copy.
    if crate::rules::retail_ini_fixture::retail_battle_rules().is_none() {
        return;
    }
    let scene = || {
        let retail = crate::rules::retail_ini_fixture::retail_battle_rules()
            .expect("retail rules are required for the ferry isolation regression");
        let (mut sim, rules, gi) = Simulation::walk_cell_input_test_scene_with(retail.rules, false);
        let owner = sim.interner().get("Local").unwrap();
        let transport = sim.spawn_object("LCRF", "Local", 4, 8, 0, &rules).unwrap();
        sim.resolve_type_handles(&rules);
        (sim, rules, owner, transport, gi)
    };
    let (old_sim, old_rules, old_owner, old_transport, _) = scene();
    let mut input = crate::app::input::state::MatchInputState::new(Default::default());
    input
        .ferry
        .routes
        .add(route_for(&old_sim, &old_rules, old_owner, old_transport, (13, 2), 0).unwrap());

    input.reset_targeting_for_new_world();
    let (fresh, rules, owner, transport, gi) = scene();
    assert_eq!(transport, old_transport, "the new world reuses object ids");
    assert!(
        input
            .ferry
            .routes
            .check(&fresh, &rules, &fresh.control_projection(), owner, 0)
            .is_empty(),
        "a prior match's ferry must not issue commands in the new world"
    );

    // A route explicitly requested in this world still boards the nearby GI.
    input
        .ferry
        .routes
        .add(route_for(&fresh, &rules, owner, transport, (13, 2), 0).unwrap());
    assert!(
        input
            .ferry
            .routes
            .check(&fresh, &rules, &fresh.control_projection(), owner, 0)
            .iter()
            .any(|order| matches!(order,
        Command::MegaMission { entity_id, mission: MissionType::Enter,
            destination: Some(TargetKind::Entity(carrier)), .. }
        if *entity_id == gi && *carrier == transport))
    );
}

#[test]
fn ferry_and_autoload_accept_only_locally_delegated_carriers_and_passengers() {
    use crate::sim::control_authority::{ControlGrant, ControlGrantLevel};
    use crate::sim::house_state::HouseState;
    use crate::sim::scenario_session::ScenarioGameMode;

    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let (mut sim, rules, _) = Simulation::walk_cell_input_test_scene_with(retail.rules, false);
    let local = sim.interner().get("Local").unwrap();
    let delegated = sim.intern("Delegated");
    sim.register_house(HouseState::new(delegated, 1, None, false, 0, 10));
    let delegated_index = sim.houses().index_of(delegated).unwrap() as u8;
    let transport = sim
        .spawn_object("LCRF", "Delegated", 4, 8, 0, &rules)
        .unwrap();
    let passenger = sim
        .spawn_object("E1", "Delegated", 5, 8, 0, &rules)
        .unwrap();
    sim.resolve_type_handles(&rules);
    sim.install_session_mode(ScenarioGameMode::Lan);
    let now = sim.session().tick();
    assert!(route_for(&sim, &rules, local, transport, (13, 2), now).is_none());
    assert!(
        crate::app::input::autoload::autoload_orders(&sim, &rules, &[passenger, transport])
            .is_empty()
    );

    let frame = sim.session().binary_frame();
    sim.session_mut_for_test().set_binary_frame_for_test(0);
    sim.install_control_grants(vec![ControlGrant {
        source: 0,
        house: delegated_index,
        level: ControlGrantLevel::UnitsOnly,
    }])
    .unwrap();
    sim.session_mut_for_test().set_binary_frame_for_test(frame);
    let mut ferry = FerryRoutes::default();
    ferry.add(route_for(&sim, &rules, local, transport, (13, 2), now).unwrap());
    let boards = |orders: &[Command]| {
        orders.iter().any(|order| {
            matches!(order, Command::MegaMission {
            entity_id, mission: MissionType::Enter,
            destination: Some(TargetKind::Entity(target)), ..
        } if *entity_id == passenger && *target == transport)
        })
    };
    assert!(boards(&ferry.check(
        &sim,
        &rules,
        &sim.control_projection(),
        local,
        now
    )));
    assert!(boards(&crate::app::input::autoload::autoload_orders(
        &sim,
        &rules,
        &[passenger, transport]
    )));
}
