//! The windowed client's beacons: presentation and transport around the
//! seat interface's `BeaconManagerClass` owner ([`crate::sim::seat_beacons`],
//! the `0x0089C3B0` singleton).
//!
//! The client keeps one manager for PlayerPtr. It sends the out-of-band
//! records `0x20`/`0x21` ([`crate::net::lan_messages::ingame`]) for its own
//! placements and deletions, posts the help lines, speaks the EVA lines,
//! plays the placement sound and admits the radar event on its minimap; the
//! records, slots, searches and presentation gates are the core owner's.
//!
//! Each record also keeps a label of up to 127 UTF-16 units (`+0x0E`).
//! [`edit_beacon_message`] writes it: the chat pre-hook's beacon branch
//! ([`crate::app::input::chat`]) while the player types, and a received
//! packet `0x22`. The label box under the beacon is
//! [`crate::app::presentation::beacon_labels`].

use crate::app::match_runtime::session::SessionMode;
use crate::net::lan_messages::ingame::BeaconRecord;
use crate::sim::radar::{RadarEventRequest, RadarEventType};
use crate::sim::seat_beacons::{
    BEACON_TEXT_UNITS, BEACONS_PER_HOUSE, Beacon, BeaconRelay, BeaconTarget, PlacementFeedback,
    radar_cell,
};

/// String `0x00818A9C`.
const EVA_BEACON_PLACED: &str = "EVA_BeaconPlaced";
/// String `0x00818A68`.
const EVA_BEACON_DETECTED: &str = "EVA_BeaconDetected";

/// `GameMode != 0 && GameMode != 5`, the beacon owners' shared test
/// (`0x00430CD4`, `0x00431331`, `0x005370A0`).
pub(crate) fn feedback_mode(mode: SessionMode) -> bool {
    !mode.is_single_player()
}

/// PlayerPtr's House array index (`[PlayerPtr] + 0x30`).
pub(crate) fn local_house_index(
    sim_runtime: &crate::app::match_runtime::sim_host::SimHost,
) -> Option<usize> {
    let sim = &sim_runtime.runtime()?.simulation;
    let local = sim.session().current_house()?;
    sim.houses().index_of(local)
}

/// `BeaconClass::VisibleToPlayer 0x004308B0` for PlayerPtr
/// ([`crate::sim::seat_beacons::visible_to_player`]).
pub(crate) fn visible_to_player(
    sim_runtime: &crate::app::match_runtime::sim_host::SimHost,
    house: usize,
    beacon: &Beacon,
) -> bool {
    sim_runtime.runtime().is_some_and(|runtime| {
        let sim = &runtime.simulation;
        sim.session().current_house().is_some_and(|local| {
            crate::sim::seat_beacons::visible_to_player(sim, local, house, beacon)
        })
    })
}

/// The records the tactical (`0x00430AC0`) and radar (`0x00431700`) loops
/// draw for PlayerPtr, House-major.
pub(crate) fn draws(
    match_state: &crate::app::match_runtime::state::MatchState,
) -> Vec<crate::render::beacon_art::BeaconDraw> {
    let Some(runtime) = match_state.sim_runtime.runtime() else {
        return Vec::new();
    };
    let sim = &runtime.simulation;
    let Some(local) = sim.session().current_house() else {
        return Vec::new();
    };
    match_state
        .match_presentation
        .beacons
        .visible(sim, local)
        .map(|(house, _, beacon)| crate::render::beacon_art::BeaconDraw {
            house,
            coord: beacon.coord,
            selected: beacon.selected,
        })
        .collect()
}

