//! Ordered tactical commands recorded from the pre-cutover windowed client.
//!
//! Capture: an origin/main fast client, `--shell-capture lan-live-host --width
//! 800 --height 600 --cursor-x 400 --cursor-y 300 --lan-bind 127.0.0.1:32160
//! --lan-peer 127.0.0.1:32170 --lan-isolation-seed 73 --lan-map XMP03T4.MAP`,
//! paired with lan-live-guest. A temporary capture hook recorded each real mouse
//! release's ordered `finish_order` batch before native-record encoding. The
//! retained replay prefix reconstructs the unmodified map at those releases.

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
            ControlProjection::for_seat(sim.session(), sim.houses(), owner, Some(0)).unwrap()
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
