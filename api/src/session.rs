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
//! This version runs the Skirmish rules only: one seat and the computer
//! houses (RFC 0002 phase 1). A match keeps the game's replay log as it
//! plays, and a replay plays back as a match whose seat is the observed
//! house ([`replay`]).

use std::num::NonZeroU64;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::Duration;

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
use vera20k_core::net::lockstep::frame_rate_for_game_speed;
use vera20k_core::sim::command::{CommandEnvelope, CommandRefusal};
use vera20k_core::sim::house_state::{HouseDifficulty, HouseState};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::replay::OFFLINE_REPLAY_HASH_INTERVAL;
use vera20k_core::sim::scenario_bootstrap::MatchLaunchDescriptor;
use vera20k_core::sim::scenario_session::ScenarioGameMode;
use vera20k_core::sim::world::{FrameEffects, SimFrameOutput, TickLane};
use vera20k_core::skirmish_launch::SkirmishLaunchSession;
use vera20k_core::skirmish_modes::skirmish_modes_from_assets;
use vera20k_core::util::version::GAME_VERSION;

use crate::launch::{launch_mode, launch_session};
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
pub enum Handled {
    Reply(proto::Response),
    /// A realtime observation of a frame the match has not reached: answer
    /// it with [`Session::observation`] once [`Session::game_loop`] is there
    /// or the match has stopped. `generation` is [`Session::generation`]
    /// when it was parked: a match restarted or replaced since then is not
    /// the one it waits for.
    AwaitLoop {
        id: u32,
        game_loop: u64,
        generation: u64,
        options: ObservationOptions,
        /// The seat asked: the answer takes the seat's reports.
        seat: bool,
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

/// The seat of a Skirmish match: the one house a client plays.
struct Seat {
    token: String,
    house: InternedId,
    player_id: u32,
    /// The connection that holds the seat; `None` before it joins and after
    /// that connection closes.
    connection: Option<ConnId>,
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
}

struct Game {
    scenario: HeadlessScenario,
    setup: Setup,
    seat: Seat,
    /// Set when the seat first joins: the match is being played from then on.
    started: bool,
    end: Option<End>,
    /// The cell frame of every grid, and the map at frame 0 in it.
    frame: CellFrame,
    start_raw: proto::StartRaw,
    /// The seat's actions from issue to report.
    ledger: ActionLedger,
    /// The seat's numbered reports between two observations.
    reports: Reports,
    /// What the seat's event stream remembers between frames.
    events: EventState,
    /// The seat's score bookkeeping (RFC 0002 section 13).
    score: ScoreBook,
    /// The quick save (RFC 0002 section 18).
    quick_save: Option<QuickSave>,
    /// Set by `quick_load`: the seat reads an observation before it acts.
    observe_first: bool,
    /// The match's replay as it plays (RFC 0002 section 17).
    recording: Recording,
    /// A replay being played back: the cursor over its recorded frames.
    /// Its seat is the observed house, held by the connection that started
    /// it.
    playback: Option<Playback>,
}

/// The match and the seat's bookkeeping as they stood at a quick save.
struct QuickSave {
    world: vera20k_core::sim::checkpoint::SimCheckpoint,
    /// The replay as it stood: a load forks it there.
    recording: Recording,
    end: Option<End>,
    ledger: ActionLedger,
    reports: Reports,
    events: EventState,
    score: ScoreBook,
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

    /// A connection closed: its seat is free to be joined again.
    pub fn connection_closed(&mut self, connection: ConnId) {
        if let Some(game) = &mut self.game
            && game.seat.connection == Some(connection)
        {
            game.seat.connection = None;
        }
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
            request::Request::JoinGame(request) => self.join_game(id, connection, &request),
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
            request::Request::Step(request) => self.step(id, connection, &request),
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
        seat: bool,
    ) -> proto::Response {
        let current = generation == self.generation;
        match &mut self.game {
            Some(game) if current => {
                let observation = game.observation(options, seat);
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
                    seat_tokens: vec![game.seat.token.clone()],
                    topology: proto::Topology::Offline as i32,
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
        let launch = launch_session(request, mode, &map_name, start_count, seed)?;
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
        };
        if setup.action_delay_frames > MAX_ACTION_DELAY_FRAMES {
            return Err((
                Error::InvalidOptions,
                format!("action_delay_frames is at most {MAX_ACTION_DELAY_FRAMES}"),
            ));
        }
        let token = seat_token().map_err(|error| (Error::LoadFailed, error))?;
        self.load_game(setup, token, None)
            .map_err(|error| (Error::LoadFailed, error))
    }

    /// Build the match of `setup` at frame 0. A load that fails or panics
    /// leaves no match, and reopens the archives for the next one.
    fn load_game(
        &mut self,
        setup: Setup,
        token: String,
        connection: Option<ConnId>,
    ) -> Result<Game, String> {
        let data_dir = self.config.data_dir.clone();
        let Some(resolved) = &setup.launch else {
            return Err("a replay is played again with start_replay".to_owned());
        };
        let launch = MatchLaunchDescriptor::from_resolved(resolved.clone())
            .map_err(|error| format!("resolve the launch: {error}"))?;
        let assets = self.assets()?;
        let loaded = catch_unwind(AssertUnwindSafe(|| {
            load_with_launch_in(
                &data_dir,
                &setup.map_name,
                setup.seed,
                &launch,
                assets,
                ScenarioGameMode::Skirmish,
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
        // The seat's events are the simulation events RFC 0001 forwards to a
        // player's client modules; forwarding changes nothing simulated.
        raw::events::enable(&mut scenario);
        let sim = scenario.sim();
        let Some(house) = sim.session().current_house() else {
            return Err("the launch built no house for the seat".to_owned());
        };
        let Some(player_id) = sim.houses().index_of(house) else {
            return Err("the seat's house is not in the house list".to_owned());
        };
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
            seat: Seat {
                token,
                house,
                player_id: player_id as u32,
                connection,
            },
            started: connection.is_some(),
            end: None,
            frame,
            start_raw,
            ledger: ActionLedger::default(),
            reports: Reports::default(),
            events: EventState::default(),
            score: ScoreBook::default(),
            quick_save: None,
            observe_first: false,
            recording,
            playback: None,
        })
    }

    fn join_game(
        &mut self,
        id: u32,
        connection: ConnId,
        request: &proto::RequestJoinGame,
    ) -> proto::Response {
        use proto::response_join_game::Error;
        // A replay's seat is its observer's, taken by `start_replay`.
        if self
            .game
            .as_ref()
            .is_some_and(|game| game.playback.is_some())
        {
            return self.wrong_status(id, "join_game");
        }
        let Some(game) = &mut self.game else {
            return self.wrong_status(id, "join_game");
        };
        let seat = &mut game.seat;
        let (error, error_details) = if seat.connection == Some(connection) {
            (
                Error::AlreadyJoined,
                "this connection already holds the seat".to_owned(),
            )
        } else if !same_bytes(seat.token.as_bytes(), request.seat_token.as_bytes()) {
            (Error::InvalidSeatToken, "no seat has this token".to_owned())
        } else if seat.connection.is_some() {
            (
                Error::SeatTaken,
                "another connection holds the seat".to_owned(),
            )
        } else {
            seat.connection = Some(connection);
            game.started = true;
            (Error::Unspecified, String::new())
        };
        let player_id = if error == Error::Unspecified {
            game.seat.player_id
        } else {
            0
        };
        self.reply(
            id,
            response::Response::JoinGame(proto::ResponseJoinGame {
                error: error as i32,
                error_details,
                player_id,
            }),
        )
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
            mut setup, seat, ..
        }) = self.game.take()
        else {
            return self.wrong_status(id, "restart_game");
        };
        if let Some(seed) = request.random_seed {
            setup.seed = seed;
        }
        let seed = setup.seed;
        let response = match self.load_game(setup, seat.token, seat.connection) {
            Ok(mut game) => {
                // The match is the same match again: it stays started even
                // while its seat's connection is away.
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
        if !admin && game.seat.connection != Some(connection) {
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
        if !admin && game.seat.connection != Some(connection) {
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
        let seat = game.seat.connection == Some(connection);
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
        let Some(game) = &mut self.game else {
            return self.wrong_status(id, "action");
        };
        if game.seat.connection != Some(connection) {
            return self.refuse(id, "action needs a seat's connection");
        }
        if game.observe_first {
            return self.refuse(
                id,
                "the match returned to its quick save: read an observation before acting",
            );
        }
        let result =
            match raw::act::check_actions(&game.scenario, game.seat.player_id, &request.actions) {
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
                    game.score.admitted(checked.len(), game_loop);
                    game.ledger.stage(checked);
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
        if game.seat.connection != Some(connection) {
            return self.refuse(id, "query needs a seat's connection");
        }
        let answer = raw::query::query(&game.scenario, game.seat.player_id, request);
        self.reply(id, response::Response::Query(answer))
    }

    fn step(
        &mut self,
        id: u32,
        connection: ConnId,
        request: &proto::RequestStep,
    ) -> proto::Response {
        if !matches!(
            self.status(),
            proto::Status::InGame | proto::Status::InReplay
        ) {
            return self.wrong_status(id, "step");
        }
        let game = self.game.as_ref().expect("a match in this status");
        if game.seat.connection != Some(connection) {
            return self.refuse(id, "step needs a seat's connection");
        }
        if game.setup.realtime {
            return self.refuse(
                id,
                "a realtime match advances by itself; step is for a stepped one",
            );
        }
        if request.count > MAX_STEP_COUNT {
            return self.refuse(
                id,
                format!("step runs at most {MAX_STEP_COUNT} frames a request"),
            );
        }
        let frames = u64::from(request.count.max(1));
        let advanced = if game.playback.is_some() {
            self.advance_replay(frames)
        } else {
            self.advance(frames)
        };
        match advanced {
            Ok(game_loop) => self.reply(
                id,
                response::Response::Step(proto::ResponseStep { game_loop }),
            ),
            Err(error) => self.refuse(id, error),
        }
    }

    /// Run up to `frames` frames, stopping at the match's end. Returns the
    /// frame reached. A frame the simulation cannot finish ends the match
    /// for good: its state is no longer one the game would reach.
    fn advance(&mut self, frames: u64) -> Result<u64, String> {
        let game = self.game.as_mut().expect("advance needs a match");
        let ran = catch_unwind(AssertUnwindSafe(|| {
            for frame in 0..frames {
                if game.end.is_some() {
                    break;
                }
                let game_loop = game.game_loop();
                // The first frame seals what the seat sent since its last
                // step: due on the next frame, plus the match's delay.
                let commands = if frame == 0 {
                    let due = game_loop + 1 + u64::from(game.setup.action_delay_frames);
                    game.ledger.seal(game.seat.house, due)
                } else {
                    Vec::new()
                };
                // The seat's sidebar strip, as one that lists every factory
                // it runs: completion is announced and a finished unit leaves
                // its factory as the window's strip makes it. The API keeps
                // no cameo requests, so a cleared one needs no bookkeeping.
                let strip = game
                    .scenario
                    .sim()
                    .production()
                    .factories()
                    .strip_visits(game.seat.house);
                let mut clear_request = |_: vera20k_core::sim::intern::InternedId| {};
                let ledger = &mut game.ledger;
                let mut observe_outcome =
                    |command: &CommandEnvelope,
                     from_player: bool,
                     outcome: Result<(), CommandRefusal>| {
                        ledger.outcome(command, from_player, outcome, game_loop + 1);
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
                game.ledger.after_frame(reached);
                let (actions, errors) = game.ledger.take_report();
                game.keep_frame(&output, actions, errors);
                game.end = game.ended();
            }
            Ok::<u64, String>(game.game_loop())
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
        if game.ledger.has_staged() {
            return self.refuse(id, "quick_save needs no action staged: step first");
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
            ledger: game.ledger.clone(),
            reports: game.reports.clone(),
            events: game.events.clone(),
            score: game.score.clone(),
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
        game.ledger = saved.ledger.clone();
        game.reports = saved.reports.clone();
        game.events = saved.events.clone();
        game.score = saved.score.clone();
        game.observe_first = true;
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
            let strip = game
                .scenario
                .sim()
                .production()
                .factories()
                .strip_visits(game.seat.house);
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

    /// Whether the match has stopped after the frame just run.
    ///
    /// A Skirmish is decided when the game decides the seat's house: it is
    /// defeated (`HouseClass::MPlayer_Defeated @ 0x004FC0B0`), or flagged to
    /// win or lose by the same function's completion or by a map's script,
    /// or the game has admitted the result for it (`HouseClass::AI
    /// @ 0x004F8440`, after the announcement's wait). The seat is the
    /// session's current house, so the admitted result is the seat's.
    fn ended(&self) -> Option<End> {
        self.decided().or_else(|| {
            (self.setup.max_game_loops != 0 && self.game_loop() >= self.setup.max_game_loops)
                .then(|| self.end_with(proto::EndReason::LoopLimit))
        })
    }

    /// The end the game has decided for the seat's house, if it has.
    fn decided(&self) -> Option<End> {
        let sim = self.scenario.sim();
        let seat = sim.houses().get(&self.seat.house)?;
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

    /// Keep one frame's reports for the seat: the actions that executed and
    /// the refusals (in a replay, its labels), its events and alerts, and
    /// its score bookkeeping.
    fn keep_frame(
        &mut self,
        output: &SimFrameOutput,
        actions: Vec<proto::ExecutedAction>,
        errors: Vec<proto::ActionError>,
    ) {
        let reached = self.game_loop();
        let outbox = self.scenario.runtime.simulation.take_client_outbox();
        let seat = self.seat.player_id;
        self.score.frame(
            &self.scenario,
            seat,
            &outbox,
            &self.events,
            actions.len(),
            reached,
        );
        let events =
            raw::events::frame_events(&mut self.events, &self.scenario, seat, &outbox, reached);
        let alerts = raw::alerts::frame_alerts(&self.scenario, seat, output, reached);
        self.reports.keep(FrameReports {
            actions,
            errors,
            events,
            alerts,
        });
    }

    /// The observation of the current frame: the seat's view, or the whole
    /// map's. `seat` delivers the seat's reports into it; anyone else reads
    /// the match without taking them.
    fn observation(
        &mut self,
        options: ObservationOptions,
        seat: bool,
    ) -> proto::ResponseObservation {
        let (player_result, end_reason) = match &self.end {
            Some(end) => (end.results.clone(), end.reason),
            None => (Vec::new(), proto::EndReason::Unspecified),
        };
        // Everyone's view of a replay is the whole map's.
        let everyone = self
            .playback
            .as_ref()
            .is_some_and(|playback| playback.observed.is_none());
        let reader = if options.disable_fog || everyone {
            Reader::WholeMap
        } else {
            Reader::Seat(self.seat.player_id)
        };
        let (mut player_common, mut raw_data) =
            raw::observe::observe(&self.scenario, reader, self.frame, options.projectiles);
        if let Some(common) = &mut player_common {
            common.color = self.seat_color();
        }
        let delivery = if seat {
            self.observe_first = false;
            self.reports.deliver()
        } else {
            Delivery::default()
        };
        raw_data.events = delivery.events;
        raw_data.alerts = delivery.alerts;
        proto::ResponseObservation {
            observation: Some(proto::Observation {
                game_loop: self.game_loop(),
                score: player_common.as_ref().map(|_| {
                    self.score
                        .score(&self.scenario, self.seat.player_id, self.game_loop())
                }),
                player_common,
                raw_data: Some(raw_data),
            }),
            player_result,
            end_reason: end_reason as i32,
            actions: delivery.actions,
            action_errors: delivery.errors,
            report: seat.then_some(delivery.range),
        }
    }

    /// The seat's `[Colors]` scheme: its launch row's color priority, mapped
    /// as the launch maps it (`Game_GetLinkedColor @ 0x0069A310` through the
    /// build's `SkirmishColorMode`, `populate_launch_houses`). A replay
    /// keeps no row for an observed house: its color is empty.
    fn seat_color(&self) -> String {
        let Some(launch) = &self.setup.launch else {
            return String::new();
        };
        let rules = &self.scenario.runtime.resources.rules;
        let priority = i32::from(launch.local_slot().color_index);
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
                let seat = house.name() == self.seat.house;
                let kind = if seat || house.is_human() {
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
            topology: proto::Topology::Offline as i32,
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
                game.seat.house,
                vera20k_core::map::entities::EntityCategory::Unit,
            )[0];
            let entity = sim.entities().get(mcv).expect("the seat's unit");
            let cell = proto::CellPoint {
                x: u32::from(entity.position.rx()),
                y: u32::from(entity.position.ry()),
            };
            let credits = sim
                .houses()
                .get(&game.seat.house)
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
            let house = sim.houses().get(&game.seat.house).expect("the seat");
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
                    game.seat.house,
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
            let house = game.seat.house;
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
}
