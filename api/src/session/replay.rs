//! Replays (RFC 0002 section 17): the game's own replay log, kept as a match
//! plays, read without playing it, and played back as a match.
//!
//! A match records what the windowed game records for an offline Skirmish
//! (`app::match_diagnostics`): the launch and frame-0 world
//! (`ReplayStartup::capture`), every command admitted by frame, the state
//! hash every [`OFFLINE_REPLAY_HASH_INTERVAL`](vera20k_core::sim::replay::OFFLINE_REPLAY_HASH_INTERVAL)
//! frames, and each debug command between frames as a recorded service
//! input. Playback rebuilds the match with the loader and cursor the game's
//! own `--replay-verify` uses (`headless_scenario::load_replay_start`,
//! `ReplayPlayback`); the seat of a replay is the observed house, whose
//! labels are the commands its player sent ([`crate::raw::labels`]).

use prost::Message;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use vera20k_core::headless_scenario::{HeadlessScenario, SIM_TICK_MS, load_replay_start};
use vera20k_core::rules::ruleset::RuleSet;
use vera20k_core::sim::debug_service::{DebugOutcome, DebugServiceInput};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::replay::{
    ReplayBuild, ReplayHeader, ReplayHouseOutcome, ReplayHouseResult, ReplayInterfaceSeat,
    ReplayInterfaceTrack, ReplayLaunchInput, ReplayLog, ReplayPlayback, ReplayStartOptions,
    ReplayStartup,
};
use vera20k_core::sim::world::{FrameEffects, SimFrameOutput, Simulation};
use vera20k_core::skirmish_launch::{AiDifficulty, SkirmishLaunchSession};
use vera20k_core::util::fixed_math::RA2_LOGIC_FRAMES_PER_SECOND;

use super::{
    CameraState, ConnId, Game, MAX_MAP_BYTES, Seat, SeatBook, Session, Setup, StoreError,
    panic_text,
};
use crate::proto::{self, response};
use crate::raw;

/// The build this server is, as a replay names it.
fn this_build() -> ReplayBuild {
    ReplayBuild::current(env!("VERA20K_SOURCE_BUILD"))
}

/// A match's replay as it plays.
#[derive(Clone)]
pub(super) enum Recording {
    /// The match was created with `record_replay` off.
    Off,
    /// The game cannot replay this match; why.
    Refused(String),
    Log(Box<ReplayLog>),
}

impl Recording {
    /// Start the replay of the frame-0 `scenario`, built from `launch`, as
    /// the windowed game starts an offline Skirmish's
    /// (`MatchDiagnostics::get_or_begin_replay`, `retain_replay_startup`).
    pub(super) fn begin(
        scenario: &HeadlessScenario,
        launch: &SkirmishLaunchSession,
        asset_selection: Option<vera20k_core::mod_launch::ReplayAssetSelection>,
        rules_digest: &str,
    ) -> Self {
        let mut log = ReplayLog::new(ReplayHeader::for_match(
            scenario.sim(),
            &scenario.runtime.resources.rules,
            RA2_LOGIC_FRAMES_PER_SECOND,
        ));
        log.build = Some(this_build());
        match ReplayStartup::capture(
            &scenario.runtime,
            ReplayLaunchInput::Slots(launch),
            &scenario.source,
            scenario.map.ini.content_hash(),
            SIM_TICK_MS,
            ReplayStartOptions {
                asset_selection,
                rules_digest: Some(rules_digest.to_owned()),
                ..Default::default()
            },
        ) {
            Ok(startup) => {
                log.startup = Some(Box::new(startup));
                Self::Log(Box::new(log))
            }
            Err(error) => Self::Refused(format!("{error:#}")),
        }
    }

    /// Record a frame the match ran: the commands it admitted and its hash.
    pub(super) fn frame(&mut self, output: &mut SimFrameOutput) {
        if let Self::Log(log) = self {
            log.record_frame(output);
        }
    }

    /// Apply a debug command between frames, recorded when the match is.
    pub(super) fn apply_debug(
        &mut self,
        sim: &mut Simulation,
        rules: &RuleSet,
        effects: &mut FrameEffects<'_>,
        input: DebugServiceInput,
    ) -> Result<DebugOutcome, String> {
        match self {
            Self::Log(log) => log.apply_debug(sim, rules, effects, input),
            Self::Off | Self::Refused(_) => input.apply(sim, rules, effects),
        }
    }
}

