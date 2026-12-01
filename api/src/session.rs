//! The match a server holds, and what each request does to it.
//!
//! [`Session`] is the one owner of the simulation on the API's side: every
//! request reaches it through [`Session::handle`], on one thread, and it
//! answers from the simulation's own state. It holds no copy of that state.
//! A match is built by the engine's headless loader
//! (`vera20k_core::headless_scenario`) from the launch the Skirmish screen
//! would build, and advanced one logic frame at a time through the runtime's
//! frame transaction, so a match played here runs the code a windowed
//! Skirmish runs.
//!
//! A match runs one of two topologies (RFC 0002 section 4). OFFLINE is the
//! Skirmish rules: one seat and the computer houses. LOCKSTEP is the network
//! rules: every participant row is a seat of one process's simulation, and
//! the seats' commands go through the core's per-seat exchange
//! (`vera20k_core::sim::seat_exchange`) stamped by the match's send policy.
//! A matched request that must wait (a lockstep join before the last one, a
//! step before the barrier opens) is parked, and the listener asks the
//! session for its answer later. A match keeps the game's replay log as it
//! plays, and a replay plays back as a match whose seat is the observed
//! house ([`replay`]).

use std::num::NonZeroU64;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use vera20k_core::assets::asset_manager::{AssetManager, MediaArchiveMode};
use vera20k_core::assets::csf_file::CsfFile;
use vera20k_core::headless_scenario::{HeadlessScenario, SIM_TICK_MS, load_with_launch_in};
use vera20k_core::map::scenario_sources::list_skirmish_scenario_records_with_assets;
use vera20k_core::map::source::{
    is_loose_map_name, keep_received_map_with_names, kept_map_file_name,
    load_map_ini_by_name_or_path_with_assets, set_downloaded_maps_dir,
};
use vera20k_core::map::waypoints::{
    multiplayer_start_waypoints_for_capacity, parse_waypoints, skirmish_player_capacity,
};
use vera20k_core::net::lockstep::{NetworkSendPolicy, frame_rate_for_game_speed};
use vera20k_core::sim::command::{CommandEnvelope, CommandRefusal};
use vera20k_core::sim::house_state::{HouseDifficulty, HouseState};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::replay::OFFLINE_REPLAY_HASH_INTERVAL;
use vera20k_core::sim::scenario_bootstrap::MatchLaunchDescriptor;
use vera20k_core::sim::scenario_session::ScenarioGameMode;
use vera20k_core::sim::seat_exchange::SeatExchange;
use vera20k_core::sim::world::{FrameEffects, SimFrameOutput, TickLane};
use vera20k_core::skirmish_launch::SkirmishLaunchSession;
use vera20k_core::skirmish_modes::skirmish_modes_from_assets;
use vera20k_core::util::version::GAME_VERSION;

use crate::launch::{
    LockstepTiming, launch_mode, launch_session, lockstep_timing, request_topology, seat_timeout,
};
use crate::proto::{self, request, response};
use crate::raw::events::EventState;
use crate::raw::ledger::ActionLedger;
use crate::raw::reports::{Delivery, FrameReports, Reports};
use crate::raw::score::ScoreBook;
use crate::raw::{self, CellFrame, Reader};
use replay::{Playback, Recording};
use vera20k_core::sim::debug_service::{DebugHouseControl, DebugServiceInput, DebugUnitProperty};
use vera20k_wasm_ext::ActionParams;

mod replay;

/// One WebSocket connection, as the listener numbers them.
pub type ConnId = u64;

/// A map file's largest size: the 32 MiB an upload may be (RFC 0002,
/// "Transport").
pub const MAX_MAP_BYTES: usize = 32 * 1024 * 1024;

/// The most frames one `step` runs. The session answers one request at a
/// time, so a step must stay short enough (seconds at the measured speeds)
/// that the administrator's `leave_game` or `quit` is not kept waiting.
pub const MAX_STEP_COUNT: u32 = 65_536;

/// The longest action delay a match accepts, in frames: about 17 seconds at
/// the game's top speed; a longer one is not a latency anyone plays at.
pub const MAX_ACTION_DELAY_FRAMES: u32 = 1024;

/// Yuri's Revenge's string table, which holds the official maps' titles.
const STRING_TABLE: &str = "ra2md.csf";

/// Where a server reads the game and keeps what clients send it.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// The game folder: the retail archives the match is built from.
    pub data_dir: PathBuf,
    /// The server's own map folder, which `save_map` and `map_data` write.
    pub maps_dir: PathBuf,
}

impl SessionConfig {
    /// The same folders as absolute paths. The map lookup searches a
    /// relative map name under each game folder, so a relative folder here
    /// would name files the lookup never finds.
    fn absolute(self) -> Self {
        let absolute = |path: PathBuf| std::path::absolute(&path).unwrap_or(path);
        Self {
            data_dir: absolute(self.data_dir),
            maps_dir: absolute(self.maps_dir),
        }
    }
}

/// What [`Session::handle`] did with a request.
#[derive(Debug)]
pub enum Handled {
    Reply(proto::Response),
    /// A realtime observation of a frame the match has not reached: answer
    /// it with [`Session::observation`] once [`Session::game_loop`] is there
    /// or the match has stopped. `generation` is [`Session::generation`]
    /// when it was parked: a match restarted or replaced since then is not
    /// the one it waits for. `seat` is the observing seat when the seat
    /// asked, whose reports the answer takes.
    AwaitLoop {
        id: u32,
        game_loop: u64,
        generation: u64,
        options: ObservationOptions,
        seat: Option<usize>,
    },
    /// A lockstep join parked until every participant has joined: ask
    /// [`Session::parked_join`] again once the match has started.
    AwaitJoin {
        id: u32,
        connection: ConnId,
        generation: u64,
    },
    /// A lockstep step parked until the barrier opens: ask
    /// [`Session::parked_step`] again once its pledged frame is reached.
    AwaitStep {
        id: u32,
        connection: ConnId,
        generation: u64,
    },
}

/// What an observation asks for besides the seat's view.
#[derive(Debug, Clone, Copy, Default)]
pub struct ObservationOptions {
    /// The whole map's view (`RequestObservation.disable_fog`).
    pub disable_fog: bool,
    /// The projectiles in sight (`RequestObservation.projectiles`).
    pub projectiles: bool,
}

/// The bookkeeping one seat's reports and score come from.
#[derive(Clone, Default)]
struct SeatBook {
    /// The seat's actions from issue to report.
    ledger: ActionLedger,
    /// The seat's numbered reports between two observations.
    reports: Reports,
    /// What the seat's event stream remembers between frames.
    events: EventState,
    /// The seat's score bookkeeping (RFC 0002 section 13).
    score: ScoreBook,
    /// Set by `quick_load`: the seat reads an observation before it acts.
    observe_first: bool,
    /// Detachments this seat has not read yet.
    detach_reports: Vec<proto::SeatDetached>,
}

/// One seat of a match: the house a connection plays and its bookkeeping. A
/// Skirmish and a replay hold one; a lockstep match holds one for every
/// participant row, in row order.
struct Seat {
    token: String,
    house: InternedId,
    player_id: u32,
    /// The connection that holds the seat; `None` before it joins and after
    /// that connection closes.
    connection: Option<ConnId>,
    /// True once the connection closed or the step timeout detached the
    /// seat. A rejoined seat is not detached.
    detached: bool,
    /// Lockstep: the frame this seat's parked step pledged.
    pledge: Option<u64>,
    /// Lockstep: the frame the parked step is answered with once the barrier
    /// lets it run.
    step_answer: Option<u64>,
    book: SeatBook,
}

/// Why and how a match stopped.
#[derive(Clone)]
struct End {
    reason: proto::EndReason,
    results: Vec<proto::PlayerResult>,
}

/// What `restart_game` needs to build the match again.
struct Setup {
    /// The name the client asked for, reported back by `game_info`.
    map_label: String,
    /// The name or path the loader finds the map by.
    map_name: String,
    /// The Choose Map list's row for the map, when it lists the map.
    listing: Option<proto::MapEntry>,
    /// The launch with every "Random" row resolved; `None` for a replay,
    /// which `restart_game` does not rebuild.
    launch: Option<SkirmishLaunchSession>,
    /// The game mode's id.
    mode_id: i32,
    seed: u32,
    realtime: bool,
    max_game_loops: u64,
    allow_debug: bool,
    allow_whole_map_view: bool,
    /// D of RFC 0002 section 5: frames between the frame a step seals the
    /// seat's actions for and the frame they are admitted.
    action_delay_frames: u32,
    /// Keep the match's replay (`RequestCreateGame.record_replay`).
    record_replay: bool,
    /// How the match's frames are run.
    topology: proto::Topology,
    /// A lockstep match's MaxAhead and send policy; `None` offline.
    lockstep_timing: Option<LockstepTiming>,
    /// Lockstep only: how long a seat that owes a step may take.
    seat_timeout: Option<Duration>,
}

struct Game {
    scenario: HeadlessScenario,
    setup: Setup,
    /// The match's seats, in participant row order. A Skirmish and a replay
    /// hold one.
    seats: Vec<Seat>,
    /// Set when the last participant joins: the match is being played from
    /// then on.
    started: bool,
    end: Option<End>,
    /// The cell frame of every grid, and the map at frame 0 in it.
    frame: CellFrame,
    start_raw: proto::StartRaw,
    /// The quick save (RFC 0002 section 18).
    quick_save: Option<QuickSave>,
    /// The match's replay as it plays (RFC 0002 section 17).
    recording: Recording,
    /// A replay being played back: the cursor over its recorded frames.
    /// Its seat is the observed house, held by the connection that started
    /// it.
    playback: Option<Playback>,
    /// A lockstep match's per-seat command ingress. `None` offline and in a
    /// replay, whose frames carry one process's commands.
    exchange: Option<SeatExchange>,
    /// When the barrier began waiting for a seat that has not stepped.
    barrier_since: Option<Instant>,
}

/// The match and the seats' bookkeeping as they stood at a quick save.
struct QuickSave {
    world: vera20k_core::sim::checkpoint::SimCheckpoint,
    /// The replay as it stood: a load forks it there.
    recording: Recording,
    end: Option<End>,
    books: Vec<SeatBook>,
}

pub struct Session {
    config: SessionConfig,
    /// The game's archives, opened at the first request that needs them and
    /// kept for every later match.
    assets: Option<AssetManager>,
    game: Option<Game>,
    /// Counts the matches this session has held, so a waiter can tell its
    /// match from a later one. Changed only by [`Self::set_game`].
    generation: u64,
    quitting: bool,
}

impl Session {
    pub fn new(config: SessionConfig) -> Self {
        let config = config.absolute();
        // The game's own "maps added to the game" folder
        // (`map::source::downloaded_maps_dir`): Choose Map's scan and the
        // loose lookup read it after the game folder, so a stored map is
        // listed and found by name the way any added map is. The folder is
        // one per process and the first to set it wins.
        set_downloaded_maps_dir(config.maps_dir.clone());
        Self {
            config,
            assets: None,
            game: None,
            generation: 0,
            quitting: false,
        }
    }

    /// Which match the session holds: a new number each time a match is
    /// built, restarted or dropped.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The one writer of `game`.
    fn set_game(&mut self, game: Option<Game>) {
        self.game = game;
        self.generation += 1;
    }

    /// True once a `quit` was answered: the server stops after sending it.
    pub fn quitting(&self) -> bool {
        self.quitting
    }

    pub fn status(&self) -> proto::Status {
        match &self.game {
            _ if self.quitting => proto::Status::Quit,
            None => proto::Status::Launched,
            Some(game) if game.end.is_some() => proto::Status::Ended,
            Some(game) if game.playback.is_some() => proto::Status::InReplay,
            Some(game) if game.started => proto::Status::InGame,
            Some(_) => proto::Status::InitGame,
        }
    }

    /// The match's frame, `None` without a match.
    pub fn game_loop(&self) -> Option<u64> {
        self.game.as_ref().map(Game::game_loop)
    }

    /// How long one frame of a running realtime match lasts; `None` when
    /// nothing advances by itself.
    ///
    /// The pace is the frame rate the match's Game Speed gives a network
    /// match (`net::lockstep::frame_rate_for_game_speed`, gamemd's
    /// PreCalcFrameRate row). The windowed game paces an offline Skirmish in
    /// its own client loop, which the headless server does not have.
    pub fn realtime_frame(&self) -> Option<Duration> {
        let game = self.game.as_ref()?;
        if !game.setup.realtime || !game.started || game.end.is_some() {
            return None;
        }
        let speed = game.scenario.sim().session().game_options().game_speed;
        let rate = u64::from(frame_rate_for_game_speed(speed).max(1));
        Some(Duration::from_nanos(1_000_000_000 / rate))
    }

    /// Run one frame of a realtime match. Returns the failure of a frame the
    /// simulation could not finish; the match is gone then.
    pub fn advance_realtime_frame(&mut self) -> Result<(), String> {
        if self.realtime_frame().is_none() {
            return Ok(());
        }
        self.advance(1).map(|_| ())
    }

    /// A connection closed: its seat detaches. The house stays in the match
    /// and gets no further commands; in a lockstep match the other seats are
    /// told, and the barrier goes on without it.
    pub fn connection_closed(&mut self, connection: ConnId) {
        let Some(game) = &mut self.game else {
            return;
        };
        let Some(index) = game.seat_index(connection) else {
            return;
        };
        if !game.started {
            // A join parked before the match started: the seat is free to be
            // joined again, and nothing was told to anyone.
            game.seats[index].connection = None;
            game.seats[index].detached = true;
            return;
        }
        Self::detach(game, index, "connection closed");
        self.pump();
    }

    /// The seat `connection` holds, when it is not detached.
    fn seat_of(&self, connection: ConnId) -> Option<usize> {
        let game = self.game.as_ref()?;
        let index = game.seat_index(connection)?;
        (!game.seats[index].detached).then_some(index)
    }

    /// When a lockstep seat that owes a step is detached: the barrier's wait
    /// began `seat_timeout` ago. `None` when nothing waits.
    pub fn seat_deadline(&self) -> Option<Instant> {
        let game = self.game.as_ref()?;
        let timeout = game.setup.seat_timeout?;
        game.barrier_since.map(|since| since + timeout)
    }

    /// Detach the seats the step timeout ran out on. Returns true when a seat
    /// was detached: the other seats' parked steps may now run.
    pub fn detach_due_seats(&mut self, now: Instant) -> bool {
        let Some(deadline) = self.seat_deadline() else {
            return false;
        };
        if now < deadline {
            return false;
        }
        let Some(game) = &mut self.game else {
            return false;
        };
        let timeout = game.setup.seat_timeout.unwrap_or_default();
        let millis = timeout.as_millis();
        let waiting: Vec<usize> = game
            .seats
            .iter()
            .enumerate()
            .filter(|(index, seat)| {
                !seat.detached
                    && seat.connection.is_some()
                    && seat.pledge.is_none()
                    && game.active(*index)
            })
            .map(|(index, _)| index)
            .collect();
        let reason = format!("did not step within {millis} ms");
        for index in waiting {
            Self::detach(game, index, &reason);
        }
        game.barrier_since = None;
        self.pump();
        true
    }

    /// Take `index`'s seat away from its connection. A parked step is
    /// answered with the last committed frame, should the connection still
    /// be there to read it.
    fn detach(game: &mut Game, index: usize, reason: &str) {
        let frame = game.game_loop();
        let seat = &mut game.seats[index];
        let player_id = seat.player_id;
        log::warn!("seat {player_id} detached at frame {frame}: {reason}");
        seat.connection = None;
        seat.detached = true;
        if seat.pledge.is_some() {
            seat.step_answer.get_or_insert(frame);
            seat.pledge = None;
        }
        if game.lockstep() {
            let report = proto::SeatDetached {
                player_id,
                game_loop: frame,
                reason: reason.to_owned(),
            };
            for (other, seat) in game.seats.iter_mut().enumerate() {
                if other != index {
                    seat.book.detach_reports.push(report.clone());
                }
            }
        }
    }

    /// Answer a parked join: the match has started, or the seat is gone.
    pub fn parked_join(
        &mut self,
        id: u32,
        connection: ConnId,
        generation: u64,
    ) -> Option<proto::Response> {
        if generation != self.generation {
            return Some(self.refuse(id, "the match the join waited for is gone"));
        }
        let Some(game) = &self.game else {
            return Some(self.refuse(id, "the match ended before the join was answered"));
        };
        if !game.started {
            // The joining connection closed before the match started: the
            // seat is free again, and this parked answer is refused.
            if game.seat_index(connection).is_none() {
                return Some(
                    self.refuse(id, "the join's connection closed before the match started"),
                );
            }
            return None;
        }
        let Some(index) = game.seat_index(connection) else {
            return Some(self.refuse(id, "the join's seat was taken by another connection"));
        };
        Some(self.reply(id, response::Response::JoinGame(game.join_response(index))))
    }

    /// Answer a parked step whose pledged frame was reached, whose house was
    /// defeated, or whose match stopped. `None` while it still waits.
    pub fn parked_step(
        &mut self,
        id: u32,
        connection: ConnId,
        generation: u64,
    ) -> Option<proto::Response> {
        if generation != self.generation {
            return Some(self.refuse(id, "the match the step waited for is gone"));
        }
        let Some(game) = &mut self.game else {
            return Some(self.refuse(id, "the match ended before the step was answered"));
        };
        let index = game.seat_index(connection)?;
        let frame = game.seats[index].step_answer.take()?;
        Some(self.reply(
            id,
            response::Response::Step(proto::ResponseStep { game_loop: frame }),
        ))
    }

    /// The answer to a request that could not be read at all.
    pub fn unreadable(&self, reason: String) -> proto::Response {
        self.refuse(0, reason)
    }

    pub fn handle(&mut self, connection: ConnId, admin: bool, request: proto::Request) -> Handled {
        let id = request.id;
        let Some(kind) = request.request else {
            return Handled::Reply(self.refuse(
                id,
                "the request names no kind this version of the API knows",
            ));
        };
        let reply = match kind {
            request::Request::Ping(_) => self.reply(
                id,
                response::Response::Ping(proto::ResponsePing {
                    build: Some(build_info()),
                    admin,
                }),
            ),
            request::Request::AvailableMaps(_) => self.available_maps(id),
            request::Request::SaveMap(request) => {
                if !admin {
                    return Handled::Reply(self.needs_admin(id, "save_map"));
                }
                self.save_map(id, request)
            }
            request::Request::CreateGame(request) => {
                if !admin {
                    return Handled::Reply(self.needs_admin(id, "create_game"));
                }
                self.create_game(id, request)
            }
            request::Request::JoinGame(request) => return self.join_game(id, connection, &request),
            request::Request::StartReplay(request) => {
                if !admin {
                    return Handled::Reply(self.needs_admin(id, "start_replay"));
                }
                self.start_replay(id, connection, request)
            }
            request::Request::SaveReplay(_) => self.save_replay(id, connection, admin),
            request::Request::ReplayInfo(request) => self.replay_info(id, admin, request),
            request::Request::RestartGame(request) => {
                if !admin {
                    return Handled::Reply(self.needs_admin(id, "restart_game"));
                }
                self.restart_game(id, &request)
            }
            request::Request::LeaveGame(_) => self.leave_game(id, connection, admin),
            request::Request::Quit(_) => {
                if !admin {
                    return Handled::Reply(self.needs_admin(id, "quit"));
                }
                self.set_game(None);
                self.quitting = true;
                self.reply(id, response::Response::Quit(proto::ResponseQuit {}))
            }
            request::Request::GameInfo(_) => self.game_info(id, connection, admin),
            request::Request::Observation(request) => {
                return self.request_observation(id, connection, admin, &request);
            }
            request::Request::Action(request) => self.action(id, connection, &request),
            request::Request::Step(request) => return self.step(id, connection, &request),
            request::Request::Data(request) => self.data(id, connection, admin, &request),
            request::Request::Query(request) => self.query(id, connection, &request),
            request::Request::Debug(request) => {
                if !admin {
                    return Handled::Reply(self.needs_admin(id, "debug"));
                }
                self.debug(id, &request)
            }
            request::Request::QuickSave(_) => {
                if !admin {
                    return Handled::Reply(self.needs_admin(id, "quick_save"));
                }
                self.quick_save(id)
            }
            request::Request::QuickLoad(_) => {
                if !admin {
                    return Handled::Reply(self.needs_admin(id, "quick_load"));
                }
                self.quick_load(id)
            }
        };
        Handled::Reply(reply)
    }

