//! Finishing a queued order: selection dispatch order, order voice and context-order filtering.

use super::context_order_receiver;
use crate::app::PlatformState;
use crate::app::diagnostics::state::DiagnosticsState;
use crate::app::frontend::state::FrontendState;
use crate::app::input::dispatch::selected_stable_ids_in_order;
use crate::app::match_runtime::sim_host::SimWrite;
use crate::app::match_runtime::state::MatchState;
use crate::app::persistence::PersistenceState;
use crate::app::process_assets::ProcessAssets;
use crate::app::renderer_state::RendererState;
use crate::audio::sfx::SfxPlayer;
use crate::sim::combat::TargetKind;
use crate::sim::command::{Command, CommandEnvelope};
pub(super) use crate::sim::seat_interface::{command_actor_id, restore_selection_dispatch_order};



/// INI voice key for the mission a command commits.
///
/// `TechnoClass::Player_Send_Command` dispatches the order-ack line by mission
/// number: Harvest, Attack, Move (shared with attack-move), Enter, Capture and
/// Unload each have their own slot, and every other mission falls to a default
/// branch that draws a random entry from the type's `VoiceSpecialAttack` list.
///
/// Capture has its **own** slot, and it is wired here now. The dispatcher at
/// `0x00708DC0` reads the type's `VoiceCapture=` (`TechnoTypeClass+0x55C`) and
/// queues it (`0x00708DE8 CALL [EDI+0x354]` = `TechnoClass::Queue_Voice @
/// 0x00708D90`); only when that slot is the `-1` sentinel (`0x00708DCB CMP
/// [EAX+0x55C],-1`) does it fall through to the Enter-voice method
/// (`0x00708DF5 CALL [EDX+0x358]` = `0x00709020`, which reads
/// `VoiceEnter=` at `+0x558` and itself falls through to `[+0x368]` when that
/// is absent). Every stock engineer ships `VoiceCapture=`, so before this arm
/// existed every engineer capture spoke the move line (Allied `EngAllMove`
/// instead of `EngAllAttackCommand`, Soviet `EngSovMove` instead of
/// `EngSovAttackCommand`; Yuri's two keys hold the same sound, so Yuri was
/// unaffected).
///
/// A building pack-up speaks at Selling stage0, so UndeployBuilding must not
/// queue a second input acknowledgement here.
///
/// The self-click halt is silent in retail as well: it builds a detonate event
/// directly instead of sending a mission, so the voice dispatch never runs.
pub(super) fn order_voice_key(command: &Command) -> Option<&'static str> {
    match command {
        Command::Move { .. } | Command::MoveToObject { .. } | Command::AttackMove { .. } => {
            Some("VoiceMove")
        }
        Command::Attack { .. } | Command::ForceAttackCell { .. } => Some("VoiceAttack"),
        Command::MegaMission {
            mission: crate::sim::mission::MissionType::Harvest,
            ..
        } => Some("VoiceHarvest"),
        Command::MegaMission {
            mission: crate::sim::mission::MissionType::Enter,
            ..
        } => Some("VoiceEnter"),
        // Eaten9 takes QueueMegaMission6FFD42's default voice branch.
        Command::MegaMission {
            mission: crate::sim::mission::MissionType::Eaten,
            ..
        } => Some("VoiceSpecialAttack"),
        Command::CaptureBuilding { .. }
        | Command::MegaMission {
            mission: crate::sim::mission::MissionType::Capture,
            ..
        } => Some("VoiceCapture"),
        // Sabotage and area guard have no dedicated slot, so retail takes the
        // default branch and speaks a VoiceSpecialAttack line.
        Command::PlantC4 { .. } | Command::Guard { .. } => Some("VoiceSpecialAttack"),
        // A self-click's deploy, unload or deploy-fire is the Unload mission
        // (`FootClass::ClickedAction_Object @ 0x004D74E0` actions 4/0x34/0x38;
        // `AircraftClass @ 0x00417BD0` action 4; a Building's garrison or
        // absorber arm `0x004434F2..0x00443562`), whose ClickedMission arm
        // speaks VoiceDeploy (vt+0x36C, `0x006FFD3A`). EjectBunker and the
        // factory primary toggle are not mapped.
        Command::DeployMcv { .. }
        | Command::ToggleInfantryDeploy { .. }
        | Command::UnloadPassengers { .. } => Some("VoiceDeploy"),
        _ => None,
    }
}