/// A replay being played back.
pub(super) struct Playback {
    cursor: ReplayPlayback,
    /// The source log also supplies optional player-interface metadata.
    log: Arc<ReplayLog>,
    tracked_labels: BTreeMap<(u32, u64), Vec<proto::ExecutedAction>>,
    record_replay: bool,
    /// The observed house's `player_id`; `None` for everyone's view.
    pub(super) observed: Option<u32>,
    /// The house whose seat recorded the replay: its sidebar strip is the
    /// one lent to played frames, whatever house is observed now.
    pub(super) recording_house: InternedId,
    pub(super) recording_player_id: u32,
    /// The recording seat's sidebar strip, reconciled each played frame as
    /// the live seat's was: the one owner the played frames lend and the
    /// recording house's observations show (protocol 0.27).
    pub(super) sidebar: vera20k_core::sim::seat_sidebar::SeatSidebar,
    /// Labels read from commands already admitted, waiting for the frame
    /// they execute.
    pending: Vec<proto::ExecutedAction>,
    /// The replay connection's camera (RFC 0002 section 19): API
    /// bookkeeping, never simulation state.
    pub(super) camera: CameraState,
}

/// The replay `log` finished at `sim`'s frame, as file bytes.
fn finished(mut log: ReplayLog, sim: &Simulation) -> Result<Vec<u8>, String> {
    log.finish(sim);
    let mut bytes = Vec::new();
    log.write_json(&mut bytes)
        .map_err(|error| format!("write the replay: {error:#}"))?;
    Ok(bytes)
}

fn tracked_labels(log: &ReplayLog) -> BTreeMap<(u32, u64), Vec<proto::ExecutedAction>> {
    let mut labels: BTreeMap<(u32, u64), Vec<proto::ExecutedAction>> = BTreeMap::new();
    let Some(track) = &log.interface_track else {
        return labels;
    };
    for seat in &track.seats {
        for entry in &seat.entries {
            let Ok(action) = proto::Action::decode(entry.action.as_slice()) else {
                continue;
            };
            let mut emitted = false;
            for encoded in &entry.executed {
                let Ok(mut label) = proto::ExecutedAction::decode(encoded.as_slice()) else {
                    continue;
                };
                label.action = Some(action.clone());
                label.player_id = Some(seat.player_id);
                label.decided_game_loop = Some(entry.decided_game_loop);
                labels
                    .entry((seat.player_id, label.game_loop))
                    .or_default()
                    .push(label);
                emitted = true;
            }
            if !emitted {
                let frame = entry
                    .refused
                    .iter()
                    .filter_map(|bytes| {
                        proto::ActionError::decode(bytes.as_slice())
                            .ok()
                            .map(|error| error.game_loop)
                    })
                    .max();
                if let Some(game_loop) = frame {
                    labels.entry((seat.player_id, game_loop)).or_default().push(
                        proto::ExecutedAction {
                            action_id: action.action_id,
                            game_loop,
                            action: Some(action),
                            player_id: Some(seat.player_id),
                            decided_game_loop: Some(entry.decided_game_loop),
                            ..Default::default()
                        },
                    );
                }
            }
        }
    }
    labels
}

/// Why a replay source could not be read.
enum SourceError {
    Missing,
    Path(String),
    Data(String),
}

impl Session {
    /// A replay from `source`: a file on the server's disk (administrator
    /// only) or its bytes, at most [`MAX_MAP_BYTES`].
    fn read_replay(
        &self,
        source: Option<&proto::ReplaySource>,
        admin: bool,
    ) -> Result<ReplayLog, SourceError> {
        use proto::replay_source::Replay;
        let bytes = match source.and_then(|source| source.replay.as_ref()) {
            None => return Err(SourceError::Missing),
            Some(Replay::ReplayPath(path)) => {
                if !admin {
                    return Err(SourceError::Path(
                        "a replay path needs the administrator's connection".to_owned(),
                    ));
                }
                let length = std::fs::metadata(path)
                    .map_err(|error| SourceError::Path(format!("{path}: {error}")))?
                    .len();
                if length > MAX_MAP_BYTES as u64 {
                    return Err(SourceError::Data(format!(
                        "{path} is larger than {MAX_MAP_BYTES} bytes"
                    )));
                }
                std::fs::read(path)
                    .map_err(|error| SourceError::Path(format!("{path}: {error}")))?
            }
            Some(Replay::ReplayData(data)) => {
                if data.len() > MAX_MAP_BYTES {
                    return Err(SourceError::Data(format!(
                        "the replay is larger than {MAX_MAP_BYTES} bytes"
                    )));
                }
                data.clone()
            }
        };
        ReplayLog::decode_json(&bytes).map_err(|error| SourceError::Data(format!("{error:#}")))
    }