    /// The current frame's observation, for a waiter [`Handled::AwaitLoop`]
    /// parked in match `generation`; a waiter whose match is gone, or was
    /// restarted, is told so. `seat` says whether the seat asked, whose
    /// reports the answer takes.
    pub fn observation(
        &mut self,
        id: u32,
        generation: u64,
        options: ObservationOptions,
        seat: Option<usize>,
    ) -> proto::Response {
        let current = generation == self.generation;
        match &mut self.game {
            Some(game) if current => {
                let observation = game.observation(options, seat, seat.is_some());
                self.reply(id, response::Response::Observation(observation))
            }
            _ => self.refuse(id, "the match ended before the frame was reached"),
        }
    }

    // --- replies ---------------------------------------------------------

    fn reply(&self, id: u32, response: response::Response) -> proto::Response {
        proto::Response {
            id,
            error: Vec::new(),
            status: self.status() as i32,
            response: Some(response),
        }
    }

    fn refuse(&self, id: u32, reason: impl Into<String>) -> proto::Response {
        proto::Response {
            id,
            error: vec![reason.into()],
            status: self.status() as i32,
            response: None,
        }
    }

    fn needs_admin(&self, id: u32, kind: &str) -> proto::Response {
        self.refuse(id, format!("{kind} needs the administrator's connection"))
    }

    fn wrong_status(&self, id: u32, kind: &str) -> proto::Response {
        self.refuse(
            id,
            format!(
                "{kind} is not possible in status {}",
                self.status().as_str_name()
            ),
        )
    }

    // --- maps ------------------------------------------------------------

    /// The game's archives, opened once.
    fn assets(&mut self) -> Result<&mut AssetManager, String> {
        if self.assets.is_none() {
            let assets = AssetManager::new(&self.config.data_dir, MediaArchiveMode::STOCK_DIGITAL)
                .map_err(|error| {
                    format!(
                        "open the game's archives in {}: {error}",
                        self.config.data_dir.display()
                    )
                })?;
            self.assets = Some(assets);
        }
        Ok(self.assets.as_mut().expect("opened above"))
    }

    fn available_maps(&mut self, id: u32) -> proto::Response {
        match self.map_entries() {
            Ok(maps) => self.reply(
                id,
                response::Response::AvailableMaps(proto::ResponseAvailableMaps { maps }),
            ),
            Err(error) => self.refuse(id, error),
        }
    }

    /// The maps the Skirmish screen's Choose Map lists, as `available_maps`
    /// reports them.
    fn map_entries(&mut self) -> Result<Vec<proto::MapEntry>, String> {
        let data_dir = self.config.data_dir.clone();
        let records = self.assets().and_then(|assets| {
            // The game's own string table gives the list its titles; without
            // one a title stays the label that names it.
            let strings = assets
                .get_with_source(STRING_TABLE)
                .and_then(|(bytes, _)| CsfFile::from_bytes(&bytes).ok());
            list_skirmish_scenario_records_with_assets(&data_dir, assets, strings.as_ref())
                .map_err(|error| format!("list the game's maps: {error:#}"))
        })?;
        Ok(records
            .iter()
            // A row without a file here (the online library's, the random-map
            // entry) is not a map `installed_map` can name.
            .filter(|record| !record.is_online() && !record.file_name.is_empty())
            .filter(|record| {
                record.kind
                    == vera20k_core::map::skirmish_scenarios::SkirmishScenarioKind::ConcreteMap
            })
            .map(|record| proto::MapEntry {
                file_name: record.file_name.clone(),
                display_name: record.display_name.clone(),
                start_positions: record.multiplayer_start_waypoints.len() as u32,
                min_players: record.min_players.map(u32::from),
                max_players: record.max_players.map(u32::from),
                game_modes: record.game_modes.clone(),
                official: record.official,
            })
            .collect())
    }

    /// Check an uploaded map and keep it in the server's map folder, under a
    /// name no other map the game finds holds (`map::source::
    /// keep_received_map_with_names`, the keeper of maps received in a
    /// room). Returns the name `installed_map` then takes.
    fn store_map(&mut self, map: &proto::MapData) -> Result<String, (StoreError, String)> {
        let name = map.name.as_str();
        let plain = Path::new(name)
            .file_name()
            .is_some_and(|file| file.to_str() == Some(name))
            && !name.contains(['/', '\\', ':', '\0']);
        if !plain || !is_loose_map_name(Path::new(name)) || kept_map_file_name(name).is_err() {
            return Err((
                StoreError::Name,
                format!(
                    "{name:?} is not a map file name: a name with a map extension, no folder, \
                     and none of the characters or names a file system refuses"
                ),
            ));
        }
        if map.data.len() > MAX_MAP_BYTES {
            return Err((
                StoreError::Data,
                format!("the map is larger than {MAX_MAP_BYTES} bytes"),
            ));
        }
        if let Err(error) = vera20k_core::map::map_file::load_from_bytes(map.data.clone()) {
            return Err((
                StoreError::Data,
                format!("the file does not read as a map: {error}"),
            ));
        }
        let data_dir = self.config.data_dir.clone();
        let maps_dir = self.config.maps_dir.clone();
        let assets = self.assets().map_err(|error| (StoreError::Write, error))?;
        // A name the archives hold is taken too: a loose file of that name
        // would replace the game's own map for every later match.
        keep_received_map_with_names(&maps_dir, &data_dir, name, &map.data, |taken| {
            assets.contains(taken)
        })
        .map(|kept| kept.name)
        .map_err(|error| (StoreError::Write, format!("keep {name}: {error:#}")))
    }

    fn save_map(&mut self, id: u32, request: proto::RequestSaveMap) -> proto::Response {
        use proto::response_save_map::Error;
        let stored = match &request.map {
            Some(map) => self.store_map(map),
            None => Err((StoreError::Name, "the request carries no map".to_owned())),
        };
        let (error, error_details, name) = match stored {
            Ok(name) => (Error::Unspecified, String::new(), name),
            Err((StoreError::Name, details)) => (Error::InvalidMapName, details, String::new()),
            Err((StoreError::Data, details)) => (Error::InvalidMapData, details, String::new()),
            Err((StoreError::Write, details)) => (Error::WriteFailed, details, String::new()),
        };
        self.reply(
            id,
            response::Response::SaveMap(proto::ResponseSaveMap {
                error: error as i32,
                error_details,
                name,
            }),
        )
    }

    // --- match setup -----------------------------------------------------

    fn create_game(&mut self, id: u32, request: proto::RequestCreateGame) -> proto::Response {
        use proto::response_create_game::Error;
        if !matches!(
            self.status(),
            proto::Status::Launched | proto::Status::Ended
        ) {
            return self.wrong_status(id, "create_game");
        }
        let created = self.build_game(&request);
        let response = match created {
            Ok(game) => {
                let response = proto::ResponseCreateGame {
                    error: Error::Unspecified as i32,
                    error_details: String::new(),
                    seat_tokens: game.seats.iter().map(|seat| seat.token.clone()).collect(),
                    topology: game.setup.topology as i32,
                    random_seed: game.setup.seed,
                };
                self.set_game(Some(game));
                response
            }
            Err((error, error_details)) => proto::ResponseCreateGame {
                error: error as i32,
                error_details,
                ..Default::default()
            },
        };
        self.reply(id, response::Response::CreateGame(response))
    }

    fn build_game(
        &mut self,
        request: &proto::RequestCreateGame,
    ) -> Result<Game, crate::launch::Refusal> {
        use proto::request_create_game::Map;
        use proto::response_create_game::Error;

        let (map_label, map_name, unknown_map) = match &request.map {
            None => return Err((Error::MissingMap, "the request names no map".to_owned())),
            Some(Map::InstalledMap(name)) => {
                if name.is_empty() || name.contains('\0') {
                    return Err((Error::InvalidMapName, "installed_map is empty".to_owned()));
                }
                (name.clone(), name.clone(), Error::InvalidMapName)
            }
            Some(Map::LocalMapPath(path)) => {
                // Absolute, so the loader reads this file and not one of the
                // same relative name in a game folder.
                let absolute = std::path::absolute(path)
                    .ok()
                    .filter(|absolute| absolute.is_file())
                    .ok_or_else(|| (Error::InvalidMapPath, format!("{path} is not a file")))?;
                (
                    path.clone(),
                    absolute.to_string_lossy().into_owned(),
                    Error::InvalidMapPath,
                )
            }
            Some(Map::MapData(map)) => {
                let name = self.store_map(map).map_err(|(error, details)| {
                    let error = match error {
                        StoreError::Name => Error::InvalidMapName,
                        StoreError::Data => Error::InvalidMapData,
                        StoreError::Write => Error::LoadFailed,
                    };
                    (error, details)
                })?;
                (name.clone(), name, Error::InvalidMapData)
            }
        };
        let seed = match request.random_seed {
            Some(seed) => seed,
            None => drawn_seed().map_err(|error| (Error::LoadFailed, error))?,
        };
        let topology = request_topology(request)?;
        if topology == proto::Topology::Lockstep {
            if request.realtime {
                return Err((
                    Error::InvalidOptions,
                    "a lockstep match advances only on step".to_owned(),
                ));
            }
            // The offline rules' D is the lockstep MaxAhead, so both are
            // bounded the same way.
            if request.action_delay_frames > MAX_ACTION_DELAY_FRAMES {
                return Err((
                    Error::InvalidOptions,
                    format!("action_delay_frames is at most {MAX_ACTION_DELAY_FRAMES}"),
                ));
            }
        }
        let timing = match topology {
            proto::Topology::Lockstep => Some(lockstep_timing(request)?),
            _ => None,
        };
        let timeout = match topology {
            proto::Topology::Lockstep => seat_timeout(request),
            _ => None,
        };

        let data_dir = self.config.data_dir.clone();
        let assets = self.assets().map_err(|error| (Error::LoadFailed, error))?;
        let modes = skirmish_modes_from_assets(assets).map_err(|error| {
            (
                Error::LoadFailed,
                format!("read the game's mode list: {error}"),
            )
        })?;
        let mode = launch_mode(request, &modes)?;
        // The map's own header says how many players it seats, as Choose Map
        // reads it (`SessionClass::ParseMultiplayerMapHeader @ 0x006994F0`).
        let header = load_map_ini_by_name_or_path_with_assets(&data_dir, &map_name, assets)
            .map_err(|error| (unknown_map, format!("map {map_label}: {error:#}")))?;
        let capacity = skirmish_player_capacity(&header.ini);
        let start_count =
            multiplayer_start_waypoints_for_capacity(&parse_waypoints(&header.ini), capacity).len();
        let launch = launch_session(request, mode, &map_name, start_count, seed, topology)?;
        // The Choose Map list's row for the map, when it lists it: its title,
        // player limits and modes, which an official map keeps outside its
        // file's `[Basic]` (`StartRaw` reports them).
        let listing = self.map_entries().ok().and_then(|entries| {
            entries
                .into_iter()
                .find(|entry| entry.file_name.eq_ignore_ascii_case(&map_name))
        });

        let setup = Setup {
            map_label,
            map_name,
            listing,
            mode_id: launch.mode.id,
            launch: Some(launch),
            seed,
            realtime: request.realtime,
            max_game_loops: request.max_game_loops,
            allow_debug: request.allow_debug,
            allow_whole_map_view: request.allow_whole_map_view,
            action_delay_frames: request.action_delay_frames,
            record_replay: request.record_replay.unwrap_or(true),
            topology,
            lockstep_timing: timing,
            seat_timeout: timeout,
        };
        if setup.action_delay_frames > MAX_ACTION_DELAY_FRAMES {
            return Err((
                Error::InvalidOptions,
                format!("action_delay_frames is at most {MAX_ACTION_DELAY_FRAMES}"),
            ));
        }
        let Some(launch) = &setup.launch else {
            return Err((Error::LoadFailed, "the launch was not built".to_owned()));
        };
        let mut tokens = Vec::with_capacity(launch.humans.len());
        for _ in &launch.humans {
            tokens.push(seat_token().map_err(|error| (Error::LoadFailed, error))?);
        }
        let connections = vec![None; tokens.len()];
        self.load_game(setup, tokens, connections, false)
            .map_err(|error| (Error::LoadFailed, error))
    }

    /// Build the match of `setup` at frame 0, with one seat for each token.
    /// A load that fails or panics leaves no match, and reopens the archives
    /// for the next one.
    fn load_game(
        &mut self,
        setup: Setup,
        tokens: Vec<String>,
        connections: Vec<Option<ConnId>>,
        started: bool,
    ) -> Result<Game, String> {
        let data_dir = self.config.data_dir.clone();
        let Some(resolved) = &setup.launch else {
            return Err("a replay is played again with start_replay".to_owned());
        };
        let launch = MatchLaunchDescriptor::from_resolved(resolved.clone())
            .map_err(|error| format!("resolve the launch: {error}"))?;
        // The network rules are a different match: a lockstep frame dispatches
        // commands from every source and stores the multiplayer checksum.
        let mode = if setup.topology == proto::Topology::Lockstep {
            ScenarioGameMode::Lan
        } else {
            ScenarioGameMode::Skirmish
        };
        let assets = self.assets()?;
        let loaded = catch_unwind(AssertUnwindSafe(|| {
            load_with_launch_in(
                &data_dir,
                &setup.map_name,
                setup.seed,
                &launch,
                assets,
                mode,
            )
        }));
        let mut scenario = match loaded {
            Ok(Ok(scenario)) => scenario,
            Ok(Err(error)) => return Err(error),
            Err(panic) => {
                // A load that stopped halfway may have left the archive
                // owner mid-change.
                self.assets = None;
                return Err(format!("the map load failed: {}", panic_text(&panic)));
            }
        };
        // The world a player's match starts from: batched paths and scans,
        // separate turn streams (`Simulation::prepare_for_play`).
        scenario.runtime.simulation.prepare_for_play();
        // A lockstep match negotiates its timing before the frame-0 capture:
        // the replay records it, and a replay of the match installs it again.
        if let Some(timing) = setup.lockstep_timing {
            scenario
                .runtime
                .simulation
                .install_network_timing(timing.max_ahead_frames as i32);
        }
        // A recorded match hashes its state as the windowed game's offline
        // replay does; otherwise only on request (`debug.state_hash`).
        scenario
            .runtime
            .simulation
            .hash_state_every(if setup.record_replay {
                OFFLINE_REPLAY_HASH_INTERVAL
            } else {
                NonZeroU64::MAX
            });
        let recording = if setup.record_replay {
            Recording::begin(&scenario, resolved)
        } else {
            Recording::Off
        };
        // The seats' events are the simulation events RFC 0001 forwards to a
        // player's client modules; forwarding changes nothing simulated.
        raw::events::enable(&mut scenario);
        let seats = {
            let sim = scenario.sim();
            if setup.topology == proto::Topology::Lockstep {
                let mut seats = Vec::with_capacity(resolved.humans.len());
                for (index, human) in resolved.humans.iter().enumerate() {
                    let Some(house) = sim.interner().get(&human.name) else {
                        return Err(format!(
                            "the launch built no house for participant {} ({:?})",
                            index, human.name
                        ));
                    };
                    if !sim.houses().contains_key(&house) {
                        return Err(format!(
                            "participant {}'s house is not in the house list",
                            index
                        ));
                    }
                    let Some(player_id) = sim.houses().index_of(house) else {
                        return Err(format!(
                            "participant {}'s house is not in the house list",
                            index
                        ));
                    };
                    seats.push(Seat {
                        token: tokens.get(index).cloned().unwrap_or_default(),
                        house,
                        player_id: player_id as u32,
                        connection: connections.get(index).copied().flatten(),
                        detached: false,
                        pledge: None,
                        step_answer: None,
                        book: SeatBook::default(),
                    });
                }
                seats
            } else {
                let Some(house) = sim.session().current_house() else {
                    return Err("the launch built no house for the seat".to_owned());
                };
                let Some(player_id) = sim.houses().index_of(house) else {
                    return Err("the seat's house is not in the house list".to_owned());
                };
                vec![Seat {
                    token: tokens.first().cloned().unwrap_or_default(),
                    house,
                    player_id: player_id as u32,
                    connection: connections.first().copied().flatten(),
                    detached: false,
                    pledge: None,
                    step_answer: None,
                    book: SeatBook::default(),
                }]
            }
        };
        if seats.len() != tokens.len() {
            return Err(format!("{} tokens for {} seats", tokens.len(), seats.len()));
        }
        let exchange = setup
            .lockstep_timing
            .map(|timing| SeatExchange::new(timing.policy, timing.max_ahead_frames));
        let frame = raw::start::cell_frame(&scenario);
        let mut start_raw = raw::start::start_raw(&scenario, frame);
        if let Some(listing) = &setup.listing {
            start_raw.map_name = listing.display_name.clone();
            start_raw.min_players = listing.min_players.unwrap_or(start_raw.min_players);
            start_raw.max_players = listing.max_players.unwrap_or(start_raw.max_players);
            start_raw.modes = listing.game_modes.clone();
        }
        Ok(Game {
            scenario,
            setup,
            seats,
            started,
            end: None,
            frame,
            start_raw,
            quick_save: None,
            recording,
            playback: None,
            exchange,
            barrier_since: None,
        })
    }

    fn join_game(
        &mut self,
        id: u32,
        connection: ConnId,
        request: &proto::RequestJoinGame,
    ) -> Handled {
        use proto::response_join_game::Error;
        // A replay's seat is its observer's, taken by `start_replay`.
        if self
            .game
            .as_ref()
            .is_some_and(|game| game.playback.is_some())
        {
            return Handled::Reply(self.wrong_status(id, "join_game"));
        }
        let Some(game) = &mut self.game else {
            return Handled::Reply(self.wrong_status(id, "join_game"));
        };
        if game
            .seats
            .iter()
            .any(|seat| seat.connection == Some(connection))
        {
            return Handled::Reply(self.reply(
                id,
                response::Response::JoinGame(proto::ResponseJoinGame {
                    error: Error::AlreadyJoined as i32,
                    error_details: "this connection already holds a seat".to_owned(),
                    player_id: 0,
                }),
            ));
        }
        let Some(index) = game
            .seats
            .iter()
            .position(|seat| same_bytes(seat.token.as_bytes(), request.seat_token.as_bytes()))
        else {
            return Handled::Reply(self.reply(
                id,
                response::Response::JoinGame(proto::ResponseJoinGame {
                    error: Error::InvalidSeatToken as i32,
                    error_details: "no seat has this token".to_owned(),
                    player_id: 0,
                }),
            ));
        };
        let (error, error_details) = if game.seats[index].connection.is_some() {
            (
                Error::SeatTaken,
                "another connection holds the seat".to_owned(),
            )
        } else {
            game.seats[index].connection = Some(connection);
            game.seats[index].detached = false;
            (Error::Unspecified, String::new())
        };
        if error != Error::Unspecified {
            return Handled::Reply(self.reply(
                id,
                response::Response::JoinGame(proto::ResponseJoinGame {
                    error: error as i32,
                    error_details,
                    player_id: 0,
                }),
            ));
        }
        // A lockstep match starts when every participant has joined; a join
        // before that parks until the last one does. A Skirmish's one seat
        // always starts it.
        let all_joined = game.seats.iter().all(|seat| seat.connection.is_some());
        game.started |= all_joined;
        if game.started {
            let response = game.join_response(index);
            Handled::Reply(self.reply(id, response::Response::JoinGame(response)))
        } else {
            Handled::AwaitJoin {
                id,
                connection,
                generation: self.generation,
            }
        }
    }

