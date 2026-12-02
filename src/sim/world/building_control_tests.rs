//! Building virtual+A0 and Object Select's state-admission prefix.
//!
//! Steam gamemd: original44F5C0,455DA0,50B730 and5F4520..5F45A0.
//! Corpus: tools/procedural_drawing_oracle/factory_destination.py --control.
//! Prepared live state, not constructor/INI execution or full UI selection.

use super::*;
use crate::rules::ini_parser::IniFile;
use crate::sim::capture_manager::MindControlLink;
use crate::sim::game_entity::GameEntity;
use crate::sim::house_state::HouseState;
use crate::sim::world::shroud_refresh::human_player_client_set;
use crate::sim::world::sim_construction::resolve_type_handles;
use crate::sim::world::sim_state_access::install_session_admission;
use crate::sim::world::world_commands::can_select_object;
use serde_json::Value;

const ACTOR: u64 = 70;

fn corpus() -> Vec<Value> {
    let packet: Value = serde_json::from_str(crate::test_fixture::text(
        "tools/procedural_drawing_oracle/factory_destination.control.json",
    ))
    .unwrap();
    let rows = packet["cases"].as_array().unwrap().clone();
    assert_eq!(rows.len(), 37);
    rows
}

fn fixture(input: &Value) -> (Simulation, RuleSet) {
    let profile = match input["profile"].as_str().unwrap() {
        "factory" => "Factory=UnitType\n",
        "barracks" => "Factory=InfantryType\n",
        "repair" => "UnitRepair=yes\n",
        "cloning" => "Cloning=yes\n",
        "construction_yard" => "ConstructionYard=yes\n",
        "ordinary" => "",
        "aircraft_factory" => {
            assert_eq!(input["factory_value"], 3);
            "Factory=AircraftType\n"
        }
        other => panic!("unknown native building profile {other}"),
    };
    let undeploy = if input["undeploy"] == true {
        "UndeploysInto=VEHICLE\n"
    } else {
        ""
    };
    let rules = RuleSet::from_ini(&IniFile::from_str(&format!(
        "[BuildingTypes]\n0=BUILDING\n[VehicleTypes]\n0=VEHICLE\n\
         [BUILDING]\nStrength=1000\nSelectable=yes\n{profile}{undeploy}\
         [VEHICLE]\nStrength=100\nSpeed=4\n"
    )))
    .unwrap();
    let mut sim = Simulation::with_seed(31);
    resolve_type_handles(&mut sim.interner, &mut sim.rule_handles, &rules);
    let owner = sim.intern("Americans");
    let mut house = HouseState::new(
        owner,
        0,
        None,
        input["human"].as_bool().unwrap_or(true),
        0,
        1,
    );
    house.set_player_control_for_test(input["player_control"].as_bool().unwrap_or(false));
    sim.houses.register(house);
    sim.session.set_current_house_for_test(Some(owner));
    sim.session.set_game_mode(
        crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(
            input["session_mode"].as_u64().unwrap_or(0) != 0,
        ),
    );
    sim.session.game_options_mut_for_test().mcv_redeploy =
        input["mcv_redeploy"].as_bool().unwrap_or(false);
    let mut actor = GameEntity::test_default_of_category(
        ACTOR,
        "BUILDING",
        "Americans",
        10,
        20,
        EntityCategory::Structure,
    );
    actor.set_owner_for_test(owner);
    actor.set_type_ref_for_test(sim.intern("BUILDING"));
    // Match the oracle's prepared Object+81 byte. The constructor leaves
    // Rust objects in limbo; this comparison starts after that lifecycle.
    actor
        .lifecycle
        .set_in_limbo_for_test(input["limbo"].as_bool().unwrap_or(false));
    if input["mind_controlled"] == true {
        // Prepared native +2C0 pointer control. This does not execute capture.
        actor.seldom.mind_control = MindControlLink::controlled_by_for_test(ACTOR + 1);
    }
    sim.substrate.entities.insert(actor);
    (sim, rules)
}