/// Play the single order-ack line for a batch of freshly queued orders.
///
/// Retail's dispatch loop clears the voice-enable flag at the end of *every*
/// iteration and restores it once after the loop, so exactly one object speaks —
/// the first entry of the selection array — and it speaks the line for the
/// mission *it* resolved, not an order-wide line. If that first object resolved
/// no order (its action mapped to a cursor-only code) nothing is spoken.
fn emit_resolved_order_voice(
    match_state: &mut MatchState,
    speaker_id: u64,
    queued: &[CommandEnvelope],
) {
    let Some(envelope) = queued
        .iter()
        .find(|env| command_actor_id(&env.payload) == Some(speaker_id))
    else {
        return;
    };
    let Some(voice_field) = order_voice_key(&envelope.payload) else {
        return;
    };
    //6FFCEA..6FFCEF passes the committed Attack argument to VoiceAttack,
    // before event encoding. A Move destination and the actor's old TarCom
    // are different owners; neither supplies this argument.
    let target = match &envelope.payload {
        Command::Attack { target_id, .. } => Some(TargetKind::Entity(*target_id)),
        Command::ForceAttackCell {
            target_rx,
            target_ry,
            ..
        } => Some(TargetKind::Cell(*target_rx, *target_ry)),
        _ => None,
    };
    emit_entity_order_voice(match_state, speaker_id, voice_field, target);
}

/// Play one entity's voice line for the given `Voice*` INI key.
///
/// The superseded app-layer order-voice helper always spoke the lowest-`stable_id` selected
/// entity; retail speaks the object that resolved the order, so order resolution
/// needs to name the speaker explicitly.
fn emit_entity_order_voice(
    match_state: &mut MatchState,
    speaker_id: u64,
    voice_field: &str,
    target: Option<TargetKind>,
) {
    if voice_field == "VoiceDeploy" {
        if let Some(runtime) = match_state.sim_runtime.write_sim(SimWrite::Command)
            && let Some(event) = crate::app::match_runtime::sound_dispatch::deploy_order_voice_event(
                &mut runtime.simulation,
                &runtime.resources.rules,
                speaker_id,
                match_state.input.selection_voice_enabled,
            )
        {
            match_state.match_audio.sound_events.push(event);
        }
        return;
    }
    if voice_field == "VoiceSpecialAttack" {
        if let Some(runtime) = match_state.sim_runtime.write_sim(SimWrite::Command)
            && let Some(event) =
                crate::app::match_runtime::sound_dispatch::default_order_voice_event(
                    &mut runtime.simulation,
                    &runtime.resources.rules,
                    speaker_id,
                    match_state.input.selection_voice_enabled,
                )
        {
            match_state.match_audio.sound_events.push(event);
        }
        return;
    }
    let Some(runtime) = match_state.sim_runtime.write_sim(SimWrite::Command) else {
        return;
    };
    let Some(id) = runtime.simulation.order_voice_request(
        &runtime.resources.rules,
        speaker_id,
        voice_field,
        target,
        match_state.input.selection_voice_enabled,
    ) else {
        return;
    };

    let event = if voice_field == "VoiceAttack" {
        crate::audio::events::GameSoundEvent::UnitAttackOrder {
            speaker_id,
            sound_id: runtime.resources.rules.sound_name(id),
        }
    } else {
        crate::audio::events::GameSoundEvent::UnitMoveOrder {
            speaker_id,
            sound_id: runtime.resources.rules.sound_name(id),
        }
    };
    match_state.match_audio.sound_events.push(event);
}