    fn restart_game(&mut self, id: u32, request: &proto::RequestRestartGame) -> proto::Response {
        use proto::response_restart_game::Error;
        if !matches!(self.status(), proto::Status::InGame | proto::Status::Ended) {
            return self.wrong_status(id, "restart_game");
        }
        if self
            .game
            .as_ref()
            .is_some_and(|game| game.setup.launch.is_none())
        {
            return self.refuse(id, "a replay is played again with start_replay");
        }
        let Some(Game {
            mut setup, seats, ..
        }) = self.game.take()
        else {
            return self.wrong_status(id, "restart_game");
        };
        if let Some(seed) = request.random_seed {
            setup.seed = seed;
        }
        let seed = setup.seed;
        let tokens: Vec<_> = seats.iter().map(|seat| seat.token.clone()).collect();
        let connections: Vec<_> = seats.iter().map(|seat| seat.connection).collect();
        let response = match self.load_game(setup, tokens, connections, true) {
            Ok(mut game) => {
                // The match is the same match again: it stays started even
                // while a seat's connection is away.
                game.started = true;
                self.set_game(Some(game));
                proto::ResponseRestartGame {
                    error: Error::Unspecified as i32,
                    error_details: String::new(),
                    random_seed: seed,
                }
            }
            Err(error_details) => {
                // The old match was taken apart for the new one: none is left.
                self.set_game(None);
                proto::ResponseRestartGame {
                    error: Error::LoadFailed as i32,
                    error_details,
                    random_seed: seed,
                }
            }
        };
        self.reply(id, response::Response::RestartGame(response))
    }

    fn leave_game(&mut self, id: u32, connection: ConnId, admin: bool) -> proto::Response {
        let Some(game) = &self.game else {
            return self.wrong_status(id, "leave_game");
        };
        if !admin && game.seat_index(connection).is_none() {
            return self.refuse(
                id,
                "leave_game needs a seat's connection or the administrator's",
            );
        }
        self.set_game(None);
        self.reply(
            id,
            response::Response::LeaveGame(proto::ResponseLeaveGame {}),
        )
    }

    // --- reading and advancing ---------------------------------------------

    /// The match, for a connection that may read it: its seat's or the
    /// administrator's.
    fn readable_game(
        &self,
        id: u32,
        connection: ConnId,
        admin: bool,
        kind: &str,
    ) -> Result<&Game, proto::Response> {
        let Some(game) = &self.game else {
            return Err(self.wrong_status(id, kind));
        };
        if !admin && game.seat_index(connection).is_none() {
            return Err(self.refuse(
                id,
                format!("{kind} needs a seat's connection or the administrator's"),
            ));
        }
        Ok(game)
    }

    fn game_info(&self, id: u32, connection: ConnId, admin: bool) -> proto::Response {
        match self.readable_game(id, connection, admin, "game_info") {
            Ok(game) => self.reply(id, response::Response::GameInfo(game.info())),
            Err(refusal) => refusal,
        }
    }

    fn request_observation(
        &mut self,
        id: u32,
        connection: ConnId,
        admin: bool,
        request: &proto::RequestObservation,
    ) -> Handled {
        let game = match self.readable_game(id, connection, admin, "observation") {
            Ok(game) => game,
            Err(refusal) => return Handled::Reply(refusal),
        };
        if !game.started {
            return Handled::Reply(self.wrong_status(id, "observation"));
        }
        if request.disable_fog && !game.setup.allow_whole_map_view {
            return Handled::Reply(self.refuse(
                id,
                "disable_fog needs a match created with allow_whole_map_view",
            ));
        }
        // An administrator without a seat reads the first seat's view
        // without taking its reports, as a Skirmish's administrator always
        // has; a seat reads its own and takes them.
        let seat = game.seat_index(connection);
        let options = ObservationOptions {
            disable_fog: request.disable_fog,
            projectiles: request.projectiles,
        };
        match request.game_loop {
            Some(game_loop) if self.realtime_frame().is_some() && game_loop > game.game_loop() => {
                Handled::AwaitLoop {
                    id,
                    game_loop,
                    generation: self.generation,
                    options,
                    seat,
                }
            }
            _ => Handled::Reply(self.observation(id, self.generation, options, seat)),
        }
    }

    /// The game's command table and house actions for the seat (RFC 0002
    /// section 8): checked now, sealed by the seat's next step.
    fn action(
        &mut self,
        id: u32,
        connection: ConnId,
        request: &proto::RequestAction,
    ) -> proto::Response {
        if self.status() != proto::Status::InGame {
            return self.wrong_status(id, "action");
        }
        let Some(index) = self.seat_of(connection) else {
            return self.refuse(id, "action needs a seat's connection");
        };
        let Some(game) = &mut self.game else {
            return self.wrong_status(id, "action");
        };
        if game.seats[index].book.observe_first {
            return self.refuse(
                id,
                "the match returned to its quick save: read an observation before acting",
            );
        }
        let player_id = game.seats[index].player_id;
        let result = match raw::act::check_actions(&game.scenario, player_id, &request.actions) {
            Ok(checked) => {
                let result = checked
                    .iter()
                    .map(|checked| proto::ActionResult {
                        action_id: checked.action.action_id,
                        code: proto::ActionResultCode::ActionResultSuccess as i32,
                        details: String::new(),
                    })
                    .collect();
                let game_loop = game.game_loop();
                let seat = &mut game.seats[index];
                seat.book.score.admitted(checked.len(), game_loop);
                seat.book.ledger.stage(checked);
                result
            }
            Err(result) => result,
        };
        self.reply(
            id,
            response::Response::Action(proto::ResponseAction { result }),
        )
    }

    /// The rules' static tables (RFC 0002 section 14), for the match's rules.
    fn data(
        &self,
        id: u32,
        connection: ConnId,
        admin: bool,
        request: &proto::RequestData,
    ) -> proto::Response {
        match self.readable_game(id, connection, admin, "data") {
            Ok(game) => {
                let rules = &game.scenario.runtime.resources.rules;
                let data = raw::data::data(rules, request);
                self.reply(id, response::Response::Data(data))
            }
            Err(refusal) => refusal,
        }
    }

    /// Read-only questions for the seat (RFC 0002 section 15).
    fn query(&self, id: u32, connection: ConnId, request: &proto::RequestQuery) -> proto::Response {
        let Some(game) = &self.game else {
            return self.wrong_status(id, "query");
        };
        if !game.started {
            return self.wrong_status(id, "query");
        }
        let Some(index) = self.seat_of(connection) else {
            return self.refuse(id, "query needs a seat's connection");
        };
        let answer = raw::query::query(&game.scenario, game.seats[index].player_id, request);
        self.reply(id, response::Response::Query(answer))
    }

    fn step(&mut self, id: u32, connection: ConnId, request: &proto::RequestStep) -> Handled {
        if !matches!(
            self.status(),
            proto::Status::InGame | proto::Status::InReplay
        ) {
            return Handled::Reply(self.wrong_status(id, "step"));
        }
        let Some(index) = self.seat_of(connection) else {
            return Handled::Reply(self.refuse(id, "step needs a seat's connection"));
        };
        let game = self.game.as_ref().expect("a match in this status");
        if game.setup.realtime {
            return Handled::Reply(self.refuse(
                id,
                "a realtime match advances by itself; step is for a stepped one",
            ));
        }
        if request.count > MAX_STEP_COUNT {
            return Handled::Reply(self.refuse(
                id,
                format!("step runs at most {MAX_STEP_COUNT} frames a request"),
            ));
        }
        let frames = u64::from(request.count.max(1));
        if game.playback.is_some() {
            return match self.advance_replay(frames) {
                Ok(game_loop) => Handled::Reply(self.reply(
                    id,
                    response::Response::Step(proto::ResponseStep { game_loop }),
                )),
                Err(error) => Handled::Reply(self.refuse(id, error)),
            };
        }
        if game.lockstep() {
            return self.step_lockstep(id, connection, index, frames);
        }
        match self.advance(frames) {
            Ok(game_loop) => Handled::Reply(self.reply(
                id,
                response::Response::Step(proto::ResponseStep { game_loop }),
            )),
            Err(error) => Handled::Reply(self.refuse(id, error)),
        }
    }

    /// A lockstep seat's step: seal its staged actions into the exchange at
    /// the committed frame, pledge frame `F + count`, and park until the
    /// barrier lets it run (or the seat is defeated or the match stops).
    fn step_lockstep(&mut self, id: u32, connection: ConnId, index: usize, frames: u64) -> Handled {
        let Some(game) = &mut self.game else {
            return Handled::Reply(self.wrong_status(id, "step"));
        };
        let frame = game.game_loop();
        let (policy, max_ahead) = {
            let exchange = game.exchange.as_ref().expect("a lockstep exchange");
            (exchange.policy(), exchange.max_ahead_frames())
        };
        // The batch is transferred at the next frame the policy sends on, and
        // its records are stamped `execute_frame(T) + 1` there: the ledger
        // keeps the same tick so the outcome matches.
        let binary = game.scenario.sim().session().binary_frame();
        let transfer = next_send_frame(policy, binary);
        let execute_tick = u64::from(policy.execute_frame(transfer, max_ahead)) + 1;
        let house = game.seats[index].house;
        let sealed = game.seats[index].book.ledger.seal(house, execute_tick);
        game.exchange
            .as_mut()
            .expect("a lockstep exchange")
            .stage(house, sealed);
        game.seats[index].pledge = Some(frame.saturating_add(frames));
        self.pump();
        let Some(game) = &mut self.game else {
            return Handled::Reply(self.refuse(
                id,
                "the step's frame could not be finished; the match was dropped",
            ));
        };
        match game.seats[index].step_answer.take() {
            Some(game_loop) => Handled::Reply(self.reply(
                id,
                response::Response::Step(proto::ResponseStep { game_loop }),
            )),
            None => Handled::AwaitStep {
                id,
                connection,
                generation: self.generation,
            },
        }
    }

    /// Run the barrier forward: answer the seats whose pledged frame was
    /// reached, whose house was defeated or whose match stopped, and advance
    /// to the smallest pledge once every active seat has one.
    fn pump(&mut self) {
        let Some(game) = self.game.as_ref() else {
            return;
        };
        if !game.lockstep() || !game.started || game.playback.is_some() {
            return;
        }
        self.answer_settled_pledges();
        let target = {
            let Some(game) = &self.game else {
                return;
            };
            if game.end.is_some() {
                return;
            }
            let active = game.active_seats();
            if active.is_empty() {
                return;
            }
            if !active
                .iter()
                .all(|&index| game.seats[index].pledge.is_some())
            {
                return;
            }
            let target = active
                .iter()
                .filter_map(|&index| game.seats[index].pledge)
                .min()
                .unwrap_or_else(|| game.game_loop());
            if target <= game.game_loop() {
                Game::answer_pledges_reached(&mut self.game);
                return;
            }
            target
        };
        let Some(game) = self.game.as_ref() else {
            return;
        };
        let frames = target.saturating_sub(game.game_loop());
        if let Err(error) = self.advance(frames) {
            log::error!("{error}");
            return;
        }
        self.answer_settled_pledges();
        Game::answer_pledges_reached(&mut self.game);
    }

    /// Answer the pledges of seats that no longer wait: the match stopped,
    /// the house was defeated, the seat detached, or the pledged frame was
    /// reached.
    fn answer_settled_pledges(&mut self) {
        loop {
            let Some(game) = &mut self.game else {
                return;
            };
            let reached = game.game_loop();
            let ended = game.end.is_some();
            let mut answered = false;
            for index in 0..game.seats.len() {
                let defeated = game.house_defeated(index);
                let seat = &mut game.seats[index];
                if let Some(pledge) = seat.pledge
                    && (pledge <= reached || ended || defeated || seat.detached)
                {
                    seat.step_answer.get_or_insert(reached);
                    seat.pledge = None;
                    answered = true;
                }
            }
            game.refresh_barrier();
            if !answered {
                return;
            }
        }
    }

    /// Run up to `frames` frames, stopping at the match's end. Returns the
    /// frame reached. A frame the simulation cannot finish ends the match
    /// for good: its state is no longer one the game would reach.
    fn advance(&mut self, frames: u64) -> Result<u64, String> {
        let lockstep = self.game.as_ref().is_some_and(Game::lockstep);
        let ran = catch_unwind(AssertUnwindSafe(|| {
            let game = self.game.as_mut().expect("advance needs a match");
            if lockstep {
                advance_lockstep(game, frames)
            } else {
                advance_offline(game, frames)
            }
        }));
        match ran {
            Ok(Ok(game_loop)) => Ok(game_loop),
            Ok(Err(error)) => {
                self.set_game(None);
                Err(format!("{error}; the match was dropped"))
            }
            Err(panic) => {
                self.set_game(None);
                self.assets = None;
                Err(format!(
                    "the simulation failed: {}; the match was dropped",
                    panic_text(&panic)
                ))
            }
        }
    }

    /// `quick_save` (RFC 0002 section 18): the match between frames, with no
    /// action staged, kept in memory with the seat's bookkeeping.
    fn quick_save(&mut self, id: u32) -> proto::Response {
        let Some(game) = &mut self.game else {
            return self.wrong_status(id, "quick_save");
        };
        if game.setup.realtime {
            return self.refuse(id, "a realtime match cannot be quick saved");
        }
        if game.playback.is_some() {
            return self.refuse(id, "a replay is not quick saved: start it again");
        }
        if game.seats.iter().any(|seat| seat.book.ledger.has_staged()) {
            return self.refuse(id, "quick_save needs no action staged: step first");
        }
        // The exchange's queues are not part of a quick save: a save taken
        // with sealed commands waiting would lose them.
        if game.seats.iter().any(|seat| seat.pledge.is_some())
            || game
                .exchange
                .as_ref()
                .is_some_and(|exchange| exchange.pending() > 0)
        {
            return self.refuse(id, "quick_save needs no step waiting: let the barrier open");
        }
        let world = match game.scenario.sim().checkpoint() {
            Ok(world) => world,
            Err(why) => return self.refuse(id, format!("the match cannot be saved: {why}")),
        };
        let saved = proto::ResponseQuickSave {
            game_loop: world.tick(),
            state_hash: world.state_hash(),
        };
        game.quick_save = Some(QuickSave {
            world,
            recording: game.recording.clone(),
            end: game.end.clone(),
            books: game.seats.iter().map(|seat| seat.book.clone()).collect(),
        });
        self.reply(id, response::Response::QuickSave(saved))
    }

    /// `quick_load`: back to the quick save, which stays for another load.
    fn quick_load(&mut self, id: u32) -> proto::Response {
        let Some(game) = &mut self.game else {
            return self.wrong_status(id, "quick_load");
        };
        let Some(saved) = &game.quick_save else {
            return self.refuse(id, "this match has no quick save");
        };
        let world = match saved.world.restore() {
            Ok(world) => world,
            Err(why) => {
                return self.refuse(id, format!("the quick save cannot be restored: {why}"));
            }
        };
        game.scenario.runtime.simulation = world;
        game.recording = saved.recording.clone();
        game.end = saved.end.clone();
        // The commands sealed into the exchange after the save belong to the
        // match that was loaded away.
        if let Some(exchange) = game.exchange.as_mut() {
            exchange.clear();
        }
        for (seat, book) in game.seats.iter_mut().zip(&saved.books) {
            seat.book = book.clone();
        }
        // A step parked before the load answers at the loaded frame: the
        // connection waits for it, and the match it pledged into is gone.
        let loaded_frame = game.game_loop();
        for seat in &mut game.seats {
            seat.book.observe_first = true;
            if seat.pledge.is_some() {
                seat.step_answer = Some(loaded_frame);
            }
            seat.pledge = None;
        }
        game.barrier_since = None;
        let loaded = proto::ResponseQuickLoad {
            game_loop: saved.world.tick(),
            state_hash: saved.world.state_hash(),
        };
        self.reply(id, response::Response::QuickLoad(loaded))
    }

