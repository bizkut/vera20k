//! The ChronoPlacement anims the local client hides while its selected Super
//! (`0x008809A0`) is not the Chrono Warp.
//!
//! The selection itself and its writers (the sidebar's `SelectClass::Action`,
//! building placement `0x004FB8A9`, `SuperClass::Launch`'s tails, the
//! revoke/suspend pass and DisplayClass's own field `+0x11B8`) are the seat
//! interface's ([`crate::sim::seat_targeting::SeatTargeting`]). The map click
//! that fires a Super only queues its event (`DisplayClass::BandBox_LeftUp @
//! 0x004AB9B0`), so the selection stays until Launch's tail.

use std::collections::BTreeSet;

use crate::audio::events::{GameSoundEvent, SoundEventQueue};
use crate::sim::anim_class::AnimId;
use crate::sim::world::Simulation;

/// The client's hiding of a Super's ChronoPlacement anim: case 3 hides
/// another house's at once and hard-stops its sound (`0x006CC485..
/// 0x006CC4A0`, `VocHandle::StopAndClear @ 0x00405D40`), and every
/// SuperClass::AI hides a held anim while the selection is not the Chrono
/// Warp and ends its sound (`0x006CBCD4..0x006CBCF9`, `VocHandle::End @
/// 0x00405FD0`: the loop stops repeating and plays its decay sample). Case 3
/// returns before its stop when the launcher is the player (`0x006CC46C`),
/// so the player's own loop only ever ends the second way. The byte
/// (AnimClass `+0x19D`) has no other writer for this anim, so a hidden one
/// stays hidden after its Super lets it go. `hidden` keeps the client's
/// bytes; anims that are gone leave it.
pub(super) fn hide_placement_anims(
    hidden: &mut BTreeSet<AnimId>,
    sim: &Simulation,
    chrono_warp_selected: bool,
    local_owner_name: Option<&str>,
    output: &mut SoundEventQueue,
) {
    hidden.retain(|anim| sim.anim(*anim).is_some());
    for (owner, anim) in sim.super_placement_anims() {
        let local = local_owner_name
            .is_some_and(|local| local.eq_ignore_ascii_case(sim.interner().resolve(owner)));
        if (local && chrono_warp_selected) || !hidden.insert(anim) {
            continue;
        }
        output.push(if local {
            GameSoundEvent::AnimationDetached { anim_id: anim }
        } else {
            GameSoundEvent::AnimationStopped {
                anim_id: anim,
                stop_sound_id: None,
                source: None,
            }
        });
    }
}

#[cfg(all(test, tests_app_match))]
mod tests {
    use super::*;
    use crate::rules::ruleset::RuleSet;
    use crate::sim::seat_targeting::{SeatTargeting, TargetingMode, chrono_warp_selected};
    use crate::sim::superweapon::chronosphere_tests::{
        SOURCE, charge_chronosphere, click, retail_world, step,
    };
    use crate::sim::world::SimSoundEvent;

    /// The selection writes of `local`'s Supers through the seat interface's
    /// owner ([`SeatTargeting::follow_super_weapon_events`]).
    fn follow_selection_writes(
        targeting: &mut Option<TargetingMode>,
        events: &[SimSoundEvent],
        sim: &Simulation,
        rules: &RuleSet,
        local: Option<&str>,
    ) {
        let Some(house) = local.and_then(|name| sim.interner().get(name)) else {
            return;
        };
        let mut owner = SeatTargeting::restored(targeting.take());
        owner.follow_super_weapon_events(events, sim, rules, house);
        *targeting = owner.mode().cloned();
    }

    fn warp_selected() -> Option<TargetingMode> {
        Some(TargetingMode::SuperWeapon("ChronoWarpSpecial".to_string()))
    }