/// `BeaconManagerClass::PlaceBeacon 0x00430BA0` for the windowed client
/// ([`crate::sim::seat_beacons::BeaconManager::place`]): the click
/// (`0x004AC09D`, no slot) and a received record (`0x0048D7CB`). The local
/// House's beacon posts `TXT_BEACON_HELP1`/`2`, speaks `EVA_BeaconPlaced`,
/// plays `[AudioVisual] PlaceBeaconSound` and is sent to every other node
/// (`0x00430D99..0x00430E4E`); a visible allied beacon raises radar event
/// `0xB` and, once admitted, `EVA_BeaconDetected`.
pub(crate) fn place_beacon(
    platform: &crate::app::state::PlatformState,
    renderer: &crate::app::renderer_state::RendererState,
    diag: &crate::app::diagnostics::state::DiagnosticsState,
    frontend: &crate::app::frontend::state::FrontendState,
    match_state: &mut crate::app::match_runtime::state::MatchState,
    process_assets: &crate::app::process_assets::ProcessAssets,
    sfx_player: &mut Option<crate::audio::sfx::SfxPlayer>,
    persistence: &crate::app::persistence::PersistenceState,
    house: usize,
    coord: [i32; 3],
    slot: Option<usize>,
) {
    let network = feedback_mode(match_state.session_mode());
    let Some(runtime) = match_state.sim_runtime.runtime() else {
        return;
    };
    let sim = &runtime.simulation;
    let Some(placement) = match_state.match_presentation.beacons.place(
        sim,
        sim.session().current_house(),
        network,
        house,
        coord,
        slot,
    ) else {
        return;
    };
    match placement.feedback {
        PlacementFeedback::None => {}
        PlacementFeedback::Local => {
            use crate::app::input::messages::{HudMessage, post_hud_message};
            post_hud_message(
                platform,
                renderer,
                diag,
                frontend,
                match_state,
                process_assets,
                sfx_player,
                persistence,
                HudMessage::BeaconHelp("TXT_BEACON_HELP1"),
            );
            post_hud_message(
                platform,
                renderer,
                diag,
                frontend,
                match_state,
                process_assets,
                sfx_player,
                persistence,
                HudMessage::BeaconHelp("TXT_BEACON_HELP2"),
            );
            crate::app::input::dispatch::push_local_eva(
                &mut match_state.match_audio,
                EVA_BEACON_PLACED,
            );
            if let Some(sound_id) =
                crate::app::state::active_rules(frontend, match_state).and_then(|rules| {
                    Some(rules.sound_name(rules.general.place_beacon_sound.as_deref()?))
                })
            {
                match_state
                    .match_audio
                    .sound_events
                    .push(crate::audio::events::GameSoundEvent::UiSound { sound_id });
            }
            send(
                &mut match_state.session,
                BeaconRelay::Placed {
                    house: placement.house,
                    slot: placement.slot,
                    coord: placement.coord,
                },
            );
        }
        PlacementFeedback::Detected => {
            if admit_radar_event(match_state, coord) {
                crate::app::input::dispatch::push_local_eva(
                    &mut match_state.match_audio,
                    EVA_BEACON_DETECTED,
                );
            }
        }
    }
}

/// `CreateRadarEvent(0xB, cell)` on the client's radar-event array.
fn admit_radar_event(
    match_state: &mut crate::app::match_runtime::state::MatchState,
    coord: [i32; 3],
) -> bool {
    let Some((rx, ry)) = radar_cell(coord) else {
        return false;
    };
    let Some(runtime) = match_state.sim_runtime.runtime() else {
        return false;
    };
    let tick = runtime.simulation.session().tick();
    let rules = &runtime.resources.rules;
    match_state
        .match_presentation
        .minimap
        .as_mut()
        .is_some_and(|minimap| {
            minimap.admit_radar_event(
                RadarEventRequest::new(RadarEventType::BeaconPlaced, rx, ry),
                tick,
                Some(rules),
            )
        })
}

/// `BeaconManagerClass::DeleteBeacon 0x004311C0` for the windowed client
/// ([`crate::sim::seat_beacons::BeaconManager::delete_beacon`]): the Delete
/// command's selected beacon (`0x00731A24`) or a received record
/// (`0x0048D7EA`); the record the owner returns is sent.
pub(crate) fn delete_beacon(
    match_state: &mut crate::app::match_runtime::state::MatchState,
    target: BeaconTarget,
) {
    let local = local_house_index(&match_state.sim_runtime);
    let network = feedback_mode(match_state.session_mode());
    if let Some(record) = match_state
        .match_presentation
        .beacons
        .delete_beacon(target, local, network)
    {
        send(&mut match_state.session, record);
    }
}

/// `BeaconManagerClass::EditBeaconMessage 0x00431450`: the chat pre-hook's
/// edits (`0x0055E5F3`, `0x0055E734`, `0x0055E7A9`, always `Selected`) and a
/// received packet (`0x0048D810`, its House and slot, never broadcast).
/// Outside GameMode 0 and 5, the search's own beacon is sent when asked
/// (`0x0043152A..0x00431678`); any other House's active, mutually allied,
/// undefeated beacon raises radar event `0xB` instead (`0x00431612..
/// 0x004316E5`), with no announcement.
pub(crate) fn edit_beacon_message(
    match_state: &mut crate::app::match_runtime::state::MatchState,
    text: Option<&[u16]>,
    target: BeaconTarget,
    broadcast: bool,
) {
    let Some((house, slot, beacon)) = match_state
        .match_presentation
        .beacons
        .set_text(target, text)
    else {
        return;
    };
    if !feedback_mode(match_state.session_mode()) {
        return;
    }
    let local = local_house_index(&match_state.sim_runtime);
    if target == BeaconTarget::Selected && Some(house) == local && broadcast {
        // `wcsncpy(.., 0x80)`; a null text sends the empty string `0x00889F64`.
        let units = text.unwrap_or_default();
        let session = &match_state.session;
        if crate::app::match_runtime::network_match::nodes(session).len() > 1 {
            match_state.session.request_beacon_text(
                house as i8,
                slot as i8,
                units.iter().copied().take(BEACON_TEXT_UNITS).collect(),
            );
        }
    } else if Some(house) != local && visible_to_player(&match_state.sim_runtime, house, &beacon) {
        admit_radar_event(match_state, beacon.coord);
    }
}