#[test]
fn building_command_capability_matches_native_rally_and_redeploy_gates() {
    let mut compared = 0;
    let mut positive_emp_controls = 0;
    for row in corpus() {
        let input = &row["input"];
        let expected = &row["expected"];
        if input["emp"].as_i64().unwrap_or(0) > 0 {
            // EMP+504 has no runtime producer. Preserve these native controls,
            // but never manufacture a field or claim this refusal is ported.
            positive_emp_controls += 1;
            continue;
        }
        // EMP zero and negative use the same native signed <=0 branch. Rust's
        // constructor-zero state represents this decision, not negative timers.
        let (sim, rules) = fixture(input);
        assert_eq!(
            techno_player_controllable(
                &sim.substrate.entities,
                &sim.interner,
                &sim.session,
                &sim.houses,
                ACTOR,
                &rules
            ),
            expected["controllable"].as_bool().unwrap(),
            "{input}"
        );
        assert!(
            expected["changed_actor_bytes"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        compared += 1;
    }
    assert_eq!((compared, positive_emp_controls), (29, 8));
}

#[test]
fn construction_yard_redeploy_follows_the_admitted_rule() {
    use crate::sim::scenario_session::ScenarioGameMode;

    let row = corpus()
        .into_iter()
        .find(|row| {
            let input = &row["input"];
            input["profile"] == "construction_yard"
                && input["mcv_redeploy"] == true
                && input["emp"].is_null()
                && row["expected"]["controllable"] == true
        })
        .unwrap();
    let (mut sim, rules) = fixture(&row["input"]);
    assert!(techno_player_controllable(
        &sim.substrate.entities,
        &sim.interner,
        &sim.session,
        &sim.houses,
        ACTOR,
        &rules
    ));

    let mode = ScenarioGameMode::Skirmish;
    let policy = mode
        .stock_rule_policy(None)
        .with_allows_construction_yard_redeploy(false);
    install_session_admission(&mut sim.session, &mut sim.mapgen_rng, mode, None, policy);
    assert!(!techno_player_controllable(
        &sim.substrate.entities,
        &sim.interner,
        &sim.session,
        &sim.houses,
        ACTOR,
        &rules
    ));
}

#[test]
fn native_player_identity_is_independent_of_the_discovery_policy() {
    use crate::sim::scenario_session::ScenarioGameMode::{Campaign, Skirmish};

    let mut sim = Simulation::new();
    let player = sim.intern("Americans");
    sim.houses
        .register(HouseState::new(player, 0, None, true, 0, 1));
    sim.session.set_current_house_for_test(Some(player));
    let scripted = sim.intern("Russians");
    let mut house = HouseState::new(scripted, 1, None, false, 0, 1);
    house.set_player_control_for_test(true);
    sim.houses.register(house);

    let campaign = Campaign
        .stock_rule_policy(None)
        .with_uses_campaign_discovery(false)
        .with_counts_player_control_as_human(false);
    install_session_admission(
        &mut sim.session,
        &mut sim.mapgen_rng,
        Campaign,
        None,
        campaign,
    );
    assert!(house_is_human_player(&sim.session, &sim.houses, scripted));
    assert_eq!(
        *human_player_client_set(&sim.session, &sim.houses, &sim.reveal_viewers, scripted),
        [player]
    );

    let skirmish = Skirmish
        .stock_rule_policy(None)
        .with_uses_campaign_discovery(true);
    install_session_admission(
        &mut sim.session,
        &mut sim.mapgen_rng,
        Skirmish,
        None,
        skirmish,
    );
    assert!(!house_is_human_player(&sim.session, &sim.houses, scripted));
    assert!(
        human_player_client_set(&sim.session, &sim.houses, &sim.reveal_viewers, scripted)
            .is_empty()
    );
}

#[test]
fn building_mission_only_selection_uses_native_virtual_control_admission() {
    let mut compared = 0;
    for row in corpus() {
        let input = &row["input"];
        if input["emp"].as_i64().unwrap_or(0) > 0 {
            continue;
        }
        for mission_only in [false, true] {
            let (mut sim, rules) = fixture(input);
            if mission_only {
                // Explicit original +3D4 state control. No Building producer
                // for this flag is asserted by this consumer regression.
                sim.substrate
                    .entities
                    .get_mut(ACTOR)
                    .unwrap()
                    .seldom
                    .mission_only
                    .mark();
            }
            let key = if mission_only { "true" } else { "false" };
            assert_eq!(
                can_select_object(
                    &sim.substrate.entities,
                    &sim.interner,
                    &sim.session,
                    &sim.fog,
                    &sim.house_alliances,
                    &sim.houses,
                    ACTOR,
                    &rules
                ),
                row["expected"]["selection_admission"][key]
                    .as_bool()
                    .unwrap(),
                "mission_only={mission_only}, {input}"
            );
            assert!(
                !sim.substrate
                    .entities
                    .get(ACTOR)
                    .unwrap()
                    .seldom
                    .selection
                    .is_selected()
            );
            compared += 1;
        }
    }
    assert_eq!(compared, 58);
}

#[test]
fn named_seat_projects_its_house_without_changing_native_view() {
    let (mut sim, rules) = fixture(&serde_json::json!({
        "profile": "factory", "session_mode": 1
    }));
    let current = sim.session.current_house().unwrap();
    let seat = sim.intern("Seat");
    sim.houses.register(HouseState::new(seat, 1, None, true, 0, 1));
    sim.substrate.entities.get_mut(ACTOR).unwrap().set_owner_for_test(seat);
    let mut other = GameEntity::test_default_of_category(
        ACTOR + 1,
        "BUILDING",
        "Americans",
        11,
        20,
        EntityCategory::Structure,
    );
    other.set_owner_for_test(current);
    other.set_type_ref_for_test(sim.intern("BUILDING"));
    sim.substrate.entities.insert(other);

    let native = control_projection(&sim.session, &sim.houses);
    let view = ControlProjection::for_seat(&sim.session, &sim.houses, seat, None).unwrap();
    assert_eq!(view.local_command_house(), Some(seat));
    assert!(native.can_order(current));
    assert!(!native.can_order(seat));
    assert!(view.native_current_player(current));
    assert!(view.can_order(seat));
    assert!(view.can_select(seat));
    assert!(view.can_manage(seat));
    assert!(!view.can_order(current));
    assert!(!view.can_order_from(current, current));
    assert!(sim.local_techno_controllable_with(&view, ACTOR, &rules));
    assert!(!sim.local_techno_controllable_with(&view, ACTOR + 1, &rules));
    assert!(sim.local_takes_rally_point_with(&view, ACTOR, current, &rules));
    assert!(!sim.local_takes_rally_point_with(&view, ACTOR + 1, current, &rules));
    assert!(sim.can_issue_local_command_with(
        &view,
        &crate::sim::command::Command::Stop { entity_id: ACTOR },
        &rules,
    ));
    assert!(!sim.can_issue_local_command_with(
        &view,
        &crate::sim::command::Command::Stop { entity_id: ACTOR + 1 },
        &rules,
    ));
    assert!(ControlProjection::for_seat(&sim.session, &sim.houses, seat, Some(0)).is_none());
}

#[test]
fn named_seat_uses_its_source_specific_delegations() {
    use crate::sim::control_authority::{ControlGrant, ControlGrantLevel};
    use crate::sim::scenario_session::ScenarioGameMode;
    use crate::sim::world::sim_state_access::{install_control_grants, install_session_mode};

    let mut sim = Simulation::with_seed(31);
    let primary = sim.intern("Primary");
    let units = sim.intern("Units");
    let full = sim.intern("Full");
    for (index, house) in [primary, units, full].into_iter().enumerate() {
        sim.houses.register(HouseState::new(house, index as u8, None, true, 0, 1));
    }
    sim.session.set_current_house_for_test(Some(units));
    install_session_mode(&mut sim.session, &mut sim.mapgen_rng, ScenarioGameMode::Lan);
    sim.session.install_shared_house_sources(vec![0, 0, 1, 2], Some(0));
    install_control_grants(&mut sim.session, &sim.houses, vec![
        ControlGrant { source: 1, house: 1, level: ControlGrantLevel::UnitsOnly },
        ControlGrant { source: 1, house: 2, level: ControlGrantLevel::FullControl },
    ]).unwrap();

    let seat = ControlProjection::for_seat(&sim.session, &sim.houses, primary, Some(1)).unwrap();
    let other = ControlProjection::for_seat(&sim.session, &sim.houses, primary, Some(0)).unwrap();
    assert!(seat.can_order(primary));
    assert!(seat.can_order(units));
    assert!(!seat.can_manage(units));
    assert!(seat.can_manage(full));
    assert!(!seat.can_manage_primary_house(full, primary));
    assert!(!other.can_order(units));
    assert!(ControlProjection::for_seat(&sim.session, &sim.houses, primary, None).is_none());
    assert!(ControlProjection::for_seat(&sim.session, &sim.houses, primary, Some(2)).is_none());
}