    /// `save_replay`: the match's replay so far.
    pub(super) fn save_replay(&self, id: u32, connection: ConnId, admin: bool) -> proto::Response {
        use proto::response_save_replay::Error;
        let Some(game) = &self.game else {
            return self.wrong_status(id, "save_replay");
        };
        if !game.started {
            return self.wrong_status(id, "save_replay");
        }
        let refused = |error: Error, details: String| proto::ResponseSaveReplay {
            error: error as i32,
            error_details: details,
            ..Default::default()
        };
        let sim = game.scenario.sim();
        let saved = if let Some(playback) = &game.playback {
            if !admin && game.seat_index(connection).is_none() {
                return self.refuse(id, "save_replay needs the administrator's connection");
            }
            if playback.record_replay {
                let mut log = (*playback.log).clone();
                let reached = game.game_loop();
                log.ticks.retain(|tick| tick.tick <= reached);
                if let Some(track) = &mut log.interface_track {
                    if !admin {
                        let player = game
                            .seat_index(connection)
                            .map(|index| game.seats[index].player_id);
                        track.seats.retain(|seat| Some(seat.player_id) == player);
                    }
                    for seat in &mut track.seats {
                        seat.entries
                            .retain(|entry| entry.decided_game_loop <= reached);
                        for entry in &mut seat.entries {
                            if entry.sealed_game_loop.is_some_and(|frame| frame > reached) {
                                entry.sealed_game_loop = None;
                                entry.sealed_step_count = None;
                            }
                            entry.executed.retain(|bytes| {
                                proto::ExecutedAction::decode(bytes.as_slice())
                                    .is_ok_and(|report| report.game_loop <= reached)
                            });
                            entry.refused.retain(|bytes| {
                                proto::ActionError::decode(bytes.as_slice())
                                    .is_ok_and(|report| report.game_loop <= reached)
                            });
                        }
                    }
                }
                finished(log, sim).map_err(|error| refused(Error::NotRecording, error))
            } else {
                Err(refused(
                    Error::NotRecording,
                    "the replay was started without record_replay".to_owned(),
                ))
            }
        } else if !admin && game.seat_index(connection).is_none() {
            return self.refuse(
                id,
                "save_replay needs a seat's connection or the administrator's",
            );
        } else if !admin && game.end.is_none() {
            // A running match's replay holds every player's commands.
            Err(refused(
                Error::NotPermitted,
                "a seat may save the replay once the match has ended".to_owned(),
            ))
        } else {
            match &game.recording {
                Recording::Log(log) => {
                    let mut log = (**log).clone();
                    let player = game
                        .seat_index(connection)
                        .map(|index| game.seats[index].player_id);
                    log.interface_track = Some(ReplayInterfaceTrack {
                        version: 1,
                        seats: game
                            .seats
                            .iter()
                            .filter(|seat| admin || Some(seat.player_id) == player)
                            .map(|seat| ReplayInterfaceSeat {
                                player_id: seat.player_id,
                                entries: seat.book.ledger.track().to_vec(),
                            })
                            .collect(),
                    });
                    finished(log, sim).map_err(|error| refused(Error::NotRecording, error))
                }
                Recording::Off => Err(refused(
                    Error::NotRecording,
                    "the match was created with record_replay off".to_owned(),
                )),
                Recording::Refused(why) => Err(refused(
                    Error::NotRecording,
                    format!("the game cannot replay this match: {why}"),
                )),
            }
        };
        let response = match saved {
            Ok(data) => proto::ResponseSaveReplay {
                data,
                game_loop: game.game_loop(),
                ..Default::default()
            },
            Err(refusal) => refusal,
        };
        self.reply(id, response::Response::SaveReplay(response))
    }