    /// `RequestDebug` (RFC 0002 section 16): each command in order, between
    /// frames. A command that changes the match runs as a debug service input
    /// ([`DebugServiceInput`]) with the boundaries a frame of this session
    /// lends (the seat's sidebar strip). A command the match cannot have (an
    /// unknown player, type or property) stops the batch; the ones before it
    /// stay applied, and the refusal says how many.
    fn debug(&mut self, id: u32, request: &proto::RequestDebug) -> proto::Response {
        use proto::{debug_command::Command, debug_result};
        let Some(game) = &mut self.game else {
            return self.wrong_status(id, "debug");
        };
        if !game.setup.allow_debug {
            return self.refuse(id, "this match was not created with allow_debug");
        }
        let mut result = Vec::with_capacity(request.debug.len());
        for (index, command) in request.debug.iter().enumerate() {
            let Some(command) = &command.command else {
                return self.refuse(
                    id,
                    "a debug command names no kind this version of the API knows",
                );
            };
            let input = match command {
                Command::StateHash(command) => {
                    let sim = game.scenario.sim();
                    let owners = if command.owners {
                        sim.state_hash_owners()
                            .iter()
                            .map(|&(name, hash)| proto::OwnerHash {
                                name: name.to_owned(),
                                hash,
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    result.push(proto::DebugResult {
                        result: Some(debug_result::Result::StateHash(proto::StateHash {
                            game_loop: game.game_loop(),
                            hash: sim.state_hash(),
                            owners,
                        })),
                    });
                    continue;
                }
                Command::TestProcess(test) => {
                    test_process(test);
                    result.push(proto::DebugResult {
                        result: Some(debug_result::Result::Applied(proto::DebugApplied::default())),
                    });
                    continue;
                }
                command => match debug_input(command) {
                    Ok(input) => input,
                    Err(why) => return self.refuse(id, format!("debug command {index}: {why}")),
                },
            };
            let Some(first) = game.seats.first() else {
                return self.refuse(id, "this match has no seat to lend a strip to debug");
            };
            let strip = game
                .scenario
                .sim()
                .production()
                .factories()
                .strip_visits(first.house);
            let mut clear_request = |_: vera20k_core::sim::intern::InternedId| {};
            let mut effects = FrameEffects::default()
                .with_production_strip(&strip)
                .with_production_request_cleared(&mut clear_request);
            let runtime = &mut game.scenario.runtime;
            match game.recording.apply_debug(
                &mut runtime.simulation,
                &runtime.resources.rules,
                &mut effects,
                input,
            ) {
                Ok(outcome) => result.push(proto::DebugResult {
                    result: Some(debug_result::Result::Applied(proto::DebugApplied {
                        created: outcome.created,
                        refused: outcome.refused,
                    })),
                }),
                Err(why) => {
                    return self.refuse(
                        id,
                        format!("debug command {index}: {why}; the {index} before it applied"),
                    );
                }
            }
        }
        self.reply(
            id,
            response::Response::Debug(proto::ResponseDebug { result }),
        )
    }
}

/// The service input of a debug command that changes the match.
fn debug_input(command: &proto::debug_command::Command) -> Result<DebugServiceInput, String> {
    use proto::debug_command::Command;
    use proto::debug_set_unit_value::Property;
    Ok(match command {
        Command::CreateUnit(create) => {
            let cell = create.cell.as_ref().ok_or("create_unit needs a cell")?;
            let coordinate =
                |value: u32| u16::try_from(value).map_err(|_| "the cell is off the map");
            DebugServiceInput::CreateUnits {
                type_name: create.r#type.clone(),
                house: create.player_id,
                cell: (coordinate(cell.x)?, coordinate(cell.y)?),
                count: create.count.max(1),
            }
        }
        Command::KillUnit(kill) => DebugServiceInput::KillUnits {
            tags: kill.tags.clone(),
        },
        Command::SetUnitValue(set) => DebugServiceInput::SetUnitValue {
            tag: set.tag,
            property: match set.property() {
                Property::Health => DebugUnitProperty::Health,
                Property::Ammo => DebugUnitProperty::Ammo,
                Property::Rank => DebugUnitProperty::Rank,
                Property::Owner => DebugUnitProperty::Owner,
                Property::Mission => DebugUnitProperty::Mission,
                Property::Unspecified => return Err("set_unit_value names no property".into()),
            },
            value: set.value,
        },
        Command::AddCredits(credits) => DebugServiceInput::AddCredits {
            house: credits.player_id,
            amount: credits.amount,
        },
        Command::TechAll(switch) => DebugServiceInput::HouseControl {
            house: switch.player_id,
            control: DebugHouseControl::IgnorePrerequisites,
            on: switch.on,
        },
        Command::InstantBuild(switch) => DebugServiceInput::HouseControl {
            house: switch.player_id,
            control: DebugHouseControl::InstantProduction,
            on: switch.on,
        },
        Command::EndGame(end) => DebugServiceInput::EndGame {
            house: end.player_id,
            win: match end.result() {
                proto::Result::Victory => true,
                proto::Result::Defeat | proto::Result::Unspecified => false,
                proto::Result::Undecided => return Err("end_game needs a result".into()),
            },
        },
        Command::SetScore(score) => DebugServiceInput::SetScore {
            house: score.player_id,
            value: score.value,
        },
        Command::RevealMap(reveal) => DebugServiceInput::RevealMap {
            house: reveal.player_id,
        },
        Command::TriggerAction(action) => DebugServiceInput::TriggerAction {
            kind: action.kind,
            target: action.target,
            params: ActionParams {
                id: action.id,
                arg: action.arg,
                arg2: action.arg2,
                value: action.value,
                value2: action.value2,
                cell: action.cell,
                house: action.house,
                other: action.other,
                ..ActionParams::default()
            },
        },
        Command::StateHash(_) | Command::TestProcess(_) => {
            return Err("not a match command".into());
        }
    })
}

/// `DebugTestProcess`: the server process misbehaves on purpose.
fn test_process(test: &proto::DebugTestProcess) {
    use proto::debug_test_process::Test;
    match test.test() {
        Test::Hang if test.delay_ms == 0 => loop {
            std::thread::sleep(Duration::from_secs(3600));
        },
        Test::Hang => std::thread::sleep(Duration::from_millis(u64::from(test.delay_ms))),
        Test::Crash => std::process::abort(),
        Test::Exit => std::process::exit(0),
        Test::Unspecified => {}
    }
}

/// Why an uploaded map was not stored.
enum StoreError {
    Name,
    Data,
    Write,
}

impl Game {
    fn game_loop(&self) -> u64 {
        self.scenario.sim().session().tick()
    }

    /// Whether the match runs the network rules: the per-seat exchange is
    /// installed only for a lockstep match, never for a replay.
    fn lockstep(&self) -> bool {
        self.exchange.is_some()
    }

    /// The seat `connection` holds, including a detached one still waiting
    /// for the answer to a request it sent.
    fn seat_index(&self, connection: ConnId) -> Option<usize> {
        self.seats
            .iter()
            .position(|seat| seat.connection == Some(connection))
    }

    /// The seats the barrier waits for: joined, not detached, and their
    /// house still playing.
    fn active_seats(&self) -> Vec<usize> {
        (0..self.seats.len())
            .filter(|&index| self.active(index))
            .collect()
    }

    fn active(&self, index: usize) -> bool {
        let seat = &self.seats[index];
        !seat.detached && seat.connection.is_some() && !self.house_defeated(index)
    }

    /// Whether the seat's house is out of the match (defeated, or gone).
    fn house_defeated(&self, index: usize) -> bool {
        self.scenario
            .sim()
            .houses()
            .get(&self.seats[index].house)
            .is_none_or(HouseState::is_defeated)
    }

    fn join_response(&self, index: usize) -> proto::ResponseJoinGame {
        proto::ResponseJoinGame {
            error: proto::response_join_game::Error::Unspecified as i32,
            error_details: String::new(),
            player_id: self.seats[index].player_id,
        }
    }

    /// Answer every pledge whose frame the match has reached; the rest stay
    /// pledged.
    fn answer_pledges_reached(game: &mut Option<Game>) {
        let Some(game) = game.as_mut() else {
            return;
        };
        let reached = game.game_loop();
        for seat in &mut game.seats {
            if seat.pledge.is_some_and(|pledge| pledge <= reached) {
                seat.step_answer.get_or_insert(reached);
                seat.pledge = None;
            }
        }
        game.refresh_barrier();
    }

    /// Say when the barrier began waiting for a step. It waits while at least
    /// one active seat has pledged and another has not; the timeout measures
    /// that wait.
    fn refresh_barrier(&mut self) {
        if !self.lockstep() || !self.started || self.end.is_some() {
            self.barrier_since = None;
            return;
        }
        let active = self.active_seats();
        if active.is_empty() {
            self.barrier_since = None;
            return;
        }
        let pledged: Vec<bool> = active
            .iter()
            .map(|&index| self.seats[index].pledge.is_some())
            .collect();
        if pledged.iter().any(|&pledged| pledged) && !pledged.iter().all(|&pledged| pledged) {
            self.barrier_since.get_or_insert_with(Instant::now);
        } else {
            self.barrier_since = None;
        }
    }

    /// Whether the match has stopped after the frame just run.
    ///
    /// A Skirmish is decided when the game decides the seat's house: it is
    /// defeated (`HouseClass::MPlayer_Defeated @ 0x004FC0B0`), or flagged to
    /// win or lose by the same function's completion or by a map's script,
    /// or the game has admitted the result for it (`HouseClass::AI
    /// @ 0x004F8440`, after the announcement's wait). A lockstep match is
    /// decided by the network completion
    /// (`Simulation::network_match_winners`, `MPlayer_Defeated4FC3DE..6B7`):
    /// each human house gets its win or lose flag, and only then is there a
    /// winner.
    fn ended(&self) -> Option<End> {
        let decided = if self.lockstep() {
            self.lockstep_decided().is_some()
        } else {
            self.decided().is_some()
        };
        decided
            .then(|| self.end_with(proto::EndReason::Game))
            .or_else(|| self.loop_limit())
    }

    /// The end a network match's completion gives
    /// (`Simulation::network_match_winners`): the winners flagged and the
    /// houses that lost defeated. A live match and a replay of one decide the
    /// same way.
    fn lockstep_decided(&self) -> Option<End> {
        self.scenario
            .sim()
            .network_match_winners()
            .is_some()
            .then(|| self.end_with(proto::EndReason::Game))
    }

    /// The end a replay reaches: the network completion for a lockstep
    /// replay, the observed house's result for a Skirmish's.
    fn replay_decided(&self) -> Option<End> {
        if self.setup.topology == proto::Topology::Lockstep {
            self.lockstep_decided()
        } else {
            self.decided()
        }
    }

    /// The end a loop limit gives, when the match reached it.
    fn loop_limit(&self) -> Option<End> {
        (self.setup.max_game_loops != 0 && self.game_loop() >= self.setup.max_game_loops)
            .then(|| self.end_with(proto::EndReason::LoopLimit))
    }

    /// The end the game has decided for a Skirmish's or a replay's one seat.
    fn decided(&self) -> Option<End> {
        let sim = self.scenario.sim();
        let seat = sim.houses().get(&self.seats.first()?.house)?;
        (result_of(seat) != proto::Result::Undecided || sim.session().outcome_request().is_some())
            .then(|| self.end_with(proto::EndReason::Game))
    }

    /// The match stopped for `reason`, with each non-passive house's result.
    fn end_with(&self, reason: proto::EndReason) -> End {
        // Each house's result as a replay ending keeps it: the admitted
        // result is the local house's (the seat's in a match, the recording
        // seat's in a replay).
        let results = vera20k_core::sim::replay::house_results(self.scenario.sim())
            .iter()
            .map(replay::player_result)
            .collect();
        End { reason, results }
    }

    /// Keep one frame's reports for seat `index`: the actions that executed
    /// and the refusals (in a replay, its labels), its events and alerts, and
    /// its score bookkeeping.
    fn keep_frame(
        &mut self,
        index: usize,
        output: &SimFrameOutput,
        actions: Vec<proto::ExecutedAction>,
        errors: Vec<proto::ActionError>,
    ) {
        let reached = self.game_loop();
        let outbox = self.scenario.runtime.simulation.take_client_outbox();
        keep_seat_frame(
            &self.scenario,
            &mut self.seats[index],
            &outbox,
            output,
            actions,
            errors,
            reached,
        );
    }

    /// The observation of the current frame: the seat's view, or the whole
    /// map's. `seat` is the view's seat (an administrator without one reads
    /// the first seat's), and `deliver` takes that seat's reports into the
    /// answer.
    fn observation(
        &mut self,
        options: ObservationOptions,
        seat: Option<usize>,
        deliver: bool,
    ) -> proto::ResponseObservation {
        let view = seat.or_else(|| (!self.seats.is_empty()).then_some(0));
        let (mut player_result, end_reason) = match &self.end {
            Some(end) => (end.results.clone(), end.reason),
            None => (Vec::new(), proto::EndReason::Unspecified),
        };
        // Everyone's view of a replay is the whole map's.
        let everyone = self
            .playback
            .as_ref()
            .is_some_and(|playback| playback.observed.is_none());
        let reader = match view {
            Some(index) if !options.disable_fog && !everyone => {
                Reader::Seat(self.seats[index].player_id)
            }
            _ => Reader::WholeMap,
        };
        let (mut player_common, mut raw_data) =
            raw::observe::observe(&self.scenario, reader, self.frame, options.projectiles);
        let color = view.map(|index| self.seat_color(index)).unwrap_or_default();
        if let Some(common) = &mut player_common {
            common.color = color;
        }
        let score = view.and_then(|index| {
            player_common.as_ref().map(|_| {
                self.seats[index].book.score.score(
                    &self.scenario,
                    self.seats[index].player_id,
                    self.game_loop(),
                )
            })
        });
        // A seat whose house is defeated while the match runs sees its own
        // defeat; the other houses' results are not its business until the
        // match stops.
        if self.end.is_none()
            && let Some(index) = view
            && self.house_defeated(index)
        {
            player_result = vec![proto::PlayerResult {
                player_id: self.seats[index].player_id,
                result: proto::Result::Defeat as i32,
            }];
        }
        let (delivery, detached) = if deliver {
            let index = view.expect("delivering observation has a seat");
            let book = &mut self.seats[index].book;
            book.observe_first = false;
            (
                book.reports.deliver(),
                std::mem::take(&mut book.detach_reports),
            )
        } else {
            (Delivery::default(), Vec::new())
        };
        raw_data.events = delivery.events;
        raw_data.alerts = delivery.alerts;
        proto::ResponseObservation {
            observation: Some(proto::Observation {
                game_loop: self.game_loop(),
                score,
                player_common,
                raw_data: Some(raw_data),
            }),
            player_result,
            end_reason: end_reason as i32,
            actions: delivery.actions,
            action_errors: delivery.errors,
            report: deliver.then_some(delivery.range),
            detached,
        }
    }

    /// A seat's `[Colors]` scheme: its launch row's color priority, mapped
    /// as the launch maps it (`Game_GetLinkedColor @ 0x0069A310` through the
    /// build's `SkirmishColorMode`, `populate_launch_houses`). A replay
    /// keeps no row for an observed house: its color is empty.
    fn seat_color(&self, index: usize) -> String {
        let Some(launch) = &self.setup.launch else {
            return String::new();
        };
        let rules = &self.scenario.runtime.resources.rules;
        let priority = i32::from(launch.humans.get(index).map_or_else(
            || launch.local_slot().color_index,
            |human| human.slot.color_index,
        ));
        let entry = rules.skirmish_colors().entry_for_priority(priority);
        rules
            .color_schemes
            .get(entry)
            .map(|scheme| scheme.name.clone())
            .unwrap_or_default()
    }

    fn info(&self) -> proto::ResponseGameInfo {
        let sim = self.scenario.sim();
        let session = sim.session();
        let header = &self.scenario.map.header;
        let (byte_length, sha256) = self
            .scenario
            .source
            .physical_identity()
            .map_or((0, String::new()), |(length, sha256)| {
                (length as u64, sha256.to_owned())
            });
        let player_info = sim
            .houses()
            .in_order()
            .enumerate()
            .map(|(index, house)| {
                let seat = self.seats.iter().find(|seat| seat.house == house.name());
                let kind = if seat.is_some() || house.is_human() {
                    proto::PlayerType::Participant
                } else if house.multiplay_passive() {
                    proto::PlayerType::MapHouse
                } else {
                    proto::PlayerType::Computer
                };
                let difficulty = match house.difficulty() {
                    _ if kind != proto::PlayerType::Computer => proto::Difficulty::Unspecified,
                    HouseDifficulty::Easy => proto::Difficulty::Easy,
                    HouseDifficulty::Normal => proto::Difficulty::Normal,
                    HouseDifficulty::Hard => proto::Difficulty::Hard,
                };
                let name_of = |id: InternedId| {
                    sim.interner()
                        .try_resolve(id)
                        .unwrap_or_default()
                        .to_owned()
                };
                proto::PlayerInfo {
                    player_id: index as u32,
                    r#type: kind as i32,
                    name: name_of(house.name()),
                    country: house.country().map(name_of).unwrap_or_default(),
                    difficulty: difficulty as i32,
                    passive: house.multiplay_passive(),
                    detached: seat.is_some_and(|seat| seat.detached),
                }
            })
            .collect();
        let options = session.game_options();
        proto::ResponseGameInfo {
            map: Some(proto::MapInfo {
                name: self.setup.map_label.clone(),
                sha256,
                byte_length,
                theater: header.theater.clone(),
                width: header.width,
                height: header.height,
                local_left: header.local_left,
                local_top: header.local_top,
                local_width: header.local_width,
                local_height: header.local_height,
            }),
            game_mode: self.setup.mode_id,
            topology: self.setup.topology as i32,
            realtime: self.setup.realtime,
            random_seed: self.setup.seed,
            player_info,
            options: Some(proto::GameOptions {
                starting_credits: Some(options.starting_credits),
                unit_count: Some(options.unit_count),
                tech_level: Some(options.tech_level),
                game_speed: Some(options.game_speed),
                short_game: Some(options.short_game),
                bases: Some(options.bases),
                bridges_destroyable: Some(options.bridges_destroyable),
                super_weapons: Some(options.super_weapons),
                build_off_ally: Some(options.build_off_ally),
                crates: Some(options.crates),
                mcv_redeploy: Some(options.mcv_redeploy),
                fog_of_war: Some(options.fog_of_war),
                shroud: Some(options.shroud),
                tiberium_grows: Some(options.tiberium_grows),
                multi_engineer: Some(options.multi_engineer),
                harvester_truce: Some(options.harvester_truce),
                ally_change_allowed: Some(options.ally_change_allowed),
            }),
            rules_hash: self
                .scenario
                .runtime
                .resources
                .rules
                .simulation_config_hash(),
            build: Some(build_info()),
            debug_allowed: self.setup.allow_debug,
            max_game_loops: self.setup.max_game_loops,
            start_raw: Some(self.start_raw.clone()),
            whole_map_view_allowed: self.setup.allow_whole_map_view,
            action_delay_frames: self.setup.action_delay_frames,
        }
    }
}

/// The frame a send policy next transfers a seat's queue: the committed
/// frame itself when it sends every frame, else the next boundary.
fn next_send_frame(policy: NetworkSendPolicy, frame: u32) -> u32 {
    match policy {
        NetworkSendPolicy::Local | NetworkSendPolicy::EveryFrame => frame,
        NetworkSendPolicy::FrameSendRate2 { frame_send_rate } => {
            let rate = frame_send_rate.get();
            frame + (rate - frame % rate) % rate
        }
    }
}

/// Keep one frame's events, alerts and score for `seat`, from the outbox the
/// frame produced once for every seat.
fn keep_seat_frame(
    scenario: &HeadlessScenario,
    seat: &mut Seat,
    outbox: &vera20k_core::sim::ext_modules::ClientOutbox,
    output: &SimFrameOutput,
    actions: Vec<proto::ExecutedAction>,
    errors: Vec<proto::ActionError>,
    reached: u64,
) {
    let player_id = seat.player_id;
    let book = &mut seat.book;
    book.score.frame(
        scenario,
        player_id,
        outbox,
        &book.events,
        actions.len(),
        reached,
    );
    let events = raw::events::frame_events(&mut book.events, scenario, player_id, outbox, reached);
    let alerts = raw::alerts::frame_alerts(scenario, player_id, output, reached);
    book.reports.keep(FrameReports {
        actions,
        errors,
        events,
        alerts,
    });
}

/// Run `frames` of a Skirmish (or a replay's live frames): one seat, whose
/// staged actions the first frame seals, and whose strip the frame lends.
fn advance_offline(game: &mut Game, frames: u64) -> Result<u64, String> {
    for frame in 0..frames {
        if game.end.is_some() {
            break;
        }
        let game_loop = game.game_loop();
        // The first frame seals what the seat sent since its last step: due
        // on the next frame, plus the match's delay.
        let commands = if frame == 0 {
            let due = game_loop + 1 + u64::from(game.setup.action_delay_frames);
            let house = game.seats[0].house;
            game.seats[0].book.ledger.seal(house, due)
        } else {
            Vec::new()
        };
        // The seat's sidebar strip, as one that lists every factory it runs:
        // completion is announced and a finished unit leaves its factory as
        // the window's strip makes it. The API keeps no cameo requests, so a
        // cleared one needs no bookkeeping.
        let strip = game
            .scenario
            .sim()
            .production()
            .factories()
            .strip_visits(game.seats[0].house);
        let mut clear_request = |_: InternedId| {};
        let seats = &mut game.seats;
        let mut observe_outcome =
            |command: &CommandEnvelope, from_player: bool, outcome: Result<(), CommandRefusal>| {
                seats[0]
                    .book
                    .ledger
                    .outcome(command, from_player, outcome, game_loop + 1);
            };
        let mut effects = FrameEffects::default()
            .with_production_strip(&strip)
            .with_production_request_cleared(&mut clear_request)
            .with_command_outcome(&mut observe_outcome);
        let mut output = game
            .scenario
            .runtime
            .advance_frame(&commands, SIM_TICK_MS, TickLane::Ordinary, &mut effects)
            .map_err(|error| {
                format!(
                    "frame {} could not be finished: {}",
                    error.tick, error.cause
                )
            })?;
        game.recording.frame(&mut output);
        let reached = game.game_loop();
        let outbox = game.scenario.runtime.simulation.take_client_outbox();
        let seat = &mut game.seats[0];
        seat.book.ledger.after_frame(reached);
        let (actions, errors) = seat.book.ledger.take_report();
        keep_seat_frame(
            &game.scenario,
            seat,
            &outbox,
            &output,
            actions,
            errors,
            reached,
        );
        game.end = game.ended();
    }
    Ok(game.game_loop())
}

/// Run `frames` of a lockstep match: every seat's strip at the boundary,
/// the exchange's transfer, then one frame whose refusals are routed to the
/// seat that owns the command.
fn advance_lockstep(game: &mut Game, frames: u64) -> Result<u64, String> {
    for _ in 0..frames {
        if game.end.is_some() {
            break;
        }
        // Every connected seat's sidebar strip runs at this boundary, as
        // each client's would; a mobile completion is sent by that seat's
        // next transfer. A detached seat has no client and no strip: its
        // house's production waits, as no one would take it.
        let mut strips = Vec::with_capacity(game.seats.len());
        for seat in &game.seats {
            if seat.detached {
                continue;
            }
            let visits = game
                .scenario
                .sim()
                .production()
                .factories()
                .strip_visits(seat.house);
            strips.push((seat.house, visits));
        }
        for (house, visits) in strips {
            let mut clear_request = |_: InternedId| {};
            let runtime = &mut game.scenario.runtime;
            let rules = &runtime.resources.rules;
            game.exchange
                .as_mut()
                .expect("a lockstep exchange")
                .publish_strip(
                    &mut runtime.simulation,
                    rules,
                    house,
                    &visits,
                    &mut clear_request,
                );
        }
        let commands = game
            .exchange
            .as_mut()
            .expect("a lockstep exchange")
            .take_frame(game.scenario.sim());
        let frame_loop = game.game_loop();
        let seats = &mut game.seats;
        let mut observe_outcome =
            |command: &CommandEnvelope, from_player: bool, outcome: Result<(), CommandRefusal>| {
                let Some(index) = seats.iter().position(|seat| seat.house == command.owner) else {
                    return;
                };
                seats[index]
                    .book
                    .ledger
                    .outcome(command, from_player, outcome, frame_loop + 1);
            };
        let mut effects = FrameEffects::default().with_command_outcome(&mut observe_outcome);
        let mut output = game
            .scenario
            .runtime
            .advance_frame(&commands, SIM_TICK_MS, TickLane::Ordinary, &mut effects)
            .map_err(|error| {
                format!(
                    "frame {} could not be finished: {}",
                    error.tick, error.cause
                )
            })?;
        game.recording.frame(&mut output);
        let reached = game.game_loop();
        let outbox = game.scenario.runtime.simulation.take_client_outbox();
        for index in 0..game.seats.len() {
            let seat = &mut game.seats[index];
            seat.book.ledger.after_frame(reached);
            let (actions, errors) = seat.book.ledger.take_report();
            keep_seat_frame(
                &game.scenario,
                seat,
                &outbox,
                &output,
                actions,
                errors,
                reached,
            );
        }
        game.end = game.ended();
    }
    Ok(game.game_loop())
}

/// A house's result as the game holds it: the win and lose flags
/// (`HouseClass::Flag_To_Win @ 0x004FC9E0`, `Flag_To_Lose @ 0x004FCBD0`) and
/// the Defeated flag (`MPlayer_Defeated @ 0x004FC0B0`).
fn result_of(house: &HouseState) -> proto::Result {
    if house.has_won() {
        proto::Result::Victory
    } else if house.has_lost() || house.is_defeated() {
        proto::Result::Defeat
    } else {
        proto::Result::Undecided
    }
}

fn build_info() -> proto::BuildInfo {
    proto::BuildInfo {
        game_version: GAME_VERSION.to_owned(),
        api_version: crate::API_VERSION.to_owned(),
    }
}

/// Equality that takes the same time wherever two equal-length inputs differ.
pub(crate) fn same_bytes(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0u8, |difference, (a, b)| difference | (a ^ b))
            == 0
}

fn random_bytes<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes)
        .map_err(|error| format!("the system gave no random bytes: {error}"))?;
    Ok(bytes)
}