    /// Case 3 selects the Chrono Warp for its player (`0x006CC46E`), case 4
    /// clears the selection (`0x006CCD1C`); another house's launches leave
    /// the local selection alone.
    #[test]
    fn the_local_chronosphere_launches_move_the_selection() {
        let Some((rules, mut sim, local)) = retail_world() else {
            return;
        };
        let remote = sim.intern("Russians");
        let sphere = sim.intern("ChronoSphereSpecial");
        let warp = sim.intern("ChronoWarpSpecial");
        let launched = |owner, sw_type| SimSoundEvent::SuperWeaponLaunched {
            owner,
            sw_type,
            world: crate::sim::components::DriveCoord::cell(21, 21, 0).into(),
        };
        let mut targeting = None;
        follow_selection_writes(
            &mut targeting,
            &[launched(remote, sphere)],
            &sim,
            &rules,
            Some("Americans"),
        );
        assert_eq!(targeting, None);
        follow_selection_writes(
            &mut targeting,
            &[launched(local, sphere)],
            &sim,
            &rules,
            Some("Americans"),
        );
        assert_eq!(targeting, warp_selected());
        assert!(chrono_warp_selected(targeting.as_ref(), &rules));
        follow_selection_writes(
            &mut targeting,
            &[launched(remote, warp)],
            &sim,
            &rules,
            Some("Americans"),
        );
        assert_eq!(targeting, warp_selected());
        follow_selection_writes(
            &mut targeting,
            &[launched(local, warp)],
            &sim,
            &rules,
            Some("Americans"),
        );
        assert_eq!(targeting, None);
        // A building placement is not a Super selection: case 4 keeps it.
        // Supplied input prior only; this test does not construct a factory.
        let mut input = crate::app::input::state::MatchInputState::new(Default::default());
        assert!(input.targeting.begin_building_placement(
            "GAPOWR",
            7,
            crate::sim::intern::InternedId::from_index(0)
        ));
        let mut placing = input.targeting.mode().cloned();
        follow_selection_writes(
            &mut placing,
            &[launched(local, warp)],
            &sim,
            &rules,
            Some("Americans"),
        );
        assert!(placing.is_some());
    }

    /// Case 7 clears the local player's Super selection (`0x006CCE41`);
    /// another house's Dominator leaves it.
    #[test]
    fn the_local_dominator_launch_clears_the_selection() {
        let Some((rules, mut sim, local)) = retail_world() else {
            return;
        };
        let remote = sim.intern("Russians");
        let dominator = sim.intern("PsychicDominatorSpecial");
        let launched = |owner| SimSoundEvent::SuperWeaponLaunched {
            owner,
            sw_type: dominator,
            world: crate::sim::components::DriveCoord::cell(21, 21, 0).into(),
        };
        let selected = || {
            Some(TargetingMode::SuperWeapon(
                "PsychicDominatorSpecial".to_string(),
            ))
        };
        let mut targeting = selected();
        follow_selection_writes(
            &mut targeting,
            &[launched(remote)],
            &sim,
            &rules,
            Some("Americans"),
        );
        assert_eq!(targeting, selected());
        follow_selection_writes(
            &mut targeting,
            &[launched(local)],
            &sim,
            &rules,
            Some("Americans"),
        );
        assert_eq!(targeting, None);
    }

    /// The local targeting writes of stock Launch cases 0, 1, 9 and 11
    /// against their captured selection at return. The charged nuclear tail
    /// runs independently of the availability of a silo (6CDD44, 6CDE16).
    #[test]
    fn the_local_launch_tails_of_cases_0_1_9_and_11_clear_the_selection() {
        let Some((rules, mut sim, local)) = retail_world() else {
            return;
        };
        let remote = sim.intern("Russians");
        let selected = || Some(TargetingMode::SuperWeapon("NukeSpecial".to_string()));
        let oracle: serde_json::Value =
            serde_json::from_str(crate::test_fixture::text("tools/superweapon_oracle.json"))
                .unwrap();
        let ares = rules.ares_form();
        for (section, name, redirected) in [
            // When the Rules were read the Ares way (`RuleSet::ares_form`),
            // Ares clears only the fired type's selection for its redirected
            // Nuke and Genetic Mutator (SWTypeExt::Launch 10033201).
            ("nuke_launch", "NukeSpecial", true),
            ("iron_curtain_launch", "IronCurtainSpecial", false),
            ("genetic_launch", "GeneticConverterSpecial", true),
            ("psychic_launch", "PsychicRevealSpecial", false),
        ] {
            if ares && redirected {
                continue;
            }
            let sw_type = sim.intern(name);
            let rows = oracle[section].as_array().unwrap();
            assert!(rows.len() > 10);
            for row in rows {
                let owner = if row["player"] == true { local } else { remote };
                let events = (row["charged"] == true).then(|| {
                    if section == "nuke_launch" {
                        SimSoundEvent::NuclearLaunchFinished { owner, sw_type }
                    } else {
                        SimSoundEvent::SuperWeaponLaunched {
                            owner,
                            sw_type,
                            world: crate::sim::components::DriveCoord::cell(40, 40, 0).into(),
                        }
                    }
                });
                let mut targeting = selected();
                follow_selection_writes(
                    &mut targeting,
                    events.as_slice(),
                    &sim,
                    &rules,
                    Some("Americans"),
                );
                let native = if row["selected_super"] == -1 {
                    None
                } else {
                    assert_eq!(row["selected_super"], 9, "{row}");
                    selected()
                };
                assert_eq!(targeting, native, "{section} {row}");
            }
        }
    }