    /// `replay_info`: what a replay holds, read without playing it.
    pub(super) fn replay_info(
        &self,
        id: u32,
        admin: bool,
        request: proto::RequestReplayInfo,
    ) -> proto::Response {
        use proto::response_replay_info::Error;
        let refused = |error: Error, details: String| proto::ResponseReplayInfo {
            error: error as i32,
            error_details: details,
            ..Default::default()
        };
        let info = match self.read_replay(request.replay.as_ref(), admin) {
            Err(SourceError::Missing) => refused(
                Error::MissingReplay,
                "the request names no replay".to_owned(),
            ),
            Err(SourceError::Path(details)) => refused(Error::InvalidReplayPath, details),
            Err(SourceError::Data(details)) => refused(Error::InvalidReplayData, details),
            Ok(log) => match log.standalone_startup() {
                Err(error) => refused(Error::NoStartup, format!("{error:#}")),
                Ok(startup) => {
                    let current = this_build();
                    let game_loops = log.ticks.last().map_or(0, |tick| tick.tick);
                    let (game_mode, players) = startup
                        .blueprint()
                        .slot_rows()
                        .map(|(mode, humans, opponents)| {
                            let humans = humans.iter().map(|human| proto::ReplayPlayer {
                                r#type: proto::PlayerType::Participant as i32,
                                name: human.name.clone(),
                                country: u32::from(human.slot.country.raw_index()),
                                difficulty: proto::Difficulty::Unspecified as i32,
                            });
                            let computers = opponents.iter().map(|computer| proto::ReplayPlayer {
                                r#type: proto::PlayerType::Computer as i32,
                                name: String::new(),
                                country: u32::from(computer.country.raw_index()),
                                difficulty: difficulty(computer.difficulty) as i32,
                            });
                            (mode, humans.chain(computers).collect())
                        })
                        .unwrap_or_default();
                    proto::ResponseReplayInfo {
                        map_name: log.header.map_name.clone(),
                        map_sha256: startup.map_sha256().to_owned(),
                        topology: topology(startup) as i32,
                        game_mode,
                        random_seed: startup.seed(),
                        players,
                        player_result: player_results(&log),
                        game_loops,
                        game_seconds: game_loops as f64 / f64::from(RA2_LOGIC_FRAMES_PER_SECOND),
                        build: log
                            .build
                            .as_ref()
                            .map(ToString::to_string)
                            .unwrap_or_default(),
                        build_matches: log.build.as_ref() == Some(&current),
                        rules_hash: log.header.rules_hash,
                        has_interface_track: log.interface_track.is_some(),
                        rules_digest: startup.rules_digest().unwrap_or_default().to_owned(),
                        ..Default::default()
                    }
                }
            },
        };
        self.reply(id, response::Response::ReplayInfo(info))
    }

    /// `start_replay`: rebuild a replay's match and play it on `step`.
    pub(super) fn start_replay(
        &mut self,
        id: u32,
        connection: ConnId,
        request: proto::RequestStartReplay,
    ) -> proto::Response {
        if !matches!(
            self.status(),
            proto::Status::Launched | proto::Status::Ended
        ) {
            return self.wrong_status(id, "start_replay");
        }
        // Loading may succeed before a later replay validation fails.
        let mut ra2 = super::Ra2Selection::new(vera20k_core::util::ra2_launch::enabled());
        let started = self.build_replay(connection, &request);
        let response = match started {
            Ok(game) => {
                if let Err(error) = self.retire_game() {
                    return self.refuse(id, error);
                }
                ra2.commit();
                let response = proto::ResponseStartReplay {
                    participant_player_ids: participants(&game),
                    game_loops: game
                        .playback
                        .as_ref()
                        .and_then(|playback| playback.cursor_length())
                        .unwrap_or(0),
                    ..Default::default()
                };
                self.set_game(Some(game));
                response
            }
            Err((error, error_details)) => proto::ResponseStartReplay {
                error: error as i32,
                error_details,
                ..Default::default()
            },
        };
        self.reply(id, response::Response::StartReplay(response))
    }

