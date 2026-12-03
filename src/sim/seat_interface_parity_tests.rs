//! Ordered tactical commands recorded from the pre-cutover windowed client.
//!
//! Capture: an origin/main fast client, `--shell-capture lan-live-host --width
//! 800 --height 600 --cursor-x 400 --cursor-y 300 --lan-bind 127.0.0.1:32160
//! --lan-peer 127.0.0.1:32170 --lan-isolation-seed 73 --lan-map XMP03T4.MAP`,
//! paired with lan-live-guest. A temporary capture hook recorded each real mouse
//! release's ordered `finish_order` batch before native-record encoding. The
//! retained replay prefix reconstructs the unmodified map at those releases.
//!
//! These are refactor-parity fixtures, not native goldens: they pin the
//! pre-move client's output so the move is shown unchanged, and make no claim
//! about gamemd. Native behavior rests on the addresses cited beside the code.

use super::{ClickMode, ClickModifiers, ClickTarget, LeftRelease, resolve_click};
use crate::sim::command::CommandEnvelope;
use crate::sim::replay::{ReplayLog, ReplayRunner};
use crate::sim::seat_cursor::OrderMode;
use crate::sim::seat_formation::FormationLocks;
use crate::sim::world::ControlProjection;

#[test]
fn recorded_client_clicks_match_each_named_seat() {
    crate::test_fixture::on_game_stack(recorded_client_clicks);
}

fn recorded_client_clicks() {
    let Some((retail, _)) = crate::rules::retail_ini_fixture::retail_assets() else {
        return;
    };
    let corpus: serde_json::Value =
        serde_json::from_str(include_str!("seat_interface_parity_corpus.json")).unwrap();
    let objects: serde_json::Value =
        serde_json::from_str(include_str!("seat_interface_parity_objects.json")).unwrap();
    let mut replay: ReplayLog = serde_json::from_value(corpus["replay"].clone()).unwrap();
    // This is a captured LAN prefix, not a completed standalone replay.
    // Rebuild its recorded launch, then play its original diagnostic frames.
    let startup = replay.startup.take().expect("recorded launch");
    let mut scene =
        crate::headless_scenario::load_replay_start(&retail, &replay.header.map_name, &startup)
            .unwrap();
    scene.runtime.simulation.prepare_for_play();
    ReplayRunner::run_runtime(
        &mut scene.runtime,
        &replay,
        crate::headless_scenario::SIM_TICK_MS,
    )
    .unwrap();
    let owner = scene.runtime.simulation.session().current_house().unwrap();
    let other = scene
        .runtime
        .simulation
        .houses()
        .order()
        .iter()
        .copied()
        .find(|&house| {
            house != owner
                && scene
                    .runtime
                    .simulation
                    .houses()
                    .get(&house)
                    .is_some_and(|state| state.is_human())
        })
        .expect("recorded opponent");
    let rules = &scene.runtime.resources.rules;
    let locks = FormationLocks::default();
    for named in [false, true] {
        if named {
            scene
                .runtime
                .simulation
                .session_mut_for_test()
                .set_current_house_for_test(Some(other));
        }
        let sim = &scene.runtime.simulation;
        let control = if named {
            ControlProjection::for_seat(sim.session(), sim.houses(), owner, None).unwrap()
        } else {
            sim.control_projection()
        };
        for row in corpus["cases"]
            .as_array()
            .unwrap()
            .iter()
            .chain(objects.as_array().unwrap())
        {
            let actor = row["actor"].as_u64().unwrap();
            let entity = sim.entities().get(actor).expect("recorded actor");
            assert_eq!(
                sim.interner().resolve(entity.type_ref()),
                row["actor_type"].as_str().unwrap()
            );
            let selected: Vec<u64> = serde_json::from_value(row["selected"].clone()).unwrap();
            let cell: (u16, u16) =
                serde_json::from_value(row.get("clicked_cell").unwrap_or(&row["ground"]).clone())
                    .unwrap();
            let order_mode = if row["attack_move"].as_bool().unwrap() {
                OrderMode::AttackMove
            } else {
                OrderMode::Move
            };
            let full_visibility = row["full_visibility"].as_bool().unwrap_or(false);
            let object = row["requested_target"].as_u64().map(|id| {
                crate::sim::seat_cursor::hover_object_by_id(sim, id, owner)
                    .expect("recorded hover target")
            });
            let result = resolve_click(
                sim,
                rules,
                &control,
                &selected,
                ClickTarget {
                    cell,
                    object,
                    cell_visible: full_visibility,
                },
                ClickModifiers {
                    ctrl: row["ctrl"].as_bool().unwrap(),
                    shift: row["shift"].as_bool().unwrap(),
                    alt: row["alt"].as_bool().unwrap(),
                },
                ClickMode::Tactical {
                    owner,
                    order_mode,
                    planning: false,
                    formation_locks: &locks,
                    select_friendly_clicks: true,
                    full_visibility,
                },
            );
            let expected: Vec<CommandEnvelope> = row["orders"]
                .as_array()
                .unwrap()
                .first()
                .map(|orders| serde_json::from_value(orders.clone()).unwrap())
                .unwrap_or_default();
            let expected: Vec<_> = expected.into_iter().map(|order| order.payload).collect();
            assert_eq!(result.commands, expected, "{} named={named}", row["name"]);
            if let Some(release) = row
                .get("release")
                .and_then(|r| r.as_array())
                .and_then(|r| r.first())
            {
                let actual = if result.pick {
                    "Pick"
                } else if result.release == LeftRelease::Select {
                    "Select"
                } else {
                    "Consumed"
                };
                assert_eq!(
                    actual,
                    release.as_str().unwrap(),
                    "{} named={named}",
                    row["name"]
                );
            }
        }
    }
}