/// 128 random bits as lowercase hex: a seat's token, or the administrator's.
pub fn seat_token() -> Result<String, String> {
    let bytes = random_bytes::<16>()?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn drawn_seed() -> Result<u32, String> {
    random_bytes::<4>().map(u32::from_le_bytes)
}

fn panic_text(panic: &Box<dyn std::any::Any + Send>) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "no message".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{PlayerSetup, PlayerType, RequestCreateGame, request_create_game};

    const ADMIN: ConnId = 1;

    fn session(data_dir: &Path) -> Session {
        Session::new(SessionConfig {
            data_dir: data_dir.to_owned(),
            // One folder for the test process: the game's map folder is set
            // once per process.
            maps_dir: std::env::temp_dir()
                .join(format!("vera20k-api-tests-maps-{}", std::process::id())),
        })
    }

    fn send(session: &mut Session, admin: bool, kind: request::Request) -> proto::Response {
        let request = proto::Request {
            id: 7,
            request: Some(kind),
        };
        match session.handle(ADMIN, admin, request) {
            Handled::Reply(response) => response,
            Handled::AwaitLoop { .. } => panic!("a stepped match parks no observation"),
            Handled::AwaitJoin { .. } | Handled::AwaitStep { .. } => {
                panic!("an offline match parks no join or step")
            }
        }
    }

    /// The game folder, for the tests that play a retail map.
    fn retail_dir() -> PathBuf {
        PathBuf::from(std::env::var_os("RA2_DIR").expect("set RA2_DIR to the game folder"))
    }

    /// Run a test body on the stack the server gives its session thread.
    fn on_game_stack(body: impl FnOnce() + Send + 'static) {
        let thread = std::thread::Builder::new()
            .stack_size(vera20k_core::util::GAME_STACK_BYTES)
            .spawn(body)
            .expect("start the test's thread");
        if let Err(panic) = thread.join() {
            std::panic::resume_unwind(panic);
        }
    }

    fn skirmish(seed: u32) -> request::Request {
        let row = |kind: PlayerType, difficulty: proto::Difficulty| PlayerSetup {
            r#type: kind as i32,
            difficulty: difficulty as i32,
            ..Default::default()
        };
        request::Request::CreateGame(RequestCreateGame {
            map: Some(request_create_game::Map::InstalledMap(
                "XMP29U2.MAP".to_owned(),
            )),
            player_setup: vec![
                row(PlayerType::Participant, proto::Difficulty::Unspecified),
                row(PlayerType::Computer, proto::Difficulty::Easy),
            ],
            random_seed: Some(seed),
            allow_debug: true,
            ..Default::default()
        })
    }

    /// Create and join a match; returns the seat's player id.
    fn start(session: &mut Session, seed: u32) -> u32 {
        let Some(response::Response::CreateGame(created)) =
            send(session, true, skirmish(seed)).response
        else {
            panic!("create_game was refused");
        };
        assert_eq!(created.error_details, "");
        assert_eq!(session.status(), proto::Status::InitGame);
        let join = request::Request::JoinGame(proto::RequestJoinGame {
            seat_token: created.seat_tokens[0].clone(),
        });
        let Some(response::Response::JoinGame(joined)) = send(session, false, join).response else {
            panic!("join_game was refused");
        };
        assert_eq!(joined.error_details, "");
        assert_eq!(session.status(), proto::Status::InGame);
        joined.player_id
    }

    fn step(session: &mut Session, count: u32) -> u64 {
        let step = request::Request::Step(proto::RequestStep { count });
        match send(session, false, step).response {
            Some(response::Response::Step(step)) => step.game_loop,
            other => panic!("step was answered with {other:?}"),
        }
    }

    fn state_hash(session: &mut Session) -> u64 {
        let debug = request::Request::Debug(proto::RequestDebug {
            debug: vec![proto::DebugCommand {
                command: Some(proto::debug_command::Command::StateHash(
                    proto::DebugStateHash { owners: false },
                )),
            }],
        });
        match send(session, true, debug).response {
            Some(response::Response::Debug(debug)) => match &debug.result[0].result {
                Some(proto::debug_result::Result::StateHash(hash)) => hash.hash,
                other => panic!("no state hash: {other:?}"),
            },
            other => panic!("debug was answered with {other:?}"),
        }
    }

    #[test]
    fn a_request_without_its_role_or_status_is_refused_and_changes_nothing() {
        // No game folder is opened: every one of these stops before a load.
        let mut session = session(Path::new("/nonexistent"));
        let create = send(&mut session, false, skirmish(1));
        assert!(create.response.is_none());
        assert!(
            create.error[0].contains("administrator"),
            "{:?}",
            create.error
        );
        let step = send(
            &mut session,
            false,
            request::Request::Step(proto::RequestStep { count: 1 }),
        );
        assert!(
            step.error[0].contains("STATUS_LAUNCHED"),
            "{:?}",
            step.error
        );
        // A kind this version does not know (a later phase's field number)
        // decodes as no kind at all.
        let unknown = session.handle(ADMIN, true, proto::Request::default());
        let Handled::Reply(unknown) = unknown else {
            panic!("an unknown request is answered at once");
        };
        assert_eq!(unknown.error.len(), 1);
        assert_eq!(session.status(), proto::Status::Launched);
    }

    #[test]
    #[ignore = "requires the retail install: plays the first frames of a stock map"]
    fn the_same_seed_plays_the_same_match_on_restart_and_on_a_new_session() {
        on_game_stack(|| {
            const FRAMES: u32 = 600;
            let mut first = session(&retail_dir());
            start(&mut first, 11);
            assert_eq!(step(&mut first, FRAMES), u64::from(FRAMES));
            let played = state_hash(&mut first);

            // The same archives, a second match: nothing of the first stays.
            let restart = request::Request::RestartGame(proto::RequestRestartGame::default());
            assert!(send(&mut first, true, restart).error.is_empty());
            assert_eq!(first.game_loop(), Some(0));
            step(&mut first, FRAMES);
            assert_eq!(state_hash(&mut first), played);

            let mut second = session(&retail_dir());
            start(&mut second, 11);
            step(&mut second, FRAMES);
            assert_eq!(state_hash(&mut second), played);

            // Another seed is another match.
            let restart = request::Request::RestartGame(proto::RequestRestartGame {
                random_seed: Some(12),
            });
            assert!(send(&mut second, true, restart).error.is_empty());
            step(&mut second, FRAMES);
            assert_ne!(state_hash(&mut second), played);
        });
    }

    #[test]
    #[ignore = "requires the retail install: plays a stock map to its loop limit"]
    fn a_match_stops_at_its_loop_limit_and_names_every_playing_house() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let request::Request::CreateGame(mut create) = skirmish(3) else {
                unreachable!()
            };
            create.max_game_loops = 40;
            let Some(response::Response::CreateGame(created)) =
                send(&mut session, true, request::Request::CreateGame(create)).response
            else {
                panic!("create_game was refused");
            };
            let join = request::Request::JoinGame(proto::RequestJoinGame {
                seat_token: created.seat_tokens[0].clone(),
            });
            send(&mut session, false, join);
            // The step asks for more frames than the limit leaves.
            assert_eq!(step(&mut session, 100), 40);
            assert_eq!(session.status(), proto::Status::Ended);
            let observe = request::Request::Observation(proto::RequestObservation::default());
            let Some(response::Response::Observation(observation)) =
                send(&mut session, false, observe).response
            else {
                panic!("observation was refused");
            };
            assert_eq!(observation.end_reason(), proto::EndReason::LoopLimit);
            // The seat and its opponent, not the map's neutral houses.
            assert_eq!(observation.player_result.len(), 2);
            assert!(
                observation
                    .player_result
                    .iter()
                    .all(|result| result.result() == proto::Result::Undecided)
            );
            // An ended match takes no more steps.
            let step = request::Request::Step(proto::RequestStep { count: 1 });
            assert!(!send(&mut session, false, step).error.is_empty());
        });
    }

    #[test]
    #[ignore = "requires the retail install: keeps a copy of a stock map's file"]
    fn an_upload_never_takes_the_name_of_a_map_the_game_ships() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let (bytes, _) = session
                .assets()
                .unwrap()
                .get_with_source("XMP29U2.MAP")
                .expect("the stock map is in the archives");
            let save = |session: &mut Session| {
                let kind = request::Request::SaveMap(proto::RequestSaveMap {
                    map: Some(proto::MapData {
                        name: "xmp29u2.map".to_owned(),
                        data: bytes.to_vec(),
                    }),
                });
                match send(session, true, kind).response {
                    Some(response::Response::SaveMap(saved)) => saved,
                    other => panic!("save_map was answered with {other:?}"),
                }
            };
            let first = save(&mut session);
            assert_eq!(first.error_details, "");
            // A file named like the archive's map would replace it in every
            // later lookup, so the upload is kept under a name of its own.
            assert!(
                !first.name.eq_ignore_ascii_case("XMP29U2.MAP"),
                "{}",
                first.name
            );
            // The same bytes again are the same kept file, not a third name.
            assert_eq!(save(&mut session).name, first.name);
        });
    }

    #[test]
    #[ignore = "requires the retail install: steps a stock map"]
    fn a_step_longer_than_the_limit_is_refused_and_runs_nothing() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            start(&mut session, 5);
            let step = request::Request::Step(proto::RequestStep {
                count: MAX_STEP_COUNT + 1,
            });
            let refused = send(&mut session, false, step);
            assert!(refused.response.is_none() && !refused.error.is_empty());
            assert_eq!(session.game_loop(), Some(0));
        });
    }

    fn observe(session: &mut Session) -> proto::ResponseObservation {
        let observe = request::Request::Observation(proto::RequestObservation::default());
        match send(session, false, observe).response {
            Some(response::Response::Observation(observation)) => observation,
            other => panic!("observation was answered with {other:?}"),
        }
    }

    #[test]
    #[ignore = "requires the retail install: deploys the seat's MCV on a stock map"]
    fn a_stepped_action_executes_on_the_frame_its_delay_names_and_is_echoed_once() {
        on_game_stack(|| {
            const DELAY: u32 = 3;
            let mut session = session(&retail_dir());
            let request::Request::CreateGame(mut create) = skirmish(9) else {
                unreachable!()
            };
            create.action_delay_frames = DELAY;
            let Some(response::Response::CreateGame(created)) =
                send(&mut session, true, request::Request::CreateGame(create)).response
            else {
                panic!("create_game was refused");
            };
            let join = request::Request::JoinGame(proto::RequestJoinGame {
                seat_token: created.seat_tokens[0].clone(),
            });
            send(&mut session, false, join);
            let sealed_at = step(&mut session, 10);
            let observation = observe(&mut session);
            let raw = observation.observation.unwrap().raw_data.unwrap();
            // The seat's country is drawn from the seed: either side's MCV.
            let mcv = raw
                .units
                .iter()
                .find(|unit| matches!(unit.unit_type.as_str(), "AMCV" | "SMCV" | "PCV"))
                .unwrap_or_else(|| panic!("the seat starts with its MCV: {:?}", raw.units))
                .tag;
            let deploy = proto::Action {
                action_id: 41,
                action: Some(proto::action::Action::Order(proto::ActionRawOrder {
                    command: 6,
                    unit_tags: vec![mcv],
                    ..Default::default()
                })),
            };
            let act = request::Request::Action(proto::RequestAction {
                actions: vec![deploy],
            });
            let Some(response::Response::Action(answer)) = send(&mut session, false, act).response
            else {
                panic!("action was refused");
            };
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess
            );

            // Sealed by the next step, for frame F + 1 + D: not before.
            for _ in 0..DELAY {
                step(&mut session, 1);
                let early = observe(&mut session);
                assert!(early.actions.is_empty(), "{:?}", early.actions);
            }
            assert_eq!(step(&mut session, 1), sealed_at + 1 + u64::from(DELAY));
            let executed = observe(&mut session);
            assert!(
                executed.action_errors.is_empty(),
                "{:?}",
                executed.action_errors
            );
            assert_eq!(executed.actions.len(), 1);
            assert_eq!(executed.actions[0].action_id, 41);
            assert_eq!(
                executed.actions[0].game_loop,
                sealed_at + 1 + u64::from(DELAY)
            );
            assert_eq!(executed.actions[0].unit_tags, vec![mcv]);
            // Reported once.
            assert!(observe(&mut session).actions.is_empty());
        });
    }

    #[test]
    #[ignore = "requires the retail install: loads a stock map"]
    fn start_raw_names_an_official_map_as_the_choose_map_list_does() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            start(&mut session, 2);
            let Some(response::Response::GameInfo(info)) = send(
                &mut session,
                true,
                request::Request::GameInfo(proto::RequestGameInfo {}),
            )
            .response
            else {
                panic!("game_info was refused");
            };
            let start_raw = info.start_raw.expect("the map at frame 0");
            let listed = session
                .map_entries()
                .unwrap()
                .into_iter()
                .find(|entry| entry.file_name.eq_ignore_ascii_case("XMP29U2.MAP"))
                .expect("The Alamo is listed");
            // An official map keeps its title and limits outside the file's
            // `[Basic]`, where `StartRaw` alone does not find them.
            assert!(!start_raw.map_name.is_empty());
            assert_eq!(start_raw.map_name, listed.display_name);
            assert_eq!(Some(start_raw.max_players), listed.max_players);
        });
    }

    /// `debug_test` (RFC 0002 QA plan): create, set a value, add credits,
    /// kill and end the game in one ordered batch, each answered in order;
    /// an unknown player stops a later batch with what applied before it.
    #[test]
    #[ignore = "requires the retail install: plays the first frames of a stock map"]
    fn a_debug_batch_applies_in_order_between_frames() {
        use proto::debug_command::Command;
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 3);
            step(&mut session, 1);
            let game = session.game.as_ref().expect("a match");
            let sim = game.scenario.sim();
            let mcv = sim.entities().owned_ids(
                game.seats[0].house,
                vera20k_core::map::entities::EntityCategory::Unit,
            )[0];
            let entity = sim.entities().get(mcv).expect("the seat's unit");
            let cell = proto::CellPoint {
                x: u32::from(entity.position.rx()),
                y: u32::from(entity.position.ry()),
            };
            let credits = sim
                .houses()
                .get(&game.seats[0].house)
                .expect("the seat")
                .economy()
                .credits();
            let batch = |commands: Vec<Command>| {
                request::Request::Debug(proto::RequestDebug {
                    debug: commands
                        .into_iter()
                        .map(|command| proto::DebugCommand {
                            command: Some(command),
                        })
                        .collect(),
                })
            };
            let create = Command::CreateUnit(proto::DebugCreateUnit {
                r#type: "E1".into(),
                player_id: seat,
                cell: Some(cell),
                count: 2,
            });
            let Some(response::Response::Debug(first)) =
                send(&mut session, true, batch(vec![create])).response
            else {
                panic!("debug was refused");
            };
            let applied = |result: &proto::DebugResult| match &result.result {
                Some(proto::debug_result::Result::Applied(applied)) => applied.clone(),
                other => panic!("not applied: {other:?}"),
            };
            let created = applied(&first.result[0]).created;
            assert_eq!(created.len(), 2);
            let commands = vec![
                Command::SetUnitValue(proto::DebugSetUnitValue {
                    tag: created[0],
                    property: proto::debug_set_unit_value::Property::Health as i32,
                    value: 40,
                }),
                Command::AddCredits(proto::DebugAddCredits {
                    player_id: seat,
                    amount: 500,
                }),
                Command::KillUnit(proto::DebugKillUnit {
                    tags: vec![created[1]],
                }),
                Command::EndGame(proto::DebugEndGame {
                    player_id: seat,
                    result: proto::Result::Defeat as i32,
                }),
            ];
            let Some(response::Response::Debug(second)) =
                send(&mut session, true, batch(commands)).response
            else {
                panic!("debug was refused");
            };
            assert_eq!(second.result.len(), 4);
            assert!(
                second
                    .result
                    .iter()
                    .all(|result| applied(result).refused == 0)
            );
            let game = session.game.as_ref().expect("a match");
            let sim = game.scenario.sim();
            let house = sim.houses().get(&game.seats[0].house).expect("the seat");
            assert_eq!(
                sim.entities()
                    .get(created[0])
                    .expect("alive")
                    .health
                    .current(),
                40
            );
            assert_eq!(house.economy().credits(), credits + 500);
            assert!(house.has_lost());

            let refused = send(
                &mut session,
                true,
                batch(vec![
                    Command::AddCredits(proto::DebugAddCredits {
                        player_id: seat,
                        amount: 1,
                    }),
                    Command::AddCredits(proto::DebugAddCredits {
                        player_id: 99,
                        amount: 1,
                    }),
                ]),
            );
            assert!(refused.response.is_none());
            assert!(
                refused.error[0].contains("debug command 1"),
                "{:?}",
                refused.error
            );
        });
    }

    /// `checkpoint_test` (RFC 0002 QA plan): a quick save taken with a
    /// delayed order in flight and a debug-created unit's events not yet
    /// delivered continues exactly: after `quick_load`, the same steps reach
    /// the same state hash at every frame and the same observations, and
    /// the seat must observe before it acts.
    #[test]
    #[ignore = "requires the retail install: plays the first frames of a stock map"]
    fn a_quick_load_continues_to_the_same_hash_at_every_frame() {
        use proto::debug_command::Command;
        on_game_stack(|| {
            const DELAY: u32 = 6;
            const FRAMES: usize = 90;
            let mut session = session(&retail_dir());
            let request::Request::CreateGame(mut create) = skirmish(11) else {
                unreachable!()
            };
            create.action_delay_frames = DELAY;
            let Some(response::Response::CreateGame(created)) =
                send(&mut session, true, request::Request::CreateGame(create)).response
            else {
                panic!("create_game was refused");
            };
            let join = request::Request::JoinGame(proto::RequestJoinGame {
                seat_token: created.seat_tokens[0].clone(),
            });
            let Some(response::Response::JoinGame(joined)) =
                send(&mut session, false, join).response
            else {
                panic!("join_game was refused");
            };
            step(&mut session, 20);
            let raw = observe(&mut session).observation.unwrap().raw_data.unwrap();
            let mcv = raw
                .units
                .iter()
                .find(|unit| matches!(unit.unit_type.as_str(), "AMCV" | "SMCV" | "PCV"))
                .expect("the seat's MCV");
            let deploy = proto::Action {
                action_id: 5,
                action: Some(proto::action::Action::Order(proto::ActionRawOrder {
                    command: 6,
                    unit_tags: vec![mcv.tag],
                    ..Default::default()
                })),
            };
            send(
                &mut session,
                false,
                request::Request::Action(proto::RequestAction {
                    actions: vec![deploy],
                }),
            );
            // Seals the order for a frame after the quick save.
            step(&mut session, 1);
            let create_unit = request::Request::Debug(proto::RequestDebug {
                debug: vec![proto::DebugCommand {
                    command: Some(Command::CreateUnit(proto::DebugCreateUnit {
                        r#type: "E1".into(),
                        player_id: joined.player_id,
                        cell: mcv.cell,
                        count: 3,
                    })),
                }],
            });
            send(&mut session, true, create_unit);
            let Some(response::Response::QuickSave(saved)) = send(
                &mut session,
                true,
                request::Request::QuickSave(proto::RequestQuickSave {}),
            )
            .response
            else {
                panic!("quick_save was refused");
            };

            let mut play = |session: &mut Session| {
                let mut hashes = Vec::with_capacity(FRAMES);
                let mut observations = Vec::with_capacity(FRAMES);
                for _ in 0..FRAMES {
                    step(session, 1);
                    hashes.push(state_hash(session));
                    observations.push(observe(session));
                }
                (hashes, observations)
            };
            let (hashes, observations) = play(&mut session);
            assert!(
                observations
                    .iter()
                    .any(|observation| !observation.actions.is_empty()),
                "the order in flight executes after the save"
            );

            let Some(response::Response::QuickLoad(loaded)) = send(
                &mut session,
                true,
                request::Request::QuickLoad(proto::RequestQuickLoad {}),
            )
            .response
            else {
                panic!("quick_load was refused");
            };
            assert_eq!(
                (loaded.game_loop, loaded.state_hash),
                (saved.game_loop, saved.state_hash)
            );
            let refused = send(
                &mut session,
                false,
                request::Request::Action(proto::RequestAction { actions: vec![] }),
            );
            assert!(
                refused.error[0].contains("observation"),
                "{:?}",
                refused.error
            );
            assert_eq!(state_hash(&mut session), saved.state_hash);
            let (again, again_observations) = play(&mut session);
            assert_eq!(again, hashes, "every frame hashes as before the load");
            assert_eq!(again_observations, observations);
        });
    }

    /// A quick save on a mini-game map keeps its module: the beacon reached
    /// after the save scores and moves (the module's tally, random stream and
    /// objects) the same before and after the load, frame by frame.
    #[test]
    #[ignore = "requires the retail install: plays the first frames of a mini-game"]
    fn a_quick_load_continues_a_mini_game_module_to_the_same_hash() {
        use proto::debug_command::Command;
        on_game_stack(|| {
            const FRAMES: usize = 30;
            let map = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../sdk/python/pyvera/maps/mini_games/MoveToBeacon.map");
            let mut session = session(&retail_dir());
            let request::Request::CreateGame(mut create) = skirmish(5) else {
                unreachable!()
            };
            create.map = Some(request_create_game::Map::MapData(proto::MapData {
                name: "MoveToBeacon.map".into(),
                data: std::fs::read(&map).expect("the committed mini-game map"),
            }));
            create.options = Some(proto::GameOptions {
                short_game: Some(false),
                ..Default::default()
            });
            let Some(response::Response::CreateGame(created)) =
                send(&mut session, true, request::Request::CreateGame(create)).response
            else {
                panic!("create_game was refused");
            };
            assert_eq!(created.error_details, "");
            let join = request::Request::JoinGame(proto::RequestJoinGame {
                seat_token: created.seat_tokens[0].clone(),
            });
            let Some(response::Response::JoinGame(joined)) =
                send(&mut session, false, join).response
            else {
                panic!("join_game was refused");
            };
            step(&mut session, 2);
            let raw = observe(&mut session).observation.unwrap().raw_data.unwrap();
            let beacon = raw
                .units
                .iter()
                .find(|unit| unit.alliance == proto::Alliance::Neutral as i32)
                .expect("the module's beacon");
            // A GI beside the beacon: the module collects it after the save.
            let create_unit = request::Request::Debug(proto::RequestDebug {
                debug: vec![proto::DebugCommand {
                    command: Some(Command::CreateUnit(proto::DebugCreateUnit {
                        r#type: "E1".into(),
                        player_id: joined.player_id,
                        cell: beacon.cell,
                        count: 1,
                    })),
                }],
            });
            send(&mut session, true, create_unit);
            let Some(response::Response::QuickSave(saved)) = send(
                &mut session,
                true,
                request::Request::QuickSave(proto::RequestQuickSave {}),
            )
            .response
            else {
                panic!("quick_save was refused");
            };
            let score = |observation: &proto::ResponseObservation| {
                let score = observation.observation.as_ref().unwrap().score.as_ref();
                score.map(|score| (score.score_type, score.score))
            };
            let mut play = |session: &mut Session| {
                let mut frames = Vec::with_capacity(FRAMES);
                for _ in 0..FRAMES {
                    step(session, 1);
                    frames.push((state_hash(session), observe(session)));
                }
                frames
            };
            let first = play(&mut session);
            let (_, last) = first.last().unwrap();
            assert_eq!(
                score(last),
                Some((proto::ScoreType::Curriculum as i32, 1)),
                "the module scored the beacon"
            );
            send(
                &mut session,
                true,
                request::Request::QuickLoad(proto::RequestQuickLoad {}),
            );
            assert_eq!(state_hash(&mut session), saved.state_hash);
            assert_eq!(play(&mut session), first, "every frame as before the load");
        });
    }

    /// The `threat` query answers with the dog's Hunt scan: its `ParasiteDog`
    /// warhead (retail Verses 100% against `none`, 0% against `heavy`)
    /// admits a GI and refuses a Rhino, which an unscored list would offer
    /// alike; asking writes nothing; and a structure, whose scan walks the
    /// rings, answers Unknown.
    #[test]
    #[ignore = "requires the retail install: plays the first frames of a stock map"]
    fn a_dogs_own_scan_admits_infantry_and_refuses_a_tank() {
        use proto::debug_command::Command;
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 3);
            step(&mut session, 2);
            let raw = observe(&mut session).observation.unwrap().raw_data.unwrap();
            let mcv = raw
                .units
                .iter()
                .find(|unit| unit.owner == seat && unit.unit_type.ends_with("MCV"))
                .expect("the seat's MCV")
                .cell
                .unwrap();
            let create = |kind: &str, player_id: u32, dx: i32| proto::DebugCommand {
                command: Some(Command::CreateUnit(proto::DebugCreateUnit {
                    r#type: kind.into(),
                    player_id,
                    cell: Some(proto::CellPoint {
                        x: mcv.x.saturating_add_signed(dx),
                        y: mcv.y,
                    }),
                    count: 1,
                })),
            };
            let enemy = 1 - seat;
            send(
                &mut session,
                true,
                request::Request::Debug(proto::RequestDebug {
                    debug: vec![
                        create("DOG", seat, 3),
                        create("GAPILL", seat, -3),
                        create("E1", enemy, 5),
                        create("HTNK", enemy, 6),
                    ],
                }),
            );
            step(&mut session, 2);
            let raw = observe(&mut session).observation.unwrap().raw_data.unwrap();
            let tag = |kind: &str, owner: u32| {
                raw.units
                    .iter()
                    .find(|unit| unit.unit_type == kind && unit.owner == owner)
                    .unwrap_or_else(|| panic!("{kind} of player {owner} in sight"))
                    .tag
            };
            let (dog, gi, rhino) = (tag("DOG", seat), tag("E1", enemy), tag("HTNK", enemy));
            let before = state_hash(&mut session);
            let query = request::Request::Query(proto::RequestQuery {
                queries: vec![proto::Query {
                    query: Some(proto::query::Query::Threat(proto::QueryThreat {
                        shooter_tag: dog,
                        candidate_tags: vec![rhino, gi, u64::MAX],
                    })),
                }],
            });
            let Some(response::Response::Query(answer)) = send(&mut session, false, query).response
            else {
                panic!("query was refused");
            };
            let Some(proto::query_result::Result::Threat(threat)) =
                answer.results[0].result.clone()
            else {
                panic!("a threat answer: {answer:?}");
            };
            let verdicts: Vec<_> = threat
                .candidates
                .iter()
                .map(|candidate| (candidate.tag, candidate.verdict))
                .collect();
            assert_eq!(
                verdicts,
                vec![
                    (rhino, proto::ThreatVerdict::Refused as i32),
                    (gi, proto::ThreatVerdict::Admitted as i32),
                    (u64::MAX, proto::ThreatVerdict::Unknown as i32),
                ]
            );
            assert!(threat.candidates[1].score > 0);
            assert_eq!(state_hash(&mut session), before, "the query wrote nothing");

            // A pillbox's scan walks the rings (its `building_override`), which
            // the query does not model: every candidate answers Unknown.
            let pillbox = tag("GAPILL", seat);
            let query = request::Request::Query(proto::RequestQuery {
                queries: vec![proto::Query {
                    query: Some(proto::query::Query::Threat(proto::QueryThreat {
                        shooter_tag: pillbox,
                        candidate_tags: vec![gi],
                    })),
                }],
            });
            let Some(response::Response::Query(answer)) = send(&mut session, false, query).response
            else {
                panic!("query was refused");
            };
            let Some(proto::query_result::Result::Threat(threat)) =
                answer.results[0].result.clone()
            else {
                panic!("a threat answer: {answer:?}");
            };
            assert_eq!(
                threat.candidates[0].verdict,
                proto::ThreatVerdict::Unknown as i32
            );
        });
    }

    fn save_replay(session: &mut Session, admin: bool) -> proto::ResponseSaveReplay {
        let save = request::Request::SaveReplay(proto::RequestSaveReplay {});
        match send(session, admin, save).response {
            Some(response::Response::SaveReplay(saved)) => saved,
            other => panic!("save_replay was answered with {other:?}"),
        }
    }

    fn start_replay(session: &mut Session, data: Vec<u8>, observed: Option<u32>) {
        let start = request::Request::StartReplay(proto::RequestStartReplay {
            replay: Some(proto::ReplaySource {
                replay: Some(proto::replay_source::Replay::ReplayData(data)),
            }),
            observed_player_id: observed,
            ..Default::default()
        });
        match send(session, true, start).response {
            Some(response::Response::StartReplay(started)) => {
                assert_eq!(started.error_details, "");
            }
            other => panic!("start_replay was answered with {other:?}"),
        }
        assert_eq!(session.status(), proto::Status::InReplay);
    }

    /// The seat's MCV, from its observation.
    fn mcv(session: &mut Session) -> u64 {
        let raw = observe(session).observation.unwrap().raw_data.unwrap();
        raw.units
            .iter()
            .find(|unit| matches!(unit.unit_type.as_str(), "AMCV" | "SMCV" | "PCV"))
            .unwrap_or_else(|| panic!("the seat starts with its MCV: {:?}", raw.units))
            .tag
    }

    fn deploy(session: &mut Session, mcv: u64) {
        let act = request::Request::Action(proto::RequestAction {
            actions: vec![proto::Action {
                action_id: 41,
                action: Some(proto::action::Action::Order(proto::ActionRawOrder {
                    command: 6,
                    unit_tags: vec![mcv],
                    ..Default::default()
                })),
            }],
        });
        let Some(response::Response::Action(answer)) = send(session, false, act).response else {
            panic!("action was refused");
        };
        assert_eq!(
            answer.result[0].code(),
            proto::ActionResultCode::ActionResultSuccess
        );
    }

    #[test]
    #[ignore = "requires the retail install: plays the first frames of a stock map"]
    fn an_api_match_replay_with_its_debug_commands_passes_the_games_verifier() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 5);
            step(&mut session, 10);
            let mcv = mcv(&mut session);
            deploy(&mut session, mcv);
            step(&mut session, 20);
            let credits = request::Request::Debug(proto::RequestDebug {
                debug: vec![proto::DebugCommand {
                    command: Some(proto::debug_command::Command::AddCredits(
                        proto::DebugAddCredits {
                            player_id: seat,
                            amount: 500,
                        },
                    )),
                }],
            });
            assert!(send(&mut session, true, credits).error.is_empty());
            step(&mut session, 320);
            let saved = save_replay(&mut session, true);
            assert_eq!(saved.error_details, "");
            let log = vera20k_core::sim::replay::ReplayLog::decode_json(&saved.data)
                .expect("the replay reads back");
            assert!(
                log.ticks
                    .iter()
                    .any(|tick| tick.scenario_services.iter().any(|service| matches!(
                        service,
                        vera20k_core::sim::replay::RecordedServiceInput::Debug { .. }
                    )))
            );
            // The game's own verifier (`vera20k --replay-verify`) rebuilds
            // the match and reaches every recorded hash.
            let verified =
                vera20k_core::sim::replay::ReplayRunner::verify(&retail_dir(), &log, None)
                    .expect("the replay verifies");
            assert_eq!(verified.final_tick, saved.game_loop);
            assert!(verified.checked_hashes > 0);
        });
    }

    #[test]
    #[ignore = "requires the retail install: plays the first frames of a stock map"]
    fn a_replay_shows_the_live_seats_observations_and_labels_its_orders() {
        /// What an observation must agree on between the match and its replay.
        fn seen(observation: &proto::ResponseObservation) -> (u64, Vec<(u64, String, u32, u32)>) {
            let observation = observation.observation.as_ref().unwrap();
            let raw = observation.raw_data.as_ref().unwrap();
            let mut units: Vec<_> = raw
                .units
                .iter()
                .map(|unit| {
                    let cell = unit.cell.unwrap_or_default();
                    (unit.tag, unit.unit_type.clone(), cell.x, cell.y)
                })
                .collect();
            units.sort();
            (observation.game_loop, units)
        }
        fn orders(observation: &proto::ResponseObservation) -> Vec<(u64, u32, Vec<u64>)> {
            observation
                .actions
                .iter()
                .map(|executed| {
                    let row = match executed.action.as_ref().and_then(|a| a.action.as_ref()) {
                        Some(proto::action::Action::Order(order)) => order.command,
                        other => panic!("not an order: {other:?}"),
                    };
                    (executed.game_loop, row, executed.unit_tags.clone())
                })
                .collect()
        }
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            // With a delay, a command is admitted frames before it executes:
            // its label is the frame it executes, as the live echo is.
            let request::Request::CreateGame(mut create) = skirmish(9) else {
                unreachable!()
            };
            create.action_delay_frames = 3;
            let Some(response::Response::CreateGame(created)) =
                send(&mut session, true, request::Request::CreateGame(create)).response
            else {
                panic!("create_game was refused");
            };
            let join = request::Request::JoinGame(proto::RequestJoinGame {
                seat_token: created.seat_tokens[0].clone(),
            });
            let Some(response::Response::JoinGame(joined)) =
                send(&mut session, false, join).response
            else {
                panic!("join_game was refused");
            };
            let seat = joined.player_id;
            let steps = [10, 1, 1, 5, 300];
            let mut live = Vec::new();
            for (index, &count) in steps.iter().enumerate() {
                if index == 1 {
                    let mcv = mcv(&mut session);
                    deploy(&mut session, mcv);
                }
                step(&mut session, count);
                let observation = observe(&mut session);
                live.push((seen(&observation), orders(&observation)));
            }
            assert!(live.iter().any(|(_, orders)| !orders.is_empty()));
            let saved = save_replay(&mut session, true);
            assert_eq!(saved.error_details, "");

            let info = request::Request::ReplayInfo(proto::RequestReplayInfo {
                replay: Some(proto::ReplaySource {
                    replay: Some(proto::replay_source::Replay::ReplayData(saved.data.clone())),
                }),
            });
            let Some(response::Response::ReplayInfo(info)) =
                send(&mut session, false, info).response
            else {
                panic!("replay_info was refused");
            };
            assert_eq!(info.error_details, "");
            assert_eq!(info.map_name, "XMP29U2.MAP");
            assert_eq!(info.random_seed, 9);
            assert_eq!(info.game_loops, saved.game_loop);
            assert!(info.build_matches);
            let kinds: Vec<_> = info.players.iter().map(|player| player.r#type()).collect();
            assert_eq!(kinds, [PlayerType::Participant, PlayerType::Computer]);
            assert_eq!(info.players[1].difficulty(), proto::Difficulty::Easy);

            send(
                &mut session,
                true,
                request::Request::LeaveGame(proto::RequestLeaveGame {}),
            );
            start_replay(&mut session, saved.data.clone(), Some(seat));
            for (&count, (live_seen, live_orders)) in steps.iter().zip(&live) {
                step(&mut session, count);
                let observation = observe(&mut session);
                assert_eq!(&seen(&observation), live_seen);
                assert_eq!(&orders(&observation), live_orders);
                assert!(
                    observation
                        .actions
                        .iter()
                        .all(|label| label.player_id == Some(seat))
                );
            }
            // The recording's last frame ends it.
            assert_eq!(
                observe(&mut session).end_reason(),
                proto::EndReason::ReplayEnd
            );

            // A replay whose recorded hash differs ends there as diverged.
            let mut log = vera20k_core::sim::replay::ReplayLog::decode_json(&saved.data).unwrap();
            let hashed = log
                .ticks
                .iter_mut()
                .find(|tick| tick.state_hash.is_some())
                .expect("a hashed frame");
            let at = hashed.tick;
            hashed.state_hash = hashed.state_hash.map(|hash| hash ^ 1);
            let mut tampered = Vec::new();
            log.write_json(&mut tampered).unwrap();
            start_replay(&mut session, tampered, Some(seat));
            assert_eq!(step(&mut session, 1000), at);
            assert_eq!(
                observe(&mut session).end_reason(),
                proto::EndReason::Diverged
            );
        });
    }

    #[test]
    #[ignore = "requires the retail install: trains a GI on a stock map"]
    fn native_records_label_by_their_header_and_the_strips_place_is_not_one() {
        use proto::debug_command::Command;
        use vera20k_core::sim::command::{CommandEnvelope, CommandRecord, RepairRecord};
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 3);
            step(&mut session, 1);
            // A construction yard, for a building the strip completes.
            let mcv = mcv(&mut session);
            deploy(&mut session, mcv);
            step(&mut session, 120);
            let cell = {
                let game = session.game.as_ref().expect("a match");
                let sim = game.scenario.sim();
                let yard = sim.entities().owned_ids(
                    game.seats[0].house,
                    vera20k_core::map::entities::EntityCategory::Structure,
                )[0];
                let entity = sim.entities().get(yard).expect("the seat's yard");
                proto::CellPoint {
                    x: u32::from(entity.position.rx()) + 6,
                    y: u32::from(entity.position.ry()),
                }
            };
            // A barracks and the money to train in it, both sides' kinds.
            for barracks in ["GAPILE", "NAHAND"] {
                let debug = request::Request::Debug(proto::RequestDebug {
                    debug: vec![proto::DebugCommand {
                        command: Some(Command::CreateUnit(proto::DebugCreateUnit {
                            r#type: barracks.into(),
                            player_id: seat,
                            cell: Some(cell),
                            count: 1,
                        })),
                    }],
                });
                send(&mut session, true, debug);
            }
            step(&mut session, 1);
            /// Queue the first of `kinds` the seat's sidebar takes.
            fn queue(session: &mut Session, kinds: [&str; 2]) -> bool {
                kinds.into_iter().any(|kind| {
                    let act = request::Request::Action(proto::RequestAction {
                        actions: vec![proto::Action {
                            action_id: 1,
                            action: Some(proto::action::Action::Order(proto::ActionRawOrder {
                                command: 9,
                                value: Some(proto::action_raw_order::Value::Type(kind.into())),
                                ..Default::default()
                            })),
                        }],
                    });
                    matches!(
                        send(session, false, act).response,
                        Some(response::Response::Action(answer))
                            if answer.result[0].code()
                                == proto::ActionResultCode::ActionResultSuccess
                    )
                })
            }
            assert!(
                queue(&mut session, ["E1", "E2"]),
                "the seat trains no infantry"
            );
            step(&mut session, 1);
            assert!(
                queue(&mut session, ["GAPOWR", "NAPOWR"]),
                "the seat builds no power plant"
            );
            step(&mut session, 2500);
            let alerts = |observation: &proto::ResponseObservation| -> Vec<i32> {
                let raw = observation
                    .observation
                    .as_ref()
                    .unwrap()
                    .raw_data
                    .as_ref()
                    .unwrap();
                raw.alerts.iter().map(|alert| alert.kind).collect()
            };
            let live_alerts = alerts(&observe(&mut session));
            let saved = save_replay(&mut session, true);
            let log = vera20k_core::sim::replay::ReplayLog::decode_json(&saved.data).unwrap();
            let commands: Vec<CommandEnvelope> = log
                .ticks
                .iter()
                .flat_map(|tick| tick.commands.clone())
                .collect();
            // The strip placed the trained unit with its own record.
            assert!(commands.iter().any(|command| matches!(
                command.payload,
                vera20k_core::sim::command::Command::SynchronizedRecord { .. }
            )));
            let game = session.game.as_ref().expect("a match");
            let house = game.seats[0].house;
            let labels = raw::labels::labels(&game.scenario, &[house], &commands);
            let rows: Vec<_> = labels
                .iter()
                .map(
                    |label| match label.action.as_ref().and_then(|a| a.action.as_ref()) {
                        Some(proto::action::Action::Order(order)) => order.command,
                        other => panic!("not an order: {other:?}"),
                    },
                )
                .collect();
            // The seat's deploy and two QueueProductions; never the strip's
            // PLACE (row 27).
            assert_eq!(rows, [6, 9, 9]);

            // A windowed player's repair click is a native record whose
            // header names the house and the frame it executes.
            let barracks = game.scenario.sim().entities().owned_ids(
                house,
                vera20k_core::map::entities::EntityCategory::Structure,
            )[1];
            let mut record = CommandRecord::encode(0, seat as i32, 0, &[]).unwrap();
            RepairRecord {
                house_id: seat as i8,
                frame: 700,
                entity_id: barracks as i32,
            }
            .write_into(&mut record);
            let labels = raw::labels::labels(
                &game.scenario,
                &[house],
                &[CommandEnvelope::synchronized(record, 650)],
            );
            assert_eq!(labels.len(), 1);
            assert_eq!(labels[0].player_id, Some(seat));
            assert_eq!(labels[0].game_loop, 700);
            assert_eq!(labels[0].unit_tags, vec![barracks]);
            assert!(matches!(
                labels[0].action.as_ref().and_then(|a| a.action.as_ref()),
                Some(proto::action::Action::Order(order)) if order.command == 14
            ));

            // A force-attack-move at a cell has a target and no destination:
            // row 4 sends the other way round, so it is no row-4 label.
            let attack_move = CommandEnvelope::new(
                house,
                5,
                vera20k_core::sim::command::Command::AttackMove {
                    entity_id: barracks,
                    target: Some(vera20k_core::sim::combat::TargetKind::Cell(40, 40)),
                    destination: None,
                },
            );
            let labels = raw::labels::labels(&game.scenario, &[house], &[attack_move]);
            assert!(labels[0].action.is_none());
            assert!(labels[0].unrepresentable.starts_with("AttackMove"));

            // Played back as the seat, the strip publishes the same alerts,
            // and its PLACE again changes nothing the recording holds.
            send(
                &mut session,
                true,
                request::Request::LeaveGame(proto::RequestLeaveGame {}),
            );
            start_replay(&mut session, saved.data.clone(), Some(seat));
            step(&mut session, 10_000);
            let replayed = observe(&mut session);
            assert_eq!(replayed.end_reason(), proto::EndReason::ReplayEnd);
            assert_eq!(alerts(&replayed), live_alerts);
            // The power plant's completion is among them.
            assert!(
                live_alerts.contains(&(proto::AlertKind::ConstructionComplete as i32)),
                "{live_alerts:?}"
            );
        });
    }

    // --- lockstep seats (RFC 0002 E2 and the decision barrier) -------------

    const SEAT_A: ConnId = 2;
    const SEAT_B: ConnId = 3;

    fn participant() -> PlayerSetup {
        PlayerSetup {
            r#type: PlayerType::Participant as i32,
            ..Default::default()
        }
    }

    /// A two-participant lockstep match on a stock map.
    fn lockstep(seed: u32, delay: u32, timeout_ms: Option<u32>) -> request::Request {
        request::Request::CreateGame(RequestCreateGame {
            map: Some(request_create_game::Map::InstalledMap(
                "XMP29U2.MAP".to_owned(),
            )),
            player_setup: vec![participant(), participant()],
            random_seed: Some(seed),
            allow_debug: true,
            topology: proto::Topology::Lockstep as i32,
            action_delay_frames: delay,
            seat_timeout_ms: timeout_ms,
            ..Default::default()
        })
    }

    fn create_lockstep(
        session: &mut Session,
        seed: u32,
        delay: u32,
        timeout_ms: Option<u32>,
    ) -> proto::ResponseCreateGame {
        let Some(response::Response::CreateGame(created)) =
            send(session, true, lockstep(seed, delay, timeout_ms)).response
        else {
            panic!("create_game was refused");
        };
        assert_eq!(created.error_details, "");
        assert_eq!(created.topology(), proto::Topology::Lockstep);
        assert_eq!(created.seat_tokens.len(), 2);
        created
    }

    /// Join `connection`'s seat; a parked join is `None` here.
    fn join_on(
        session: &mut Session,
        connection: ConnId,
        token: &str,
    ) -> Option<proto::ResponseJoinGame> {
        let request = proto::Request {
            id: 21,
            request: Some(request::Request::JoinGame(proto::RequestJoinGame {
                seat_token: token.to_owned(),
            })),
        };
        match session.handle(connection, false, request) {
            Handled::Reply(response) => match response.response {
                Some(response::Response::JoinGame(joined)) => {
                    assert_eq!(joined.error_details, "");
                    Some(joined)
                }
                other => panic!("join_game was answered with {other:?}"),
            },
            Handled::AwaitJoin {
                id,
                connection,
                generation,
            } => {
                assert!(session.parked_join(id, connection, generation).is_none());
                None
            }
            other => panic!("join_game parked as {other:?}"),
        }
    }

    /// Join both seats; returns their player ids in row order. The first
    /// join parks until the second starts the match, and its answer is polled
    /// there.
    fn join_two(session: &mut Session, created: &proto::ResponseCreateGame) -> (u32, u32) {
        let request = proto::Request {
            id: 21,
            request: Some(request::Request::JoinGame(proto::RequestJoinGame {
                seat_token: created.seat_tokens[0].clone(),
            })),
        };
        let Handled::AwaitJoin {
            id,
            connection,
            generation,
        } = session.handle(SEAT_A, false, request)
        else {
            panic!("the first join waits for the second participant");
        };
        assert!(session.parked_join(id, connection, generation).is_none());
        assert_eq!(session.status(), proto::Status::InitGame);
        let second = join_on(session, SEAT_B, &created.seat_tokens[1])
            .expect("the last join starts the match");
        let first = session
            .parked_join(id, connection, generation)
            .expect("the parked join is answered once the match starts");
        let Some(response::Response::JoinGame(first)) = first.response else {
            panic!("the parked join answered with {:?}", first.response);
        };
        assert_eq!(session.status(), proto::Status::InGame);
        (first.player_id, second.player_id)
    }

    struct ParkedStep {
        id: u32,
        connection: ConnId,
        generation: u64,
    }

    enum Stepped {
        Answered(u64),
        Parked(ParkedStep),
    }

    fn step_on(session: &mut Session, connection: ConnId, count: u32) -> Stepped {
        let request = proto::Request {
            id: 30,
            request: Some(request::Request::Step(proto::RequestStep { count })),
        };
        match session.handle(connection, false, request) {
            Handled::Reply(response) => match response.response {
                Some(response::Response::Step(step)) => Stepped::Answered(step.game_loop),
                other => panic!("step was answered with {other:?}"),
            },
            Handled::AwaitStep {
                id,
                connection,
                generation,
            } => Stepped::Parked(ParkedStep {
                id,
                connection,
                generation,
            }),
            other => panic!("step parked as {other:?}"),
        }
    }

    fn parked_step(session: &mut Session, parked: ParkedStep) -> Option<u64> {
        match session
            .parked_step(parked.id, parked.connection, parked.generation)?
            .response
        {
            Some(response::Response::Step(step)) => Some(step.game_loop),
            other => panic!("the parked step answered with {other:?}"),
        }
    }

    fn observe_on(session: &mut Session, connection: ConnId) -> proto::ResponseObservation {
        let request = proto::Request {
            id: 22,
            request: Some(request::Request::Observation(Default::default())),
        };
        match session.handle(connection, false, request) {
            Handled::Reply(response) => match response.response {
                Some(response::Response::Observation(observation)) => observation,
                other => panic!("observation was answered with {other:?}"),
            },
            other => panic!("observation parked as {other:?}"),
        }
    }

    /// The seat's own MCV tag, from its observation.
    fn seat_mcv(observation: &proto::ResponseObservation, player_id: u32) -> u64 {
        observation
            .observation
            .as_ref()
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap()
            .units
            .iter()
            .find(|unit| unit.owner == player_id && unit.unit_type.ends_with("MCV"))
            .unwrap_or_else(|| panic!("player {player_id} starts with its MCV"))
            .tag
    }

    fn deploy_on(session: &mut Session, connection: ConnId, player_id: u32, action_id: u32) {
        let mcv = seat_mcv(&observe_on(session, connection), player_id);
        let request = proto::Request {
            id: 23,
            request: Some(request::Request::Action(proto::RequestAction {
                actions: vec![proto::Action {
                    action_id,
                    action: Some(proto::action::Action::Order(proto::ActionRawOrder {
                        command: 6,
                        unit_tags: vec![mcv],
                        ..Default::default()
                    })),
                }],
            })),
        };
        match session.handle(connection, false, request) {
            Handled::Reply(response) => assert_eq!(
                response
                    .response
                    .and_then(|response| match response {
                        response::Response::Action(answer) => Some(answer),
                        _ => None,
                    })
                    .expect("action was answered")
                    .result[0]
                    .code(),
                proto::ActionResultCode::ActionResultSuccess
            ),
            other => panic!("action parked as {other:?}"),
        }
    }

    #[test]
    #[ignore = "requires the retail install: joins two seats of a stock map"]
    fn a_lockstep_match_starts_when_the_last_participant_joins() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 7, 0, None);
            assert_eq!(session.status(), proto::Status::InitGame);
            let (first, second) = join_two(&mut session, &created);
            assert_ne!(first, second);
            let request = proto::Request {
                id: 24,
                request: Some(request::Request::GameInfo(proto::RequestGameInfo {})),
            };
            let Handled::Reply(response) = session.handle(SEAT_A, false, request) else {
                panic!("game_info parked");
            };
            let Some(response::Response::GameInfo(info)) = response.response else {
                panic!("game_info was refused");
            };
            assert_eq!(info.topology(), proto::Topology::Lockstep);
            assert_eq!(
                info.player_info
                    .iter()
                    .filter(|player| player.r#type() == PlayerType::Participant)
                    .count(),
                2
            );
        });
    }

    #[test]
    #[ignore = "requires the retail install: steps two seats of a stock map"]
    fn a_lockstep_step_runs_when_every_seat_pledges_and_answers_at_its_pledge() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 9, 0, None);
            join_two(&mut session, &created);
            // A asks for 5 frames first; nothing runs until B asks too.
            let Stepped::Parked(a) = step_on(&mut session, SEAT_A, 5) else {
                panic!("the barrier let A run before B stepped");
            };
            assert_eq!(session.game_loop(), Some(0));
            // B asks for 3: the match runs to 3 and answers B, which asked
            // for the smallest frame; A stays pledged for 5.
            assert!(matches!(
                step_on(&mut session, SEAT_B, 3),
                Stepped::Answered(3)
            ));
            assert!(parked_step(&mut session, a).is_none());
            assert_eq!(session.game_loop(), Some(3));
            // B asks for 2 more, so both have pledged 5: both are answered.
            assert!(matches!(
                step_on(&mut session, SEAT_B, 2),
                Stepped::Answered(5)
            ));
            assert_eq!(session.game_loop(), Some(5));
        });
    }

    #[test]
    #[ignore = "requires the retail install: deploys two seats' MCVs on a stock map"]
    fn a_lockstep_action_executes_at_the_send_policy_frame_and_is_reported_to_its_seat() {
        on_game_stack(|| {
            const DELAY: u32 = 3;
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 11, DELAY, None);
            let (first, second) = join_two(&mut session, &created);
            deploy_on(&mut session, SEAT_A, first, 41);
            deploy_on(&mut session, SEAT_B, second, 42);
            // Both pledge 4: native frame 3's tail (tick 4) runs the deploys.
            let Stepped::Parked(a) = step_on(&mut session, SEAT_A, 4) else {
                panic!("the barrier let A run before B stepped");
            };
            assert!(matches!(
                step_on(&mut session, SEAT_B, 4),
                Stepped::Answered(4)
            ));
            let observed_a = observe_on(&mut session, SEAT_A);
            let observed_b = observe_on(&mut session, SEAT_B);
            assert_eq!(observed_a.actions.len(), 1, "{:?}", observed_a.actions);
            assert_eq!(observed_b.actions.len(), 1, "{:?}", observed_b.actions);
            // Each seat reads its own action, on the frame the policy stamped
            // it for (the transfer's MaxAhead frame, executed in its tail).
            assert_eq!(observed_a.actions[0].action_id, 41);
            assert_eq!(observed_b.actions[0].action_id, 42);
            assert_eq!(observed_a.actions[0].game_loop, u64::from(DELAY) + 1);
            assert_eq!(observed_b.actions[0].game_loop, u64::from(DELAY) + 1);
            assert!(observed_a.action_errors.is_empty());
            assert!(observed_b.action_errors.is_empty());
            assert_eq!(parked_step(&mut session, a), Some(4));
        });
    }

    /// The same two commands, staged and stepped in either arrival order,
    /// reach one state: the exchange orders a frame's records by sender.
    #[test]
    #[ignore = "requires the retail install: plays two seats of a stock map"]
    fn lockstep_seats_permuted_arrival_order_reach_the_same_state() {
        on_game_stack(|| {
            fn play(swap: bool) -> u64 {
                let mut session = session(&retail_dir());
                let created = create_lockstep(&mut session, 13, 3, None);
                let (first, second) = join_two(&mut session, &created);
                deploy_on(&mut session, SEAT_A, first, 41);
                deploy_on(&mut session, SEAT_B, second, 42);
                let parked = if swap {
                    let parked = step_on(&mut session, SEAT_A, 20);
                    let Stepped::Parked(a) = parked else {
                        panic!("A ran before B stepped");
                    };
                    assert!(matches!(
                        step_on(&mut session, SEAT_B, 20),
                        Stepped::Answered(20)
                    ));
                    a
                } else {
                    let parked = step_on(&mut session, SEAT_B, 20);
                    let Stepped::Parked(b) = parked else {
                        panic!("B ran before A stepped");
                    };
                    assert!(matches!(
                        step_on(&mut session, SEAT_A, 20),
                        Stepped::Answered(20)
                    ));
                    b
                };
                assert!(parked_step(&mut session, parked).is_some());
                assert_eq!(session.game_loop(), Some(20));
                state_hash(&mut session)
            }
            assert_eq!(play(false), play(true));
        });
    }

    #[test]
    #[ignore = "requires the retail install: steps two seats of a stock map"]
    fn a_seat_that_disconnects_is_detached_and_the_other_seat_keeps_stepping() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 15, 0, None);
            let (first, second) = join_two(&mut session, &created);
            let Stepped::Parked(a) = step_on(&mut session, SEAT_A, 1) else {
                panic!("A ran before B stepped");
            };
            assert!(matches!(
                step_on(&mut session, SEAT_B, 1),
                Stepped::Answered(1)
            ));
            assert_eq!(parked_step(&mut session, a), Some(1));
            session.connection_closed(SEAT_B);
            // A alone is answered at once, and reads the detachment.
            assert!(matches!(
                step_on(&mut session, SEAT_A, 5),
                Stepped::Answered(6)
            ));
            let observation = observe_on(&mut session, SEAT_A);
            assert_eq!(observation.detached.len(), 1);
            assert_eq!(observation.detached[0].player_id, second);
            assert!(observation.detached[0].reason.contains("closed"));
            assert_eq!(observation.detached[0].game_loop, 1);
            // The house is still in the match, marked detached.
            let request = proto::Request {
                id: 25,
                request: Some(request::Request::GameInfo(proto::RequestGameInfo {})),
            };
            let Handled::Reply(response) = session.handle(SEAT_A, false, request) else {
                panic!("game_info parked");
            };
            let Some(response::Response::GameInfo(info)) = response.response else {
                panic!("game_info was refused");
            };
            let detached: Vec<_> = info
                .player_info
                .iter()
                .filter(|player| player.detached)
                .map(|player| player.player_id)
                .collect();
            assert_eq!(detached, [second]);
            assert!(
                info.player_info
                    .iter()
                    .any(|player| player.player_id == first)
            );
            // The detached seat takes no more requests.
            let refused = session.handle(
                SEAT_B,
                false,
                proto::Request {
                    id: 26,
                    request: Some(request::Request::Step(proto::RequestStep { count: 1 })),
                },
            );
            assert!(matches!(refused, Handled::Reply(response) if !response.error.is_empty()));
        });
    }

    #[test]
    #[ignore = "requires the retail install: steps two seats of a stock map"]
    fn a_seat_that_does_not_step_within_the_timeout_is_detached() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 17, 0, Some(1_000));
            let (_first, second) = join_two(&mut session, &created);
            let Stepped::Parked(a) = step_on(&mut session, SEAT_A, 10) else {
                panic!("A ran before B stepped");
            };
            assert!(session.seat_deadline().is_some());
            let due = session.seat_deadline().unwrap() + Duration::from_millis(1);
            assert!(!session.detach_due_seats(Instant::now()));
            assert!(session.detach_due_seats(due));
            // B is gone; A's pledge runs to 10 and is answered.
            assert_eq!(parked_step(&mut session, a), Some(10));
            assert_eq!(session.game_loop(), Some(10));
            let request = proto::Request {
                id: 27,
                request: Some(request::Request::GameInfo(proto::RequestGameInfo {})),
            };
            let Handled::Reply(response) = session.handle(SEAT_A, false, request) else {
                panic!("game_info parked");
            };
            let Some(response::Response::GameInfo(info)) = response.response else {
                panic!("game_info was refused");
            };
            assert!(
                info.player_info
                    .iter()
                    .find(|player| player.player_id == second)
                    .is_some_and(|player| player.detached)
            );
            assert!(session.seat_deadline().is_none());
        });
    }

    /// Step both seats by the same count; every seat is answered.
    fn step_both(session: &mut Session, count: u32) -> u64 {
        let Stepped::Parked(a) = step_on(session, SEAT_A, count) else {
            panic!("A ran before B stepped");
        };
        let Stepped::Answered(reached) = step_on(session, SEAT_B, count) else {
            panic!("B was not answered when A pledged too");
        };
        assert_eq!(parked_step(session, a), Some(reached));
        reached
    }

    fn action_on(
        session: &mut Session,
        connection: ConnId,
        action: proto::Action,
    ) -> proto::ResponseAction {
        let request = proto::Request {
            id: 31,
            request: Some(request::Request::Action(proto::RequestAction {
                actions: vec![action],
            })),
        };
        match session.handle(connection, false, request) {
            Handled::Reply(response) => match response.response {
                Some(response::Response::Action(answer)) => answer,
                other => panic!("action was answered with {other:?}"),
            },
            other => panic!("action parked as {other:?}"),
        }
    }

    fn debug_batch(session: &mut Session, commands: Vec<proto::DebugCommand>) {
        let response = send(
            session,
            true,
            request::Request::Debug(proto::RequestDebug { debug: commands }),
        );
        let Some(response::Response::Debug(debug)) = response.response else {
            panic!("debug was refused: {:?}", response.error);
        };
        for (index, result) in debug.result.iter().enumerate() {
            match &result.result {
                Some(proto::debug_result::Result::Applied(applied)) => {
                    assert_eq!(applied.refused, 0, "debug command {index} was refused")
                }
                other => panic!("debug command {index}: {other:?}"),
            }
        }
    }

    /// The second seat's barracks trains an infantryman. Its completion is
    /// published by that seat's own sidebar strip at the frame boundary, sent
    /// through its own exchange lane and journaled as one PLACE: the unit
    /// appears on the map owned by the second seat, and the match's replay
    /// still reaches its recorded hashes.
    #[test]
    #[ignore = "requires the retail install: trains a unit for the second seat of a stock map"]
    fn a_second_seats_trained_unit_leaves_its_barracks_through_its_own_strip() {
        use proto::debug_command::Command;
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            // America's barracks (GAPILE) trains the GI (E1); explicit
            // countries keep the test from drawing another side.
            let row = |name: &str, color: u32| PlayerSetup {
                r#type: PlayerType::Participant as i32,
                name: name.to_owned(),
                country: Some(0),
                color: Some(color),
                ..Default::default()
            };
            let created = match send(
                &mut session,
                true,
                request::Request::CreateGame(RequestCreateGame {
                    map: Some(request_create_game::Map::InstalledMap(
                        "XMP29U2.MAP".to_owned(),
                    )),
                    player_setup: vec![row("Host", 0), row("Guest", 1)],
                    random_seed: Some(23),
                    allow_debug: true,
                    topology: proto::Topology::Lockstep as i32,
                    action_delay_frames: 3,
                    // No starting force: the only GI is the one the barracks
                    // trains.
                    options: Some(proto::GameOptions {
                        starting_credits: Some(0),
                        unit_count: Some(0),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
            )
            .response
            {
                Some(response::Response::CreateGame(created)) => created,
                other => panic!("create_game was refused: {other:?}"),
            };
            assert_eq!(created.error_details, "");
            let (_first, second) = join_two(&mut session, &created);
            // The map hands each player its starting force in the opening
            // frames: let all of it land before the barracks trains anything,
            // so a new GI is the trained one.
            step_both(&mut session, 60);

            /// The second seat's GI tags it can read now.
            fn gis(session: &mut Session, second: u32) -> std::collections::BTreeSet<u64> {
                observe_on(session, SEAT_B)
                    .observation
                    .and_then(|observation| observation.raw_data)
                    .map(|raw| {
                        raw.units
                            .iter()
                            .filter(|unit| {
                                unit.owner == second
                                    && unit.unit_type == "E1"
                                    // The product waits in its factory at the
                                    // unplaced origin until the strip sends
                                    // its PLACE.
                                    && unit
                                        .pos
                                        .is_some_and(|pos| pos.x != 0 || pos.y != 0)
                            })
                            .map(|unit| unit.tag)
                            .collect()
                    })
                    .unwrap_or_default()
            }
            let before = gis(&mut session, second);
            let observed = observe_on(&mut session, SEAT_B);
            let cell = observed
                .observation
                .as_ref()
                .unwrap()
                .raw_data
                .as_ref()
                .unwrap()
                .units
                .iter()
                .find(|unit| unit.owner == second && unit.unit_type.ends_with("MCV"))
                .and_then(|unit| unit.cell)
                .expect("the second seat's MCV has a cell");
            debug_batch(
                &mut session,
                vec![
                    proto::DebugCommand {
                        command: Some(Command::CreateUnit(proto::DebugCreateUnit {
                            r#type: "GAPILE".to_owned(),
                            player_id: second,
                            cell: Some(proto::CellPoint {
                                x: cell.x + 5,
                                y: cell.y,
                            }),
                            count: 1,
                        })),
                    },
                    proto::DebugCommand {
                        command: Some(Command::AddCredits(proto::DebugAddCredits {
                            player_id: second,
                            amount: 5_000,
                        })),
                    },
                ],
            );
            // A frame for the barracks to be registered and its factory
            // listed in the seat's sidebar.
            step_both(&mut session, 1);

            let queue = action_on(
                &mut session,
                SEAT_B,
                proto::Action {
                    action_id: 7,
                    action: Some(proto::action::Action::Order(proto::ActionRawOrder {
                        command: 9,
                        value: Some(proto::action_raw_order::Value::Type("E1".to_owned())),
                        ..Default::default()
                    })),
                },
            );
            assert_eq!(
                queue.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess,
                "{:?}",
                queue.result
            );
            // Step until the trained GI appears, in chunks shorter than the
            // barracks' build time so a second one cannot complete unseen.
            let mut trained = Vec::new();
            let mut game_loop = 1;
            while game_loop < 2_500 && trained.is_empty() {
                game_loop = step_both(&mut session, 20);
                let now = gis(&mut session, second);
                trained = now.difference(&before).copied().collect();
            }
            assert_eq!(trained.len(), 1, "one GI left the barracks");
            let trained = trained[0];
            let observed = observe_on(&mut session, SEAT_B);
            let raw = observed
                .observation
                .as_ref()
                .unwrap()
                .raw_data
                .as_ref()
                .unwrap();
            assert!(
                raw.units.iter().any(|unit| unit.tag == trained
                    && unit.owner == second
                    && unit.unit_type == "E1"),
                "the trained GI is on the map, owned by the second seat"
            );

            // The recording journaled exactly one native record: the strip's
            // PLACE of the GI, sent as the second seat's own command.
            let saved = save_replay(&mut session, true);
            assert_eq!(saved.error_details, "");
            let log = vera20k_core::sim::replay::ReplayLog::decode_json(&saved.data)
                .expect("the replay reads back");
            let records: Vec<_> = log
                .ticks
                .iter()
                .flat_map(|tick| tick.commands.iter())
                .filter_map(|command| match &command.payload {
                    vera20k_core::sim::command::Command::SynchronizedRecord { record } => {
                        Some(record.clone())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(records.len(), 1, "one PLACE for the one trained unit");
            let place = vera20k_core::sim::command::PlaceRecord::decode(&records[0])
                .expect("the strip's record is a PLACE");
            assert_eq!(place.house_id, second as i8);
            assert!(place.rtti > 0, "a mobile PLACE names its RTTI");
            assert_eq!(
                place.type_index, -1,
                "the strip's mobile PLACE, not a building"
            );
            assert!(place.frame > 0);

            // The unit's send is the seat's own: the replay reaches every
            // recorded hash, the PLACE included.
            let verified =
                vera20k_core::sim::replay::ReplayRunner::verify(&retail_dir(), &log, None)
                    .expect("the replay with the strip's PLACE verifies");
            assert_eq!(verified.final_tick, saved.game_loop);
            assert!(verified.checked_hashes > 0);
        });
    }

    /// A connection holds one seat: a second join on it is refused even when
    /// the other seat's token is free.
    #[test]
    #[ignore = "requires the retail install: joins two seats of a stock map"]
    fn a_connection_holds_one_seat_and_restart_waits_for_the_match_to_start() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 31, 0, None);
            // A match still waiting for its seats cannot be restarted.
            let restart = send(
                &mut session,
                true,
                request::Request::RestartGame(proto::RequestRestartGame::default()),
            );
            assert!(
                restart.response.is_none() && !restart.error.is_empty(),
                "{:?}",
                restart.error
            );
            let join = |token: &str| proto::Request {
                id: 40,
                request: Some(request::Request::JoinGame(proto::RequestJoinGame {
                    seat_token: token.to_owned(),
                })),
            };
            let Handled::AwaitJoin {
                id,
                connection,
                generation,
            } = session.handle(SEAT_A, false, join(&created.seat_tokens[0]))
            else {
                panic!("the first join waits for the second participant");
            };
            // The same connection may not take the second seat.
            let Handled::Reply(response) =
                session.handle(SEAT_A, false, join(&created.seat_tokens[1]))
            else {
                panic!("the second join on one connection parked");
            };
            let Some(response::Response::JoinGame(joined)) = response.response else {
                panic!("the second join was refused as a request");
            };
            assert_eq!(
                joined.error(),
                proto::response_join_game::Error::AlreadyJoined,
                "{}",
                joined.error_details
            );
            let second = join_on(&mut session, SEAT_B, &created.seat_tokens[1])
                .expect("the last join starts the match");
            let first = session
                .parked_join(id, connection, generation)
                .expect("the parked join is answered once the match starts");
            let Some(response::Response::JoinGame(first)) = first.response else {
                panic!("the parked join answered with {:?}", first.response);
            };
            assert_ne!(first.player_id, second.player_id);
            assert_eq!(session.status(), proto::Status::InGame);
        });
    }

    /// A parked join whose connection closes frees its seat at once: the
    /// parked answer is refused and the token can be joined again.
    #[test]
    #[ignore = "requires the retail install: joins two seats of a stock map"]
    fn a_parked_join_whose_connection_closes_frees_its_seat() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 33, 0, None);
            let join = |token: &str| proto::Request {
                id: 41,
                request: Some(request::Request::JoinGame(proto::RequestJoinGame {
                    seat_token: token.to_owned(),
                })),
            };
            let Handled::AwaitJoin {
                id,
                connection,
                generation,
            } = session.handle(SEAT_A, false, join(&created.seat_tokens[0]))
            else {
                panic!("the first join waits for the second participant");
            };
            session.connection_closed(SEAT_A);
            let refused = session
                .parked_join(id, connection, generation)
                .expect("the closed join is answered, not left parked");
            assert!(!refused.error.is_empty(), "{:?}", refused.error);
            // The seat is free: the next connection takes it, and parks
            // until the other participant joins.
            const OTHER: ConnId = 4;
            let Handled::AwaitJoin {
                id,
                connection,
                generation,
            } = session.handle(SEAT_B, false, join(&created.seat_tokens[0]))
            else {
                panic!("the freed seat did not park");
            };
            assert!(session.parked_join(id, connection, generation).is_none());
            let second = join_on(&mut session, OTHER, &created.seat_tokens[1])
                .expect("the last join starts the match");
            let first = session
                .parked_join(id, connection, generation)
                .expect("the freed seat's parked join is answered");
            let Some(response::Response::JoinGame(first)) = first.response else {
                panic!("the parked join answered with {:?}", first.response);
            };
            assert_ne!(first.player_id, second.player_id);
            assert_eq!(session.status(), proto::Status::InGame);
        });
    }

    /// A quick save cannot hold the exchange's sealed commands, and a quick
    /// load answers a step parked before it at the loaded frame instead of
    /// leaving the connection waiting.
    #[test]
    #[ignore = "requires the retail install: steps two seats of a stock map"]
    fn a_quick_load_answers_a_parked_lockstep_step() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 35, 0, None);
            let (first, _second) = join_two(&mut session, &created);
            let Some(response::Response::QuickSave(saved)) = send(
                &mut session,
                true,
                request::Request::QuickSave(proto::RequestQuickSave {}),
            )
            .response
            else {
                panic!("quick_save was refused");
            };
            assert_eq!(saved.game_loop, 0);
            // A stages a deploy, then parks for frame 5 with it sealed into
            // the exchange; B is answered at 1.
            deploy_on(&mut session, SEAT_A, first, 41);
            let Stepped::Parked(a) = step_on(&mut session, SEAT_A, 5) else {
                panic!("A ran before B stepped");
            };
            assert!(matches!(
                step_on(&mut session, SEAT_B, 1),
                Stepped::Answered(1)
            ));
            // The exchange holds A's sealed batch: a save would lose it.
            let refused = send(
                &mut session,
                true,
                request::Request::QuickSave(proto::RequestQuickSave {}),
            );
            assert!(
                refused.response.is_none() && !refused.error.is_empty(),
                "{:?}",
                refused.error
            );
            let Some(response::Response::QuickLoad(loaded)) = send(
                &mut session,
                true,
                request::Request::QuickLoad(proto::RequestQuickLoad {}),
            )
            .response
            else {
                panic!("quick_load was refused");
            };
            assert_eq!(loaded.game_loop, 0);
            // A's parked step is answered at the loaded frame; the match
            // goes on from there.
            assert_eq!(parked_step(&mut session, a), Some(0));
            assert_eq!(session.game_loop(), Some(0));
            let exchange = session.game.as_ref().unwrap().exchange.as_ref().unwrap();
            assert_eq!(exchange.pending(), 0, "the loaded-away send is forgotten");
            assert_eq!(step_both(&mut session, 3), 3);
        });
    }

    /// A lockstep replay decides as the live match did: the network
    /// completion, not the observed seat's own defeat. The first seat is
    /// flagged defeated while the second still plays, so the match is not
    /// decided and the replay runs to its last frame.
    #[test]
    #[ignore = "requires the retail install: plays a two-seat lockstep replay"]
    fn a_lockstep_replay_ends_on_the_network_decision_not_one_seats_defeat() {
        use proto::debug_command::Command;
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            // Two humans and a computer on a map that seats three: with the
            // first human out, the second and the computer still play, so the
            // network completion has not decided the match.
            let request = request::Request::CreateGame(RequestCreateGame {
                map: Some(request_create_game::Map::InstalledMap(
                    "XMP03T4.MAP".to_owned(),
                )),
                player_setup: vec![
                    participant(),
                    participant(),
                    PlayerSetup {
                        r#type: PlayerType::Computer as i32,
                        difficulty: proto::Difficulty::Easy as i32,
                        ..Default::default()
                    },
                ],
                random_seed: Some(37),
                allow_debug: true,
                topology: proto::Topology::Lockstep as i32,
                ..Default::default()
            });
            let Some(response::Response::CreateGame(created)) =
                send(&mut session, true, request).response
            else {
                panic!("create_game was refused");
            };
            assert_eq!(created.error_details, "");
            let (first, _second) = join_two(&mut session, &created);
            step_both(&mut session, 1);
            debug_batch(
                &mut session,
                vec![proto::DebugCommand {
                    command: Some(Command::EndGame(proto::DebugEndGame {
                        player_id: first,
                        result: proto::Result::Defeat as i32,
                    })),
                }],
            );
            step_both(&mut session, 10);
            assert_eq!(session.status(), proto::Status::InGame);
            let saved = save_replay(&mut session, true);
            assert_eq!(saved.error_details, "");
            assert!(saved.game_loop >= 11);
            send(
                &mut session,
                true,
                request::Request::LeaveGame(proto::RequestLeaveGame {}),
            );
            // Observed as the defeated seat: the old rule would stop the
            // replay on its defeat.
            start_replay(&mut session, saved.data, Some(first));
            step(&mut session, 1_000);
            assert_eq!(
                observe(&mut session).end_reason(),
                proto::EndReason::ReplayEnd
            );
        });
    }

    #[test]
    #[ignore = "requires the retail install: plays and verifies a two-seat lockstep match"]
    fn a_lockstep_matches_replay_passes_the_games_verifier_and_plays_back() {
        on_game_stack(|| {
            fn play(session: &mut Session) -> proto::ResponseCreateGame {
                let mut request = lockstep(19, 3, None);
                if let request::Request::CreateGame(create) = &mut request {
                    create.max_game_loops = 320;
                }
                let Some(response::Response::CreateGame(created)) =
                    send(session, true, request).response
                else {
                    panic!("create_game was refused");
                };
                assert_eq!(created.error_details, "");
                let (first, second) = join_two(session, &created);
                deploy_on(session, SEAT_A, first, 41);
                deploy_on(session, SEAT_B, second, 42);
                let Stepped::Parked(a) = step_on(session, SEAT_A, 320) else {
                    panic!("A ran before B stepped");
                };
                assert!(matches!(
                    step_on(session, SEAT_B, 320),
                    Stepped::Answered(320)
                ));
                assert_eq!(parked_step(session, a), Some(320));
                assert_eq!(session.status(), proto::Status::Ended);
                created
            }
            let mut session = session(&retail_dir());
            play(&mut session);
            let saved = save_replay(&mut session, true);
            assert_eq!(saved.error_details, "", "{:?}", saved.error);
            assert_eq!(saved.game_loop, 320);
            let log = vera20k_core::sim::replay::ReplayLog::decode_json(&saved.data)
                .expect("the replay reads back");
            let verified =
                vera20k_core::sim::replay::ReplayRunner::verify(&retail_dir(), &log, None)
                    .expect("the lockstep replay verifies");
            assert_eq!(verified.final_tick, 320);
            assert!(verified.checked_hashes > 0);

            let info = request::Request::ReplayInfo(proto::RequestReplayInfo {
                replay: Some(proto::ReplaySource {
                    replay: Some(proto::replay_source::Replay::ReplayData(saved.data.clone())),
                }),
            });
            let Some(response::Response::ReplayInfo(info)) =
                send(&mut session, false, info).response
            else {
                panic!("replay_info was refused");
            };
            assert_eq!(info.topology(), proto::Topology::Lockstep);
            assert_eq!(
                info.players
                    .iter()
                    .filter(|player| player.r#type() == PlayerType::Participant)
                    .count(),
                2
            );

            send(
                &mut session,
                true,
                request::Request::LeaveGame(proto::RequestLeaveGame {}),
            );
            start_replay(&mut session, saved.data, None);
            step(&mut session, 1_000);
            assert_eq!(
                observe(&mut session).end_reason(),
                proto::EndReason::ReplayEnd
            );
        });
    }
}