    fn build_replay(
        &mut self,
        connection: ConnId,
        request: &proto::RequestStartReplay,
    ) -> Result<Game, (proto::response_start_replay::Error, String)> {
        use proto::response_start_replay::Error;
        let log = match self.read_replay(request.replay.as_ref(), true) {
            Ok(log) => log,
            Err(SourceError::Missing) => {
                return Err((
                    Error::MissingReplay,
                    "the request names no replay".to_owned(),
                ));
            }
            Err(SourceError::Path(details)) => return Err((Error::InvalidReplayPath, details)),
            Err(SourceError::Data(details)) => return Err((Error::InvalidReplayData, details)),
        };
        log.check_build(&this_build())
            .map_err(|error| (Error::WrongBuild, format!("{error:#}")))?;
        let log = Arc::new(log);
        let startup = log
            .standalone_startup()
            .map_err(|error| (Error::NoStartup, format!("{error:#}")))?;
        let map_name = match &request.map_data {
            Some(map) => self
                .store_map(map)
                .map_err(|(error, details)| match error {
                    StoreError::Write => (Error::LoadFailed, details),
                    StoreError::Name | StoreError::Data => (Error::MapMismatch, details),
                })?,
            None => log.header.map_name.clone(),
        };
        let data_dir = self.config.data_dir.clone();
        let loaded = catch_unwind(AssertUnwindSafe(|| {
            load_replay_start(&data_dir, &map_name, startup)
        }));
        let mut scenario = match loaded {
            Ok(Ok(scenario)) => scenario,
            Ok(Err(error)) => return Err((Error::LoadFailed, format!("{error:#}"))),
            Err(panic) => {
                return Err((
                    Error::LoadFailed,
                    format!("the map load failed: {}", panic_text(&panic)),
                ));
            }
        };
        if scenario
            .source
            .physical_identity()
            .is_none_or(|(_, sha256)| sha256 != startup.map_sha256())
        {
            return Err((
                Error::MapMismatch,
                format!(
                    "{map_name} is not the map the replay recorded (SHA-256 {})",
                    startup.map_sha256()
                ),
            ));
        }
        scenario.runtime.simulation.prepare_for_play();
        raw::events::enable(&mut scenario);
        let map_hash = scenario.map.ini.content_hash();
        // Preparing applies the replay's recorded frame-0 services.
        let prepared = catch_unwind(AssertUnwindSafe(|| {
            ReplayPlayback::prepare(
                &mut scenario.runtime,
                Arc::clone(&log),
                &scenario.source,
                map_hash,
            )
        }));
        let cursor = match prepared {
            Ok(Ok(cursor)) => cursor,
            Ok(Err(error)) => return Err((Error::LoadFailed, format!("{error:#}"))),
            Err(panic) => {
                return Err((
                    Error::LoadFailed,
                    format!("the replay's start failed: {}", panic_text(&panic)),
                ));
            }
        };

        let sim = scenario.sim();
        let houses: Vec<_> = sim.houses().in_order().collect();
        let observed = match request.observed_player_id {
            None => None,
            Some(player_id) => match houses.get(player_id as usize) {
                Some(house) if !house.multiplay_passive() => Some(player_id),
                _ => {
                    return Err((
                        Error::InvalidObservedPlayer,
                        format!("player {player_id} is not a player of the replay"),
                    ));
                }
            },
        };
        // Everyone's view still needs a house for the seat's bookkeeping,
        // which it does not report: the recording seat's.
        let seat_index = match observed {
            Some(player_id) => player_id as usize,
            None => sim
                .session()
                .current_house()
                .and_then(|house| sim.houses().index_of(house))
                .unwrap_or(0),
        };
        let Some(house) = houses.get(seat_index).map(|house| house.name()) else {
            return Err((Error::LoadFailed, "the replay built no house".to_owned()));
        };
        let mode_id = startup
            .blueprint()
            .slot_rows()
            .map_or(0, |(mode, _, _)| mode);
        let frame = raw::start::cell_frame(&scenario);
        let start_raw = raw::start::start_raw(&scenario, frame);
        let setup = Setup {
            map_label: log.header.map_name.clone(),
            map_name,
            listing: None,
            launch: None,
            mode_id,
            seed: startup.seed(),
            realtime: false,
            max_game_loops: 0,
            allow_debug: false,
            allow_whole_map_view: request.whole_map_view || observed.is_none(),
            action_delay_frames: 0,
            record_replay: request.record_replay,
            topology: topology(startup),
            lockstep_timing: None,
            seat_timeout: None,
            observer_token: String::new(),
            data: startup.asset_selection().map(|selection| {
                use vera20k_core::util::{
                    ares_launch::AresSetting, kratos_launch::KratosSetting,
                    npatch_launch::NpatchSetting,
                };
                proto::GameData {
                    mod_folder: selection
                        .source_dir()
                        .map(|path| path.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    ares: match selection.ares() {
                        AresSetting::Auto => None,
                        AresSetting::On => Some(true),
                        AresSetting::Off => Some(false),
                    },
                    kratos: match selection.kratos() {
                        KratosSetting::Auto => None,
                        KratosSetting::On => Some(true),
                        KratosSetting::Off => Some(false),
                    },
                    npatch: match selection.npatch() {
                        NpatchSetting::Auto => None,
                        NpatchSetting::On => Some(true),
                        NpatchSetting::Off => Some(false),
                    },
                    ra2_mode: Some(selection.ra2()),
                }
            }),
            asset_selection: startup.asset_selection().cloned(),
            rules_digest: startup.rules_digest().unwrap_or_default().to_owned(),
        };
        let interface_labels = tracked_labels(&log);
        // The live seat's string table: tied cameos sort by their CSF
        // names, so the recording seat's strip keeps the pressed indices.
        let csf = self.string_table();
        Ok(Game {
            csf,
            scenario,
            setup,
            seats: vec![Seat {
                token: String::new(),
                house,
                player_id: seat_index as u32,
                connection: Some(connection),
                detached: false,
                pledge: None,
                step_answer: None,
                book: SeatBook::default(),
            }],
            observers: Vec::new(),
            started: true,
            end: None,
            frame,
            start_raw,
            quick_save: None,
            recording: Recording::Off,
            playback: Some(Playback {
                cursor,
                log,
                tracked_labels: interface_labels,
                record_replay: request.record_replay,
                observed,
                recording_house: house,
                recording_player_id: seat_index as u32,
                sidebar: Default::default(),
                pending: Vec::new(),
                camera: Default::default(),
            }),
            exchange: None,
            barrier_since: None,
        })
    }

    /// Play up to `frames` of the replay's recorded frames, stopping where
    /// the match is decided, the recording ends or its hash differs.
    /// Returns the frame reached.
    pub(super) fn advance_replay(&mut self, frames: u64) -> Result<u64, String> {
        let game = self.game.as_mut().expect("advance_replay needs a replay");
        let ran = catch_unwind(AssertUnwindSafe(|| {
            for _ in 0..frames {
                if game.end.is_some() {
                    break;
                }
                let playback = game.playback.as_mut().expect("a replay");
                // The labels of the commands this frame admits, read while
                // the objects they name stand: every house's, so a later
                // perspective switch finds the chosen house's admitted ones.
                // Delivery keeps the observed house's.
                let houses: Vec<_> = game
                    .scenario
                    .sim()
                    .houses()
                    .in_order()
                    .map(|house| house.name())
                    .collect();
                let labels =
                    raw::labels::labels(&game.scenario, &houses, playback.cursor.next_commands());
                playback.pending.extend(labels);
                // The recording seat's sidebar strip, as the live match lent
                // it: its completions publish the same alerts. The strip's
                // own PLACE records come from the recording, and the cursor
                // drops the ones it issues again (`take_due_replay_commands`).
                // Another observed house has no strip.
                // The lent strip is the recording seat's, not the observed
                // house's: switching the observed house must not change what
                // the played frames simulate. It is reconciled with this
                // frame's House facts as the live seat's strip was.
                let playback = game.playback.as_mut().expect("a replay");
                let seat_house = playback.recording_house;
                let sim = game.scenario.sim();
                let strip = if sim.session().current_house() == Some(seat_house) {
                    playback.sidebar.reconcile_from_sim(
                        sim,
                        &game.scenario.runtime.resources.rules,
                        game.csf.as_ref(),
                        seat_house,
                        vera20k_core::sim::seat_sidebar::DEFAULT_VISIBLE_ROWS,
                    );
                    super::strip_visits(sim, &playback.sidebar, seat_house)
                } else {
                    Vec::new()
                };
                let mut clear_request = |_: vera20k_core::sim::intern::InternedId| {};
                let mut effects = FrameEffects::default()
                    .with_production_strip(&strip)
                    .with_production_request_cleared(&mut clear_request);
                let playback = game.playback.as_mut().expect("a replay");
                let played = playback
                    .cursor
                    .advance(&mut game.scenario.runtime, &mut effects);
                let output = match played {
                    Ok(Some(output)) => output,
                    Ok(None) => {
                        game.end = Some(game.end_with(proto::EndReason::ReplayEnd));
                        break;
                    }
                    Err(error) => {
                        log::warn!("replay diverged: {error:#}");
                        game.end = Some(game.end_with(proto::EndReason::Diverged));
                        break;
                    }
                };
                let reached = game.game_loop();
                let playback = game.playback.as_mut().expect("a replay");
                // The recording seat's strip follows the frame's House and
                // Sidebar facts, as the live seat's did (`keep_seat_frame`);
                // its pointer is not replayed.
                let ares = game.scenario.runtime.resources.rules.ares();
                for fact in &output.lifecycle_outputs {
                    let _ = playback.sidebar.apply_lifecycle_output(
                        fact,
                        Some(playback.recording_house),
                        ares,
                    );
                }
                // The labels whose commands executed by this frame.
                if let Some(player_id) = playback.observed
                    && let Some(labels) = playback.tracked_labels.get(&(player_id, reached))
                {
                    playback.pending.extend(labels.iter().cloned());
                }
                let (labels, later) = std::mem::take(&mut playback.pending)
                    .into_iter()
                    .partition(|label| label.game_loop <= reached);
                playback.pending = later;
                // The observed house's labels, as the perspective stands now.
                let observed = playback.observed;
                let has_track = observed.is_some_and(|player_id| {
                    playback.log.interface_track.as_ref().is_some_and(|track| {
                        track.seats.iter().any(|seat| seat.player_id == player_id)
                    })
                });
                let labels: Vec<_> = labels
                    .into_iter()
                    .filter(|label: &proto::ExecutedAction| {
                        (observed.is_none() || label.player_id == observed)
                            && (!has_track || label.decided_game_loop.is_some())
                    })
                    .collect();
                if observed.is_some() {
                    game.keep_frame(0, &output, labels, Vec::new());
                } else {
                    // Events, alerts and score are a seat's; everyone's view
                    // reports the labels alone.
                    let _ = game.scenario.runtime.simulation.take_client_outbox();
                    game.seats[0]
                        .book
                        .reports
                        .keep(crate::raw::reports::FrameReports {
                            actions: labels,
                            ..Default::default()
                        });
                }
                // A lockstep replay ends when the network completion decides
                // it, as the live match did; a Skirmish's when its observed
                // house is decided.
                game.end = game.replay_decided();
                let playback = game.playback.as_ref().expect("a replay");
                if game.end.is_none() && !playback.cursor.can_advance() {
                    game.end = Some(game.end_with(proto::EndReason::ReplayEnd));
                }
            }
            game.game_loop()
        }));
        match ran {
            Ok(game_loop) => Ok(game_loop),
            Err(panic) => {
                self.set_game(None);
                self.invalidate_assets();
                Err(format!(
                    "the replay failed: {}; it was dropped",
                    panic_text(&panic)
                ))
            }
        }
    }
}

impl Playback {
    /// The last frame the replay holds.
    fn cursor_length(&self) -> Option<u64> {
        self.cursor.last_tick()
    }
}

/// The `player_id`s of the replay's human houses.
fn participants(game: &Game) -> Vec<u32> {
    game.scenario
        .sim()
        .houses()
        .in_order()
        .enumerate()
        .filter(|(_, house)| house.is_human())
        .map(|(index, _)| index as u32)
        .collect()
}

fn topology(startup: &ReplayStartup) -> proto::Topology {
    if startup.game_mode().is_network() {
        proto::Topology::Lockstep
    } else {
        proto::Topology::Offline
    }
}

fn difficulty(difficulty: AiDifficulty) -> proto::Difficulty {
    match difficulty {
        AiDifficulty::Easy => proto::Difficulty::Easy,
        AiDifficulty::Normal => proto::Difficulty::Normal,
        AiDifficulty::Hard => proto::Difficulty::Hard,
    }
}

fn player_results(log: &ReplayLog) -> Vec<proto::PlayerResult> {
    log.house_results()
        .unwrap_or_default()
        .iter()
        .map(player_result)
        .collect()
}

/// A house's result as the protocol reports it.
pub(super) fn player_result(result: &ReplayHouseResult) -> proto::PlayerResult {
    proto::PlayerResult {
        player_id: result.house,
        result: match result.outcome {
            ReplayHouseOutcome::Undecided => proto::Result::Undecided,
            ReplayHouseOutcome::Victory => proto::Result::Victory,
            ReplayHouseOutcome::Defeat => proto::Result::Defeat,
        } as i32,
    }
}