/// Selection policy recorded from the origin/main client over the same LAN
/// world: point, Shift add/remove, band (including an empty box), type select,
/// Next/Previous wrap, combatants, health and veterancy. Each case's expected
/// list is the ordered `Command::Select` the client's ledger would send.
///
/// Refactor-parity fixtures, not native goldens: they pin the pre-move
/// client's output so the move is shown unchanged, and make no claim about
/// gamemd. Native behavior rests on the addresses cited beside the code.
#[test]
fn recorded_client_selection_matches_each_named_seat() {
    crate::test_fixture::on_game_stack(recorded_client_selection);
}

fn recorded_client_selection() {
    let Some((retail, _)) = crate::rules::retail_ini_fixture::retail_assets() else {
        return;
    };
    let corpus: serde_json::Value =
        serde_json::from_str(include_str!("seat_selection_parity_corpus.json")).unwrap();
    let mut replay: crate::sim::replay::ReplayLog =
        serde_json::from_value(corpus["replay"].clone()).unwrap();
    let startup = replay.startup.take().expect("recorded launch");
    let mut scene =
        crate::headless_scenario::load_replay_start(&retail, &replay.header.map_name, &startup)
            .unwrap();
    scene.runtime.simulation.prepare_for_play();
    crate::sim::replay::ReplayRunner::run_runtime(
        &mut scene.runtime,
        &replay,
        crate::headless_scenario::SIM_TICK_MS,
    )
    .unwrap();
    let owner = scene.runtime.simulation.session().current_house().unwrap();
    let other = scene
        .runtime
        .simulation
        .houses()
        .order()
        .iter()
        .copied()
        .find(|&house| {
            house != owner
                && scene
                    .runtime
                    .simulation
                    .houses()
                    .get(&house)
                    .is_some_and(|state| state.is_human())
        })
        .expect("recorded opponent");
    let rules = &scene.runtime.resources.rules;
    for named in [false, true] {
        if named {
            scene
                .runtime
                .simulation
                .session_mut_for_test()
                .set_current_house_for_test(Some(other));
        }
        let sim = &scene.runtime.simulation;
        let control = if named {
            ControlProjection::for_seat(sim.session(), sim.houses(), owner, None).unwrap()
        } else {
            sim.control_projection()
        };
        let owner_name = sim.interner().resolve(owner);
        let seat_world = crate::sim::seat_pick::SeatWorld::new(sim, Some(rules), control.clone());
        let screen_order: Vec<u64> = sim
            .display_draw_order(Some(rules))
            .into_iter()
            .map(|(_, id)| id)
            .filter(|id| sim.entities().get(*id).is_some())
            .collect();
        let map_order = crate::sim::seat_selection::map_entity_creation_order(sim.entities());
        let playfield = sim.playfield_bounds().is_some();
        for row in corpus["cases"].as_array().unwrap() {
            let input = &row["input"];
            let selected: Vec<u64> =
                serde_json::from_value(row["input"]["selected"].clone()).unwrap_or_default();
            let mutation = match input["kind"].as_str().unwrap() {
                "point" => {
                    crate::sim::seat_selection::compute_click_selection_snapshot_with_playfield(
                        seat_world,
                        &screen_order,
                        &selected,
                        Some(sim.fog()),
                        Some(owner_name),
                        input["x"].as_f64().unwrap() as f32,
                        input["y"].as_f64().unwrap() as f32,
                        input["shift"].as_bool().unwrap_or(false),
                        Some(rules),
                        Some(sim.interner()),
                        playfield,
                        sim.resolved_terrain(),
                    )
                    .unwrap_or_default()
                }
                "band" => {
                    crate::sim::seat_selection::compute_box_selection_snapshot_with_playfield(
                        seat_world,
                        &screen_order,
                        &screen_order,
                        &selected,
                        Some((sim.fog(), sim.house_alliances().as_map())),
                        Some(owner_name),
                        input["min_x"].as_f64().unwrap() as f32,
                        input["min_y"].as_f64().unwrap() as f32,
                        input["max_x"].as_f64().unwrap() as f32,
                        input["max_y"].as_f64().unwrap() as f32,
                        input["shift"].as_bool().unwrap_or(false),
                        Some(rules),
                        Some(sim.houses()),
                        Some(sim.interner()),
                        playfield,
                    )
                    .unwrap_or_default()
                }
                "type" => {
                    crate::sim::seat_selection::compute_type_select_tap_with_playfield(
                        seat_world,
                        &screen_order,
                        &map_order,
                        &selected,
                        Some((sim.fog(), sim.house_alliances().as_map())),
                        Some(owner_name),
                        Some(rules),
                        Some(sim.interner()),
                        input["across_map"].as_bool().unwrap_or(false),
                        playfield,
                    )
                    .mutation
                }
                "next" | "previous" => {
                    let direction = if input["kind"] == "next" {
                        crate::sim::seat_selection::ObjectDirection::Next
                    } else {
                        crate::sim::seat_selection::ObjectDirection::Previous
                    };
                    let next = crate::sim::seat_selection::next_object(
                        sim,
                        owner,
                        Some(rules),
                        &control,
                        selected.first().copied(),
                        direction,
                    );
                    crate::sim::seat_selection::SelectionMutation {
                        clear: true,
                        select: next.into_iter().collect(),
                        ..Default::default()
                    }
                }
                "combatants" => {
                    crate::sim::seat_selection::combatant_selection(
                        sim,
                        rules,
                        &control,
                        &screen_order,
                        &map_order,
                        &selected,
                        true,
                        false,
                    )
                    .mutation
                }
                "health" | "veterancy" => {
                    let kind = if input["kind"] == "health" {
                        crate::sim::seat_selection::CategoryNavigationKind::Health
                    } else {
                        crate::sim::seat_selection::CategoryNavigationKind::Veterancy
                    };
                    let mut navigation = crate::sim::seat_selection::CategoryNavigation::default();
                    crate::sim::seat_selection::category_selection(
                        sim,
                        rules,
                        &control,
                        &mut navigation,
                        kind,
                        false,
                        &screen_order,
                        selected.clone(),
                        true,
                    )
                    .expect("navigation admitted")
                    .mutation
                }
                other => panic!("unknown case {other}"),
            };
            let effects = crate::sim::seat_selection::resolve_selection_mutation_for(
                sim,
                Some(rules),
                selected,
                None,
                false,
                false,
                Some(owner),
                Some(&control),
                &mutation,
            );
            let expected_ids: Vec<u64> =
                serde_json::from_value(row["expected"]["entity_ids"].clone()).unwrap();
            assert_eq!(
                effects.ordered, expected_ids,
                "{} named={named}",
                row["name"]
            );
            assert_eq!(
                !mutation.clear,
                row["expected"]["additive"].as_bool().unwrap(),
                "{} named={named}",
                row["name"]
            );
        }
    }
}