/// The receive arm `0x0048D7F4..0x0048D810`: EditBeaconMessage with the
/// packet's sign-extended House and slot, so `(-1, -1)` is the search. VERA
/// drops other indices outside the House's three slots, which native would
/// read across rows.
pub(crate) fn receive_text(
    match_state: &mut crate::app::match_runtime::state::MatchState,
    house: i8,
    slot: i8,
    text: &[u16],
) {
    let target = match (house, slot) {
        (-1, -1) => BeaconTarget::Selected,
        (house, slot) => match (usize::try_from(house), usize::try_from(slot)) {
            (Ok(house), Ok(slot)) if slot < BEACONS_PER_HOUSE => BeaconTarget::Slot { house, slot },
            _ => return,
        },
    };
    edit_beacon_message(match_state, Some(text), target, false);
}

/// `0x00431170(PlayerPtr)`, the pre-hook's test: PlayerPtr's House has a
/// beacon selected.
pub(crate) fn own_selected(match_state: &crate::app::match_runtime::state::MatchState) -> bool {
    local_house_index(&match_state.sim_runtime).is_some_and(|house| {
        match_state
            .match_presentation
            .beacons
            .selected_of(house)
            .is_some()
    })
}

/// MPlayer_Defeated's local branch: DeleteAllBeacons for PlayerPtr
/// (`0x004FC1BD..0x004FC1C6`), then beacon mode off (`0x004FC1FA`).
pub(crate) fn local_player_defeated(
    platform: &crate::app::state::PlatformState,
    renderer: &crate::app::renderer_state::RendererState,
    diag: &crate::app::diagnostics::state::DiagnosticsState,
    frontend: &crate::app::frontend::state::FrontendState,
    match_state: &mut crate::app::match_runtime::state::MatchState,
    process_assets: &crate::app::process_assets::ProcessAssets,
    sfx_player: &mut Option<crate::audio::sfx::SfxPlayer>,
    persistence: &crate::app::persistence::PersistenceState,
) {
    if let Some(local) = local_house_index(&match_state.sim_runtime) {
        match_state.match_presentation.beacons.delete_all(local);
    }
    crate::app::input::beacon::set_place_beacon_mode(
        platform,
        renderer,
        diag,
        frontend,
        match_state,
        process_assets,
        sfx_player,
        persistence,
        crate::app::input::beacon::BeaconModeRequest::Off,
    );
}

/// The receive arms `0x0048D798..0x0048D7EF`. The record's House and slot
/// index the manager directly natively; a record outside the actual House
/// registry is dropped by the shared placement owner.
pub(crate) fn receive(
    platform: &crate::app::state::PlatformState,
    renderer: &crate::app::renderer_state::RendererState,
    diag: &crate::app::diagnostics::state::DiagnosticsState,
    frontend: &crate::app::frontend::state::FrontendState,
    match_state: &mut crate::app::match_runtime::state::MatchState,
    process_assets: &crate::app::process_assets::ProcessAssets,
    sfx_player: &mut Option<crate::audio::sfx::SfxPlayer>,
    persistence: &crate::app::persistence::PersistenceState,
    record: BeaconRecord,
) {
    match record {
        BeaconRecord::Placed { house, slot, coord } => {
            let (Ok(house), Ok(slot)) = (usize::try_from(house), usize::try_from(slot)) else {
                return;
            };
            if slot < BEACONS_PER_HOUSE {
                place_beacon(
                    platform,
                    renderer,
                    diag,
                    frontend,
                    match_state,
                    process_assets,
                    sfx_player,
                    persistence,
                    house,
                    coord,
                    Some(slot),
                );
            }
        }
        BeaconRecord::Deleted { house, slot } => {
            if let (Ok(house), Ok(slot)) = (usize::try_from(house), usize::try_from(slot)) {
                delete_beacon(match_state, BeaconTarget::Slot { house, slot });
            }
        }
    }
}

/// The send loop over nodes 1.. (`[0x00A8DA78]`, count `[0x00A8DA84]`):
/// the core record as the 61-byte global record `0x20`/`0x21`.
fn send(session: &mut crate::app::match_runtime::session::MatchSession, record: BeaconRelay) {
    if crate::app::match_runtime::network_match::nodes(session).len() > 1 {
        session.request_beacon(match record {
            BeaconRelay::Placed { house, slot, coord } => BeaconRecord::Placed {
                house: house as i8,
                slot: slot as i8,
                coord,
            },
            BeaconRelay::Deleted { house, slot } => BeaconRecord::Deleted {
                house: house as i8,
                slot: slot as i8,
            },
        });
    }
}