/// Commit a resolved context dispatch: one voice line, the queue, then its timer.
///
/// Every exit from order resolution goes through here so the single-speaker rule
/// holds for the capability branches (garrison, C4, capture, depot, bunker,
/// deploy) as well as for the move/attack tail.
/// Display4ABFA9 calls Selection4AE750, then unconditionally starts the global
/// action-line timer at4ABFAE, including Move1/NoMove2 with no admitted event.
/// Both take the common4AC294 exit and RET4AC2A7, without visiting Select7.
/// The return value means that dispatch consumed the click, not that it
/// admitted an event; an empty batch must not fall through to selection clear.
/// Friendly click-selection and an empty selection never enter this boundary.
/// Evidence: tools/procedural_drawing_oracle/action_lines.
pub(super) fn finish_order(
    platform: &PlatformState,
    renderer: &RendererState,
    diag: &DiagnosticsState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    sfx_player: &mut Option<SfxPlayer>,
    persistence: &PersistenceState,
    mut queued: Vec<CommandEnvelope>,
    speaker_id: Option<u64>,
    rally_announce: bool,
    clicked_cell: Option<(u16, u16)>,
) -> bool {
    let planning = match_state.input.planning.active();
    if let Some(runtime) = match_state.sim_runtime.runtime() {
        let proposed = !queued.is_empty();
        let sim = &runtime.simulation;
        retain_context_orders(sim, &runtime.resources.rules, &mut queued);
        if sim.session().has_custom_control_grants() {
            let Some(primary) = sim.control_projection().local_command_house() else {
                return false;
            };
            for order in &mut queued {
                order.owner = primary;
            }
        }
        if proposed && queued.is_empty() {
            return true;
        }
    }
    let sim = match_state.sim_runtime.runtime().map(|rt| &rt.simulation);
    let mut selected = selected_stable_ids_in_order(
        sim,
        crate::app::state::active_rules(frontend, match_state),
        &match_state.input.selection_order,
        match_state.input.selection_order_pending,
    );
    if let Some(sim) = sim {
        let control = sim.control_projection();
        selected.retain(|&actor| context_order_receiver(sim, &control, actor));
    }
    restore_selection_dispatch_order(&mut queued, &selected);
    let admitted = if planning {
        crate::app::input::planning_mode::queue_orders(
            platform,
            renderer,
            diag,
            frontend,
            match_state,
            process_assets,
            persistence,
            &selected,
            queued,
            clicked_cell,
        )
    } else {
        // The local acknowledgement reads the resolved input order before
        // encoding. Only the native record enters the gameplay queue.
        let (encoded, feedback): (Vec<_>, Vec<_>) =
            if let Some(sim) = match_state.sim_runtime.runtime().map(|rt| &rt.simulation) {
                queued
                    .into_iter()
                    .filter_map(|envelope| {
                        crate::app::input::commands::encode_ordinary_local_command(
                            sim,
                            envelope.clone(),
                        )
                        .map(|encoded| (encoded, envelope))
                    })
                    .unzip()
            } else {
                (queued.clone(), queued)
            };
        let mut accepted = true;
        if !encoded.is_empty() {
            if let Some(sim) = match_state
                .sim_runtime
                .write_sim(SimWrite::Command)
                .map(|rt| &mut rt.simulation)
            {
                accepted = sim.issue_local_commands(encoded);
            }
            if accepted {
                // VERA guard zone: any manual context order (including SetRally
                // on a guarded factory) replaces its automated guard assignment.
                crate::app::input::guard_zone::cancel_for_commands(
                    &mut match_state.input,
                    &feedback,
                );
                if let Some(speaker_id) = speaker_id {
                    emit_resolved_order_voice(match_state, speaker_id, &feedback);
                }
            }
        }
        if !accepted {
            super::super::messages::post_command_backpressure(
                platform,
                renderer,
                diag,
                frontend,
                match_state,
                process_assets,
                sfx_player,
                persistence,
            );
        }
        accepted
    };
    // Building4437A3 passes announce=true to443860 in planning too.
    // LeftUp4ABF78..4ABF8E refuses before dispatch; admitted clicks announce
    // after the append attempt, including a full OutList or a missed search
    // (4439DC/443A89 ->443A2B..443A69). Source: original gamemd.exe.
    // Sim-scale deviation: a click VERA's larger queue refuses is not
    // admitted, so it does not announce.
    if admitted && rally_announce {
        crate::app::input::dispatch::push_local_eva(
            &mut match_state.match_audio,
            crate::app::match_runtime::eva_producers::EVA_NEW_RALLY_POINT_ESTABLISHED,
        );
    }
    //4ABF94's admitted planning route joins the same70D150 suffix at
    //4ABFAE;4ABF8E's refusal exits4AC294 without restarting this timer.
    if admitted
        && let Some(frame) = match_state
            .sim_runtime
            .runtime()
            .map(|rt| rt.simulation.session().binary_frame())
    {
        match_state
            .match_presentation
            .target_lines
            .start_timer(frame);
    }
    true
}

pub(super) fn retain_context_orders(
    sim: &crate::sim::world::Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    queued: &mut Vec<CommandEnvelope>,
) {
    let control = sim.control_projection();
    queued.retain(|order| sim.can_issue_local_command_with(&control, &order.payload, rules));
}