/// Control-group policy recorded from the pre-cutover client over the same LAN
/// world: the four bindings, two-modifier chords, the double-tap window, the
/// command bar's Team buttons and the selection each recall/centre/add
/// produces. Every case was recorded with the owner as the current House and
/// runs here twice: as the native viewer and as a named seat (the client set
/// to another House, with the owner's `ControlProjection`). A decision that
/// read the session's current House would fail the mixed-owner cases.
///
/// Refactor-parity fixtures, not native goldens: they pin the pre-move
/// client's output so the move is shown unchanged, and make no claim about
/// gamemd. Native behavior rests on the addresses cited beside the code.
#[test]
fn recorded_client_control_groups_match_each_named_seat() {
    crate::test_fixture::on_game_stack(recorded_client_control_groups);
}

fn recorded_client_control_groups() {
    use crate::sim::seat_control_groups::{
        self, GroupModifiers, GroupPressAction, command_bar_team_press_action,
    };
    use std::time::Duration;

    let Some((retail, _)) = crate::rules::retail_ini_fixture::retail_assets() else {
        return;
    };
    let corpus: serde_json::Value =
        serde_json::from_str(include_str!("seat_control_group_parity_corpus.json")).unwrap();
    let mut replay: crate::sim::replay::ReplayLog =
        serde_json::from_value(corpus["replay"].clone()).unwrap();
    let startup = replay.startup.take().expect("recorded launch");
    let mut scene =
        crate::headless_scenario::load_replay_start(&retail, &replay.header.map_name, &startup)
            .unwrap();
    scene.runtime.simulation.prepare_for_play();
    crate::sim::replay::ReplayRunner::run_runtime(
        &mut scene.runtime,
        &replay,
        crate::headless_scenario::SIM_TICK_MS,
    )
    .unwrap();
    let owner = scene.runtime.simulation.session().current_house().unwrap();
    let other = scene
        .runtime
        .simulation
        .houses()
        .order()
        .iter()
        .copied()
        .find(|&house| {
            house != owner
                && scene
                    .runtime
                    .simulation
                    .houses()
                    .get(&house)
                    .is_some_and(|state| state.is_human())
        })
        .expect("recorded opponent");
    let action_by_name = |name: &str| match name {
        "Assign" => GroupPressAction::Assign,
        "AddToSelection" => GroupPressAction::AddToSelection,
        "Center" => GroupPressAction::Center,
        "Recall" => GroupPressAction::Recall,
        other => panic!("unknown recorded action {other}"),
    };
    for named in [false, true] {
        if named {
            scene
                .runtime
                .simulation
                .session_mut_for_test()
                .set_current_house_for_test(Some(other));
        }
        let sim = &scene.runtime.simulation;
        let control = if named {
            ControlProjection::for_seat(sim.session(), sim.houses(), owner, None).unwrap()
        } else {
            sim.control_projection()
        };
        for case in corpus["cases"].as_array().unwrap() {
            let group: Vec<u64> = serde_json::from_value(case["group"].clone()).unwrap();
            let selected: Vec<u64> = serde_json::from_value(case["selected"].clone()).unwrap();
            let modifiers = GroupModifiers {
                shift: case["modifiers"]["shift"].as_bool().unwrap(),
                ctrl: case["modifiers"]["ctrl"].as_bool().unwrap(),
                alt: case["modifiers"]["alt"].as_bool().unwrap(),
            };
            let slot = case["slot"].as_u64().unwrap() as usize;
            let last_press = case["last_press"].as_object().map(|last| {
                (
                    last["slot"].as_u64().unwrap() as usize,
                    Duration::from_millis(last["elapsed_ms"].as_u64().unwrap()),
                )
            });
            let action = if case["command_bar"].as_bool().unwrap() {
                Some(command_bar_team_press_action(
                    &seat_control_groups::team_walk_members(sim, &control, &group),
                    &seat_control_groups::team_walk_members(sim, &control, &selected),
                ))
            } else {
                seat_control_groups::control_group_action_for_input(
                    sim, &control, modifiers, slot, &group, &selected, last_press,
                )
            };
            assert_eq!(
                action,
                case["expected"]["action"].as_str().map(action_by_name),
                "{} named={named}",
                case["name"]
            );
            let selection = action.and_then(|action| {
                seat_control_groups::team_selection(sim, &control, action, &group, &selected)
            });
            match case["expected"]["team_selection"].as_object() {
                Some(expected) => {
                    let selection = selection
                        .unwrap_or_else(|| panic!("{} has a team selection", case["name"]));
                    let clear = expected["clear"].as_bool().unwrap();
                    let expected_select: Vec<u64> =
                        serde_json::from_value(expected["select"].clone()).unwrap();
                    assert_eq!(selection.clear, clear, "{} named={named}", case["name"]);
                    assert_eq!(
                        selection.select, expected_select,
                        "{} named={named}",
                        case["name"]
                    );
                }
                None => assert!(
                    selection.is_none(),
                    "{} has no team selection",
                    case["name"]
                ),
            }
        }
    }
}