    /// Cases 5, 6 and 8 clear the local player's Super selection on their
    /// shared tail (`0x006CD50F`, `0x006CD6F8`), whichever Super is selected;
    /// another house's launch leaves it. `tools/superweapon_oracle.json`
    /// `spy_plane_launch` runs case 8: each charged row of the player's ends
    /// with the selection at -1 and every other row leaves it, and VERA's
    /// launch reports every charged row once (`spy_plane_tests`).
    #[test]
    fn the_local_paradrop_and_spy_plane_launches_clear_the_selection() {
        let Some((rules, mut sim, local)) = retail_world() else {
            return;
        };
        let remote = sim.intern("Russians");
        let launched = |owner, sw_type| SimSoundEvent::SuperWeaponLaunched {
            owner,
            sw_type,
            world: crate::sim::components::DriveCoord::cell(21, 21, 0).into(),
        };
        let selected = || Some(TargetingMode::SuperWeapon("NukeSpecial".to_string()));
        let oracle: serde_json::Value =
            serde_json::from_str(crate::test_fixture::text("tools/superweapon_oracle.json"))
                .unwrap();
        let rows = oracle["spy_plane_launch"].as_array().unwrap();
        assert!(rows.len() > 10);
        let spy_plane = sim.intern("SpyPlaneSpecial");
        for row in rows {
            let owner = if row["player"] == true { local } else { remote };
            // ClickFire admits only a charged Super: no launch, no report.
            let events = if row["charged"] == true {
                vec![launched(owner, spy_plane)]
            } else {
                Vec::new()
            };
            let mut targeting = selected();
            follow_selection_writes(&mut targeting, &events, &sim, &rules, Some("Americans"));
            let expected = if row["selected_super"] == -1 {
                None
            } else {
                assert_eq!(row["selected_super"], 9, "{row}");
                selected()
            };
            assert_eq!(targeting, expected, "{row}");
        }
        for name in ["ParaDropSpecial", "AmericanParaDropSpecial"] {
            let sw_type = sim.intern(name);
            let mut targeting = selected();
            follow_selection_writes(
                &mut targeting,
                &[launched(remote, sw_type)],
                &sim,
                &rules,
                Some("Americans"),
            );
            assert_eq!(targeting, selected(), "{name}");
            follow_selection_writes(
                &mut targeting,
                &[launched(local, sw_type)],
                &sim,
                &rules,
                Some("Americans"),
            );
            assert_eq!(targeting, None, "{name}");
        }
    }

    /// The revoke/suspend pass drops the player's selection when the selected
    /// Super's hold changes or it is lost (`0x0050B181..0x0050B190`); another
    /// Super's or another house's report leaves it.
    #[test]
    fn the_selected_supers_hold_change_or_loss_drops_the_selection() {
        let Some((rules, mut sim, local)) = retail_world() else {
            return;
        };
        let remote = sim.intern("Russians");
        let sphere = sim.intern("ChronoSphereSpecial");
        let warp = sim.intern("ChronoWarpSpecial");
        let changed = |owner, sw_type| SimSoundEvent::SuperWeaponStatusChanged { owner, sw_type };
        let mut targeting = warp_selected();
        follow_selection_writes(
            &mut targeting,
            &[changed(local, sphere), changed(remote, warp)],
            &sim,
            &rules,
            Some("Americans"),
        );
        assert_eq!(targeting, warp_selected());
        follow_selection_writes(
            &mut targeting,
            &[changed(local, warp)],
            &sim,
            &rules,
            Some("Americans"),
        );
        assert_eq!(targeting, None);
    }