/// Order-mode and Planning Mode state-machine parity: cases recorded from the
/// pre-move client's Display setters and `PlanningInputState` transitions.
/// Refactor-parity fixtures, not native goldens (see the corpus note).
#[test]
fn recorded_client_order_modes_match_the_core_owner() {
    recorded_client_order_modes();
}

fn recorded_client_order_modes() {
    use crate::sim::seat_order_modes::{BeaconModeRequest, SeatOrderModes, SelectionMode};
    use crate::sim::seat_planning::SeatPlanningMode;

    let corpus: serde_json::Value =
        serde_json::from_str(include_str!("seat_order_mode_parity_corpus.json")).unwrap();
    let mut modes_for = |v: &serde_json::Value| {
        SeatOrderModes::from_bytes(
            v["repair"].as_bool().unwrap(),
            v["sell"].as_bool().unwrap(),
            v["power"].as_bool().unwrap(),
            v["beacon"].as_bool().unwrap(),
        )
    };
    let bytes = |m: SeatOrderModes| [m.repair(), m.sell(), m.power(), m.beacon()];
    for case in corpus["order_modes"].as_array().unwrap() {
        let mut modes = modes_for(&case["start"]);
        let action = &case["action"];
        let before = bytes(modes);
        let changed = match action["kind"].as_str().unwrap() {
            "selection" => {
                let mode = match action["mode"].as_str().unwrap() {
                    "Repair" => SelectionMode::Repair,
                    "Sell" => SelectionMode::Sell,
                    other => panic!("unknown mode {other}"),
                };
                modes.toggle_selection_mode(
                    mode,
                    action["placement_armed"].as_bool().unwrap(),
                    action["owned_buildings"].as_i64().unwrap() as i32,
                )
            }
            "power" => modes.set_power_mode(
                action["toggle"].as_bool().unwrap(),
                action["placement_armed"].as_bool().unwrap(),
                action["owned_buildings"].as_i64().unwrap() as i32,
            ),
            "beacon" => {
                let request = match action["request"].as_str().unwrap() {
                    "Toggle" => BeaconModeRequest::Toggle,
                    "Off" => BeaconModeRequest::Off,
                    other => panic!("unknown beacon request {other}"),
                };
                modes
                    .set_beacon_mode(
                        request,
                        action["placement_armed"].as_bool().unwrap(),
                        action["can_place"].as_bool().unwrap(),
                    )
                    .is_some()
            }
            "disable_cursor" => {
                modes.disable_cursor_modes();
                bytes(modes) != before
            }
            "disable_selection" => {
                modes.disable_selection_modes(action["placement_armed"].as_bool().unwrap());
                bytes(modes) != before
            }
            other => panic!("unknown order-mode action {other}"),
        };
        assert_eq!(
            changed,
            case["changed"].as_bool().unwrap(),
            "{} changed",
            case["name"]
        );
        let expected = modes_for(&case["expected"]);
        assert_eq!(bytes(modes), bytes(expected), "{} bytes", case["name"]);
    }

    let mut planning_for = |v: &serde_json::Value| {
        let mut planning = SeatPlanningMode::default();
        if v["active"].as_bool().unwrap() {
            planning.set_active(true);
        }
        if let Some(node) = v["highlight"].as_u64() {
            planning.retain_clicked_node(node);
        }
        if let Some(help) = v["help"].as_array() {
            for (index, count) in help.iter().enumerate() {
                for _ in 0..count.as_i64().unwrap() {
                    planning.admit_help(index, i32::MAX);
                }
            }
        }
        planning
    };
    for case in corpus["planning"].as_array().unwrap() {
        let mut planning = planning_for(&case["start"]);
        let action = &case["action"];
        let mut message = None;
        let changed = match action["kind"].as_str().unwrap() {
            "set_active" => planning.set_active(action["active"].as_bool().unwrap()),
            "retain" => {
                message = planning.retain_clicked_node(action["node"].as_u64().unwrap());
                true
            }
            "node_deleted" => {
                planning.node_deleted(action["node"].as_u64().unwrap(), action["next"].as_u64());
                true
            }
            "right_release" => {
                let point = [
                    action["point"][0].as_i64().unwrap() as i32,
                    action["point"][1].as_i64().unwrap() as i32,
                ];
                planning.right_press(
                    None,
                    true,
                    [
                        action["press"][0].as_i64().unwrap() as i32,
                        action["press"][1].as_i64().unwrap() as i32,
                    ],
                );
                planning.right_release(action["empty"].as_bool().unwrap(), point);
                true
            }
            "intro" => {
                message = planning.intro(
                    action["button"].as_bool().unwrap(),
                    action["press"].as_bool().unwrap(),
                );
                true
            }
            other => panic!("unknown planning action {other}"),
        };
        let expected = planning_for(&case["expected"]);
        let _ = changed;
        assert_eq!(
            planning.active(),
            expected.active(),
            "{} active",
            case["name"]
        );
        assert_eq!(
            planning.highlighted_node(),
            expected.highlighted_node(),
            "{} highlight",
            case["name"]
        );
        if let Some(expected_message) = case["expected"].get("message") {
            assert_eq!(
                message,
                expected_message.as_str(),
                "{} message",
                case["name"]
            );
        }
    }
}

/// RFC 0002 phase 5 acceptance: `seat_interface_parity` as one suite over
/// every extracted part. Each part's own runner reads the corpus recorded
/// from the pre-move client over the retained LAN world (click, selection,
/// control groups, order modes/planning), or the part's own refactor-parity
/// fixture (camera, sidebar, radar), for the native viewer and a named seat
/// where the corpus carries both. No new goldens: this entry point only runs
/// what the per-part tests already run.
#[test]
fn seat_interface_parity() {
    crate::test_fixture::on_game_stack(|| {
        recorded_client_clicks();
        recorded_client_selection();
        recorded_client_control_groups();
        recorded_client_order_modes();
        crate::sim::seat_camera::parity_corpus();
        crate::sim::seat_sidebar::parity_corpus();
        crate::sim::seat_radar::geometry::parity_corpus();
        crate::sim::seat_radar::events::parity_corpus();
        crate::sim::seat_radar::visibility::parity_corpus();
    });
}