    /// The local player's ChronoPlacement anim shows while the Chrono Warp is
    /// selected and hides, with one sound stop, once it is not
    /// (`0x006CBCD4..0x006CBCF9`); another house's hides at once
    /// (`0x006CC485..0x006CC4A0`); a gone anim leaves the set.
    #[test]
    fn placement_anims_hide_off_the_chrono_warp_selection() {
        let Some((rules, mut sim, americans)) = retail_world() else {
            return;
        };
        charge_chronosphere(&mut sim, americans);
        click(&mut sim, &rules, americans, "ChronoSphereSpecial", SOURCE);
        let anims = sim.super_placement_anims();
        assert_eq!(anims.len(), 1);
        let own = anims[0].1;

        let mut hidden = BTreeSet::new();
        let mut output = SoundEventQueue::new();
        hide_placement_anims(&mut hidden, &sim, true, Some("Americans"), &mut output);
        assert!(hidden.is_empty());
        assert!(output.drain().is_empty());

        hide_placement_anims(&mut hidden, &sim, false, Some("Americans"), &mut output);
        hide_placement_anims(&mut hidden, &sim, false, Some("Americans"), &mut output);
        assert_eq!(hidden, BTreeSet::from([own]));
        // SuperClass::AI ends the player's own loop (`0x006CBCF9`, End
        // `0x00405FD0`): ChronosphereSelect plays out its decay sample.
        let ends = output.drain();
        assert!(
            matches!(
                ends.as_slice(),
                [GameSoundEvent::AnimationDetached { anim_id }] if *anim_id == own
            ),
            "{ends:?}"
        );

        // Seen from the Russians' client the anim is another house's, and
        // Launch case 3 hard-stops its loop (`0x006CC4A0`, `0x00405D40`).
        let mut theirs = BTreeSet::new();
        hide_placement_anims(&mut theirs, &sim, true, Some("Russians"), &mut output);
        assert_eq!(theirs, BTreeSet::from([own]));
        let stops = output.drain();
        assert!(
            matches!(
                stops.as_slice(),
                [GameSoundEvent::AnimationStopped { anim_id, .. }] if *anim_id == own
            ),
            "{stops:?}"
        );

        // Released by the warp, the anim plays out and leaves.
        click(&mut sim, &rules, americans, "ChronoWarpSpecial", (40, 40));
        for _ in 0..200 {
            if sim.anim(own).is_none() {
                break;
            }
            step(&mut sim, &rules);
        }
        assert!(sim.anim(own).is_none());
        hide_placement_anims(&mut hidden, &sim, false, Some("Americans"), &mut output);
        assert!(hidden.is_empty());
    }

    /// The map click only queues its event (`0x004AB9B0`), so the selection
    /// holds until Launch's tail: the Chronosphere until case 3 selects the
    /// Chrono Warp, and that until case 4 clears it. The player's
    /// ChronoPlacement anim shows throughout, then plays out unhidden.
    #[test]
    fn the_selection_holds_from_the_click_to_the_launch_tail() {
        use crate::sim::command::{Command, CommandEnvelope};
        let Some((rules, mut sim, americans)) = retail_world() else {
            return;
        };
        charge_chronosphere(&mut sim, americans);
        let selected = |name: &str| Some(TargetingMode::SuperWeapon(name.to_string()));
        // A click whose event executes three frames on, as input delay does.
        let click = |sim: &mut Simulation, name: &str, (rx, ry): (u16, u16)| {
            let sw_type_id = sim.intern(name);
            sim.queue_command(CommandEnvelope::new(
                americans,
                sim.session().tick() + 3,
                Command::LaunchSuperWeapon {
                    sw_type_id,
                    target_rx: rx,
                    target_ry: ry,
                },
            ));
        };
        let mut targeting = selected("ChronoSphereSpecial");
        let mut hidden = BTreeSet::new();
        let mut output = SoundEventQueue::new();
        // The app's frame (`sim_tick`): the frame's events move the
        // selection, then the client hides its anims.
        let mut frame = |sim: &mut Simulation, targeting: &mut Option<TargetingMode>| {
            step(sim, &rules);
            let events = sim.take_sound_events_for_test();
            follow_selection_writes(targeting, &events, sim, &rules, Some("Americans"));
            let warp = chrono_warp_selected(targeting.as_ref(), &rules);
            hide_placement_anims(&mut hidden, sim, warp, Some("Americans"), &mut output);
        };

        click(&mut sim, "ChronoSphereSpecial", SOURCE);
        for _ in 0..2 {
            frame(&mut sim, &mut targeting);
            assert_eq!(targeting, selected("ChronoSphereSpecial"));
        }
        frame(&mut sim, &mut targeting);
        assert_eq!(targeting, warp_selected());
        let anims = sim.super_placement_anims();
        assert_eq!(anims.len(), 1);
        let own = anims[0].1;

        click(&mut sim, "ChronoWarpSpecial", (40, 40));
        for _ in 0..2 {
            frame(&mut sim, &mut targeting);
            assert_eq!(targeting, warp_selected());
        }
        frame(&mut sim, &mut targeting);
        assert_eq!(targeting, None);
        assert!(sim.super_placement_anims().is_empty());
        let mut frames = 0;
        while sim.anim(own).is_some() {
            frame(&mut sim, &mut targeting);
            frames += 1;
            assert!(frames < 200, "the anim never plays out");
        }
        assert!(frames > 1, "the anim plays out after the warp");
        assert!(hidden.is_empty());
        assert!(output.drain().is_empty());
    }
}
