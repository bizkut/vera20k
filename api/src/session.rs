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
use vera20k_core::headless_scenario::{
    HeadlessScenario, SIM_TICK_MS, load_with_launch_and_process_in,
};
use vera20k_core::map::scenario_sources::list_skirmish_scenario_records_with_assets;
use vera20k_core::map::source::{
    is_loose_map_name, keep_received_map_with_names, kept_map_file_name,
    load_map_ini_by_name_or_path_with_assets, set_downloaded_maps_dir,
};
use vera20k_core::map::waypoints::{
    multiplayer_start_waypoints_for_capacity, parse_waypoints, skirmish_player_capacity,
};
use vera20k_core::net::lockstep::{NetworkSendPolicy, frame_rate_for_game_speed};
use vera20k_core::sim::command::{Command, CommandEnvelope, CommandRefusal};
use vera20k_core::sim::house_state::{HouseDifficulty, HouseState};
use vera20k_core::sim::intern::InternedId;
use vera20k_core::sim::replay::OFFLINE_REPLAY_HASH_INTERVAL;
use vera20k_core::sim::scenario_bootstrap::MatchLaunchDescriptor;
use vera20k_core::sim::scenario_session::ScenarioGameMode;
use vera20k_core::sim::seat_beacons::{BeaconRelay, BeaconTarget, PlacementFeedback};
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

/// The longest chat message, in UTF-8 bytes (RFC 0002 section 19).
pub const MAX_CHAT_BYTES: usize = 256;

/// Chat messages one seat may send within [`CHAT_WINDOW_FRAMES`]: a bound on
/// flooding another connection, not a game rule.
pub const CHAT_MESSAGES_PER_WINDOW: u32 = 20;

/// The window chat is counted over: one game minute.
pub const CHAT_WINDOW_FRAMES: u64 = 900;

/// The most chat messages one connection's inbox keeps; the oldest are
/// dropped first.
const MAX_CHAT_INBOX: usize = 256;
/// `[0x00825C88]`: a taunt is sent at most once per 5000 ms (`0x0053638C`).
const TAUNT_INTERVAL_MS: u64 = 5000;

/// The most observer connections one match admits.
pub const MAX_OBSERVERS: usize = 8;

/// The longest action delay a match accepts, in frames: about 17 seconds at
/// the game's top speed; a longer one is not a latency anyone plays at.
pub const MAX_ACTION_DELAY_FRAMES: u32 = 1024;

/// Restore the process-wide RA2 launch switch if a prospective launch fails.
struct Ra2Selection {
    previous: bool,
    committed: bool,
}

impl Ra2Selection {
    fn new(selected: bool) -> Self {
        let previous = vera20k_core::util::ra2_launch::enabled();
        vera20k_core::util::ra2_launch::set(selected);
        Self {
            previous,
            committed: false,
        }
    }
    fn commit(&mut self) {
        self.committed = true;
    }
}

impl Drop for Ra2Selection {
    fn drop(&mut self) {
        if !self.committed {
            vera20k_core::util::ra2_launch::set(self.previous);
        }
    }
}
/// Yuri's Revenge's string table, which holds the official maps' titles.
const STRING_TABLE: &str = "ra2md.csf";

/// `assets`' string table (`ra2md.csf`), if it reads.
fn string_table(assets: &mut AssetManager) -> Option<CsfFile> {
    assets
        .get_with_source(STRING_TABLE)
        .and_then(|(bytes, _)| CsfFile::from_bytes(&bytes).ok())
}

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
        view: ObservationView,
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
    /// The seat's screen feature layers (`RequestObservation.spatial_layers`).
    pub spatial_layers: bool,
}

/// Whose observation a connection reads: its seat's (with its reports), or
/// an observer's (with its perspective and chat). Neither is the
/// administrator's view of the first seat.
#[derive(Debug, Clone, Copy, Default)]
pub struct ObservationView {
    pub seat: Option<usize>,
    /// The observer's connection: resolved to its index when the answer is
    /// built, so a waiter never indexes an observer that left.
    pub observer: Option<ConnId>,
}

/// Whose view an observer reads (RFC 0002 section 19).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Perspective {
    /// Everyone's: the whole map, allowed only by `allow_whole_map_view`.
    Everyone,
    /// One human player's house, read with that seat's gate.
    House(u32),
    /// Neither is available: the match allows no whole map and has no human
    /// player. The observer reads nothing until one exists.
    Unavailable,
}

/// What an observer's camera follows; the camera itself is API bookkeeping.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum FollowTarget {
    #[default]
    None,
    Player(u32),
    Units(Vec<u64>),
}

/// An observer's camera: where it was last moved, and what it follows. The
/// game's camera has no distance to set (RFC 0002 section 19).
#[derive(Debug, Clone, Default)]
struct CameraState {
    center: Option<proto::Point>,
    follow: FollowTarget,
}

/// How many messages a connection sent in the current chat window.
#[derive(Debug, Clone, Copy, Default)]
struct ChatWindow {
    start: Option<u64>,
    count: u32,
}

impl ChatWindow {
    /// The messages this connection sent in the window holding `game_loop`.
    fn count_in(&self, game_loop: u64) -> u32 {
        match self.start {
            Some(start) if game_loop < start.saturating_add(CHAT_WINDOW_FRAMES) => self.count,
            _ => 0,
        }
    }

    /// Whether one more message at `game_loop`, beside `pending` already
    /// accepted in the same batch, would exceed the bound.
    fn is_full(&self, game_loop: u64, pending: u32) -> bool {
        self.count_in(game_loop).saturating_add(pending) >= CHAT_MESSAGES_PER_WINDOW
    }

    fn record(&mut self, game_loop: u64) {
        match self.start {
            Some(start) if game_loop < start.saturating_add(CHAT_WINDOW_FRAMES) => {
                self.count += 1;
            }
            _ => {
                self.start = Some(game_loop);
                self.count = 1;
            }
        }
    }
}

/// One observer connection of a match: no house, its own perspective and
/// camera, and the chat it has not read yet.
struct Observer {
    connection: Option<ConnId>,
    perspective: Perspective,
    camera: CameraState,
    chat: Vec<proto::ChatMessage>,
    taunt: Vec<proto::TauntMessage>,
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
    /// Chat this seat has not read yet.
    chat: Vec<proto::ChatMessage>,
    /// How much chat this seat sent in the current window.
    chat_sent: ChatWindow,
    /// Taunts this seat has not read yet.
    taunt: Vec<proto::TauntMessage>,
    /// The taunt rate limit (`[0x00825C88]`): one a seat every five seconds.
    last_taunt: Option<std::time::Instant>,
    /// InterfaceOptions.raw_affects_selection: the admitted units of a raw
    /// order become this seat's selection (RFC 0002 section 8, "Selection").
    raw_affects_selection: bool,
    /// InterfaceOptions.minimap_beacons (protocol 0.28): VERA's minimap
    /// beacon click.
    minimap_beacons: bool,
    /// The seat's spatial layer grid and tactical viewport (RFC 0002 section
    /// 11). Interface state; it sets the camera's viewport and is reported
    /// with every camera. Cloned by a quick save.
    spatial: vera20k_core::sim::seat_spatial::SpatialCameraSetup,
    /// The seat's own selection. UI/API state, never the shared simulation's
    /// local byte and never a command.
    selection: vera20k_core::sim::seat_selection::SeatSelection,
    /// The seat's own ten control groups (RFC 0002 section 12). Like the
    /// selection, they are per player and never the shared local group slot.
    control_groups: vera20k_core::sim::seat_control_groups::SeatControlGroups,
    /// The seat's order-mode bytes (Repair, Sell, Power, Beacon): interface
    /// state, never the shared simulation's local presentation.
    order_modes: vera20k_core::sim::seat_order_modes::SeatOrderModes,
    /// The seat's Planning Mode editing state (active, retained highlight,
    /// help counters). The plan itself is the simulation's shared state.
    planning: vera20k_core::sim::seat_planning::SeatPlanningMode,
    /// The seat's own sidebar: tab, scroll, retained cameo order, requests,
    /// Factory links, prediction gates and ready buildings. Interface state,
    /// never the shared simulation's and never hashed.
    sidebar: vera20k_core::sim::seat_sidebar::SeatSidebar,
    /// The seat's armed tactical pointer: a ready building waiting to be
    /// placed or the selected superweapon, with the placement transaction
    /// (`sim::seat_targeting`). Interface state, never hashed or exchanged,
    /// cloned by a quick save.
    targeting: vera20k_core::sim::seat_targeting::SeatTargeting,
    /// The seat's multiplayer beacons (`BeaconManagerClass`, phase 6): its own
    /// manager and the records its admitted actions send the other seats.
    /// Out of band: never a command, hashed, exchanged as a frame or
    /// replayed.
    beacons: raw::beacons::SeatBeacons,
    /// The seat's radar-event array (RFC 0002 section 10): the per-viewer
    /// `CreateRadarEvent` owner. Presentation state, never hashed, never
    /// exchanged, cloned by a quick save.
    radar: vera20k_core::sim::seat_radar::events::RadarEvents,
    /// The seat's cached generated radar surface, rebuilt on the playfield
    /// authority revision.
    radar_geometry: raw::alerts::RadarGeometryCache,
    /// The seat's radar tracker (`RadarClass+0x1258`, phase 6), its house the
    /// viewer, passed every frame as `TechnoClass+0x4A0` does: the minimap's
    /// dots and the radar click's pick. Interface state, never hashed,
    /// exchanged or replayed; its EnemyObjectSensed events reach only
    /// `radar`. Cloned by a quick save.
    seat_radar: vera20k_core::sim::seat_radar::seat::SeatRadar,
    /// The seat's cached screen sampling and terrain bytes for the feature
    /// layers, rebuilt when the camera, the setup or the terrain changes.
    spatial_cache: raw::spatial::SpatialCache,
    /// The seat's camera (RFC 0002 sections 9 and 10): position, viewport and
    /// clamp. Interface state, never the shared simulation's, never hashed and
    /// never exchanged; a quick save carries it with the seat's book.
    camera: vera20k_core::sim::seat_camera::SeatCamera,
    /// The seat's armed input modes (RFC 0002 section 10 `ActionUI`:
    /// Formation Line, Ferry, Guard Zone).
    input_modes: vera20k_core::sim::seat_input_modes::SeatInputModes,
    /// The seat's formation locks (VERA): the places a locked selection keeps.
    formation_locks: vera20k_core::sim::seat_formation::FormationLocks,
    /// The seat's VERA ferry routes and guard zones (`sim::seat_ferry`,
    /// `sim::seat_guard_zone`): input state whose orders the seat's frames
    /// send for its house. Never hashed or exchanged; a quick save carries it
    /// with the seat's book.
    automation: raw::act::SeatAutomation,
    /// Sealed offline commands the frame applies at its ingress, waiting for
    /// the frame their `execute_tick` names. `advance_offline` passes them on
    /// that frame only; a step may end before they are due, and a quick save
    /// carries them with the seat's book.
    pending_frame_ingress: Vec<CommandEnvelope>,
}

/// The seat's initial book: its camera opens on the house's native opening
/// view (`CenterCameraOnPlayerTechnos 0x004AC4F0`, the per-seat house arm) and
/// the stock 1024 × 768 viewport, clamped to the map's LocalSize bounds.
fn opening_seat_book(
    sim: &vera20k_core::sim::world::Simulation,
    house: vera20k_core::sim::intern::InternedId,
    bounds: Option<vera20k_core::map::playfield::PlayfieldBounds>,
) -> SeatBook {
    let mut camera = vera20k_core::sim::seat_camera::SeatCamera::opening(
        sim,
        house,
        vera20k_core::sim::seat_camera::CameraView::stock(),
        bounds,
    );
    // The scenario reader fills all four `View1..4` slots with the opening
    // view (`camera::seed_view_bookmarks_from_opening_view`).
    let seeded = vera20k_core::sim::seat_camera::opening_view(sim, house)
        .map(|(_, cell)| cell)
        .or_else(|| camera.centre_cell(sim));
    if let Some(cell) = seeded {
        camera.seed_bookmarks(cell);
    }
    SeatBook {
        camera,
        ..SeatBook::default()
    }
}

/// A join's `InterfaceOptions.spatial` as the core setup. A pair given one
/// side only, a zero dimension, or one over the core bound is refused so the
/// join is too (RFC 0002 section 11).
fn spatial_setup_from_proto(
    setup: &proto::SpatialCameraSetup,
) -> Result<vera20k_core::sim::seat_spatial::SpatialCameraSetup, String> {
    use vera20k_core::sim::seat_spatial::SpatialCameraSetup;
    let pair = |width: Option<u32>, height: Option<u32>| match (width, height) {
        (None, None) => Ok(None),
        (Some(width), Some(height)) => Ok(Some((width, height))),
        _ => Err("a width and its height must be given together".to_owned()),
    };
    let screen = pair(setup.screen_width, setup.screen_height)?;
    let minimap = pair(setup.minimap_width, setup.minimap_height)?;
    let viewport = pair(setup.viewport_width, setup.viewport_height)?;
    let speed_type = if setup.speed_type.trim().is_empty() {
        vera20k_core::rules::locomotor_type::SpeedType::Foot
    } else {
        let speed =
            vera20k_core::rules::locomotor_type::SpeedType::from_ini(setup.speed_type.trim());
        if speed == vera20k_core::rules::locomotor_type::SpeedType::Invalid {
            return Err(format!("unknown speed type {:?}", setup.speed_type));
        }
        speed
    };
    SpatialCameraSetup::with_overrides(screen, minimap, viewport)
        .map(|setup| setup.with_speed_type(speed_type))
        .map_err(|error| error.to_string())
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
    /// The match's observer token: `join_game` with it joins as an observer
    /// (RFC 0002 section 19).
    observer_token: String,
    data: Option<proto::GameData>,
    asset_selection: Option<vera20k_core::mod_launch::ReplayAssetSelection>,
    rules_digest: String,
}

struct Game {
    scenario: HeadlessScenario,
    setup: Setup,
    /// The match's seats, in participant row order. A Skirmish and a replay
    /// hold one.
    seats: Vec<Seat>,
    /// The match's observer connections. They own no house and never vote.
    observers: Vec<Observer>,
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
    /// The game's string table, loaded once, for the seats' sidebar cameo
    /// keys (`ra2md.csf`, the same table `available_maps` reads).
    csf: Option<CsfFile>,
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
    assets: Option<vera20k_core::process_assets::ProcessAssetSources>,
    active_mod: Option<vera20k_core::mod_launch::ActiveMod>,
    selected_data: Option<proto::GameData>,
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
            active_mod: None,
            selected_data: None,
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

    fn invalidate_assets(&mut self) {
        self.assets = None;
        self.active_mod = None;
        self.selected_data = None;
    }

    /// Return a live match's Rules writes before the process owner is reused.
    fn transfer_live_rules(&mut self) -> Result<(), String> {
        let Some(game) = self.game.as_mut().filter(|game| game.playback.is_none()) else {
            return Ok(());
        };
        let owner = self
            .assets
            .as_mut()
            .and_then(|sources| sources.native_rules.as_mut())
            .ok_or_else(|| "native rules are unavailable while retiring the match".to_owned())?;
        vera20k_core::process_assets::transfer_outgoing_simulation_rules(
            owner,
            &mut game.scenario.runtime.simulation,
        )
        .map_err(|error| format!("retire match rules: {error}"))
    }

    /// Retire and drop a match before changing its process assets.
    fn retire_game(&mut self) -> Result<(), String> {
        let result = self.transfer_live_rules();
        if result.is_err() {
            self.invalidate_assets();
        }
        if self.game.is_some() {
            self.set_game(None);
        }
        result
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
        if let Some(index) = game.observer_index(connection) {
            game.observers.remove(index);
            return;
        }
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
            request::Request::Step(request) => return self.step(id, connection, admin, &request),
            request::Request::ObsAction(request) => {
                self.obs_action(id, connection, admin, &request)
            }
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
    /// restarted, is told so. `view` says whose view the answer takes: a
    /// seat's with its reports, or an observer's with its chat.
    pub fn observation(
        &mut self,
        id: u32,
        generation: u64,
        options: ObservationOptions,
        view: ObservationView,
    ) -> proto::Response {
        let current = generation == self.generation;
        if current
            && let Some(game) = self.game.as_ref()
            && let Some(connection) = view.observer
        {
            let Some(index) = game.observer_index(connection) else {
                return self.refuse(id, "the observer's connection left the match");
            };
            if !options.disable_fog && game.observers[index].perspective == Perspective::Unavailable
            {
                return self.refuse(
                    id,
                    "the match shows observers no perspective: it allows no whole-map view and \
                     has no human player to watch",
                );
            }
        }
        match &mut self.game {
            Some(game) if current => match game.observation(options, view) {
                Ok(observation) => self.reply(id, response::Response::Observation(observation)),
                Err(reason) => self.refuse(id, reason),
            },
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

    /// The game's string table (`ra2md.csf`), which names and orders a
    /// seat's cameos; none when the archives cannot be opened.
    fn string_table(&mut self) -> Option<CsfFile> {
        self.assets().ok().and_then(string_table)
    }

    /// The game's archives, opened once.
    fn assets(&mut self) -> Result<&mut AssetManager, String> {
        if self.assets.is_none() {
            let mut sources = vera20k_core::process_assets::ProcessAssetSources::new(
                MediaArchiveMode::STOCK_DIGITAL,
            );
            sources.manager = Some(sources.reconstruct_manager(&self.config.data_dir).map_err(
                |error| {
                    format!(
                        "open the game's archives in {}: {error}",
                        self.config.data_dir.display()
                    )
                },
            )?);
            self.assets = Some(sources);
        }
        self.assets
            .as_mut()
            .and_then(|sources| sources.manager.as_mut())
            .ok_or_else(|| "assets are unavailable".to_owned())
    }
    fn select_data(
        &self,
        data: &proto::GameData,
    ) -> Result<
        (
            vera20k_core::process_assets::ProcessAssetSources,
            Option<vera20k_core::mod_launch::ActiveMod>,
        ),
        crate::launch::Refusal,
    > {
        use proto::response_create_game::Error;
        use vera20k_core::util::{
            ares_launch::AresSetting,
            ini_roots::{IniProfile, IniRootConfig},
            kratos_launch::KratosSetting,
            npatch_launch::NpatchSetting,
        };
        let path = Path::new(&data.mod_folder);
        let active = if data.mod_folder.is_empty() {
            None
        } else {
            let path = if path.is_absolute() {
                path.to_path_buf()
            } else {
                vera20k_core::mod_launch::find_folder(
                    &self.config.data_dir.join("Mods"),
                    &data.mod_folder,
                )
                .map(|(_, path)| path)
                .ok_or_else(|| {
                    (
                        Error::ModNotFound,
                        format!("mod folder {:?} was not found", data.mod_folder),
                    )
                })?
            };
            Some(
                vera20k_core::mod_launch::resolve_folder(&path)
                    .map_err(|error| (Error::ModNotFound, error.to_string()))?,
            )
        };
        let ares = match data.ares {
            Some(true) => AresSetting::On,
            Some(false) => AresSetting::Off,
            None => AresSetting::Auto,
        };
        let kratos = match data.kratos {
            Some(true) => KratosSetting::On,
            Some(false) => KratosSetting::Off,
            None => KratosSetting::Auto,
        };
        let npatch = match data.npatch {
            Some(true) => NpatchSetting::On,
            Some(false) => NpatchSetting::Off,
            None => NpatchSetting::Auto,
        };
        let ra2 = data.ra2_mode.unwrap_or(false);
        // The launch switch must be selected before opening the archive stack.
        let roots = IniRootConfig {
            profile: if ra2 { IniProfile::Ra2 } else { IniProfile::Yr },
            ..Default::default()
        };
        let (resources, ares, kratos) = vera20k_core::mod_launch::resources_for(
            active.as_ref(),
            &roots,
            MediaArchiveMode::STOCK_DIGITAL,
            ares,
            kratos,
        )
        .map_err(|error| (Error::RulesLoadFailed, error))?;
        let mut sources =
            vera20k_core::process_assets::ProcessAssetSources::new(MediaArchiveMode::STOCK_DIGITAL);
        sources.resources = resources;
        sources.ares_setting = ares;
        sources.kratos_setting = kratos;
        sources.npatch_setting = npatch;
        let assets = sources
            .reconstruct_manager(&self.config.data_dir)
            .map_err(|error| (Error::RulesLoadFailed, error.to_string()))?;
        let audio = vera20k_core::rules::audio_sources::AudioDefinitions::select(&assets);
        sources
            .initialize_rules(
                &assets,
                std::sync::Arc::clone(audio.sounds()),
                std::sync::Arc::clone(audio.eva()),
            )
            .map_err(|error| (Error::RulesLoadFailed, error))?;
        sources.return_from_loading(assets);
        Ok((sources, active))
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
        Self::map_entries_with_assets(&data_dir, self.assets()?)
    }

    fn map_entries_with_assets(
        data_dir: &Path,
        assets: &mut AssetManager,
    ) -> Result<Vec<proto::MapEntry>, String> {
        let strings = string_table(assets);
        let records =
            list_skirmish_scenario_records_with_assets(data_dir, assets, strings.as_ref())
                .map_err(|error| format!("list the game's maps: {error:#}"))?;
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
                    observer_token: game.setup.observer_token.clone(),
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

        let selected_data = request.data.clone().unwrap_or_default();
        let mut ra2 = Ra2Selection::new(selected_data.ra2_mode.unwrap_or(false));
        let mut candidate =
            if self.assets.is_none() || self.selected_data.as_ref() != Some(&selected_data) {
                Some(self.select_data(&selected_data)?)
            } else {
                None
            };
        let (sources, active_mod) = match candidate.as_mut() {
            Some((sources, active)) => (sources, active.as_ref()),
            None => (
                self.assets
                    .as_mut()
                    .ok_or_else(|| (Error::RulesLoadFailed, "assets are unavailable".to_owned()))?,
                self.active_mod.as_ref(),
            ),
        };
        let asset_selection = vera20k_core::mod_launch::ReplayAssetSelection::capture(
            sources
                .manager()
                .ok_or_else(|| (Error::RulesLoadFailed, "assets are unavailable".to_owned()))?,
            active_mod.map(|active| active.source_dir.as_path()),
            MediaArchiveMode::STOCK_DIGITAL,
        )
        .map_err(|error| (Error::RulesLoadFailed, error))?;
        let data_dir = self.config.data_dir.clone();
        let assets = sources.manager.as_mut().ok_or_else(|| {
            (
                Error::RulesLoadFailed,
                "asset manager is unavailable".to_owned(),
            )
        })?;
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
        let listing = Self::map_entries_with_assets(&data_dir, assets)
            .ok()
            .and_then(|entries| {
                entries
                    .into_iter()
                    .find(|entry| entry.file_name.eq_ignore_ascii_case(&map_name))
            });
        let rules_digest = sources
            .multiplayer_rules_digest(&launch.mode.override_file)
            .map_err(|error| (Error::RulesLoadFailed, error))?;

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
            data: Some(request.data.clone().unwrap_or_default()),
            asset_selection: Some(asset_selection),
            rules_digest,
            observer_token: seat_token().map_err(|error| (Error::LoadFailed, error))?,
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
        self.retire_game()
            .map_err(|error| (Error::RulesLoadFailed, error))?;
        if let Some((mut sources, active)) = candidate {
            if let Some(assets) = sources.manager.as_mut() {
                assets.open_for_play();
            }
            self.assets = Some(sources);
            self.active_mod = active;
            self.selected_data = Some(selected_data);
        }
        let connections = vec![None; tokens.len()];
        let result = self
            .load_game(setup, tokens, connections, false)
            .map_err(|error| (Error::LoadFailed, error));
        if result.is_ok() {
            ra2.commit();
        } else {
            self.invalidate_assets();
        }
        result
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
        let sources = self
            .assets
            .as_mut()
            .ok_or_else(|| "assets are unavailable".to_owned())?;
        let assets = sources
            .manager
            .as_mut()
            .ok_or_else(|| "asset manager is unavailable".to_owned())?;
        let owner = sources
            .native_rules
            .as_mut()
            .ok_or_else(|| "native rules are unavailable".to_owned())?;
        // Each API launch is an independent seeded episode. Preserve its
        // sources but not retained scalars from the preceding match.
        if setup.topology != proto::Topology::Lockstep {
            owner
                .reset_for_network_match()
                .map_err(|error| format!("reset episode rules: {error}"))?;
        }
        let loaded = catch_unwind(AssertUnwindSafe(|| {
            load_with_launch_and_process_in(
                &data_dir,
                &setup.map_name,
                setup.seed,
                &launch,
                assets,
                mode,
                owner,
            )
        }));
        let mut scenario = match loaded {
            Ok(Ok(scenario)) => scenario,
            Ok(Err(error)) => return Err(error),
            Err(panic) => {
                // A load that stopped halfway may have left the archive
                // owner mid-change.
                self.invalidate_assets();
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
            Recording::begin(
                &scenario,
                resolved,
                setup.asset_selection.clone(),
                &setup.rules_digest,
            )
        } else {
            Recording::Off
        };
        // The seats' events are the simulation events RFC 0001 forwards to a
        // player's client modules; forwarding changes nothing simulated.
        raw::events::enable(&mut scenario);
        let mut seats = {
            let sim = scenario.sim();
            let bounds = scenario.runtime.view().playfield_authority().0;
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
                        book: opening_seat_book(sim, house, bounds),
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
                    book: opening_seat_book(sim, house, bounds),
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
        let csf = self.string_table();
        let mut start_raw = raw::start::start_raw(&scenario, frame);
        if let Some(listing) = &setup.listing {
            start_raw.map_name = listing.display_name.clone();
            start_raw.min_players = listing.min_players.unwrap_or(start_raw.min_players);
            start_raw.max_players = listing.max_players.unwrap_or(start_raw.max_players);
            start_raw.modes = listing.game_modes.clone();
        }
        for seat in &mut seats {
            let rules = &scenario.runtime.resources.rules;
            seat.book.sidebar.reconcile_from_sim(
                scenario.sim(),
                rules,
                csf.as_ref(),
                seat.house,
                vera20k_core::sim::seat_sidebar::DEFAULT_VISIBLE_ROWS,
            );
        }
        Ok(Game {
            scenario,
            setup,
            // A match with no participant has nobody to wait for: the
            // administrator steps it, or it runs in realtime.
            started: started || seats.is_empty(),
            seats,
            observers: Vec::new(),
            end: None,
            frame,
            start_raw,
            quick_save: None,
            recording,
            playback: None,
            exchange,
            csf,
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
            || game.observer_index(connection).is_some()
        {
            return Handled::Reply(self.reply(
                id,
                response::Response::JoinGame(proto::ResponseJoinGame {
                    error: Error::AlreadyJoined as i32,
                    error_details: "this connection already holds a seat".to_owned(),
                    player_id: 0,
                    observer: false,
                }),
            ));
        }
        let token = request.seat_token.as_str();
        // The interface's spatial setup is checked before the seat changes: a
        // refused join leaves the seat exactly as it was.
        let spatial = match request
            .interface
            .as_ref()
            .and_then(|interface| interface.spatial.as_ref())
        {
            None => vera20k_core::sim::seat_spatial::SpatialCameraSetup::stock(),
            Some(setup) => match spatial_setup_from_proto(setup) {
                Ok(setup) => setup,
                Err(error_details) => {
                    return Handled::Reply(self.reply(
                        id,
                        response::Response::JoinGame(proto::ResponseJoinGame {
                            error: Error::InvalidInterface as i32,
                            error_details,
                            player_id: 0,
                            observer: false,
                        }),
                    ));
                }
            },
        };
        let Some(index) = game
            .seats
            .iter()
            .position(|seat| same_bytes(seat.token.as_bytes(), token.as_bytes()))
        else {
            // Not a seat: an observer token joins as an observer, which owns
            // no house and never votes (RFC 0002 section 19).
            if !token.is_empty()
                && !game.setup.observer_token.is_empty()
                && same_bytes(game.setup.observer_token.as_bytes(), token.as_bytes())
            {
                return Handled::Reply(self.join_observer(id, connection));
            }
            return Handled::Reply(self.reply(
                id,
                response::Response::JoinGame(proto::ResponseJoinGame {
                    error: Error::InvalidSeatToken as i32,
                    error_details: "no seat or observer has this token".to_owned(),
                    player_id: 0,
                    observer: false,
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
                    observer: false,
                }),
            ));
        }
        // Interface options belong to the successful join: a refused one
        // changes nothing, and an absent interface is the default.
        game.seats[index].book.raw_affects_selection = request
            .interface
            .as_ref()
            .is_some_and(|interface| interface.raw_affects_selection);
        game.seats[index].book.minimap_beacons = request
            .interface
            .as_ref()
            .is_some_and(|interface| interface.minimap_beacons);
        // The spatial setup sets the seat's camera viewport (RFC 0002 section
        // 11); the position is kept and re-clamped for the new view.
        let bounds = game.scenario.runtime.view().playfield_authority().0;
        let book = &mut game.seats[index].book;
        book.spatial = spatial;
        book.camera.set_view_clamped(spatial.camera_view(), bounds);
        // A lockstep match starts when every participant has joined; a join
        // before that parks until the last one does. A Skirmish's one seat
        // always starts it, and a match with no participant is already
        // started.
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

    /// A connection that joined with the observer token: it adds an observer
    /// to the match, which owns no house and does not wait for a start.
    fn join_observer(&mut self, id: u32, connection: ConnId) -> proto::Response {
        use proto::response_join_game::Error;
        let Some(game) = &mut self.game else {
            return self.wrong_status(id, "join_game");
        };
        if game.observers.len() >= MAX_OBSERVERS {
            return self.reply(
                id,
                response::Response::JoinGame(proto::ResponseJoinGame {
                    error: Error::TooManyObservers as i32,
                    error_details: format!("the match admits at most {MAX_OBSERVERS} observers"),
                    player_id: 0,
                    observer: false,
                }),
            );
        }
        let perspective = game.default_perspective();
        game.observers.push(Observer {
            connection: Some(connection),
            perspective,
            camera: CameraState::default(),
            chat: Vec::new(),
            taunt: Vec::new(),
        });
        self.reply(
            id,
            response::Response::JoinGame(proto::ResponseJoinGame {
                error: Error::Unspecified as i32,
                error_details: String::new(),
                player_id: 0,
                observer: true,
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
        if let Err(error_details) = self.transfer_live_rules() {
            self.invalidate_assets();
            self.set_game(None);
            return self.reply(
                id,
                response::Response::RestartGame(proto::ResponseRestartGame {
                    error: Error::LoadFailed as i32,
                    error_details,
                    ..Default::default()
                }),
            );
        }
        let Some(Game {
            mut setup,
            seats,
            observers,
            ..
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
        // `InterfaceOptions` is the connection's, not the match's: a restart
        // rebuilds the seat books from the setup alone, so carry the join-time
        // options across the same seats.
        let interface: Vec<_> = seats
            .iter()
            .map(|seat| {
                (
                    (seat.book.raw_affects_selection, seat.book.minimap_beacons),
                    seat.book.spatial,
                    seat.book.camera.revision(),
                )
            })
            .collect();
        let response = match self.load_game(setup, tokens, connections, true) {
            Ok(mut game) => {
                let bounds = game.scenario.runtime.view().playfield_authority().0;
                for (seat, ((raw_affects_selection, minimap_beacons), spatial, revision)) in
                    game.seats.iter_mut().zip(interface)
                {
                    seat.book.raw_affects_selection = raw_affects_selection;
                    seat.book.minimap_beacons = minimap_beacons;
                    seat.book.spatial = spatial;
                    seat.book.camera.set_view_clamped(spatial.camera_view(), bounds);
                    // A restart is a new interface lifetime for the camera:
                    // the revision stays monotonic, so a stamp from before
                    // the restart is stale.
                    seat.book
                        .camera
                        .ensure_revision_at_least(revision.wrapping_add(1));
                }
                // The match is the same match again: it stays started even
                // while a seat's connection is away, and its observers keep
                // watching.
                game.started = true;
                game.observers = observers;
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
        let Some(game) = &mut self.game else {
            return self.wrong_status(id, "leave_game");
        };
        // An observer leaving takes its own connection out of the match; the
        // match goes on for everyone else.
        if let Some(index) = game.observer_index(connection) {
            game.observers.remove(index);
            return self.reply(
                id,
                response::Response::LeaveGame(proto::ResponseLeaveGame {}),
            );
        }
        if !admin && game.seat_index(connection).is_none() {
            return self.refuse(
                id,
                "leave_game needs a seat's connection or the administrator's",
            );
        }
        if let Err(error) = self.retire_game() {
            return self.refuse(id, error);
        }
        self.reply(
            id,
            response::Response::LeaveGame(proto::ResponseLeaveGame {}),
        )
    }

    // --- reading and advancing ---------------------------------------------

    /// The match, for a connection that may read it: its seat's, an
    /// observer's, or the administrator's.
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
        if !admin
            && game.seat_index(connection).is_none()
            && game.observer_index(connection).is_none()
        {
            return Err(self.refuse(
                id,
                format!("{kind} needs a seat's or an observer's connection or the administrator's"),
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
        // has; a seat reads its own and takes them; an observer reads its
        // perspective and takes its chat.
        let view = ObservationView {
            seat: game.seat_index(connection),
            observer: game.observer_index(connection).map(|_| connection),
        };
        if let Some(connection) = view.observer
            && let Some(index) = game.observer_index(connection)
            && !request.disable_fog
            && game.observers[index].perspective == Perspective::Unavailable
        {
            return Handled::Reply(self.refuse(
                id,
                "the match shows observers no perspective: it allows no whole-map view and \
                 has no human player to watch",
            ));
        }
        let options = ObservationOptions {
            disable_fog: request.disable_fog,
            projectiles: request.projectiles,
            spatial_layers: request.spatial_layers,
        };
        match request.game_loop {
            Some(game_loop) if self.realtime_frame().is_some() && game_loop > game.game_loop() => {
                Handled::AwaitLoop {
                    id,
                    game_loop,
                    generation: self.generation,
                    options,
                    view,
                }
            }
            _ => Handled::Reply(self.observation(id, self.generation, options, view)),
        }
    }

    /// The game's command table and house actions for the seat (RFC 0002
    /// section 8): checked now, sealed by the seat's next step. A chat action
    /// is checked and delivered now; it is a network message, never a staged
    /// command.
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
        // The batch is admitted whole or not at all: a refused chat or
        // command rejects every action of it. A taunt is a network message
        // checked on its own: a refused taunt reports its own code and the
        // rest of the batch proceeds, so a batch cannot deliver two.
        let mut results: Vec<Option<proto::ActionResult>> = vec![None; request.actions.len()];
        let mut chats: Vec<(usize, proto::ChatMessage)> = Vec::new();
        let mut taunts: Vec<(usize, proto::TauntMessage)> = Vec::new();
        let mut taunt_refusals: Vec<(usize, proto::ActionResultCode, String)> = Vec::new();
        let mut refused: Option<(usize, proto::ActionResultCode, String)> = None;
        // The taunt rate window counts the batch's own earlier taunts: the
        // provisional timestamp advances with each one admitted here.
        let mut taunt_at = game.seats[index].book.last_taunt;
        for (position, action) in request.actions.iter().enumerate() {
            match &action.action {
                Some(proto::action::Action::Chat(chat)) => {
                    match check_chat(game, index, chat, chats.len() as u32) {
                        Ok(message) => chats.push((position, message)),
                        Err((code, details)) => {
                            refused = Some((position, code, details));
                            break;
                        }
                    }
                }
                Some(proto::action::Action::Taunt(taunt)) => {
                    match check_taunt(game, index, taunt, taunt_at) {
                        Ok(message) => {
                            taunt_at = Some(std::time::Instant::now());
                            taunts.push((position, message));
                        }
                        Err((code, details)) => taunt_refusals.push((position, code, details)),
                    }
                }
                _ => {}
            }
        }
        let raw_positions: Vec<usize> = request
            .actions
            .iter()
            .enumerate()
            .filter(|(_, action)| {
                !matches!(
                    action.action,
                    Some(proto::action::Action::Chat(_)) | Some(proto::action::Action::Taunt(_))
                )
            })
            .map(|(position, _)| position)
            .collect();
        let raw_actions: Vec<proto::Action> = raw_positions
            .iter()
            .map(|&position| request.actions[position].clone())
            .collect();
        let staged_commands = game.seats[index].book.ledger.staged_command_count();
        // A chat refusal rejects the whole batch before commands are checked;
        // checking would otherwise commit a draft selection the batch never
        // admitted.
        if refused.is_none()
            && !game
                .scenario
                .sim()
                .session()
                .execution_topology()
                .is_lockstep()
        {
            let groups = offline_control_groups(game.scenario.sim(), &game.seats[index].book);
            game.seats[index].book.control_groups = groups;
        }
        let checked = if refused.is_none() {
            let book = &mut game.seats[index].book;
            // Plan limits count the seat's plan records already staged or
            // in flight. Planned records are dispatched in the command tail,
            // never through `pending_frame_ingress`.
            let mut reservation = vera20k_core::sim::seat_planning::PlanReservation::default();
            let sim = game.scenario.sim();
            if let Some(&house) = sim.houses().order().get(player_id as usize) {
                reservation.extend(sim, house, book.ledger.plan_commands());
            }
            raw::act::check_actions_with_interface(
                &game.scenario,
                player_id,
                &raw_actions,
                staged_commands,
                &book.ledger.unexecuted_paid_super_weapon_commands(),
                book.raw_affects_selection,
                &mut book.selection,
                &mut book.control_groups,
                &mut book.order_modes,
                &mut book.planning,
                &reservation,
                &mut book.sidebar,
                &mut book.targeting,
                &mut book.beacons,
                &mut book.camera,
                &mut book.input_modes,
                &mut book.formation_locks,
                &mut book.automation,
                &mut book.radar,
                book.spatial,
                Some(&book.seat_radar),
                book.minimap_beacons,
            )
        } else {
            Ok(Vec::new())
        };
        if refused.is_none()
            && let Err(raw_results) = &checked
        {
            for (position, result) in raw_positions.iter().zip(raw_results) {
                results[*position] = Some(result.clone());
            }
        }
        if refused.is_none() && checked.is_ok() {
            let game_loop = game.game_loop();
            for (position, message) in chats {
                game.seats[index].book.chat_sent.record(game_loop);
                results[position] = Some(proto::ActionResult {
                    action_id: request.actions[position].action_id,
                    code: proto::ActionResultCode::ActionResultSuccess as i32,
                    details: String::new(),
                });
                game.deliver_chat(index, message);
            }
            game.seats[index].book.last_taunt = taunt_at;
            for (position, message) in taunts {
                results[position] = Some(proto::ActionResult {
                    action_id: request.actions[position].action_id,
                    code: proto::ActionResultCode::ActionResultSuccess as i32,
                    details: String::new(),
                });
                game.deliver_taunt(index, message);
            }
            for (position, code, details) in taunt_refusals {
                results[position] = Some(proto::ActionResult {
                    action_id: request.actions[position].action_id,
                    code: code as i32,
                    details,
                });
            }
            if let Ok(checked) = checked {
                for position in raw_positions {
                    results[position] = Some(proto::ActionResult {
                        action_id: request.actions[position].action_id,
                        code: proto::ActionResultCode::ActionResultSuccess as i32,
                        details: String::new(),
                    });
                }
                let recording = matches!(game.recording, Recording::Log(_));
                let seat = &mut game.seats[index];
                seat.book.score.admitted(checked.len(), game_loop);
                seat.book.ledger.stage(checked, game_loop, recording);
                reconcile_paid_pointer(&game.scenario, seat);
                deliver_beacons(game, index, game_loop);
            }
        } else {
            if let Some((position, code, details)) = refused {
                results[position] = Some(proto::ActionResult {
                    action_id: request.actions[position].action_id,
                    code: code as i32,
                    details,
                });
            }
            for (position, action) in request.actions.iter().enumerate() {
                results[position].get_or_insert_with(|| proto::ActionResult {
                    action_id: action.action_id,
                    code: proto::ActionResultCode::ActionResultBatchRejected as i32,
                    details: "another action in this batch was refused".to_owned(),
                });
            }
            for (position, code, details) in taunt_refusals {
                results[position] = Some(proto::ActionResult {
                    action_id: request.actions[position].action_id,
                    code: code as i32,
                    details,
                });
            }
        }
        let result = results.into_iter().map(Option::unwrap_or_default).collect();
        self.reply(
            id,
            response::Response::Action(proto::ResponseAction { result }),
        )
    }

    /// `obs_action` (RFC 0002 section 19): an observer's perspective and
    /// camera, or a replay connection's. It changes no simulation state.
    fn obs_action(
        &mut self,
        id: u32,
        connection: ConnId,
        admin: bool,
        request: &proto::RequestObsAction,
    ) -> proto::Response {
        let status = self.status();
        let Some(game) = self.game.as_mut() else {
            return self.wrong_status(id, "obs_action");
        };
        let outcome: Result<Vec<proto::ObsActionResult>, String> = if game.playback.is_some() {
            if status != proto::Status::InReplay {
                Err(format!(
                    "obs_action is not possible in status {}",
                    status.as_str_name()
                ))
            } else if !admin && game.seat_index(connection).is_none() {
                Err("obs_action needs the replay's connection or the administrator's".to_owned())
            } else {
                Ok(game.obs_action_replay(request))
            }
        } else if let Some(index) = game.observer_index(connection) {
            if status != proto::Status::InGame {
                Err(format!(
                    "obs_action is not possible in status {}",
                    status.as_str_name()
                ))
            } else {
                Ok(game.obs_action_observer(index, request))
            }
        } else {
            Err(
                "obs_action needs an observer's connection: join_game with the observer token"
                    .to_owned(),
            )
        };
        match outcome {
            Ok(result) => self.reply(
                id,
                response::Response::ObsAction(proto::ResponseObsAction { result }),
            ),
            Err(reason) => self.refuse(id, reason),
        }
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

    fn step(
        &mut self,
        id: u32,
        connection: ConnId,
        admin: bool,
        request: &proto::RequestStep,
    ) -> Handled {
        if !matches!(
            self.status(),
            proto::Status::InGame | proto::Status::InReplay
        ) {
            return Handled::Reply(self.wrong_status(id, "step"));
        }
        let Some(game) = self.game.as_ref() else {
            return Handled::Reply(self.wrong_status(id, "step"));
        };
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
            if self.seat_of(connection).is_none() {
                return Handled::Reply(self.refuse(id, "step needs a seat's connection"));
            }
            return match self.advance_replay(frames) {
                Ok(game_loop) => Handled::Reply(self.reply(
                    id,
                    response::Response::Step(proto::ResponseStep { game_loop }),
                )),
                Err(error) => Handled::Reply(self.refuse(id, error)),
            };
        }
        if game.lockstep() && game.seats.is_empty() {
            // A match with no participant is stepped by the administrator
            // (RFC 0002 section 5); observers never vote.
            if !admin {
                return Handled::Reply(self.refuse(
                    id,
                    "this match has no participant: the administrator steps it",
                ));
            }
            return match self.advance(frames) {
                Ok(game_loop) => Handled::Reply(self.reply(
                    id,
                    response::Response::Step(proto::ResponseStep { game_loop }),
                )),
                Err(error) => Handled::Reply(self.refuse(id, error)),
            };
        }
        let Some(index) = self.seat_of(connection) else {
            return Handled::Reply(self.refuse(id, "step needs a seat's connection"));
        };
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
        let sealed = game.seats[index]
            .book
            .ledger
            .seal(house, execute_tick, frame, frames);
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
                self.invalidate_assets();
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
        // The camera revision stays monotonic across a load: the restored
        // camera is one move past what the seat had, so a stamp from before
        // the load is stale even when the restored view is identical.
        let revisions: Vec<u64> = game
            .seats
            .iter()
            .map(|seat| seat.book.camera.revision())
            .collect();
        for (seat, (book, revision)) in game.seats.iter_mut().zip(saved.books.iter().zip(revisions))
        {
            seat.book = book.clone();
            seat.book
                .camera
                .ensure_revision_at_least(revision.wrapping_add(1));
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
            // A match with no participant has no strip to lend; the command
            // still applies, as a map script's service input does.
            let strip = game
                .seats
                .first()
                .map(|first| seat_strip_visits(game.scenario.sim(), first))
                .unwrap_or_default();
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

    /// The observer `connection` holds.
    fn observer_index(&self, connection: ConnId) -> Option<usize> {
        self.observers
            .iter()
            .position(|observer| observer.connection == Some(connection))
    }

    /// The perspective a new observer starts with: the whole map when the
    /// match allows it, else the first human player's view. A match with
    /// neither (only computers, no whole map) leaves the observer without a
    /// view rather than showing it the whole map (RFC 0002 section 4).
    fn default_perspective(&self) -> Perspective {
        if self.setup.allow_whole_map_view {
            return Perspective::Everyone;
        }
        first_human_house(&self.scenario).map_or(Perspective::Unavailable, Perspective::House)
    }

    /// Whether `player_id` names a human player's house an observer may read
    /// (RFC 0002 section 19). A computer house has no fog planes of its own
    /// (E2), so it is not one.
    fn human_perspective(&self, player_id: u32) -> bool {
        human_house(&self.scenario, player_id)
    }

    /// The reader an observer's perspective uses.
    fn perspective_reader(perspective: Perspective) -> Option<Reader> {
        match perspective {
            Perspective::Everyone => Some(Reader::WholeMap),
            Perspective::House(player_id) => Some(Reader::Seat(player_id)),
            Perspective::Unavailable => None,
        }
    }

    /// Drop followed units that died or left the observer's sight; a follow
    /// with no units left ends (RFC 0002 section 19).
    fn prune_observer_follows(&mut self, index: usize) {
        let Some(reader) = Self::perspective_reader(self.observers[index].perspective) else {
            return;
        };
        let camera = &mut self.observers[index].camera;
        if let FollowTarget::Units(tags) = &mut camera.follow {
            tags.retain(|&tag| followed_unit_seen(&self.scenario, reader, tag));
            if tags.is_empty() {
                camera.follow = FollowTarget::None;
            }
        }
    }

    /// Drop the replay connection's followed units that died or left its
    /// observed view.
    fn prune_replay_follows(&mut self) {
        let Some(playback) = self.playback.as_ref() else {
            return;
        };
        let reader = playback.observed.map_or(Reader::WholeMap, Reader::Seat);
        if !matches!(playback.camera.follow, FollowTarget::Units(_)) {
            return;
        }
        let playback = self.playback.as_mut().expect("a replay");
        if let FollowTarget::Units(tags) = &mut playback.camera.follow {
            tags.retain(|&tag| followed_unit_seen(&self.scenario, reader, tag));
            if tags.is_empty() {
                playback.camera.follow = FollowTarget::None;
            }
        }
    }

    /// Why `player_id` is not a live observer's perspective, if it is not.
    fn perspective_refusal(&self, player_id: u32) -> Option<proto::ObsActionResult> {
        if self.human_perspective(player_id) {
            return None;
        }
        let exists = self
            .scenario
            .sim()
            .houses()
            .order()
            .get(player_id as usize)
            .is_some();
        Some(if exists {
            obs_result(
                proto::ActionResultCode::ActionResultNotSupported,
                "a computer house has no fog planes of its own to read; watch a human player \
                 or the whole map",
            )
        } else {
            obs_result(
                proto::ActionResultCode::ActionResultInvalidArgument,
                format!("house {player_id} is not in this match"),
            )
        })
    }

    /// Apply one `obs_action` request to a live observer.
    fn obs_action_observer(
        &mut self,
        index: usize,
        request: &proto::RequestObsAction,
    ) -> Vec<proto::ObsActionResult> {
        request
            .actions
            .iter()
            .map(|action| {
                use proto::obs_action::Action;
                match action.action.as_ref() {
                    None => obs_result(
                        proto::ActionResultCode::ActionResultInvalidArgument,
                        "the action carries no action",
                    ),
                    Some(Action::PlayerPerspective(perspective)) => {
                        self.observer_perspective(index, perspective)
                    }
                    Some(Action::CameraMove(move_)) => self.observer_camera_move(index, move_),
                    Some(Action::CameraFollowPlayer(follow)) => {
                        self.observer_follow_player(index, follow)
                    }
                    Some(Action::CameraFollowUnits(follow)) => {
                        self.observer_follow_units(index, follow)
                    }
                }
            })
            .collect()
    }

    fn observer_perspective(
        &mut self,
        index: usize,
        perspective: &proto::ActionObserverPlayerPerspective,
    ) -> proto::ObsActionResult {
        use proto::action_observer_player_perspective::Perspective as Asked;
        match perspective.perspective {
            None => obs_result(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the action names no perspective",
            ),
            Some(Asked::Everyone(_)) => {
                if !self.setup.allow_whole_map_view {
                    return obs_result(
                        proto::ActionResultCode::ActionResultNotPermitted,
                        "this match does not allow the whole-map view",
                    );
                }
                let observer = &mut self.observers[index];
                observer.perspective = Perspective::Everyone;
                observer.camera.follow = FollowTarget::None;
                obs_success()
            }
            Some(Asked::PlayerId(player_id)) => {
                if let Some(refusal) = self.perspective_refusal(player_id) {
                    return refusal;
                }
                let observer = &mut self.observers[index];
                observer.perspective = Perspective::House(player_id);
                observer.camera.follow = FollowTarget::None;
                obs_success()
            }
        }
    }

    fn observer_camera_move(
        &mut self,
        index: usize,
        move_: &proto::ActionObserverCameraMove,
    ) -> proto::ObsActionResult {
        let Some(pos) = move_.pos else {
            return obs_result(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the camera move names no point",
            );
        };
        let camera = &mut self.observers[index].camera;
        camera.center = Some(pos);
        camera.follow = FollowTarget::None;
        obs_success()
    }

    fn observer_follow_player(
        &mut self,
        index: usize,
        follow: &proto::ActionObserverCameraFollowPlayer,
    ) -> proto::ObsActionResult {
        if let Some(refusal) = self.perspective_refusal(follow.player_id) {
            return refusal;
        }
        self.observers[index].camera.follow = FollowTarget::Player(follow.player_id);
        obs_success()
    }

    fn observer_follow_units(
        &mut self,
        index: usize,
        follow: &proto::ActionObserverCameraFollowUnits,
    ) -> proto::ObsActionResult {
        let Some(reader) = Self::perspective_reader(self.observers[index].perspective) else {
            return obs_result(
                proto::ActionResultCode::ActionResultNotPermitted,
                "the observer has no perspective to follow units in",
            );
        };
        if follow.unit_tags.is_empty() {
            return obs_result(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "follow_units names no unit",
            );
        }
        if let Some(missing) = follow
            .unit_tags
            .iter()
            .find(|&&tag| !followed_unit_seen(&self.scenario, reader, tag))
        {
            return obs_result(
                proto::ActionResultCode::ActionResultInvalidTarget,
                format!("unit {missing} is not in sight"),
            );
        }
        self.observers[index].camera.follow = FollowTarget::Units(follow.unit_tags.clone());
        obs_success()
    }

    /// Apply one `obs_action` request to a replay's connection: its
    /// perspective is the replay's observed house, or everyone. A replay's
    /// perspective may name any non-passive house the replay played, as
    /// `start_replay` does.
    fn obs_action_replay(
        &mut self,
        request: &proto::RequestObsAction,
    ) -> Vec<proto::ObsActionResult> {
        request
            .actions
            .iter()
            .map(|action| {
                use proto::obs_action::Action;
                match action.action.as_ref() {
                    None => obs_result(
                        proto::ActionResultCode::ActionResultInvalidArgument,
                        "the action carries no action",
                    ),
                    Some(Action::PlayerPerspective(perspective)) => {
                        self.replay_perspective(perspective)
                    }
                    Some(Action::CameraMove(move_)) => self.replay_camera_move(move_),
                    Some(Action::CameraFollowPlayer(follow)) => self.replay_follow_player(follow),
                    Some(Action::CameraFollowUnits(follow)) => self.replay_follow_units(follow),
                }
            })
            .collect()
    }

    fn replay_perspective(
        &mut self,
        perspective: &proto::ActionObserverPlayerPerspective,
    ) -> proto::ObsActionResult {
        use proto::action_observer_player_perspective::Perspective as Asked;
        match perspective.perspective {
            None => obs_result(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the action names no perspective",
            ),
            Some(Asked::Everyone(_)) => {
                if !self.setup.allow_whole_map_view {
                    return obs_result(
                        proto::ActionResultCode::ActionResultNotPermitted,
                        "the replay was started without whole_map_view",
                    );
                }
                self.repoint_replay_seat(None);
                obs_success()
            }
            Some(Asked::PlayerId(player_id)) => {
                let valid = self
                    .scenario
                    .sim()
                    .houses()
                    .order()
                    .get(player_id as usize)
                    .is_some_and(|&house| {
                        self.scenario
                            .sim()
                            .houses()
                            .get(&house)
                            .is_some_and(|state| !state.multiplay_passive())
                    });
                if !valid {
                    return obs_result(
                        proto::ActionResultCode::ActionResultInvalidArgument,
                        format!("player {player_id} is not a player of the replay"),
                    );
                }
                self.repoint_replay_seat(Some(player_id));
                obs_success()
            }
        }
    }

    /// Point the replay's seat at the house to observe, as `start_replay`
    /// does: its reports, events, alerts, labels and score become that
    /// house's from here on (its report book starts fresh at the switch).
    /// The lent strip stays the recording house's, so the played frames do
    /// not change.
    fn repoint_replay_seat(&mut self, observed: Option<u32>) {
        let (house, player_id) = match observed {
            Some(player_id) => {
                let Some(&house) = self.scenario.sim().houses().order().get(player_id as usize)
                else {
                    return;
                };
                (house, player_id)
            }
            None => {
                let playback = self.playback.as_ref().expect("a replay");
                (playback.recording_house, playback.recording_player_id)
            }
        };
        let playback = self.playback.as_mut().expect("a replay");
        playback.observed = observed;
        playback.camera.follow = FollowTarget::None;
        let seat = &mut self.seats[0];
        seat.house = house;
        seat.player_id = player_id;
        seat.book = SeatBook::default();
        seat.pledge = None;
        seat.step_answer = None;
    }

    fn replay_camera_move(
        &mut self,
        move_: &proto::ActionObserverCameraMove,
    ) -> proto::ObsActionResult {
        let Some(pos) = move_.pos else {
            return obs_result(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "the camera move names no point",
            );
        };
        let camera = &mut self.playback.as_mut().expect("a replay").camera;
        camera.center = Some(pos);
        camera.follow = FollowTarget::None;
        obs_success()
    }

    fn replay_follow_player(
        &mut self,
        follow: &proto::ActionObserverCameraFollowPlayer,
    ) -> proto::ObsActionResult {
        let valid = self
            .scenario
            .sim()
            .houses()
            .order()
            .get(follow.player_id as usize)
            .is_some_and(|&house| {
                self.scenario
                    .sim()
                    .houses()
                    .get(&house)
                    .is_some_and(|state| !state.multiplay_passive())
            });
        if !valid {
            return obs_result(
                proto::ActionResultCode::ActionResultInvalidArgument,
                format!("player {} is not a player of the replay", follow.player_id),
            );
        }
        self.playback.as_mut().expect("a replay").camera.follow =
            FollowTarget::Player(follow.player_id);
        obs_success()
    }

    fn replay_follow_units(
        &mut self,
        follow: &proto::ActionObserverCameraFollowUnits,
    ) -> proto::ObsActionResult {
        if follow.unit_tags.is_empty() {
            return obs_result(
                proto::ActionResultCode::ActionResultInvalidArgument,
                "follow_units names no unit",
            );
        }
        let observed = self.playback.as_ref().expect("a replay").observed;
        let reader = observed.map_or(Reader::WholeMap, Reader::Seat);
        if let Some(missing) = follow
            .unit_tags
            .iter()
            .find(|&&tag| !followed_unit_seen(&self.scenario, reader, tag))
        {
            return obs_result(
                proto::ActionResultCode::ActionResultInvalidTarget,
                format!("unit {missing} is not in sight"),
            );
        }
        self.playback.as_mut().expect("a replay").camera.follow =
            FollowTarget::Units(follow.unit_tags.clone());
        obs_success()
    }

    /// Deliver a chat message to the seats and observers it is for (RFC 0002
    /// section 19). The sender reads its own message; observers read every
    /// message, whatever its scope.
    fn deliver_chat(&mut self, sender: usize, message: proto::ChatMessage) {
        use proto::ChatScope;
        let scope = ChatScope::try_from(message.scope).unwrap_or(ChatScope::Unspecified);
        let sender_house = self.seats[sender].house;
        let included: Vec<usize> = {
            let sim = self.scenario.sim();
            let alliances = sim.house_alliances();
            self.seats
                .iter()
                .enumerate()
                .filter(|&(index, seat)| {
                    if index == sender {
                        return true;
                    }
                    match scope {
                        ChatScope::Everyone => true,
                        ChatScope::Allies => {
                            alliances.is_allied(sim.interner(), sender_house, seat.house)
                                && alliances.is_allied(sim.interner(), seat.house, sender_house)
                        }
                        ChatScope::Player => message.to_player_id == Some(seat.player_id),
                        ChatScope::Unspecified => false,
                    }
                })
                .map(|(index, _)| index)
                .collect()
        };
        for index in included {
            let inbox = &mut self.seats[index].book.chat;
            inbox.push(message.clone());
            if inbox.len() > MAX_CHAT_INBOX {
                inbox.remove(0);
            }
        }
        for observer in &mut self.observers {
            observer.chat.push(message.clone());
            if observer.chat.len() > MAX_CHAT_INBOX {
                observer.chat.remove(0);
            }
        }
    }

    /// Relay one taunt to every seat and observer, as packet `0x1D` reaches
    /// every Multiplay House. A network message, never a command.
    fn deliver_taunt(&mut self, sender: usize, message: proto::TauntMessage) {
        let _ = sender;
        for seat in &mut self.seats {
            seat.book.taunt.push(message.clone());
            if seat.book.taunt.len() > MAX_CHAT_INBOX {
                seat.book.taunt.remove(0);
            }
        }
        for observer in &mut self.observers {
            observer.taunt.push(message.clone());
            if observer.taunt.len() > MAX_CHAT_INBOX {
                observer.taunt.remove(0);
            }
        }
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

    /// Whether the house at `player_id` is out of the match (defeated, or
    /// gone).
    fn house_defeated_id(&self, player_id: u32) -> bool {
        let sim = self.scenario.sim();
        sim.houses()
            .order()
            .get(player_id as usize)
            .is_none_or(|&house| sim.houses().get(&house).is_none_or(HouseState::is_defeated))
    }

    fn join_response(&self, index: usize) -> proto::ResponseJoinGame {
        proto::ResponseJoinGame {
            error: proto::response_join_game::Error::Unspecified as i32,
            error_details: String::new(),
            player_id: self.seats[index].player_id,
            observer: false,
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
        view: ObservationView,
    ) -> Result<proto::ResponseObservation, String> {
        if let Some(connection) = view.observer {
            let Some(index) = self.observer_index(connection) else {
                return Err("the observer's connection left the match".to_owned());
            };
            return self.observer_observation(options, index);
        }
        Ok(self.seat_observation(options, view.seat))
    }

    fn seat_observation(
        &mut self,
        options: ObservationOptions,
        seat: Option<usize>,
    ) -> proto::ResponseObservation {
        if self.playback.is_some() {
            self.prune_replay_follows();
        }
        let view = seat.or_else(|| (!self.seats.is_empty()).then_some(0));
        let (mut player_result, end_reason) = match &self.end {
            Some(end) => (end.results.clone(), end.reason),
            None => (Vec::new(), proto::EndReason::Unspecified),
        };
        // A replay reads the house its connection observes (which
        // `obs_action` can switch), or everyone's whole map. A live seat
        // reads its own house, or the whole map when asked.
        let playback_observed = self.playback.as_ref().map(|playback| playback.observed);
        let (reader, score_seat, outcome_player) = match playback_observed {
            Some(observed) => match observed {
                Some(player_id) if !options.disable_fog => {
                    let score_seat = self
                        .seats
                        .iter()
                        .position(|seat| seat.player_id == player_id);
                    (Reader::Seat(player_id), score_seat, Some(player_id))
                }
                _ => (Reader::WholeMap, None, None),
            },
            None => match view {
                Some(index) if !options.disable_fog => {
                    let player_id = self.seats[index].player_id;
                    (Reader::Seat(player_id), Some(index), Some(player_id))
                }
                _ => (Reader::WholeMap, None, None),
            },
        };
        let (mut player_common, mut raw_data) =
            raw::observe::observe(&self.scenario, reader, self.frame, options.projectiles);
        // A live seat's own control groups. A replay records no per-seat
        // groups, and a whole-map reader owns none (RFC 0002 section 12).
        if self.playback.is_none()
            && let (Some(index), Reader::Seat(player_id)) = (view, reader)
        {
            let sim = self.scenario.sim();
            if let Some(seat) = self.seats.get(index)
                && let Some(house) = sim.houses().order().get(player_id as usize).copied()
                && let Some(control) = raw::click::control(sim, player_id, house)
            {
                // Offline, Techno+214 is the authority and the projection
                // includes assignments staged for the next step; a lockstep
                // seat's groups never reach the shared local slot, so it
                // reads its own list.
                let projection = (!sim.session().execution_topology().is_lockstep())
                    .then(|| offline_control_groups(sim, &seat.book));
                raw_data.control_groups = (0..10)
                    .map(|slot| proto::ControlGroup {
                        index: slot as u32,
                        unit_tags: match &projection {
                            Some(groups) => groups.members(sim, &control, slot),
                            None => seat.book.control_groups.members(sim, &control, slot),
                        },
                    })
                    .collect();
            }
        }
        // A live seat's beacons: the records of its own manager it sees. A
        // whole-map reader, an observer and a replay hold no manager.
        if self.playback.is_none()
            && let (Some(index), Reader::Seat(_)) = (view, reader)
            && let Some(seat) = self.seats.get(index)
        {
            raw_data.beacons =
                raw::beacons::observed(&seat.book.beacons.store, self.scenario.sim(), seat.house);
            raw_data.ferry_routes = seat
                .book
                .automation
                .ferry
                .routes()
                .iter()
                .map(ferry_route)
                .collect();
            raw_data.guard_zones = seat
                .book
                .automation
                .guard_zones
                .zones()
                .into_iter()
                .map(guard_zone)
                .collect();
        }
        // A live seat's camera. A whole-map reader owns none, and a replay
        // records no per-seat interface state (RFC 0002 section 7, "camera").
        if self.playback.is_none()
            && let (Some(index), Reader::Seat(_)) = (view, reader)
            && let Some(player) = raw_data.player.as_mut()
        {
            let camera = &self.seats[index].book.camera;
            let spatial = self.seats[index].book.spatial;
            let (x, y) = camera.world_origin();
            let (width, height) = camera.world_size();
            let (screen_width, screen_height) = spatial.screen();
            let (minimap_width, minimap_height) = spatial.minimap();
            player.camera = Some(proto::Camera {
                x,
                y,
                width: width.round() as u32,
                height: height.round() as u32,
                revision: camera.revision(),
                screen_width,
                screen_height,
                minimap_width,
                minimap_height,
            });
        }
        // The seat's screen feature layers (RFC 0002 section 11). Only a
        // live seat has a camera and a sidebar; a whole-map read, an
        // observer and replay playback answer none.
        let spatial = if options.spatial_layers
            && self.playback.is_none()
            && let (Some(index), Reader::Seat(_)) = (view, reader)
        {
            let seat = &mut self.seats[index];
            let armed = seat
                .book
                .targeting
                .armed_building_type()
                .and_then(|name| self.scenario.sim().interner().get(name));
            let (camera, cache) = (&seat.book.camera, &mut seat.book.spatial_cache);
            let setup = seat.book.spatial;
            let gate = raw::seat_view(&self.scenario, reader);
            let screen = cache.screen_layers(
                &self.scenario,
                &gate,
                camera,
                setup,
                armed,
                &raw_data.effects,
                seat.book.selection.ordered(),
                &raw_data.units,
            );
            let surface = seat.book.radar_geometry.geometry(self.scenario.sim());
            let minimap = raw::minimap::minimap_layers(
                &self.scenario,
                &gate,
                &raw::minimap::MinimapSeat {
                    house: seat.house,
                    camera: &seat.book.camera,
                    setup,
                    radar: &seat.book.seat_radar,
                    events: &seat.book.radar,
                    beacons: &seat.book.beacons.store,
                    selected: seat.book.selection.ordered(),
                    surface,
                },
            );
            Some(proto::SpatialObservation {
                screen: Some(screen),
                minimap: Some(minimap),
            })
        } else {
            None
        };
        let color = view.map(|index| self.seat_color(index)).unwrap_or_default();
        if let Some(common) = &mut player_common {
            common.color = color;
        }
        let score = score_seat.and_then(|index| {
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
        // match stops. A replay's observed house reads its defeat the same
        // way.
        if self.end.is_none()
            && let Some(player_id) = outcome_player
            && self.house_defeated_id(player_id)
        {
            player_result = vec![proto::PlayerResult {
                player_id,
                result: proto::Result::Defeat as i32,
            }];
        }
        let deliver = seat.is_some();
        let (delivery, detached, chat, taunt) = if deliver {
            let index = view.expect("delivering observation has a seat");
            let book = &mut self.seats[index].book;
            book.observe_first = false;
            (
                book.reports.deliver(),
                std::mem::take(&mut book.detach_reports),
                std::mem::take(&mut book.chat),
                std::mem::take(&mut book.taunt),
            )
        } else {
            (Delivery::default(), Vec::new(), Vec::new(), Vec::new())
        };
        raw_data.events = delivery.events;
        raw_data.alerts = delivery.alerts;
        let mut ui = match &self.playback {
            None => view
                .and_then(|index| self.seats.get(index))
                .and_then(|seat| sidebar_ui(&self.scenario, seat)),
            // A replay shows the recording house's own strip to its own
            // view alone, as its interface track is its own (protocol
            // 0.27); its pointer is not replayed, so no targeting panel.
            Some(playback) => match reader {
                Reader::Seat(player_id) if player_id == playback.recording_player_id => {
                    sidebar_panel(
                        &self.scenario,
                        &playback.sidebar,
                        playback.recording_house,
                        &Default::default(),
                    )
                    .map(|sidebar| proto::ObservationUi {
                        sidebar: Some(sidebar),
                        ..Default::default()
                    })
                }
                _ => None,
            },
        };
        // A live seat's selection panel: its members in selection order,
        // gated as the raw units it reads (protocol 0.26). A whole-map
        // reader, an observer and a replay hold no selection.
        if self.playback.is_none()
            && let (Some(index), Reader::Seat(_)) = (view, reader)
            && let Some(seat) = self.seats.get(index)
        {
            let sim = self.scenario.sim();
            let readable: std::collections::HashSet<u64> =
                raw_data.units.iter().map(|unit| unit.tag).collect();
            let members = sim
                .houses()
                .order()
                .get(seat.player_id as usize)
                .copied()
                .and_then(|house| {
                    let control = raw::click::control(sim, seat.player_id, house)?;
                    Some(seat.book.selection.members(sim, house, &control))
                })
                .unwrap_or_default();
            ui.get_or_insert_with(Default::default).selection = Some(proto::SelectionPanel {
                unit_tags: members
                    .into_iter()
                    .filter(|tag| readable.contains(tag))
                    .collect(),
            });
        }
        // `Observation.abilities`: what the current selection can do now,
        // the union of each selected unit's `abilities{unit}` answer with the
        // duplicates by command removed, in command-table row order.
        let abilities = if self.playback.is_none() {
            view.and_then(|index| {
                let seat = self.seats.get(index)?;
                let sim = self.scenario.sim();
                let house = sim.houses().order().get(seat.player_id as usize).copied()?;
                let control = raw::click::control(sim, seat.player_id, house)?;
                let selected = seat.book.selection.members(sim, house, &control);
                let rules = &self.scenario.runtime.resources.rules;
                let mut all = Vec::new();
                for unit in selected {
                    if let Some(list) = vera20k_core::sim::seat_abilities::unit_abilities(
                        sim, rules, &control, house, unit,
                    ) {
                        all.extend(list);
                    }
                }
                all.sort_by_key(|ability| ability.command);
                all.dedup_by_key(|ability| ability.command);
                Some(
                    all.into_iter()
                        .map(|ability| proto::UnitAbility {
                            command: ability.command,
                            name: raw::act::row_name(ability.command).to_owned(),
                            needs_point: ability.needs_point,
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        proto::ResponseObservation {
            observation: Some(proto::Observation {
                game_loop: self.game_loop(),
                score,
                player_common,
                raw_data: Some(raw_data),
                ui,
                abilities,
                spatial,
            }),
            player_result,
            end_reason: end_reason as i32,
            actions: delivery.actions,
            action_errors: delivery.errors,
            report: deliver.then_some(delivery.range),
            detached,
            chat,
            taunt,
        }
    }

    /// An observer's observation: its perspective's view, and the chat it has
    /// not read. It has no house, no reports and no score of its own.
    fn observer_observation(
        &mut self,
        options: ObservationOptions,
        index: usize,
    ) -> Result<proto::ResponseObservation, String> {
        self.prune_observer_follows(index);
        let perspective = self.observers[index].perspective;
        let reader = if options.disable_fog {
            Reader::WholeMap
        } else {
            match perspective {
                Perspective::Everyone => Reader::WholeMap,
                Perspective::House(player_id) => Reader::Seat(player_id),
                // Never silently replaced by the whole map (RFC 0002
                // section 4): the request paths refuse this before here.
                Perspective::Unavailable => {
                    return Err(
                        "the match shows observers no perspective: it allows no whole-map view \
                         and has no human player to watch"
                            .to_owned(),
                    );
                }
            }
        };
        let (mut player_result, end_reason) = match &self.end {
            Some(end) => (end.results.clone(), end.reason),
            None => (Vec::new(), proto::EndReason::Unspecified),
        };
        let (mut player_common, raw_data) =
            raw::observe::observe(&self.scenario, reader, self.frame, options.projectiles);
        let observed_house = match reader {
            Reader::Seat(player_id) => Some(player_id),
            Reader::WholeMap => None,
        };
        let color = observed_house
            .and_then(|player_id| {
                self.seats
                    .iter()
                    .position(|seat| seat.player_id == player_id)
            })
            .map(|seat| self.seat_color(seat))
            .unwrap_or_default();
        if let Some(common) = &mut player_common {
            common.color = color;
        }
        let score = observed_house.and_then(|player_id| {
            let seat = self
                .seats
                .iter()
                .position(|seat| seat.player_id == player_id)?;
            player_common.as_ref().map(|_| {
                self.seats[seat]
                    .book
                    .score
                    .score(&self.scenario, player_id, self.game_loop())
            })
        });
        // A watched player's own defeat shows while the match runs, as the
        // player's seat reads it.
        if self.end.is_none()
            && let Some(player_id) = observed_house
            && let Some(&house) = self.scenario.sim().houses().order().get(player_id as usize)
            && self
                .scenario
                .sim()
                .houses()
                .get(&house)
                .is_some_and(|state| state.is_defeated() || state.has_lost())
        {
            player_result = vec![proto::PlayerResult {
                player_id,
                result: proto::Result::Defeat as i32,
            }];
        }
        let chat = std::mem::take(&mut self.observers[index].chat);
        let taunt = std::mem::take(&mut self.observers[index].taunt);
        Ok(proto::ResponseObservation {
            observation: Some(proto::Observation {
                game_loop: self.game_loop(),
                score,
                player_common,
                raw_data: Some(raw_data),
                ui: None,
                abilities: Vec::new(),
                spatial: None,
            }),
            player_result,
            end_reason: end_reason as i32,
            actions: Vec::new(),
            action_errors: Vec::new(),
            report: None,
            detached: Vec::new(),
            chat,
            taunt,
        })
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
            data: self.setup.data.clone(),
            rules_digest: self.setup.rules_digest.clone(),
        }
    }
}

/// A seat's strip visits: its retained cameo links in game order, then any
/// factory the strip has no cameo for, so a headless seat still leaves a
/// finished unit as the window's lend did. A human's strip never visits an
/// unlinked factory (`LinkFactory 0x006A6140`); the fallback covers a raw
/// semantic production ordered before its cameo reconciles, or after it is
/// gone. The windowed client never takes it.
fn seat_strip_visits(
    sim: &vera20k_core::sim::world::Simulation,
    seat: &Seat,
) -> Vec<vera20k_core::sim::production::ProductionFactoryVisit> {
    strip_visits(sim, &seat.book.sidebar, seat.house)
}

/// The factory visits `house`'s strip `sidebar` lends a frame: its cameo
/// order first, then any factory the strip does not hold.
pub(super) fn strip_visits(
    sim: &vera20k_core::sim::world::Simulation,
    sidebar: &vera20k_core::sim::seat_sidebar::SeatSidebar,
    house: InternedId,
) -> Vec<vera20k_core::sim::production::ProductionFactoryVisit> {
    let mut visits = sidebar.production_factory_visits(sim, Some(house));
    for visit in sim.production().factories().strip_visits(house) {
        if !visits.iter().any(|found| {
            found.type_id == visit.type_id
                && found.category == visit.category
                && found.construction_order == visit.construction_order
        }) {
            visits.push(visit);
        }
    }
    visits
}

pub(crate) fn sidebar_tab_proto(
    tab: vera20k_core::sim::seat_sidebar::SidebarTab,
) -> proto::SidebarTab {
    use vera20k_core::sim::seat_sidebar::SidebarTab as Tab;
    match tab {
        Tab::Building => proto::SidebarTab::Building,
        Tab::Defense => proto::SidebarTab::Defense,
        Tab::Infantry => proto::SidebarTab::Infantry,
        Tab::Vehicle => proto::SidebarTab::Vehicle,
    }
}

/// The seat's sidebar panel (RFC 0002 section 12) from its own retained
/// strip.
fn sidebar_ui(scenario: &HeadlessScenario, seat: &Seat) -> Option<proto::ObservationUi> {
    Some(proto::ObservationUi {
        sidebar: Some(sidebar_panel(
            scenario,
            &seat.book.sidebar,
            seat.house,
            &seat.book.targeting,
        )?),
        targeting: Some(proto::TargetingPanel {
            placement_type: seat
                .book
                .targeting
                .armed_building_type()
                .unwrap_or_default()
                .to_owned(),
            super_weapon_type: seat
                .book
                .targeting
                .armed_super_weapon_type()
                .unwrap_or_default()
                .to_owned(),
        }),
        // Filled beside the raw units it is gated by.
        selection: None,
    })
}

/// `house`'s strip `sidebar` as the observation's panel, its cameos armed
/// as `targeting` arms them.
fn sidebar_panel(
    scenario: &HeadlessScenario,
    sidebar: &vera20k_core::sim::seat_sidebar::SeatSidebar,
    house: InternedId,
    targeting: &vera20k_core::sim::seat_targeting::SeatTargeting,
) -> Option<proto::SidebarPanel> {
    let sim = scenario.sim();
    let rules = &scenario.runtime.resources.rules;
    let observed = sidebar.observe(
        sim,
        rules,
        house,
        vera20k_core::sim::seat_sidebar::DEFAULT_VISIBLE_ROWS,
        targeting,
    )?;
    let active = observed.active_tab.tab_index();
    let strips = observed
        .strips
        .iter()
        .enumerate()
        .map(|(index, cameos)| proto::SidebarStrip {
            tab: sidebar_tab_proto(vera20k_core::sim::seat_sidebar::SidebarTab::all()[index])
                as i32,
            cameos: cameos
                .iter()
                .map(|cameo| proto::SidebarCameo {
                    r#type: cameo.type_name.clone(),
                    superweapon: matches!(
                        cameo.id,
                        vera20k_core::sim::seat_sidebar::CameoId::SuperWeapon(_)
                    ),
                    enabled: cameo.enabled,
                    at_build_limit: cameo.at_build_limit,
                    progress: cameo.progress,
                    queued_count: cameo.queued_count,
                    building: cameo.building,
                    held: cameo.held,
                    ready: cameo.ready,
                    armed: cameo.armed,
                })
                .collect(),
        })
        .collect();
    Some(proto::SidebarPanel {
        active_tab: sidebar_tab_proto(observed.active_tab) as i32,
        scroll_row: observed.scroll_rows[active] as u32,
        max_scroll_rows: observed.max_scroll_rows[active] as u32,
        strips,
    })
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

/// The offline seat's groups as both admission and observation read them: the
/// simulation's keyboard projection with the seat's frame-ingress assignments
/// that are sealed but not due, and those still staged for its next step,
/// replayed in issue order. Techno+214 remains the authority for committed
/// frames.
fn offline_control_groups(
    sim: &vera20k_core::sim::world::Simulation,
    book: &SeatBook,
) -> vera20k_core::sim::seat_control_groups::SeatControlGroups {
    let mut groups = vera20k_core::sim::seat_control_groups::SeatControlGroups::default();
    let mut staged = pending_control_groups(&book.pending_frame_ingress);
    staged.extend(book.ledger.staged_control_groups());
    groups.sync_from_projection(&sim.projected_control_groups(), &staged);
    groups
}

/// The control-group assignments a seat's sealed frame-ingress commands make,
/// in issue order, for the offline mirror before their due frame.
fn pending_control_groups(commands: &[CommandEnvelope]) -> Vec<(usize, Vec<u64>)> {
    commands
        .iter()
        .filter_map(|command| match &command.payload {
            Command::AssignControlGroup { group, entity_ids } => {
                vera20k_core::sim::seat_control_groups::slot_for_raw_group(*group)
                    .map(|slot| (slot, entity_ids.clone()))
            }
            _ => None,
        })
        .collect()
}

/// The input tail of `PlanMgr_Process_Frame 0x00637270` for an API seat,
/// once per frame after the frame's events, as the windowed client runs it
/// (`app::input::planning_mode::frame_pass` after `Main_Tick`'s events,
/// `0x0055DEA4`): a planned terminal order or fifteenth node of the seat's
/// house queues `AC4C90` (append `0x006383BF`); then a selection drops the
/// retained highlight (`0x0063727B..0x0063728F`), and a queued message
/// deselects everything (`Tactical::Unselect_All 0x006DA740` at
/// `0x00637463`), the offline client's empty `Select`; `AC4C08` resets
/// (`0x0063753F`). Only this pass clears the highlight, so a Delete key in
/// the same batch as a new selection still deletes the retained node, as
/// the client's key does before its next frame. Replay playback runs none.
fn planning_frame_pass(scenario: &HeadlessScenario, seat: &mut Seat, output: &SimFrameOutput) {
    let sim = scenario.sim();
    let book = &mut seat.book;
    for fact in &output.lifecycle_outputs {
        if let vera20k_core::sim::world::LifecycleOutput::PlanningFramePassQueued { owner, message } =
            fact
            && *owner == seat.house
        {
            book.planning.queue_frame_pass_message(*message);
        }
    }
    let empty = raw::click::control(sim, seat.player_id, seat.house).is_none_or(|control| {
        vera20k_core::sim::seat_planning::planning_actors(
            sim,
            &control,
            book.selection.members(sim, seat.house, &control),
        )
        .is_empty()
    });
    if book.planning.begin_frame_pass(empty).is_some() {
        // VERA's shared unselect owner also clears the beacon selection.
        book.selection.clear();
        book.selection.take_unselected_all();
        book.beacons.store.clear_selection();
        if !sim.session().execution_topology().is_lockstep() {
            book.ledger.stage_interface_command(Command::Select {
                entity_ids: Vec::new(),
                additive: false,
            });
        }
    }
    book.planning.end_frame_pass();
}

/// One ferry route as the observation reports it.
fn ferry_route(route: &vera20k_core::sim::seat_ferry::FerryRoute) -> proto::FerryRoute {
    use vera20k_core::sim::seat_ferry::Leg;
    let point = |(x, y): (u16, u16)| proto::CellPoint {
        x: u32::from(x),
        y: u32::from(y),
    };
    proto::FerryRoute {
        transport_tag: route.transport(),
        pickup: Some(point(route.pickup())),
        drop: Some(point(route.drop_spot())),
        via: route.via().iter().copied().map(point).collect(),
        leg: match route.leg() {
            Leg::Loading => proto::ferry_route::Leg::Loading,
            Leg::ToDrop => proto::ferry_route::Leg::ToDrop,
            Leg::Unloading => proto::ferry_route::Leg::Unloading,
            Leg::ToPickup => proto::ferry_route::Leg::ToPickup,
        } as i32,
    }
}

/// One guard zone as the observation reports it.
fn guard_zone(zone: vera20k_core::sim::seat_guard_zone::GuardZoneView) -> proto::GuardZone {
    use vera20k_core::sim::seat_guard_zone::GuardZoneKind;
    proto::GuardZone {
        tag: zone.entity_id,
        center: Some(proto::CellPoint {
            x: u32::from(zone.center.0),
            y: u32::from(zone.center.1),
        }),
        kind: match zone.kind {
            GuardZoneKind::Ground => proto::guard_zone::Kind::Ground,
            GuardZoneKind::Air => proto::guard_zone::Kind::Air,
            GuardZoneKind::FactoryGround => proto::guard_zone::Kind::FactoryGround,
            GuardZoneKind::FactoryAir => proto::guard_zone::Kind::FactoryAir,
            GuardZoneKind::Support => proto::guard_zone::Kind::Support,
        } as i32,
    }
}

/// VERA's automation frame passes for an API seat, once per frame after the
/// frame's events as the windowed client runs them (`app::input::ferry::
/// frame_pass`, then `app::input::guard_zone::frame_pass`): every eighth
/// game loop the ferry routes' orders ([`FerryRoutes::frame_pass`]), every
/// fourth the guard zones' ([`GuardZones::frame_pass`]), for the seat's own
/// house with the seat's control; the zones aim with the seat's own sight,
/// never another house's. In issue order. Replay playback runs none.
///
/// [`FerryRoutes::frame_pass`]: vera20k_core::sim::seat_ferry::FerryRoutes::frame_pass
/// [`GuardZones::frame_pass`]: vera20k_core::sim::seat_guard_zone::GuardZones::frame_pass
fn automation_frame_pass(scenario: &HeadlessScenario, seat: &mut Seat) -> Vec<Command> {
    let sim = scenario.sim();
    let Some(control) = raw::click::control(sim, seat.player_id, seat.house) else {
        return Vec::new();
    };
    let rules = &scenario.runtime.resources.rules;
    let automation = &mut seat.book.automation;
    let mut orders = automation
        .ferry
        .frame_pass(sim, rules, &control, seat.house);
    orders.extend(
        automation
            .guard_zones
            .frame_pass(sim, rules, &control, seat.house, seat.house),
    );
    orders
}

/// The windowed client's `reconcile_paid_super_weapon_cursor` for an API
/// seat, after a batch is staged and after each frame its own Super pointer
/// followed: a paid two-click ticket the seat's pointer no longer holds is
/// cancelled by the seat's own command (the ticket is its house's), projected
/// past the commands the seat issued that the game has not executed, so a
/// batch's own Begin counts and a sent cancellation is not repeated. Replay
/// playback issues nothing.
fn reconcile_paid_pointer(scenario: &HeadlessScenario, seat: &mut Seat) {
    let staged = seat.book.ledger.unexecuted_paid_super_weapon_commands();
    if let Some(cancel) = seat.book.targeting.paid_cursor_cancellation(
        scenario.sim(),
        &scenario.runtime.resources.rules,
        seat.house,
        &staged,
    ) {
        seat.book.ledger.stage_interface_command(cancel);
    }
}

/// The beacon records seat `sender`'s admitted batch sent (`0x20`/`0x21`),
/// as every other node receives them (`Network__ProcessGlobalPackets
/// 0x0048D798..0x0048D7EF`): each other seat's own manager stores or deletes
/// the record, and a placement it may see raises its radar event `0xB` and
/// `EVA_BeaconDetected` in its alerts. The sender hears its own
/// `EVA_BeaconPlaced`. Out of band: no command, frame or replay.
fn deliver_beacons(game: &mut Game, sender: usize, game_loop: u64) {
    let records = std::mem::take(&mut game.seats[sender].book.beacons.outbox);
    if records.is_empty() {
        return;
    }
    let scenario = &game.scenario;
    let sim = scenario.sim();
    let network = raw::beacons::network(sim);
    for record in records {
        for (index, seat) in game.seats.iter_mut().enumerate() {
            let player_id = seat.player_id;
            let book = &mut seat.book;
            let alerts = match record {
                BeaconRelay::Placed { house, slot, coord } => {
                    let Some(&owner) = sim.houses().order().get(house) else {
                        continue;
                    };
                    let feedback = if index == sender {
                        PlacementFeedback::Local
                    } else {
                        match book.beacons.store.place(
                            sim,
                            Some(seat.house),
                            network,
                            house,
                            coord,
                            Some(slot),
                        ) {
                            Some(placement) => placement.feedback,
                            None => continue,
                        }
                    };
                    raw::alerts::beacon_alerts(
                        scenario,
                        player_id,
                        owner,
                        feedback,
                        coord,
                        game_loop,
                        &mut book.radar,
                        &mut book.radar_geometry,
                    )
                }
                BeaconRelay::Deleted { house, slot } => {
                    if index != sender {
                        book.beacons.store.delete(
                            BeaconTarget::Slot { house, slot },
                            sim.houses().index_of(seat.house),
                        );
                    }
                    continue;
                }
            };
            book.reports.keep(FrameReports {
                alerts,
                ..Default::default()
            });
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
    // The seat's own sidebar follows the frame's House and Sidebar facts.
    let sidebar_house = seat.house;
    let rules = &scenario.runtime.resources.rules;
    let ares = rules.ares();
    // The seat's selected Super follows its launches' tails, then its
    // placement follows the receiver's facts, in the windowed client's order
    // (`app::match_runtime::sim_tick`).
    book.targeting.follow_super_weapon_events(
        &output.sound_events,
        scenario.sim(),
        rules,
        sidebar_house,
    );
    for fact in &output.lifecycle_outputs {
        if let Some(cursor_clear) =
            book.sidebar
                .apply_lifecycle_output(fact, Some(sidebar_house), ares)
        {
            book.targeting
                .apply_lifecycle_output(&cursor_clear, Some(sidebar_house));
        }
        book.targeting
            .apply_lifecycle_output(fact, Some(sidebar_house));
    }
    // One Sidebar Action per simulation frame moves one queued scroll row,
    // exactly as the windowed client's strip AI does.
    book.sidebar
        .step_pending_scroll(vera20k_core::sim::seat_sidebar::DEFAULT_VISIBLE_ROWS, 1);
    // A conversion carried native +214 to its successor; the seat's own group
    // list follows (RFC 0002 section 12).
    for fact in &output.lifecycle_outputs {
        if let vera20k_core::sim::world::LifecycleOutput::ObjectReplaced { from, to } = fact {
            book.control_groups.replace_member(*from, *to);
        }
    }
    let alerts = raw::alerts::frame_alerts(
        scenario,
        player_id,
        output,
        reached,
        &mut book.radar,
        &mut book.radar_geometry,
    );
    // The seat's radar tracker pass after the frame's radar requests, as the
    // client's picture follows its dispatch (`MinimapRenderer::sync`).
    let surface = book.radar_geometry.geometry(scenario.sim());
    book.seat_radar.sync(
        scenario.sim(),
        rules,
        sidebar_house,
        surface,
        &mut book.radar,
        reached,
    );
    book.radar.advance_to_frame(
        reached,
        &scenario.runtime.resources.rules.radar_event_config,
    );
    // The Follow camera hangs off the end of the object pass
    // (`LogicClass__PerTickUpdate 0x0055B6B8`): snap onto the followed
    // object, or release it once it is gone or deselected.
    let follow_selected = {
        let sim = scenario.sim();
        raw::click::control(sim, player_id, seat.house)
            .map(|control| book.selection.members(sim, seat.house, &control))
            .unwrap_or_default()
    };
    let bounds = scenario.runtime.view().playfield_authority().0;
    book.camera.update_follow(
        scenario.sim(),
        &follow_selected,
        &output.lifecycle_outputs,
        bounds,
    );
    // The follow frame commits its clamped view itself; a frame without a
    // follow still services a map-bound change.
    if book.camera.follow_target().is_none() {
        book.camera.clamp(bounds);
    }
    book.formation_locks.retain(|id| {
        scenario
            .sim()
            .entities()
            .get(id)
            .is_some_and(|entity| entity.is_alive())
    });
    // MPlayer_Defeated's local branch deletes the seat's own beacons, by
    // slot so nothing is sent, and leaves beacon mode (`0x004FC1BD..
    // 0x004FC1C6`, `0x004FC1FA`).
    for fact in &output.lifecycle_outputs {
        if let vera20k_core::sim::world::LifecycleOutput::MultiplayerHouseDefeated { owner, .. } =
            fact
            && *owner == seat.house
        {
            if let Some(index) = scenario.sim().houses().index_of(seat.house) {
                book.beacons.store.delete_all(index);
            }
            book.order_modes.set_beacon_mode(
                vera20k_core::sim::seat_order_modes::BeaconModeRequest::Off,
                book.targeting.armed_building_type().is_some(),
                false,
            );
        }
    }
    // A deleted plan node clears or hands on this seat's highlight
    // (`Planning__ExecuteEvent 0x006380EE`), for its own house only.
    for fact in &output.lifecycle_outputs {
        if let vera20k_core::sim::world::LifecycleOutput::PlanningNodeDeleted {
            owner,
            node_id,
            next_node,
        } = fact
            && *owner == seat.house
        {
            book.planning.node_deleted(*node_id, *next_node);
        }
    }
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
        let execute_tick = game_loop + 1;
        // The first frame seals what the seat sent since its last step. A
        // frame-ingress command is applied from the frame's own command slice,
        // not the persistent tail queue, so hold it until its due frame; the
        // tail queue keeps its own delayed commands.
        let mut commands: Vec<CommandEnvelope> = game.seats[0]
            .book
            .pending_frame_ingress
            .iter()
            .filter(|command| command.execute_tick <= execute_tick)
            .cloned()
            .collect();
        if frame == 0 {
            let due = game_loop + 1 + u64::from(game.setup.action_delay_frames);
            let house = game.seats[0].house;
            let sealed = game.seats[0]
                .book
                .ledger
                .seal(house, due, game_loop, frames);
            for command in sealed {
                if command.payload.uses_frame_ingress() && command.execute_tick > execute_tick {
                    game.seats[0].book.pending_frame_ingress.push(command);
                } else {
                    commands.push(command);
                }
            }
        }
        // The seat's own retained strip, reconciled with this frame's House
        // facts; completion and a finished unit's departure follow its cameo
        // order exactly as the windowed client's strip.
        let strip = {
            let Game {
                scenario,
                seats,
                csf,
                ..
            } = &mut *game;
            let seat = &mut seats[0];
            seat.book.sidebar.reconcile_from_sim(
                scenario.sim(),
                &scenario.runtime.resources.rules,
                csf.as_ref(),
                seat.house,
                vera20k_core::sim::seat_sidebar::DEFAULT_VISIBLE_ROWS,
            );
            seat_strip_visits(scenario.sim(), seat)
        };
        let mut cleared = Vec::new();
        let mut clear_request = |type_id: InternedId| cleared.push(type_id);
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
        game.seats[0]
            .book
            .pending_frame_ingress
            .retain(|command| command.execute_tick > execute_tick);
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
        planning_frame_pass(&game.scenario, seat, &output);
        // The offline client schedules the routes' orders straight into the
        // next frame (`try_schedule_command`), mid-step too.
        for command in automation_frame_pass(&game.scenario, seat) {
            seat.book.pending_frame_ingress.push(CommandEnvelope::new(
                seat.house,
                reached + 1,
                command,
            ));
        }
        reconcile_paid_pointer(&game.scenario, seat);
        game.end = game.ended();
        for type_id in cleared.drain(..) {
            game.seats[0].book.sidebar.clear_production_request(type_id);
        }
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
        {
            let Game {
                scenario,
                seats,
                csf,
                ..
            } = &mut *game;
            for seat in seats.iter_mut() {
                if seat.detached {
                    continue;
                }
                seat.book.sidebar.reconcile_from_sim(
                    scenario.sim(),
                    &scenario.runtime.resources.rules,
                    csf.as_ref(),
                    seat.house,
                    vera20k_core::sim::seat_sidebar::DEFAULT_VISIBLE_ROWS,
                );
                let visits = {
                    // Reborrow for the helper while the sidebar is not
                    // mutably borrowed.
                    let sim = scenario.sim();
                    seat_strip_visits(sim, seat)
                };
                strips.push((seat.house, visits));
            }
        }
        for (house, visits) in strips {
            let index = game
                .seats
                .iter()
                .position(|seat| seat.house == house)
                .expect("a seat's own strip");
            let mut clear_request = |type_id: InternedId| {
                game.seats[index]
                    .book
                    .sidebar
                    .clear_production_request(type_id);
            };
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
            planning_frame_pass(&game.scenario, seat, &output);
            // A detached seat sends nothing, as a disconnected client: its
            // ticket is reconciled once it rejoins and steps again, and its
            // routes wait.
            if !seat.detached {
                // A lockstep client sends its routes' orders with its input;
                // a seat's go out with its next step.
                for command in automation_frame_pass(&game.scenario, seat) {
                    seat.book.ledger.stage_interface_command(command);
                }
                reconcile_paid_pointer(&game.scenario, seat);
            }
        }
        game.end = game.ended();
    }
    Ok(game.game_loop())
}

/// A successful `obs_action` result.
fn obs_success() -> proto::ObsActionResult {
    proto::ObsActionResult {
        code: proto::ActionResultCode::ActionResultSuccess as i32,
        details: String::new(),
    }
}

/// A refused `obs_action` result.
fn obs_result(code: proto::ActionResultCode, details: impl Into<String>) -> proto::ObsActionResult {
    proto::ObsActionResult {
        code: code as i32,
        details: details.into(),
    }
}

/// The first human house that is not an observer's, by house index.
fn first_human_house(scenario: &HeadlessScenario) -> Option<u32> {
    let sim = scenario.sim();
    sim.houses()
        .order()
        .iter()
        .enumerate()
        .find(|&(_, &house)| {
            sim.houses().get(&house).is_some_and(|state| {
                state.is_human()
                    && !state.multiplay_passive()
                    && !sim.session().is_observer_house(house)
            })
        })
        .map(|(index, _)| index as u32)
}

/// Whether `player_id` names a human player's house an observer may read
/// (RFC 0002 section 19). A computer house has no fog planes of its own
/// (E2), so it is not one.
fn human_house(scenario: &HeadlessScenario, player_id: u32) -> bool {
    let sim = scenario.sim();
    sim.houses()
        .order()
        .get(player_id as usize)
        .is_some_and(|&house| {
            sim.houses().get(&house).is_some_and(|state| {
                state.is_human()
                    && !state.multiplay_passive()
                    && !sim.session().is_observer_house(house)
            })
        })
}

/// Whether a followed unit is alive and in `reader`'s sight now; a follow
/// ends when it is not (RFC 0002 section 19).
fn followed_unit_seen(scenario: &HeadlessScenario, reader: Reader, tag: u64) -> bool {
    let alive = scenario
        .sim()
        .entities()
        .get(tag)
        .is_some_and(|entity| entity.is_alive());
    if !alive {
        return false;
    }
    let view = raw::seat_view(scenario, reader);
    vera20k_core::sim::ext_modules::client_reads::sees_object(&view, tag as i64)
}

/// `ActionTaunt`: the native key's checks (`TauntCommandClass::Execute
/// 0x00536350`), in order: a network match, the seat's house still in the
/// match, the five-second rate limit against the batch's provisional
/// timestamp, and the taunt number 1..8.
fn check_taunt(
    game: &Game,
    seat: usize,
    taunt: &proto::ActionTaunt,
    last_taunt: Option<std::time::Instant>,
) -> Result<proto::TauntMessage, (proto::ActionResultCode, String)> {
    use proto::ActionResultCode as Code;
    if !game
        .scenario
        .sim()
        .session()
        .execution_topology()
        .is_lockstep()
    {
        return Err((
            Code::ActionResultNotPermitted,
            "a taunt needs a network match; this seat plays against computers".to_owned(),
        ));
    }
    if game.house_defeated(seat) {
        return Err((
            Code::ActionResultVetoed,
            "the seat's house is out of the match".to_owned(),
        ));
    }
    if let Some(last) = last_taunt
        && last.elapsed() < std::time::Duration::from_millis(TAUNT_INTERVAL_MS)
    {
        return Err((
            Code::ActionResultRateLimited,
            format!("a taunt is sent at most once every {TAUNT_INTERVAL_MS} ms"),
        ));
    }
    if !(1..=8).contains(&taunt.number) {
        return Err((
            Code::ActionResultInvalidArgument,
            format!("taunt number {} is not 1..8", taunt.number),
        ));
    }
    Ok(proto::TauntMessage {
        player_id: game.seats[seat].player_id,
        number: taunt.number,
    })
}

/// Check a chat action for the seat: a message within the byte bound and the
/// seat's rate, addressed to a scope that exists. The message it delivers is
/// stamped with the committed frame it was sent at.
fn check_chat(
    game: &Game,
    seat: usize,
    chat: &proto::ActionChat,
    pending: u32,
) -> Result<proto::ChatMessage, (proto::ActionResultCode, String)> {
    use proto::ActionResultCode as Code;
    let invalid = |details: String| (Code::ActionResultInvalidArgument, details);
    let scope = proto::ChatScope::try_from(chat.scope).map_err(|_| {
        invalid(format!(
            "chat scope {} is not one this version knows",
            chat.scope
        ))
    })?;
    if scope == proto::ChatScope::Unspecified {
        return Err(invalid("the message names no chat scope".to_owned()));
    }
    if chat.message.trim().is_empty() {
        return Err(invalid("the message is empty".to_owned()));
    }
    if chat.message.len() > MAX_CHAT_BYTES {
        return Err(invalid(format!(
            "the message is {} bytes; chat is at most {MAX_CHAT_BYTES}",
            chat.message.len()
        )));
    }
    let to_player_id = match scope {
        proto::ChatScope::Player => {
            let Some(player_id) = chat.player_id else {
                return Err(invalid(
                    "a player-scoped message needs the house it is for".to_owned(),
                ));
            };
            if !game.seats.iter().any(|seat| seat.player_id == player_id) {
                return Err(invalid(format!(
                    "player {player_id} is not a participant of this match"
                )));
            }
            Some(player_id)
        }
        proto::ChatScope::Everyone | proto::ChatScope::Allies => {
            if chat.player_id.is_some() {
                return Err(invalid(
                    "player_id is only for a player-scoped message".to_owned(),
                ));
            }
            None
        }
        proto::ChatScope::Unspecified => unreachable!("checked above"),
    };
    if game.seats[seat]
        .book
        .chat_sent
        .is_full(game.game_loop(), pending)
    {
        return Err((
            Code::ActionResultRateLimited,
            format!("at most {CHAT_MESSAGES_PER_WINDOW} chat messages a game minute"),
        ));
    }
    Ok(proto::ChatMessage {
        from_player_id: game.seats[seat].player_id,
        message: chat.message.clone(),
        game_loop: game.game_loop(),
        scope: scope as i32,
        to_player_id,
    })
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

    #[test]
    fn a_join_spatial_setup_is_checked_and_defaults_to_stock() {
        use vera20k_core::sim::seat_spatial::SpatialCameraSetup;
        assert_eq!(
            spatial_setup_from_proto(&proto::SpatialCameraSetup::default()).unwrap(),
            SpatialCameraSetup::stock()
        );
        let full = proto::SpatialCameraSetup {
            screen_width: Some(320),
            screen_height: Some(240),
            minimap_width: Some(32),
            minimap_height: Some(24),
            viewport_width: Some(400),
            viewport_height: Some(300),
            speed_type: String::new(),
        };
        let setup = spatial_setup_from_proto(&full).unwrap();
        assert_eq!(setup.screen(), (320, 240));
        assert_eq!(setup.minimap(), (32, 24));
        assert_eq!(setup.viewport(), (400, 300));
        assert_eq!(
            setup.speed_type(),
            vera20k_core::rules::locomotor_type::SpeedType::Foot
        );
        // A chosen speed type is kept; an unknown one refuses the join.
        let tracked = proto::SpatialCameraSetup {
            speed_type: "Track".to_owned(),
            ..Default::default()
        };
        assert_eq!(
            spatial_setup_from_proto(&tracked).unwrap().speed_type(),
            vera20k_core::rules::locomotor_type::SpeedType::Track
        );
        let unknown = proto::SpatialCameraSetup {
            speed_type: "Hovercraft".to_owned(),
            ..Default::default()
        };
        assert!(
            spatial_setup_from_proto(&unknown)
                .unwrap_err()
                .contains("unknown speed type")
        );
        // One side of a pair names nothing the setup can use.
        let half = proto::SpatialCameraSetup {
            screen_width: Some(64),
            ..Default::default()
        };
        assert!(
            spatial_setup_from_proto(&half)
                .unwrap_err()
                .contains("together")
        );
        let zero = proto::SpatialCameraSetup {
            screen_width: Some(0),
            screen_height: Some(64),
            ..Default::default()
        };
        assert!(spatial_setup_from_proto(&zero).unwrap_err().contains("zero"));
        let large = proto::SpatialCameraSetup {
            viewport_width: Some(5000),
            viewport_height: Some(300),
            ..Default::default()
        };
        assert!(
            spatial_setup_from_proto(&large)
                .unwrap_err()
                .contains("larger")
        );
    }

    /// Two observations of the same simulation differ only in the seat camera
    /// revision, which is monotonic across a quick load by contract.
    fn without_camera_revision(
        mut observation: proto::ResponseObservation,
    ) -> proto::ResponseObservation {
        if let Some(raw) = observation
            .observation
            .as_mut()
            .and_then(|observation| observation.raw_data.as_mut())
            && let Some(player) = raw.player.as_mut()
            && let Some(camera) = player.camera.as_mut()
        {
            camera.revision = 0;
        }
        observation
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
        start_request(session, skirmish(seed))
    }

    /// The same, with `RequestCreateGame.action_delay_frames`.
    fn skirmish_delayed(seed: u32, delay: u32) -> request::Request {
        let request::Request::CreateGame(mut create) = skirmish(seed) else {
            unreachable!("skirmish builds a create_game request");
        };
        create.action_delay_frames = delay;
        request::Request::CreateGame(create)
    }

    fn start_request(session: &mut Session, request: request::Request) -> u32 {
        let Some(response::Response::CreateGame(created)) = send(session, true, request).response
        else {
            panic!("create_game was refused");
        };
        assert_eq!(created.error_details, "");
        assert_eq!(session.status(), proto::Status::InitGame);
        let join = request::Request::JoinGame(proto::RequestJoinGame {
            seat_token: created.seat_tokens[0].clone(),
            interface: None,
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
                interface: None,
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
                interface: None,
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
                camera_revision: 0,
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

    /// An offline seat's `plan` action stages the planned records and their
    /// PLANCOMMIT, and the frame applies them (RFC 0002 section 9, "Plan").
    #[test]
    #[ignore = "requires the retail install: loads a stock map"]
    fn an_offline_plan_action_executes_on_its_step() {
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
                interface: None,
            });
            send(&mut session, false, join);
            let sealed_at = step(&mut session, 10);
            let observation = observe(&mut session);
            let raw = observation.observation.unwrap().raw_data.unwrap();
            let mcv = raw
                .units
                .iter()
                .find(|unit| matches!(unit.unit_type.as_str(), "AMCV" | "SMCV" | "PCV"))
                .unwrap_or_else(|| panic!("the seat starts with its MCV: {:?}", raw.units))
                .tag;
            let (x, y) = raw
                .units
                .iter()
                .find(|unit| unit.tag == mcv)
                .and_then(|unit| unit.cell)
                .map(|cell| (cell.x, cell.y))
                .unwrap_or((20, 20));
            let seat_owner = raw
                .units
                .iter()
                .find(|unit| unit.tag == mcv)
                .map(|unit| unit.owner);
            let second = raw
                .units
                .iter()
                .find(|unit| unit.tag != mcv && Some(unit.owner) == seat_owner)
                .map(|unit| unit.tag);
            let mut unit_tags = vec![mcv];
            unit_tags.extend(second);
            let plan = proto::Action {
                action_id: 51,
                camera_revision: 0,
                action: Some(proto::action::Action::Plan(proto::ActionRawPlan {
                    unit_tags,
                    nodes: vec![proto::ActionRawPlanNode {
                        command: 0,
                        target: Some(proto::action_raw_plan_node::Target::Cell(
                            proto::CellPoint {
                                x: x.saturating_add(2),
                                y,
                            },
                        )),
                    }],
                    commit: true,
                    ..Default::default()
                })),
            };
            let act = request::Request::Action(proto::RequestAction {
                actions: vec![plan],
            });
            let Some(response::Response::Action(answer)) = send(&mut session, false, act).response
            else {
                panic!("action was refused");
            };
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess,
                "{}",
                answer.result[0].details
            );
            for _ in 0..DELAY {
                step(&mut session, 1);
                assert!(observe(&mut session).actions.is_empty());
            }
            assert_eq!(step(&mut session, 1), sealed_at + 1 + u64::from(DELAY));
            let executed = observe(&mut session);
            assert!(
                executed.action_errors.is_empty(),
                "{:?}",
                executed.action_errors
            );
            assert_eq!(executed.actions.len(), 1);
            assert_eq!(executed.actions[0].action_id, 51);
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

    #[test]
    #[ignore = "requires the retail install: creates a stock match"]
    fn join_interface_options_apply_only_on_success() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let request::Request::CreateGame(create) = skirmish(12) else {
                unreachable!()
            };
            let Some(response::Response::CreateGame(created)) =
                send(&mut session, true, request::Request::CreateGame(create)).response
            else {
                panic!("create_game was refused");
            };
            let token = created.seat_tokens[0].clone();
            let join = |interface| {
                request::Request::JoinGame(proto::RequestJoinGame {
                    seat_token: token.clone(),
                    interface,
                })
            };
            let joined = send(
                &mut session,
                false,
                join(Some(proto::InterfaceOptions {
                    minimap_beacons: false,
                    raw_affects_selection: true,
                    spatial: None,
                })),
            );
            assert!(matches!(
                joined.response,
                Some(response::Response::JoinGame(_))
            ));
            assert!(
                session.game.as_ref().unwrap().seats[0]
                    .book
                    .raw_affects_selection
            );
            // A refused join leaves the option alone: connection 2 finds the
            // seat taken and carries no interface.
            let refused = session.handle(
                2,
                false,
                proto::Request {
                    id: 8,
                    request: Some(join(None)),
                },
            );
            assert!(matches!(refused, Handled::Reply(_)));
            assert!(
                session.game.as_ref().unwrap().seats[0]
                    .book
                    .raw_affects_selection
            );
            // A successful rejoin with no interface is the default (off).
            session.game.as_mut().unwrap().seats[0].connection = None;
            let rejoined = session.handle(
                2,
                false,
                proto::Request {
                    id: 9,
                    request: Some(join(None)),
                },
            );
            assert!(matches!(rejoined, Handled::Reply(_)));
            assert!(
                !session.game.as_ref().unwrap().seats[0]
                    .book
                    .raw_affects_selection
            );
        });
    }

    /// A join's spatial setup sets the seat camera's viewport and layer grid,
    /// and an absurd one is refused before the seat changes.
    #[test]
    #[ignore = "requires the retail install: creates a stock match"]
    fn join_spatial_setup_sets_the_camera_viewport_and_refuses_an_absurd_one() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let request::Request::CreateGame(create) = skirmish(14) else {
                unreachable!()
            };
            let Some(response::Response::CreateGame(created)) =
                send(&mut session, true, request::Request::CreateGame(create)).response
            else {
                panic!("create_game was refused");
            };
            let token = created.seat_tokens[0].clone();
            let spatial = proto::SpatialCameraSetup {
                screen_width: Some(320),
                screen_height: Some(240),
                minimap_width: Some(32),
                minimap_height: Some(24),
                viewport_width: Some(400),
                viewport_height: Some(300),
                speed_type: String::new(),
            };
            let joined = send(
                &mut session,
                false,
                request::Request::JoinGame(proto::RequestJoinGame {
                    seat_token: token.clone(),
                    interface: Some(proto::InterfaceOptions {
                        minimap_beacons: false,
                        raw_affects_selection: false,
                        spatial: Some(spatial),
                    }),
                }),
            );
            assert!(matches!(
                joined.response,
                Some(response::Response::JoinGame(_))
            ));
            {
                let game = session.game.as_ref().unwrap();
                assert_eq!(game.seats[0].book.spatial.screen(), (320, 240));
                assert_eq!(game.seats[0].book.camera.view().tactical, (400, 300));
                assert_eq!(game.seats[0].book.camera.view().origin, (0, 0));
            }
            // A zero viewport is refused, and the seat keeps its setup.
            let absurd = proto::SpatialCameraSetup {
                viewport_width: Some(0),
                viewport_height: Some(300),
                ..Default::default()
            };
            let refused = session.handle(
                2,
                false,
                proto::Request {
                    id: 9,
                    request: Some(request::Request::JoinGame(proto::RequestJoinGame {
                        seat_token: token,
                        interface: Some(proto::InterfaceOptions {
                            minimap_beacons: false,
                            raw_affects_selection: false,
                            spatial: Some(absurd),
                        }),
                    })),
                },
            );
            let Handled::Reply(refused) = refused else {
                panic!("a join always replies");
            };
            let Some(response::Response::JoinGame(refused)) = refused.response else {
                panic!("the join reply is a join reply");
            };
            assert_eq!(
                refused.error,
                proto::response_join_game::Error::InvalidInterface as i32
            );
            assert!(refused.error_details.contains("zero"), "{refused:?}");
            let game = session.game.as_ref().unwrap();
            assert_eq!(game.seats[0].book.spatial.screen(), (320, 240));
            assert_eq!(game.seats[0].book.camera.view().tactical, (400, 300));
        });
    }

    /// A quick load restores the saved camera, and the revision stays
    /// monotonic: the restored camera is one move past the saved revision, so
    /// a stamp from before the load is stale.
    #[test]
    #[ignore = "requires the retail install: creates a stock match"]
    fn quick_load_keeps_the_camera_revision_monotonic() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let request::Request::CreateGame(create) = skirmish(15) else {
                unreachable!()
            };
            let Some(response::Response::CreateGame(created)) =
                send(&mut session, true, request::Request::CreateGame(create)).response
            else {
                panic!("create_game was refused");
            };
            let joined = send(
                &mut session,
                false,
                request::Request::JoinGame(proto::RequestJoinGame {
                    seat_token: created.seat_tokens[0].clone(),
                    interface: None,
                }),
            );
            assert!(matches!(
                joined.response,
                Some(response::Response::JoinGame(_))
            ));
            let saved = session.game.as_ref().unwrap().seats[0]
                .book
                .camera
                .revision();
            let save = send(
                &mut session,
                true,
                request::Request::QuickSave(proto::RequestQuickSave {}),
            );
            assert!(save.response.is_some(), "{save:?}");
            let load = send(
                &mut session,
                true,
                request::Request::QuickLoad(proto::RequestQuickLoad {}),
            );
            assert!(load.response.is_some(), "{load:?}");
            let camera = &session.game.as_ref().unwrap().seats[0].book.camera;
            assert!(camera.revision() > saved);
            assert!(!camera.admits_revision(saved));
        });
    }

    /// A restart rebuilds each seat's book from the setup, but the join-time
    /// `InterfaceOptions` belong to the connection, not the match: they
    /// survive the restart like the seat and its token do.
    #[test]
    #[ignore = "requires the retail install: creates a stock match"]
    fn restart_keeps_the_seats_interface_options() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let request::Request::CreateGame(create) = skirmish(13) else {
                unreachable!()
            };
            let Some(response::Response::CreateGame(created)) =
                send(&mut session, true, request::Request::CreateGame(create)).response
            else {
                panic!("create_game was refused");
            };
            let joined = send(
                &mut session,
                false,
                request::Request::JoinGame(proto::RequestJoinGame {
                    seat_token: created.seat_tokens[0].clone(),
                    interface: Some(proto::InterfaceOptions {
                        minimap_beacons: false,
                        raw_affects_selection: true,
                        spatial: Some(proto::SpatialCameraSetup {
                            screen_width: Some(128),
                            screen_height: Some(96),
                            viewport_width: Some(400),
                            viewport_height: Some(300),
                            ..Default::default()
                        }),
                    }),
                }),
            );
            assert!(matches!(
                joined.response,
                Some(response::Response::JoinGame(_))
            ));
            let before = session.game.as_ref().unwrap().seats[0]
                .book
                .camera
                .revision();
            let restart = send(
                &mut session,
                true,
                request::Request::RestartGame(proto::RequestRestartGame::default()),
            );
            assert!(restart.error.is_empty(), "{:?}", restart.error);
            let game = session.game.as_ref().unwrap();
            assert!(game.seats[0].book.raw_affects_selection);
            assert_eq!(game.seats[0].book.spatial.screen(), (128, 96));
            assert_eq!(game.seats[0].book.camera.view().tactical, (400, 300));
            // The revision stays monotonic across the restart, so a stamp
            // from before it is stale.
            assert!(game.seats[0].book.camera.revision() > before);
            assert!(!game.seats[0].book.camera.admits_revision(before));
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
                interface: None,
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
                camera_revision: 0,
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
            let strip = |observations: Vec<proto::ResponseObservation>| {
                observations
                    .into_iter()
                    .map(without_camera_revision)
                    .collect::<Vec<_>>()
            };
            assert_eq!(strip(again_observations), strip(observations));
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
                interface: None,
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
            let strip = |frames: Vec<(u64, proto::ResponseObservation)>| {
                frames
                    .into_iter()
                    .map(|(hash, observation)| (hash, without_camera_revision(observation)))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                strip(play(&mut session)),
                strip(first),
                "every frame as before the load"
            );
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
    #[test]
    #[ignore = "requires the retail install: ends a match before refusing a new mod"]
    fn refused_mod_launch_keeps_ended_match_readable() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let request::Request::CreateGame(mut create) = skirmish(3) else {
                unreachable!()
            };
            create.max_game_loops = 2;
            let Some(response::Response::CreateGame(created)) =
                send(&mut session, true, request::Request::CreateGame(create)).response
            else {
                panic!("create was refused");
            };
            send(
                &mut session,
                false,
                request::Request::JoinGame(proto::RequestJoinGame {
                    seat_token: created.seat_tokens[0].clone(),
                    interface: None,
                }),
            );
            assert_eq!(step(&mut session, 2), 2);
            assert_eq!(session.status(), proto::Status::Ended);
            let request::Request::CreateGame(mut create) = skirmish(3) else {
                unreachable!()
            };
            create.data = Some(proto::GameData {
                mod_folder: std::env::temp_dir()
                    .join(format!("missing-{}", seat_token().unwrap()))
                    .to_string_lossy()
                    .into_owned(),
                ..Default::default()
            });
            let Some(response::Response::CreateGame(refused)) =
                send(&mut session, true, request::Request::CreateGame(create)).response
            else {
                panic!("create had no typed response");
            };
            assert_eq!(
                refused.error(),
                proto::response_create_game::Error::ModNotFound
            );
            assert_eq!(session.status(), proto::Status::Ended);
            assert!(observe(&mut session).observation.is_some());
            assert!(save_replay(&mut session, true).error_details.is_empty());
        });
    }

    #[test]
    fn refused_mod_launch_restores_ra2_switch() {
        const CHILD: &str = "VERA20K_API_RA2_REFUSAL_TEST";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "session::tests::refused_mod_launch_restores_ra2_switch",
                    "--test-threads=1",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "RA2 refusal probe did not run: {output:?}"
            );
            return;
        }
        let _restore = Ra2Selection::new(false);
        let mut session = session(Path::new("missing-retail"));
        let request::Request::CreateGame(mut create) = skirmish(3) else {
            unreachable!()
        };
        create.data = Some(proto::GameData {
            mod_folder: std::env::temp_dir()
                .join(format!("missing-{}", seat_token().unwrap()))
                .to_string_lossy()
                .into_owned(),
            ra2_mode: Some(true),
            ..Default::default()
        });
        let Some(response::Response::CreateGame(refused)) =
            send(&mut session, true, request::Request::CreateGame(create)).response
        else {
            panic!("create had no typed response");
        };
        assert_eq!(
            refused.error(),
            proto::response_create_game::Error::ModNotFound
        );
        assert!(!vera20k_core::util::ra2_launch::enabled());
    }

    #[test]
    #[ignore = "requires the retail install: loads a replay before refusing its viewer"]
    fn refused_replay_after_loading_restores_ra2_switch() {
        const CHILD: &str = "VERA20K_API_RA2_REPLAY_REFUSAL_TEST";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "session::tests::refused_replay_after_loading_restores_ra2_switch",
                    "--ignored",
                    "--test-threads=1",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{output:?}"
            );
            return;
        }
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            start(&mut session, 5);
            step(&mut session, 1);
            let replay = save_replay(&mut session, true);
            assert!(replay.error_details.is_empty());
            send(
                &mut session,
                true,
                request::Request::LeaveGame(proto::RequestLeaveGame {}),
            );
            vera20k_core::util::ra2_launch::set(true);
            let request = proto::RequestStartReplay {
                replay: Some(proto::ReplaySource {
                    replay: Some(proto::replay_source::Replay::ReplayData(replay.data)),
                }),
                observed_player_id: Some(u32::MAX),
                ..Default::default()
            };
            let Some(response::Response::StartReplay(refused)) =
                send(&mut session, true, request::Request::StartReplay(request)).response
            else {
                panic!("start_replay had no typed response");
            };
            assert_eq!(
                refused.error(),
                proto::response_start_replay::Error::InvalidObservedPlayer
            );
            assert!(vera20k_core::util::ra2_launch::enabled());
        });
    }

    #[test]
    #[ignore = "requires the retail install: plays a modded match and replay"]
    fn modded_match_reports_rules_and_replay_rejects_changed_or_missing_mod() {
        on_game_stack(|| {
            let root = std::env::temp_dir().join(format!("vera-api-mod-{}", seat_token().unwrap()));
            std::fs::create_dir(&root).unwrap();
            let rules = root.join("MPBattleMD.ini");
            std::fs::write(&rules, b"[E1]\nCost=777\n").unwrap();
            let mut session = session(&retail_dir());
            start(&mut session, 5);
            let cost = |session: &mut Session| {
                let request = proto::RequestData {
                    unit_types: true,
                    ..Default::default()
                };
                let Some(response::Response::Data(data)) =
                    send(session, true, request::Request::Data(request)).response
                else {
                    panic!("data was refused");
                };
                data.unit_types
                    .iter()
                    .find(|unit| unit.name == "E1")
                    .unwrap()
                    .cost
            };
            let stock_cost = cost(&mut session);
            assert_eq!(stock_cost, 200);
            send(
                &mut session,
                true,
                request::Request::LeaveGame(proto::RequestLeaveGame {}),
            );

            let request::Request::CreateGame(mut request) = skirmish(5) else {
                unreachable!()
            };
            request.data = Some(proto::GameData {
                mod_folder: root.to_string_lossy().into_owned(),
                ..Default::default()
            });
            let Some(response::Response::CreateGame(created)) =
                send(&mut session, true, request::Request::CreateGame(request)).response
            else {
                panic!("create_game was refused");
            };
            assert!(
                created.error_details.is_empty(),
                "{}",
                created.error_details
            );
            send(
                &mut session,
                false,
                request::Request::JoinGame(proto::RequestJoinGame {
                    seat_token: created.seat_tokens[0].clone(),
                    interface: None,
                }),
            );
            assert_eq!(cost(&mut session), 777);
            let Some(response::Response::GameInfo(info)) = send(
                &mut session,
                true,
                request::Request::GameInfo(proto::RequestGameInfo {}),
            )
            .response
            else {
                panic!("game_info was refused");
            };
            assert_eq!(info.data.unwrap().mod_folder, root.to_string_lossy());
            assert!(!info.rules_digest.is_empty());
            step(&mut session, 8);
            let saved = save_replay(&mut session, true);
            assert!(saved.error_details.is_empty());
            let log = vera20k_core::sim::replay::ReplayLog::decode_json(&saved.data).unwrap();
            assert!(
                vera20k_core::sim::replay::ReplayRunner::verify(&retail_dir(), &log, None).is_ok()
            );
            send(
                &mut session,
                true,
                request::Request::LeaveGame(proto::RequestLeaveGame {}),
            );

            let refuse_replay = |session: &mut Session| {
                let request = proto::RequestStartReplay {
                    replay: Some(proto::ReplaySource {
                        replay: Some(proto::replay_source::Replay::ReplayData(saved.data.clone())),
                    }),
                    ..Default::default()
                };
                let Some(response::Response::StartReplay(reply)) =
                    send(session, true, request::Request::StartReplay(request)).response
                else {
                    panic!("start_replay was not answered");
                };
                assert_eq!(
                    reply.error(),
                    proto::response_start_replay::Error::LoadFailed
                );
                assert!(!reply.error_details.is_empty());
            };
            std::fs::write(&rules, b"[E1]\nCost=778\n").unwrap();
            refuse_replay(&mut session);
            std::fs::remove_file(&rules).unwrap();
            std::fs::remove_dir(&root).unwrap();
            refuse_replay(&mut session);
        });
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
                camera_revision: 0,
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

    /// A replay observed as its recording house shows that seat's own strip,
    /// the one the played frames lend, cameo for cameo as the live seat saw
    /// it; another house and the whole map get no panel (protocol 0.27).
    #[test]
    #[ignore = "requires the retail install: plays the first frames of a stock map"]
    fn a_replay_shows_the_recording_seat_its_own_strip_and_no_one_else() {
        fn strips(observation: &proto::ResponseObservation) -> Option<Vec<(i32, Vec<String>)>> {
            let ui = observation.observation.as_ref()?.ui.as_ref()?;
            Some(
                ui.sidebar
                    .as_ref()?
                    .strips
                    .iter()
                    .map(|strip| {
                        let types = strip.cameos.iter().map(|c| c.r#type.clone()).collect();
                        (strip.tab, types)
                    })
                    .collect(),
            )
        }
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 9);
            step(&mut session, 10);
            let mcv = mcv(&mut session);
            deploy(&mut session, mcv);
            step(&mut session, 300);
            let live = strips(&observe(&mut session)).expect("the live seat's strip");
            assert!(live.iter().any(|(_, types)| !types.is_empty()));
            let saved = save_replay(&mut session, true);
            send(
                &mut session,
                true,
                request::Request::LeaveGame(proto::RequestLeaveGame {}),
            );
            let other = 1 - seat;
            for observed in [Some(seat), Some(other), None] {
                start_replay(&mut session, saved.data.clone(), observed);
                // The live seat's string table, whose names break the
                // cameos' sort ties.
                assert!(session.game.as_ref().expect("a replay").csf.is_some());
                step(&mut session, 310);
                let shown = strips(&observe(&mut session));
                if observed == Some(seat) {
                    assert_eq!(
                        shown.as_ref(),
                        Some(&live),
                        "the recording seat's own strip"
                    );
                } else {
                    assert_eq!(
                        shown, None,
                        "{observed:?} holds no strip of the recording seat"
                    );
                }
                send(
                    &mut session,
                    true,
                    request::Request::LeaveGame(proto::RequestLeaveGame {}),
                );
            }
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
                interface: None,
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
            let log = vera20k_core::sim::replay::ReplayLog::decode_json(&saved.data).unwrap();
            let track = log.interface_track.as_ref().unwrap();
            let entry = &track
                .seats
                .iter()
                .find(|row| row.player_id == seat)
                .unwrap()
                .entries[0];
            assert_eq!(entry.decided_game_loop, 10);
            assert_eq!(entry.sealed_game_loop, Some(10));
            assert!(!entry.executed.is_empty());
            vera20k_core::sim::replay::ReplayRunner::verify(&retail_dir(), &log, None).unwrap();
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
            assert!(info.has_interface_track);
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
                for label in &observation.actions {
                    assert_eq!(label.decided_game_loop, Some(10));
                    assert_eq!(label.action_id, 41);
                }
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
                            camera_revision: 0,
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

    /// RFC 0002 section 11, `PlaceBuilding` and the right button: a ready
    /// cameo arms the seat's placement; a release outside the build area is
    /// the client's CannotDeployHere (CANNOT_PLACE, still armed); the right
    /// button disarms; the release where the seat may build sends PLACE, and
    /// the building stands.
    #[test]
    #[ignore = "requires the retail install: builds a power plant on a stock map"]
    fn a_seat_places_its_ready_building_with_a_screen_click() {
        use proto::debug_command::Command;
        use vera20k_core::sim::seat_spatial::SpatialProjection;
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 3);
            step(&mut session, 1);
            let mcv = mcv(&mut session);
            deploy(&mut session, mcv);
            step(&mut session, 120);
            let instant = request::Request::Debug(proto::RequestDebug {
                debug: vec![proto::DebugCommand {
                    command: Some(Command::InstantBuild(proto::DebugHouseSwitch {
                        player_id: seat,
                        on: true,
                    })),
                }],
            });
            send(&mut session, true, instant);
            let act = |session: &mut Session, action: proto::action::Action| {
                let request = request::Request::Action(proto::RequestAction {
                    actions: vec![proto::Action {
                        action_id: 1,
                        camera_revision: 0,
                        action: Some(action),
                    }],
                });
                match send(session, false, request).response {
                    Some(response::Response::Action(answer)) => answer.result[0].code(),
                    other => panic!("action was answered with {other:?}"),
                }
            };
            let queued = ["GAPOWR", "NAPOWR"].into_iter().find(|kind| {
                act(
                    &mut session,
                    proto::action::Action::Order(proto::ActionRawOrder {
                        command: 9,
                        value: Some(proto::action_raw_order::Value::Type((*kind).into())),
                        ..Default::default()
                    }),
                ) == proto::ActionResultCode::ActionResultSuccess
            });
            let kind = queued.expect("the seat builds a power plant").to_owned();
            let ui = |session: &mut Session| {
                observe(session)
                    .observation
                    .and_then(|observation| observation.ui)
                    .expect("the seat's panels")
            };
            let mut cameo = None;
            for _ in 0..60 {
                step(&mut session, 5);
                let panel = ui(&mut session).sidebar.expect("the sidebar");
                cameo = panel.strips.iter().find_map(|strip| {
                    strip
                        .cameos
                        .iter()
                        .position(|cameo| cameo.r#type == kind && cameo.ready)
                        .map(|index| (strip.tab, index as u32))
                });
                if cameo.is_some() {
                    break;
                }
            }
            let (tab, index) = cameo.expect("the power plant becomes ready");
            let arm = proto::action::Action::CameoClick(proto::ActionCameoClick {
                tab,
                index,
                button: proto::CameoButton::Left as i32,
            });
            let armed_type = |session: &mut Session| {
                ui(session)
                    .targeting
                    .expect("the targeting panel")
                    .placement_type
            };
            assert_eq!(
                act(&mut session, arm.clone()),
                proto::ActionResultCode::ActionResultSuccess
            );
            assert_eq!(armed_type(&mut session), kind);

            // The seat's screen bins: the first whose foundation the seat may
            // place, and the first outside its build area.
            let (inside, outside) = {
                let game = session.game.as_ref().expect("a match");
                let book = &game.seats[0].book;
                let sim = game.scenario.sim();
                let rules = &game.scenario.runtime.resources.rules;
                let house = game.seats[0].house;
                let object = rules.object(&kind).expect("the power plant's type");
                let projection = SpatialProjection::new(book.spatial, &book.camera);
                let (width, height) = book.spatial.screen();
                let mut inside = None;
                let mut outside = None;
                for y in 0..height {
                    for x in 0..width {
                        let Some(world) = projection.screen_bin_world_sample(y, x) else {
                            continue;
                        };
                        let cell = vera20k_core::sim::seat_pick::world_point_to_cell(
                            world.0,
                            world.1,
                            sim.resolved_terrain().map(|terrain| {
                                terrain as &dyn vera20k_core::map::terrain::TacticalCellLookup
                            }),
                        );
                        let origin = object.foundation.placement_origin_at_cursor(cell);
                        let preview = vera20k_core::sim::production::placement_preview_for_owner_with_overlays(
                            sim,
                            rules,
                            Some(house),
                            sim.interner().resolve(house),
                            &kind,
                            origin.0,
                            origin.1,
                            Some(rules.overlay_registry()),
                        )
                        .expect("a preview");
                        let point = proto::SpatialPoint { x, y };
                        if preview.valid && preview.in_build_area && preview.foundation_visible {
                            inside.get_or_insert(point);
                        } else if !preview.in_build_area && preview.foundation_visible {
                            outside.get_or_insert(point);
                        }
                    }
                }
                (
                    inside.expect("a bin where the seat may build"),
                    outside.expect("an explored bin outside the build area"),
                )
            };
            assert_eq!(
                act(
                    &mut session,
                    proto::action::Action::PlaceBuilding(proto::ActionPlaceBuilding {
                        on_minimap: false,
                        point: Some(outside),
                    })
                ),
                proto::ActionResultCode::ActionResultCannotPlace
            );
            assert_eq!(
                armed_type(&mut session),
                kind,
                "a refused click stays armed"
            );
            assert_eq!(
                act(
                    &mut session,
                    proto::action::Action::RightClick(proto::ActionRightClick {})
                ),
                proto::ActionResultCode::ActionResultSuccess
            );
            assert_eq!(armed_type(&mut session), "", "the right button disarms");
            assert_eq!(
                act(&mut session, arm),
                proto::ActionResultCode::ActionResultSuccess
            );
            // The release the seat would send for any click: `Order` routes it
            // to the armed placement whatever the selection.
            assert_eq!(
                act(
                    &mut session,
                    proto::action::Action::SpatialOrder(proto::ActionSpatialOrder {
                        point: Some(inside),
                        ..Default::default()
                    })
                ),
                proto::ActionResultCode::ActionResultSuccess
            );
            assert_eq!(armed_type(&mut session), "", "the click disarms");
            step(&mut session, 5);
            let raw = observe(&mut session).observation.unwrap().raw_data.unwrap();
            assert!(
                raw.units.iter().any(|unit| unit.unit_type == kind),
                "the power plant stands"
            );
            assert_eq!(
                armed_type(&mut session),
                "",
                "a placed building stays disarmed"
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
                interface: None,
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
        join_two_with(session, created, None)
    }

    /// [`join_two`] with the first seat's `InterfaceOptions`.
    fn join_two_with(
        session: &mut Session,
        created: &proto::ResponseCreateGame,
        interface: Option<proto::InterfaceOptions>,
    ) -> (u32, u32) {
        let request = proto::Request {
            id: 21,
            request: Some(request::Request::JoinGame(proto::RequestJoinGame {
                seat_token: created.seat_tokens[0].clone(),
                interface,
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
            .find(|unit| {
                unit.owner == player_id
                    && (unit.unit_type.ends_with("MCV") || unit.unit_type == "PCV")
            })
            .unwrap_or_else(|| panic!("player {player_id} starts with its MCV"))
            .tag
    }

    /// A live seat's observation carries its camera: the stock viewport at
    /// zoom 1, and the moved origin after `camera_move`.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn a_seat_observation_reports_its_camera() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let _player = start(&mut session, 1);
            let camera_of = |session: &mut Session| {
                observe_on(session, ADMIN)
                    .observation
                    .and_then(|observation| observation.raw_data)
                    .and_then(|raw| raw.player)
                    .and_then(|player| player.camera)
                    .expect("a live seat reports its camera")
            };
            let opening = camera_of(&mut session);
            assert_eq!((opening.width, opening.height), (856, 736));
            assert!(opening.x.is_finite() && opening.y.is_finite());
            let move_to = proto::Action {
                action_id: 1,
                camera_revision: 0,
                action: Some(proto::action::Action::CameraMove(proto::ActionCameraMove {
                    target: Some(proto::action_camera_move::Target::Center(proto::Point {
                        x: 40 * 256 + 128,
                        y: 20 * 256 + 128,
                        z: 0,
                    })),
                })),
            };
            let sent = send(
                &mut session,
                false,
                request::Request::Action(proto::RequestAction {
                    actions: vec![move_to],
                }),
            );
            assert!(matches!(sent.response, Some(response::Response::Action(_))));
            step(&mut session, 1);
            let moved = camera_of(&mut session);
            assert_ne!(
                (moved.x, moved.y),
                (opening.x, opening.y),
                "the camera move reaches the observation"
            );
            assert_eq!((moved.width, moved.height), (856, 736));
        });
    }

    /// The seat's own object of a type, from its observation.
    fn seat_building(
        observation: &proto::ResponseObservation,
        player_id: u32,
        unit_type: &str,
    ) -> Option<u64> {
        observation
            .observation
            .as_ref()?
            .raw_data
            .as_ref()?
            .units
            .iter()
            .find(|unit| unit.owner == player_id && unit.unit_type == unit_type)
            .map(|unit| unit.tag)
    }

    /// Select exactly one seat object by tag, as the seat interface action.
    fn select_on(session: &mut Session, connection: ConnId, action_id: u32, tag: u64) {
        let request = proto::Request {
            id: 24,
            request: Some(request::Request::Action(proto::RequestAction {
                actions: vec![proto::Action {
                    action_id,
                    camera_revision: 0,
                    action: Some(proto::action::Action::Selection(proto::ActionSelection {
                        kind: proto::action_selection::Kind::Tags as i32,
                        unit_tags: vec![tag],
                        additive: false,
                        group: 0,
                    })),
                }],
            })),
        };
        let Handled::Reply(response) = session.handle(connection, false, request) else {
            panic!("a selection action does not park");
        };
        let Some(response::Response::Action(answer)) = response.response else {
            panic!("no action answer");
        };
        assert_eq!(
            answer.result[0].code,
            proto::ActionResultCode::ActionResultSuccess as i32,
            "{}",
            answer.result[0].details
        );
    }

    /// A control-group action on a slot.
    fn control_group_on(
        session: &mut Session,
        connection: ConnId,
        action_id: u32,
        kind: proto::action_selection::Kind,
        slot: u32,
    ) {
        let request = proto::Request {
            id: 25,
            request: Some(request::Request::Action(proto::RequestAction {
                actions: vec![proto::Action {
                    action_id,
                    camera_revision: 0,
                    action: Some(proto::action::Action::Selection(proto::ActionSelection {
                        kind: kind as i32,
                        unit_tags: Vec::new(),
                        additive: false,
                        group: slot,
                    })),
                }],
            })),
        };
        let Handled::Reply(response) = session.handle(connection, false, request) else {
            panic!("a control-group action does not park");
        };
        let Some(response::Response::Action(answer)) = response.response else {
            panic!("no action answer");
        };
        assert_eq!(
            answer.result[0].code,
            proto::ActionResultCode::ActionResultSuccess as i32,
            "{}",
            answer.result[0].details
        );
    }

    fn deploy_on(session: &mut Session, connection: ConnId, player_id: u32, action_id: u32) {
        let mcv = seat_mcv(&observe_on(session, connection), player_id);
        send_order_on(session, connection, action_id, 6, mcv);
    }

    /// A command row on one named unit.
    fn send_order_on(
        session: &mut Session,
        connection: ConnId,
        action_id: u32,
        command: u32,
        tag: u64,
    ) {
        let request = proto::Request {
            id: 23,
            request: Some(request::Request::Action(proto::RequestAction {
                actions: vec![proto::Action {
                    action_id,
                    camera_revision: 0,
                    action: Some(proto::action::Action::Order(proto::ActionRawOrder {
                        command,
                        unit_tags: vec![tag],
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
    #[ignore = "requires the retail install: plays the seat's stock map"]
    fn offline_delayed_frame_ingress_waits_for_its_due_frame() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let player = start_request(&mut session, skirmish_delayed(43, 3));
            let observation = observe_on(&mut session, ADMIN);
            let mcv = seat_mcv(&observation, player);
            let second = observation
                .observation
                .as_ref()
                .unwrap()
                .raw_data
                .as_ref()
                .unwrap()
                .units
                .iter()
                .find(|unit| unit.owner == player && unit.tag != mcv)
                .map(|unit| unit.tag)
                .expect("the seat starts with another unit");
            select_on(&mut session, ADMIN, 1, mcv);
            control_group_on(
                &mut session,
                ADMIN,
                2,
                proto::action_selection::Kind::GroupAssign,
                3,
            );
            // D=3: the assignment's execute frame is 4 while this step ends at
            // 1, so the command must be held, not dropped by frame 1.
            step(&mut session, 1);
            let game = session.game.as_ref().unwrap();
            assert_eq!(
                game.scenario
                    .sim()
                    .entities()
                    .get(mcv)
                    .unwrap()
                    .object_group(),
                -1,
                "the delayed command has not run yet"
            );
            // A recall before the due frame already sees the held assignment.
            select_on(&mut session, ADMIN, 3, second);
            control_group_on(
                &mut session,
                ADMIN,
                4,
                proto::action_selection::Kind::GroupRecall,
                3,
            );
            let game = session.game.as_ref().unwrap();
            assert_eq!(game.seats[0].book.selection.ordered(), &[mcv]);
            step(&mut session, 3);
            let game = session.game.as_ref().unwrap();
            assert_eq!(
                game.scenario
                    .sim()
                    .entities()
                    .get(mcv)
                    .unwrap()
                    .object_group(),
                2,
                "slot3 is native raw group 2"
            );
            let observation = observe_on(&mut session, ADMIN);
            assert!(observation.action_errors.is_empty());
            assert!(
                observation
                    .actions
                    .iter()
                    .any(|action| action.action_id == 2),
                "the held action is reported once it executes"
            );
            let slot = observation
                .observation
                .as_ref()
                .unwrap()
                .raw_data
                .as_ref()
                .unwrap()
                .control_groups
                .iter()
                .find(|group| group.index == 3)
                .map(|group| group.unit_tags.clone())
                .unwrap_or_default();
            assert_eq!(slot, [mcv]);
        });
    }

    #[test]
    #[ignore = "requires the retail install: plays the seat's stock map"]
    fn offline_control_groups_project_before_the_step_and_reach_native_214() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let player = start(&mut session, 31);
            let observation = observe_on(&mut session, ADMIN);
            let mcv = seat_mcv(&observation, player);
            let second = observation
                .observation
                .as_ref()
                .unwrap()
                .raw_data
                .as_ref()
                .unwrap()
                .units
                .iter()
                .find(|unit| unit.owner == player && unit.tag != mcv)
                .map(|unit| unit.tag)
                .expect("the seat starts with another unit");
            select_on(&mut session, ADMIN, 1, mcv);
            control_group_on(
                &mut session,
                ADMIN,
                2,
                proto::action_selection::Kind::GroupAssign,
                3,
            );
            // The staged assignment is part of the observation before `step`,
            // as the client's queued command is.
            let observed = observe_on(&mut session, ADMIN);
            let staged_slot = observed
                .observation
                .as_ref()
                .unwrap()
                .raw_data
                .as_ref()
                .unwrap()
                .control_groups
                .iter()
                .find(|group| group.index == 3)
                .map(|group| group.unit_tags.clone())
                .unwrap_or_default();
            assert_eq!(staged_slot, [mcv]);
            // Same tick: the next batch's recall must also see it, as the
            // client's queued command does.
            select_on(&mut session, ADMIN, 3, second);
            control_group_on(
                &mut session,
                ADMIN,
                4,
                proto::action_selection::Kind::GroupRecall,
                3,
            );
            let game = session.game.as_ref().unwrap();
            assert_eq!(game.seats[0].book.selection.ordered(), &[mcv]);
            step(&mut session, 1);
            let observation = observe_on(&mut session, ADMIN);
            let slot = observation
                .observation
                .as_ref()
                .unwrap()
                .raw_data
                .as_ref()
                .unwrap()
                .control_groups
                .iter()
                .find(|group| group.index == 3)
                .map(|group| group.unit_tags.clone())
                .unwrap_or_default();
            assert_eq!(slot, [mcv]);
            let game = session.game.as_ref().unwrap();
            assert_eq!(
                game.scenario
                    .sim()
                    .entities()
                    .get(mcv)
                    .unwrap()
                    .object_group(),
                2,
                "slot3 is native raw group 2 (Ctrl+3)"
            );
        });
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

    #[test]
    #[ignore = "requires the retail install: plays two seats of a stock map"]
    fn lockstep_seats_keep_separate_selections() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 21, 3, None);
            let (a, b) = join_two(&mut session, &created);
            let mcv_a = seat_mcv(&observe_on(&mut session, SEAT_A), a);
            let mcv_b = seat_mcv(&observe_on(&mut session, SEAT_B), b);
            select_on(&mut session, SEAT_A, 51, mcv_a);
            select_on(&mut session, SEAT_B, 52, mcv_b);
            {
                let game = session.game.as_ref().unwrap();
                assert_eq!(game.seats[0].book.selection.ordered(), &[mcv_a]);
                assert_eq!(game.seats[1].book.selection.ordered(), &[mcv_b]);
                assert!(
                    !game
                        .scenario
                        .sim()
                        .entities()
                        .values()
                        .any(|entity| entity.seldom.selection.is_selected()),
                    "a seat's selection never writes the shared local byte"
                );
            }
            // Step both seats so an old Command::Select adapter would have
            // executed and drained the other seat's shared bits.
            let _ = step_on(&mut session, SEAT_A, 1);
            let _ = step_on(&mut session, SEAT_B, 1);
            let game = session.game.as_ref().unwrap();
            assert_eq!(game.seats[0].book.selection.ordered(), &[mcv_a]);
            assert_eq!(game.seats[1].book.selection.ordered(), &[mcv_b]);
            assert!(
                !game
                    .scenario
                    .sim()
                    .entities()
                    .values()
                    .any(|entity| entity.seldom.selection.is_selected())
            );
        });
    }

    /// A lockstep seat that is not the local house still receives its own
    /// sidebar facts (construction options and Factory links), and its queued
    /// scroll rows move one per simulation frame.
    #[test]
    #[ignore = "requires the retail install: two seats and a stock map"]
    fn a_non_local_seat_gains_sidebar_facts() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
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
                    ..Default::default()
                }),
            )
            .response
            {
                Some(response::Response::CreateGame(created)) => created,
                other => panic!("create_game was refused: {other:?}"),
            };
            let (_first, second) = join_two(&mut session, &created);
            step_both(&mut session, 60);
            let panel = |session: &mut Session| {
                observe_on(session, SEAT_B)
                    .observation
                    .and_then(|observation| observation.ui)
                    .and_then(|ui| ui.sidebar)
                    .expect("the seat's sidebar panel")
            };
            let observed = observe_on(&mut session, SEAT_B);
            let mcv = observed
                .observation
                .as_ref()
                .unwrap()
                .raw_data
                .as_ref()
                .unwrap()
                .units
                .iter()
                .find(|unit| unit.owner == second && unit.unit_type.ends_with("MCV"))
                .map(|unit| unit.tag)
                .expect("the second seat's MCV");
            let order = |id: u32, command: u32, value: Option<proto::action_raw_order::Value>| {
                proto::Action {
                    action_id: id,
                    camera_revision: 0,
                    action: Some(proto::action::Action::Order(proto::ActionRawOrder {
                        command,
                        value,
                        unit_tags: if command == 6 { vec![mcv] } else { Vec::new() },
                        ..Default::default()
                    })),
                }
            };
            action_on(&mut session, SEAT_B, order(1, 6, None));
            step_both(&mut session, 150);
            let cameos = panel(&mut session)
                .strips
                .iter()
                .flat_map(|strip| strip.cameos.iter())
                .filter(|cameo| !cameo.superweapon)
                .count();
            assert!(cameos > 0, "the deployed yard's options reach the seat");
            action_on(
                &mut session,
                SEAT_B,
                order(
                    2,
                    9,
                    Some(proto::action_raw_order::Value::Type("GAPOWR".to_owned())),
                ),
            );
            step_both(&mut session, 5);
            let gapowr = panel(&mut session)
                .strips
                .iter()
                .flat_map(|strip| strip.cameos.iter())
                .find(|cameo| cameo.r#type == "GAPOWR")
                .cloned()
                .expect("GAPOWR's cameo");
            assert!(
                gapowr.building || gapowr.held || gapowr.ready || gapowr.progress > 0.0,
                "the seat's Factory link feeds the cameo's live state"
            );
        });
    }

    /// The retail Chronosphere pair as a paid two-click ticket for `house`.
    fn paid_chrono_ticket(
        scenario: &HeadlessScenario,
    ) -> vera20k_core::sim::superweapon::PaidSuperWeaponSelection {
        let interner = scenario.sim().interner();
        vera20k_core::sim::superweapon::PaidSuperWeaponSelection {
            source: interner
                .get("ChronoSphereSpecial")
                .expect("retail's Chronosphere"),
            destination: interner
                .get("ChronoWarpSpecial")
                .expect("retail's Chrono Warp"),
            sequence: 1,
        }
    }

    /// The client reconciles its paid Super pointer after every frame
    /// (`reconcile_paid_super_weapon_cursor` in `sim_tick`), not only after
    /// its own input: a ticket the seat's pointer no longer holds after a
    /// frame (`follow_super_weapon_events` dropped it, a NuclearLaunchFinished
    /// say) is cancelled by the seat's own command, once.
    #[test]
    #[ignore = "requires the retail install: a stock map"]
    fn a_frame_cancels_the_paid_ticket_the_seats_pointer_dropped() {
        use vera20k_core::sim::command::Command;
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            start(&mut session, 3);
            step(&mut session, 1);
            let ticket = {
                let game = session.game.as_mut().expect("a match");
                let ticket = paid_chrono_ticket(&game.scenario);
                let house = game.seats[0].house;
                let mut instance = vera20k_core::sim::superweapon::SuperWeaponInstance::new(
                    ticket.source,
                    house,
                    0,
                );
                instance.set_paid_selection_for_test(Some(ticket));
                game.scenario
                    .runtime
                    .simulation
                    .super_weapons_mut_for_test()
                    .entry(house)
                    .or_default()
                    .insert(ticket.source, instance);
                assert_eq!(game.seats[0].book.targeting.armed_super_weapon_type(), None);
                ticket
            };
            step(&mut session, 1);
            let ledger = &session.game.as_ref().expect("a match").seats[0].book.ledger;
            assert_eq!(
                ledger.unexecuted_paid_super_weapon_commands(),
                vec![Command::CancelPaidSuperWeapon { selection: ticket }],
                "the frame's reconcile stages the seat's cancellation"
            );
        });
    }

    /// A batch's own Begin counts: the reconcile after a batch projects past
    /// the commands the seat issued but the game has not executed, so a
    /// Begin followed by a right click in one batch is cancelled, and a
    /// staged cancellation is not repeated.
    #[test]
    #[ignore = "requires the retail install: a stock map"]
    fn a_batch_cancels_its_own_begin_its_pointer_dropped() {
        use vera20k_core::sim::command::Command;
        on_game_stack(|| {
            let scenario = crate::raw::fixture::alamo();
            let house = *scenario.sim().houses().order().first().expect("a house");
            let ticket = paid_chrono_ticket(&scenario);
            let mut seat = Seat {
                token: String::new(),
                house,
                player_id: 0,
                connection: None,
                detached: false,
                pledge: None,
                step_answer: None,
                book: SeatBook::default(),
            };
            let begin = Command::BeginPaidSuperWeapon {
                selection: ticket,
                target_rx: 40,
                target_ry: 40,
            };
            seat.book.ledger.stage(
                vec![raw::act::CheckedAction {
                    action: proto::Action::default(),
                    units: Vec::new(),
                    commands: vec![begin.clone()],
                    no_commands_ok: false,
                    selection_command: None,
                }],
                0,
                false,
            );
            // The batch's right click dropped the pointer: it holds nothing.
            reconcile_paid_pointer(&scenario, &mut seat);
            let cancel = Command::CancelPaidSuperWeapon { selection: ticket };
            assert_eq!(
                seat.book.ledger.unexecuted_paid_super_weapon_commands(),
                vec![begin.clone(), cancel.clone()]
            );
            reconcile_paid_pointer(&scenario, &mut seat);
            assert_eq!(
                seat.book.ledger.unexecuted_paid_super_weapon_commands(),
                vec![begin, cancel],
                "a staged cancellation is not repeated"
            );
        });
    }

    /// The API's per-frame sidebar step advances one queued scroll row.
    #[test]
    #[ignore = "requires the retail install: a stock map"]
    fn an_api_frame_steps_one_sidebar_scroll_row() {
        use vera20k_core::sim::seat_sidebar::{Cameo, CameoId, CameoKey, SidebarTab};
        let mut scenario = crate::raw::fixture::alamo();
        let house = *scenario.sim().houses().order().first().expect("a house");
        let mut seat = Seat {
            token: String::new(),
            house,
            player_id: 0,
            connection: None,
            detached: false,
            pledge: None,
            step_answer: None,
            book: SeatBook::default(),
        };
        let ids: Vec<_> = (0..24)
            .map(|offset| vera20k_core::sim::intern::InternedId::from_index(70_000 + offset))
            .collect();
        let candidates: Vec<_> = ids
            .iter()
            .enumerate()
            .map(|(offset, &type_id)| Cameo {
                id: CameoId::Object(type_id),
                tab: SidebarTab::Building,
                available: true,
                key: CameoKey::Techno {
                    own_side: true,
                    considered_aircraft: false,
                    naval: false,
                    tech_level: 1,
                    cost: 100,
                    name: format!("TEST{offset}"),
                },
            })
            .collect();
        seat.book.sidebar.reconcile_cameos(
            house,
            &candidates,
            vera20k_core::sim::seat_sidebar::DEFAULT_VISIBLE_ROWS,
            &ids,
            false,
        );
        assert!(seat.book.sidebar.queue_scroll(
            SidebarTab::Building,
            true,
            vera20k_core::sim::seat_sidebar::DEFAULT_VISIBLE_ROWS,
            1,
        ));
        let output = scenario
            .runtime
            .advance_frame(
                &[],
                SIM_TICK_MS,
                vera20k_core::sim::world::TickLane::Ordinary,
                &mut vera20k_core::sim::world::FrameEffects::default(),
            )
            .expect("the frame finishes");
        keep_seat_frame(
            &scenario,
            &mut seat,
            &vera20k_core::sim::ext_modules::ClientOutbox::default(),
            &output,
            Vec::new(),
            Vec::new(),
            scenario.sim().session().tick(),
        );
        assert_eq!(seat.book.sidebar.scroll_row(SidebarTab::Building), 1);
    }

    #[test]
    #[ignore = "requires the retail install: plays two seats of a stock map"]
    fn lockstep_seats_keep_separate_control_groups() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 21, 3, None);
            let (a, b) = join_two(&mut session, &created);
            let mcv_a = seat_mcv(&observe_on(&mut session, SEAT_A), a);
            let mcv_b = seat_mcv(&observe_on(&mut session, SEAT_B), b);
            select_on(&mut session, SEAT_A, 51, mcv_a);
            select_on(&mut session, SEAT_B, 52, mcv_b);
            control_group_on(
                &mut session,
                SEAT_A,
                61,
                proto::action_selection::Kind::GroupAssign,
                4,
            );
            control_group_on(
                &mut session,
                SEAT_B,
                62,
                proto::action_selection::Kind::GroupAssign,
                4,
            );
            let observed_a = observe_on(&mut session, SEAT_A);
            let observed_b = observe_on(&mut session, SEAT_B);
            let slot = |observation: &proto::ResponseObservation| {
                observation
                    .observation
                    .as_ref()
                    .unwrap()
                    .raw_data
                    .as_ref()
                    .unwrap()
                    .control_groups
                    .iter()
                    .find(|group| group.index == 4)
                    .map(|group| group.unit_tags.clone())
                    .unwrap_or_default()
            };
            assert_eq!(slot(&observed_a), [mcv_a]);
            assert_eq!(slot(&observed_b), [mcv_b]);
            // Step both seats: an old Command::AssignControlGroup adapter
            // would have written one shared local slot, so the other seat's
            // recall would see this seat's MCV.
            let Stepped::Parked(parked) = step_on(&mut session, SEAT_A, 1) else {
                panic!("A stepped before B");
            };
            assert!(matches!(
                step_on(&mut session, SEAT_B, 1),
                Stepped::Answered(1)
            ));
            assert_eq!(parked_step(&mut session, parked), Some(1));
            {
                let game = session.game.as_ref().unwrap();
                assert_eq!(game.seats[0].book.control_groups.group(4), &[mcv_a]);
                assert_eq!(game.seats[1].book.control_groups.group(4), &[mcv_b]);
                let sim = game.scenario.sim();
                for id in [mcv_a, mcv_b] {
                    assert_eq!(
                        sim.entities().get(id).unwrap().control_group(),
                        -1,
                        "a seat's group never writes the shared local slot"
                    );
                }
            }
            let observed_a = observe_on(&mut session, SEAT_A);
            let observed_b = observe_on(&mut session, SEAT_B);
            assert_eq!(slot(&observed_a), [mcv_a]);
            assert_eq!(slot(&observed_b), [mcv_b]);
            // UnitClass::Deploy7397CC copies +214 to the construction yard; a
            // seat's own list follows the conversion.
            deploy_on(&mut session, SEAT_A, a, 71);
            let Stepped::Parked(parked) = step_on(&mut session, SEAT_A, 600) else {
                panic!("A stepped before B");
            };
            let Stepped::Answered(loop_frame) = step_on(&mut session, SEAT_B, 600) else {
                panic!("B parked");
            };
            assert_eq!(loop_frame, 601, "B answered {loop_frame}");
            assert_eq!(parked_step(&mut session, parked), Some(601));
            let observed_a = observe_on(&mut session, SEAT_A);
            let yard = seat_building(&observed_a, a, "GACNST")
                .expect("the MCV deployed into a construction yard");
            assert_eq!(slot(&observed_a), [yard]);
            {
                let game = session.game.as_ref().unwrap();
                assert_eq!(game.seats[0].book.control_groups.group(4), &[yard]);
            }
            // The recall reads the carried membership, not the retired MCV.
            control_group_on(
                &mut session,
                SEAT_A,
                72,
                proto::action_selection::Kind::GroupRecall,
                4,
            );
            let game = session.game.as_ref().unwrap();
            assert_eq!(game.seats[0].book.selection.ordered(), &[yard]);
            // Mission_Selling/undeploy 44A052 copies +214 the other way: the
            // yard's slot follows its replacement MCV.
            send_order_on(&mut session, SEAT_A, 73, 7, yard);
            let Stepped::Parked(parked) = step_on(&mut session, SEAT_A, 600) else {
                panic!("A stepped before B");
            };
            let Stepped::Answered(loop_frame) = step_on(&mut session, SEAT_B, 600) else {
                panic!("B parked");
            };
            assert_eq!(loop_frame, 1201, "B answered {loop_frame}");
            assert_eq!(parked_step(&mut session, parked), Some(1201));
            let observed_a = observe_on(&mut session, SEAT_A);
            let mcv = seat_mcv(&observed_a, a);
            assert_eq!(slot(&observed_a), [mcv]);
            let game = session.game.as_ref().unwrap();
            assert_eq!(game.seats[0].book.control_groups.group(4), &[mcv]);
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
                    camera_revision: 0,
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
            // The raw PRODUCE is the client's native record too; exactly one
            // of those records is the strip's mobile PLACE.
            let places: Vec<_> = records
                .iter()
                .filter(|record| vera20k_core::sim::command::PlaceRecord::decode(record).is_some())
                .collect();
            assert_eq!(places.len(), 1, "one PLACE for the one trained unit");
            let place = vera20k_core::sim::command::PlaceRecord::decode(places[0])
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
                    interface: None,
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
                    interface: None,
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
            let track = log.interface_track.as_ref().unwrap();
            assert_eq!(track.seats.len(), 2);
            assert!(track.seats.iter().all(|seat| seat.entries.len() == 1));
            let request = proto::Request {
                id: 99,
                request: Some(request::Request::SaveReplay(proto::RequestSaveReplay {})),
            };
            let Handled::Reply(response) = session.handle(SEAT_A, false, request) else {
                panic!("seat save did not answer");
            };
            let Some(response::Response::SaveReplay(seat_save)) = response.response else {
                panic!("seat save was refused");
            };
            let seat_log =
                vera20k_core::sim::replay::ReplayLog::decode_json(&seat_save.data).unwrap();
            let own = session
                .game
                .as_ref()
                .unwrap()
                .seats
                .iter()
                .find(|seat| seat.connection == Some(SEAT_A))
                .unwrap()
                .player_id;
            let tracks = &seat_log.interface_track.unwrap().seats;
            assert_eq!(tracks.len(), 1);
            assert_eq!(tracks[0].player_id, own);
            let other = track
                .seats
                .iter()
                .find(|seat| seat.player_id != own)
                .unwrap()
                .player_id;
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
            start_replay(&mut session, saved.data.clone(), Some(other));
            step(&mut session, 4);
            let observed = observe(&mut session);
            assert_eq!(observed.actions.len(), 1);
            assert_eq!(observed.actions[0].player_id, Some(other));
            assert_eq!(observed.actions[0].action_id, 42);
            assert_eq!(observed.actions[0].decided_game_loop, Some(0));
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

    // --- observers and chat (RFC 0002 section 19) --------------------------

    const OBSERVER: ConnId = 4;

    fn computer(difficulty: proto::Difficulty) -> PlayerSetup {
        PlayerSetup {
            r#type: PlayerType::Computer as i32,
            difficulty: difficulty as i32,
            ..Default::default()
        }
    }

    /// A match with no participant: two computers play and the
    /// administrator steps it.
    fn ai_only(seed: u32, allow_whole_map_view: bool, allow_debug: bool) -> request::Request {
        request::Request::CreateGame(RequestCreateGame {
            map: Some(request_create_game::Map::InstalledMap(
                "XMP29U2.MAP".to_owned(),
            )),
            player_setup: vec![
                computer(proto::Difficulty::Easy),
                computer(proto::Difficulty::Easy),
            ],
            random_seed: Some(seed),
            allow_debug,
            allow_whole_map_view,
            ..Default::default()
        })
    }

    fn created(session: &mut Session, request: request::Request) -> proto::ResponseCreateGame {
        let Some(response::Response::CreateGame(created)) = send(session, true, request).response
        else {
            panic!("create_game was refused");
        };
        assert_eq!(created.error_details, "");
        created
    }

    fn join_observer(
        session: &mut Session,
        connection: ConnId,
        token: &str,
    ) -> proto::ResponseJoinGame {
        let request = proto::Request {
            id: 25,
            request: Some(request::Request::JoinGame(proto::RequestJoinGame {
                seat_token: token.to_owned(),
                interface: None,
            })),
        };
        let Handled::Reply(response) = session.handle(connection, false, request) else {
            panic!("an observer join never parks");
        };
        let Some(response::Response::JoinGame(joined)) = response.response else {
            panic!("join_game was answered with {:?}", response.response);
        };
        joined
    }

    fn admin_step(session: &mut Session, count: u32) -> u64 {
        let request = proto::Request {
            id: 31,
            request: Some(request::Request::Step(proto::RequestStep { count })),
        };
        let Handled::Reply(response) = session.handle(ADMIN, true, request) else {
            panic!("the administrator's step never parks");
        };
        match response.response {
            Some(response::Response::Step(step)) => step.game_loop,
            other => panic!("step was answered with {other:?}"),
        }
    }

    fn obs_action_on(
        session: &mut Session,
        connection: ConnId,
        actions: Vec<proto::ObsAction>,
    ) -> Vec<proto::ObsActionResult> {
        let request = proto::Request {
            id: 40,
            request: Some(request::Request::ObsAction(proto::RequestObsAction {
                actions,
            })),
        };
        let Handled::Reply(response) = session.handle(connection, false, request) else {
            panic!("obs_action never parks");
        };
        match response.response {
            Some(response::Response::ObsAction(action)) => action.result,
            other => panic!("obs_action was answered with {other:?}"),
        }
    }

    fn perspective(player_id: u32) -> proto::ObsAction {
        proto::ObsAction {
            action: Some(proto::obs_action::Action::PlayerPerspective(
                proto::ActionObserverPlayerPerspective {
                    perspective: Some(
                        proto::action_observer_player_perspective::Perspective::PlayerId(player_id),
                    ),
                },
            )),
        }
    }

    fn everyone() -> proto::ObsAction {
        proto::ObsAction {
            action: Some(proto::obs_action::Action::PlayerPerspective(
                proto::ActionObserverPlayerPerspective {
                    perspective: Some(
                        proto::action_observer_player_perspective::Perspective::Everyone(true),
                    ),
                },
            )),
        }
    }

    fn camera_move(x: i32, y: i32) -> proto::ObsAction {
        proto::ObsAction {
            action: Some(proto::obs_action::Action::CameraMove(
                proto::ActionObserverCameraMove {
                    pos: Some(proto::Point { x, y, z: 0 }),
                },
            )),
        }
    }

    fn follow_units(tags: Vec<u64>) -> proto::ObsAction {
        proto::ObsAction {
            action: Some(proto::obs_action::Action::CameraFollowUnits(
                proto::ActionObserverCameraFollowUnits { unit_tags: tags },
            )),
        }
    }

    fn code(result: &proto::ObsActionResult) -> proto::ActionResultCode {
        result.code()
    }

    /// The units of `player_id` an observation lists, by tag.
    fn owned_tags(
        observation: &proto::ResponseObservation,
        player_id: u32,
    ) -> std::collections::BTreeSet<u64> {
        observation
            .observation
            .as_ref()
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap()
            .units
            .iter()
            .filter(|unit| unit.owner == player_id)
            .map(|unit| unit.tag)
            .collect()
    }

    fn chat_action(
        action_id: u32,
        message: &str,
        scope: proto::ChatScope,
        player_id: Option<u32>,
    ) -> proto::Action {
        proto::Action {
            action_id,
            camera_revision: 0,
            action: Some(proto::action::Action::Chat(proto::ActionChat {
                message: message.to_owned(),
                scope: scope as i32,
                player_id,
            })),
        }
    }

    fn say(
        session: &mut Session,
        connection: ConnId,
        action_id: u32,
        message: &str,
        scope: proto::ChatScope,
        player_id: Option<u32>,
    ) -> proto::ActionResult {
        let request = proto::Request {
            id: 41,
            request: Some(request::Request::Action(proto::RequestAction {
                actions: vec![chat_action(action_id, message, scope, player_id)],
            })),
        };
        let Handled::Reply(response) = session.handle(connection, false, request) else {
            panic!("action never parks");
        };
        match response.response {
            Some(response::Response::Action(action)) => action.result.into_iter().next().unwrap(),
            other => panic!("action was answered with {other:?}"),
        }
    }

    /// An observer reads a match with no participant to its result while the
    /// administrator steps it; it sees the whole map and cannot step itself.
    #[test]
    #[ignore = "requires the retail install: an AI-only lockstep match"]
    fn an_observer_watches_an_ai_only_match_to_its_result() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = created(&mut session, ai_only(23, true, true));
            assert!(created.seat_tokens.is_empty());
            assert!(!created.observer_token.is_empty());
            assert_eq!(created.topology(), proto::Topology::Lockstep);
            // The match has nobody to wait for: it is already playing.
            assert_eq!(session.status(), proto::Status::InGame);
            let joined = join_observer(&mut session, OBSERVER, &created.observer_token);
            assert_eq!(
                joined.error,
                proto::response_join_game::Error::Unspecified as i32
            );
            assert!(joined.observer);
            assert_eq!(joined.player_id, 0);
            let whole = observe_on(&mut session, OBSERVER);
            assert!(
                whole.observation.as_ref().unwrap().player_common.is_none(),
                "the observer's default view is the whole map"
            );
            assert!(
                !whole
                    .observation
                    .as_ref()
                    .unwrap()
                    .raw_data
                    .as_ref()
                    .unwrap()
                    .units
                    .is_empty()
            );
            // An observer never votes: its step is refused and the match
            // stays where it was.
            let observer_step = proto::Request {
                id: 42,
                request: Some(request::Request::Step(proto::RequestStep { count: 4 })),
            };
            let Handled::Reply(refused) = session.handle(OBSERVER, false, observer_step) else {
                panic!("an observer's step never parks");
            };
            assert!(refused.response.is_none());
            assert!(!refused.error.is_empty());
            // The administrator steps the AI-vs-AI match. Two Easy
            // computers do not settle The Alamo in seconds of a debug build,
            // so after a short run the game's own completion is reached by
            // killing one side's units; the other side is left standing.
            admin_step(&mut session, 32);
            if session.status() != proto::Status::Ended {
                let info = {
                    let request = proto::Request {
                        id: 43,
                        request: Some(request::Request::GameInfo(proto::RequestGameInfo {})),
                    };
                    let Handled::Reply(response) = session.handle(ADMIN, true, request) else {
                        panic!("game_info never parks");
                    };
                    match response.response {
                        Some(response::Response::GameInfo(info)) => info,
                        other => panic!("game_info was answered with {other:?}"),
                    }
                };
                let playing: Vec<u32> = info
                    .player_info
                    .iter()
                    .filter(|player| player.r#type() == PlayerType::Computer && !player.passive)
                    .map(|player| player.player_id)
                    .collect();
                assert_eq!(playing.len(), 2);
                let doomed: Vec<u64> = observe_on(&mut session, OBSERVER)
                    .observation
                    .as_ref()
                    .unwrap()
                    .raw_data
                    .as_ref()
                    .unwrap()
                    .units
                    .iter()
                    .filter(|unit| unit.owner == playing[0])
                    .map(|unit| unit.tag)
                    .collect();
                assert!(!doomed.is_empty());
                debug_batch(
                    &mut session,
                    vec![proto::DebugCommand {
                        command: Some(proto::debug_command::Command::KillUnit(
                            proto::DebugKillUnit { tags: doomed },
                        )),
                    }],
                );
                admin_step(&mut session, 8);
            }
            assert_eq!(session.status(), proto::Status::Ended);
            let ended = observe_on(&mut session, OBSERVER);
            assert_eq!(ended.end_reason(), proto::EndReason::Game);
            let results: Vec<_> = ended
                .player_result
                .iter()
                .map(|result| result.result())
                .collect();
            assert_eq!(results.len(), 2, "{results:?}");
            assert!(results.contains(&proto::Result::Defeat));
            // No house is a human's, so the network completion flags no
            // winner: the computer left standing is undecided (RFC 0002
            // section 13's rule for the houses left standing).
            assert!(session.game_loop().unwrap() > 0);
            // The AI-only match's replay is recordable (E8), and a replay's
            // connection takes `obs_action` too: everyone's view, then one
            // computer's.
            let info = {
                let request = proto::Request {
                    id: 46,
                    request: Some(request::Request::GameInfo(proto::RequestGameInfo {})),
                };
                let Handled::Reply(response) = session.handle(ADMIN, true, request) else {
                    panic!("game_info never parks");
                };
                match response.response {
                    Some(response::Response::GameInfo(info)) => info,
                    other => panic!("game_info was answered with {other:?}"),
                }
            };
            let playing: Vec<u32> = info
                .player_info
                .iter()
                .filter(|player| player.r#type() == PlayerType::Computer && !player.passive)
                .map(|player| player.player_id)
                .collect();
            assert_eq!(playing.len(), 2);
            let saved = save_replay(&mut session, true);
            assert_eq!(saved.error_details, "");
            send(
                &mut session,
                true,
                request::Request::LeaveGame(proto::RequestLeaveGame {}),
            );
            start_replay(&mut session, saved.data, None);
            let result = obs_action_on(&mut session, ADMIN, vec![everyone()]);
            assert_eq!(
                code(&result[0]),
                proto::ActionResultCode::ActionResultSuccess
            );
            let result = obs_action_on(&mut session, ADMIN, vec![perspective(playing[0])]);
            assert_eq!(
                code(&result[0]),
                proto::ActionResultCode::ActionResultSuccess
            );
            step(&mut session, 1);
            let seen = observe_on(&mut session, ADMIN);
            assert!(
                seen.observation
                    .as_ref()
                    .unwrap()
                    .raw_data
                    .as_ref()
                    .unwrap()
                    .units
                    .iter()
                    .any(|unit| unit.owner == playing[0]),
                "the replay's observer reads the house it chose"
            );
        });
    }

    /// A waiting observation names its observer's connection, so one that
    /// leaves while the answer waits is refused instead of reading the
    /// observer that took its place.
    #[test]
    #[ignore = "requires the retail install: two seats and two observers"]
    fn a_waiting_observers_observation_is_refused_after_it_leaves() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 47, 0, None);
            join_two(&mut session, &created);
            join_observer(&mut session, OBSERVER, &created.observer_token);
            let other: ConnId = 5;
            join_observer(&mut session, other, &created.observer_token);
            let generation = session.generation();
            let view = ObservationView {
                seat: None,
                observer: Some(OBSERVER),
            };
            let answer = session.observation(50, generation, ObservationOptions::default(), view);
            assert!(answer.response.is_some());
            // The first observer leaves and the second shifts into its
            // vector slot.
            let leave = proto::Request {
                id: 51,
                request: Some(request::Request::LeaveGame(proto::RequestLeaveGame {})),
            };
            let Handled::Reply(reply) = session.handle(OBSERVER, false, leave) else {
                panic!("leave_game never parks");
            };
            assert!(reply.response.is_some());
            let refused = session.observation(52, generation, ObservationOptions::default(), view);
            assert!(
                refused.response.is_none(),
                "the left observer's answer is gone"
            );
            assert!(refused.error[0].contains("left"));
            // A closed observer's waiter is refused the same way.
            let view = ObservationView {
                seat: None,
                observer: Some(other),
            };
            assert!(
                session
                    .observation(53, generation, ObservationOptions::default(), view)
                    .response
                    .is_some()
            );
            session.connection_closed(other);
            let refused = session.observation(54, generation, ObservationOptions::default(), view);
            assert!(refused.response.is_none());
        });
    }

    /// A batch cannot send more chat than a game minute allows: the messages
    /// accepted earlier in the same batch count.
    #[test]
    #[ignore = "requires the retail install: two seats and an observer"]
    fn a_chat_batch_cannot_exceed_the_rate() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 53, 0, None);
            join_two(&mut session, &created);
            join_observer(&mut session, OBSERVER, &created.observer_token);
            let actions: Vec<proto::Action> = (0..=CHAT_MESSAGES_PER_WINDOW)
                .map(|index| chat_action(index, "flood", proto::ChatScope::Everyone, None))
                .collect();
            let request = proto::Request {
                id: 55,
                request: Some(request::Request::Action(proto::RequestAction { actions })),
            };
            let Handled::Reply(response) = session.handle(SEAT_A, false, request) else {
                panic!("action never parks");
            };
            let Some(response::Response::Action(answer)) = response.response else {
                panic!("action was answered with {:?}", response.response);
            };
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultBatchRejected
            );
            assert_eq!(
                answer.result.last().unwrap().code(),
                proto::ActionResultCode::ActionResultRateLimited
            );
            assert!(
                observe_on(&mut session, OBSERVER).chat.is_empty(),
                "a refused batch delivers nothing"
            );
        });
    }

    /// Switching a replay's perspective points its seat at the new house, so
    /// its labels, reports and score are that house's.
    #[test]
    #[ignore = "requires the retail install: two seats and their replay"]
    fn a_replay_perspective_switch_repoints_its_reports() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 43, 3, None);
            let (first, second) = join_two(&mut session, &created);
            deploy_on(&mut session, SEAT_A, first, 41);
            deploy_on(&mut session, SEAT_B, second, 42);
            step_both(&mut session, 6);
            let saved = save_replay(&mut session, true);
            assert_eq!(saved.error_details, "");
            send(
                &mut session,
                true,
                request::Request::LeaveGame(proto::RequestLeaveGame {}),
            );
            start_replay(&mut session, saved.data, Some(first));
            // Both deploys are admitted on the first frame and execute
            // MaxAhead frames later: switch while they are pending.
            step(&mut session, 1);
            assert!(observe_on(&mut session, ADMIN).actions.is_empty());
            let result = obs_action_on(&mut session, ADMIN, vec![perspective(second)]);
            assert_eq!(
                code(&result[0]),
                proto::ActionResultCode::ActionResultSuccess
            );
            assert_eq!(
                session.game.as_ref().unwrap().seats[0].player_id,
                second,
                "the replay's seat reports the observed house"
            );
            let mut labels = Vec::new();
            for _ in 0..8 {
                if session.status() == proto::Status::Ended {
                    break;
                }
                step(&mut session, 1);
                labels.extend(observe_on(&mut session, ADMIN).actions);
            }
            assert!(
                labels.iter().any(|action| action.player_id == Some(second)),
                "{labels:?}"
            );
            assert!(
                labels
                    .iter()
                    .all(|action| action.player_id.is_none() || action.player_id == Some(second)),
                "another house's label leaked: {labels:?}"
            );
        });
    }

    /// An observer reads one human player's view, switches it, and is never
    /// given the whole map without `allow_whole_map_view`.
    #[test]
    #[ignore = "requires the retail install: two seats and an observer"]
    fn an_observer_switches_perspective_and_is_refused_the_whole_map() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 29, 0, None);
            assert!(!created.observer_token.is_empty());
            let (first, second) = join_two(&mut session, &created);
            let joined = join_observer(&mut session, OBSERVER, &created.observer_token);
            assert!(joined.observer);
            // The default perspective is the first human player's; ask for
            // each explicitly and read what it shows.
            let result = obs_action_on(&mut session, OBSERVER, vec![perspective(first)]);
            assert_eq!(
                code(&result[0]),
                proto::ActionResultCode::ActionResultSuccess
            );
            let seen = observe_on(&mut session, OBSERVER);
            let own = observe_on(&mut session, SEAT_A);
            assert_eq!(owned_tags(&seen, first), owned_tags(&own, first));
            assert!(owned_tags(&seen, second).is_empty(), "the enemy is in fog");
            let result = obs_action_on(&mut session, OBSERVER, vec![perspective(second)]);
            assert_eq!(
                code(&result[0]),
                proto::ActionResultCode::ActionResultSuccess
            );
            let seen = observe_on(&mut session, OBSERVER);
            let own = observe_on(&mut session, SEAT_B);
            assert_eq!(owned_tags(&seen, second), owned_tags(&own, second));
            assert!(!owned_tags(&seen, second).is_empty());
            assert!(owned_tags(&seen, first).is_empty());
            // The whole map is refused, and an explicit whole-map request
            // with it: neither is replaced by a perspective.
            let result = obs_action_on(&mut session, OBSERVER, vec![everyone()]);
            assert_eq!(
                code(&result[0]),
                proto::ActionResultCode::ActionResultNotPermitted
            );
            let request = proto::Request {
                id: 44,
                request: Some(request::Request::Observation(proto::RequestObservation {
                    disable_fog: true,
                    ..Default::default()
                })),
            };
            let Handled::Reply(refused) = session.handle(OBSERVER, false, request) else {
                panic!("observation never parks");
            };
            assert!(refused.response.is_none());
            assert!(refused.error[0].contains("allow_whole_map_view"));
            // Observers neither act nor vote.
            let action = proto::Request {
                id: 45,
                request: Some(request::Request::Action(proto::RequestAction {
                    actions: vec![chat_action(1, "hello", proto::ChatScope::Everyone, None)],
                })),
            };
            let Handled::Reply(refused) = session.handle(OBSERVER, false, action) else {
                panic!("an observer's action never parks");
            };
            assert!(refused.response.is_none());
            assert!(refused.error[0].contains("seat"));
            assert_eq!(session.status(), proto::Status::InGame);
        });
    }

    /// Chat reaches everyone, the sender's allies or one player, depending
    /// on its scope; it is length-bounded, rate-bounded, leaves the state
    /// hash alone and is not recorded in a replay.
    #[test]
    #[ignore = "requires the retail install: two seats and an observer"]
    fn chat_reaches_its_scope_and_never_enters_the_match() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 31, 0, None);
            let (first, second) = join_two(&mut session, &created);
            let joined = join_observer(&mut session, OBSERVER, &created.observer_token);
            assert!(joined.observer);
            // Everyone: both seats and the observer read it.
            let result = say(
                &mut session,
                SEAT_A,
                1,
                "unique-chat-token everyone",
                proto::ChatScope::Everyone,
                None,
            );
            assert_eq!(result.code(), proto::ActionResultCode::ActionResultSuccess);
            for connection in [SEAT_A, SEAT_B, OBSERVER] {
                let chat = observe_on(&mut session, connection).chat;
                assert_eq!(chat.len(), 1, "connection {connection}");
                assert_eq!(chat[0].from_player_id, first);
                assert_eq!(chat[0].scope(), proto::ChatScope::Everyone);
                assert_eq!(chat[0].game_loop, 0);
            }
            // Allies: the sender and the observer read it; the enemy seat
            // does not.
            let result = say(
                &mut session,
                SEAT_A,
                2,
                "unique-chat-token allies",
                proto::ChatScope::Allies,
                None,
            );
            assert_eq!(result.code(), proto::ActionResultCode::ActionResultSuccess);
            assert!(observe_on(&mut session, SEAT_B).chat.is_empty());
            assert_eq!(
                observe_on(&mut session, SEAT_A).chat[0].scope(),
                proto::ChatScope::Allies
            );
            assert_eq!(observe_on(&mut session, OBSERVER).chat.len(), 1);
            // One player: the target and the observer read it.
            let result = say(
                &mut session,
                SEAT_A,
                3,
                "unique-chat-token player",
                proto::ChatScope::Player,
                Some(second),
            );
            assert_eq!(result.code(), proto::ActionResultCode::ActionResultSuccess);
            let chat = observe_on(&mut session, SEAT_B).chat;
            assert_eq!(chat.len(), 1);
            assert_eq!(chat[0].scope(), proto::ChatScope::Player);
            assert_eq!(chat[0].to_player_id, Some(second));
            assert_eq!(observe_on(&mut session, OBSERVER).chat.len(), 1);
            // A message longer than 256 UTF-8 bytes is refused.
            let long = "x".repeat(MAX_CHAT_BYTES + 1);
            let result = say(
                &mut session,
                SEAT_A,
                4,
                &long,
                proto::ChatScope::Everyone,
                None,
            );
            assert_eq!(
                result.code(),
                proto::ActionResultCode::ActionResultInvalidArgument
            );
            assert!(observe_on(&mut session, SEAT_B).chat.is_empty());
            assert!(observe_on(&mut session, OBSERVER).chat.is_empty());
            // Chat is not simulation state: the hash does not move.
            let before = state_hash(&mut session);
            say(
                &mut session,
                SEAT_A,
                5,
                "unique-chat-token hash",
                proto::ChatScope::Everyone,
                None,
            );
            assert_eq!(state_hash(&mut session), before);
            // It is not recorded: the replay's bytes do not carry it.
            let saved = save_replay(&mut session, true);
            assert_eq!(saved.error_details, "");
            assert!(
                !saved
                    .data
                    .windows(18)
                    .any(|window| window == b"unique-chat-token"),
                "a replay records no chat"
            );
            // The rate bound: a seat may send a bounded number a game minute.
            let mut refused = None;
            // One more than the bound: the last one is refused.
            for index in 0..=CHAT_MESSAGES_PER_WINDOW {
                let result = say(
                    &mut session,
                    SEAT_B,
                    100 + index,
                    "rate",
                    proto::ChatScope::Everyone,
                    None,
                );
                if result.code() != proto::ActionResultCode::ActionResultSuccess {
                    refused = Some(result);
                    break;
                }
            }
            let refused = refused.expect("the rate bound refuses one message");
            assert_eq!(
                refused.code(),
                proto::ActionResultCode::ActionResultRateLimited
            );
        });
    }

    /// One `abilities{unit}` answer through the session, from the seat's
    /// connection.
    fn abilities_query(session: &mut Session, unit_tag: u64) -> proto::QueryResult {
        let query = proto::Request {
            id: 26,
            request: Some(request::Request::Query(proto::RequestQuery {
                queries: vec![proto::Query {
                    query: Some(proto::query::Query::Abilities(proto::QueryAbilities {
                        unit_tag,
                    })),
                }],
            })),
        };
        let Handled::Reply(response) = session.handle(ADMIN, false, query) else {
            panic!("a query never parks");
        };
        let Some(response::Response::Query(answer)) = response.response else {
            panic!("query was refused: {:?}", response.error);
        };
        answer.results.into_iter().next().expect("one answer")
    }

    fn taunt_action(action_id: u32, number: u32) -> proto::Action {
        proto::Action {
            action_id,
            camera_revision: 0,
            action: Some(proto::action::Action::Taunt(proto::ActionTaunt { number })),
        }
    }

    /// `abilities{unit}` end to end (RFC 0002 section 15, protocol 0.16): the
    /// seat's own unit answers its command rows, while a foreign unit, a unit
    /// the seat cannot read and a tag no unit holds answer the same `Unknown`
    /// the other object queries give. The question writes nothing.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn abilities_query_answers_a_seat_unit_and_refuses_foreign_or_hidden_ones() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 5);
            step(&mut session, 2);
            let raw = observe(&mut session).observation.unwrap().raw_data.unwrap();
            let mcv = raw
                .units
                .iter()
                .find(|unit| unit.owner == seat && unit.unit_type.ends_with("MCV"))
                .expect("the seat's MCV");
            let cell = mcv.cell.expect("the MCV's cell");
            let enemy = 1 - seat;
            // The seat's own visibility image: explored or shrouded cells away
            // from the opening are where an enemy the seat cannot read stands.
            let visibility = raw
                .map_state
                .as_ref()
                .and_then(|state| state.visibility.as_ref())
                .expect("the seat's visibility image");
            let size = visibility.size.as_ref().expect("the image's size");
            let width = size.x as usize;
            // Cells the seat does not see now, nearest first but outside the
            // opening's sight: land around a base takes an object.
            let mut hidden_cells: Vec<(i64, proto::CellPoint)> = (0..size.y as usize)
                .flat_map(|y| (0..width).map(move |x| (x, y)))
                .filter(|&(x, y)| visibility.data.get(y * width + x).is_some_and(|&seen| seen != 2))
                .map(|(x, y)| {
                    let distance = (x as i64 - i64::from(cell.x)).abs()
                        + (y as i64 - i64::from(cell.y)).abs();
                    (
                        distance,
                        proto::CellPoint {
                            x: x as u32,
                            y: y as u32,
                        },
                    )
                })
                .filter(|(distance, _)| (9..=24).contains(distance))
                .collect();
            hidden_cells.sort_by_key(|(distance, _)| *distance);
            let hidden_cells: Vec<proto::CellPoint> = hidden_cells
                .into_iter()
                .take(24)
                .map(|(_, cell)| cell)
                .collect();
            assert!(
                !hidden_cells.is_empty(),
                "the map is shrouded away from the opening"
            );
            let create = |kind: &str, player_id: u32, cell: proto::CellPoint| {
                proto::DebugCommand {
                    command: Some(proto::debug_command::Command::CreateUnit(
                        proto::DebugCreateUnit {
                            r#type: kind.to_owned(),
                            player_id,
                            cell: Some(cell),
                            count: 1,
                        },
                    )),
                }
            };
            let mut debug = vec![
                create(
                    "DOG",
                    seat,
                    proto::CellPoint {
                        x: cell.x + 3,
                        y: cell.y,
                    },
                ),
                create(
                    "E1",
                    enemy,
                    proto::CellPoint {
                        x: cell.x + 5,
                        y: cell.y,
                    },
                ),
            ];
            debug.extend(hidden_cells.iter().map(|&at| create("E1", enemy, at)));
            let response = send(
                &mut session,
                true,
                request::Request::Debug(proto::RequestDebug { debug }),
            );
            let Some(response::Response::Debug(debug)) = response.response else {
                panic!("debug was refused: {:?}", response.error);
            };
            let applied = |index: usize| match &debug.result[index].result {
                Some(proto::debug_result::Result::Applied(applied)) => applied,
                other => panic!("debug command {index}: {other:?}"),
            };
            assert_eq!(applied(0).refused, 0, "the seat's DOG spawns");
            assert_eq!(applied(1).refused, 0, "the enemy in sight spawns");
            let dog = applied(0).created[0];
            let visible_enemy = applied(1).created[0];
            let hidden_enemy = (2..debug.result.len())
                .find_map(|index| applied(index).created.first().copied())
                .unwrap_or_else(|| {
                    let refused: Vec<_> = (2..debug.result.len())
                        .map(|index| {
                            (
                                hidden_cells[index - 2],
                                applied(index).refused,
                                applied(index).created.clone(),
                            )
                        })
                        .collect();
                    panic!("an enemy spawns out of sight: {refused:?}")
                });
            step(&mut session, 2);
            let raw = observe(&mut session).observation.unwrap().raw_data.unwrap();
            assert!(raw.units.iter().any(|unit| unit.tag == dog));
            assert!(raw.units.iter().any(|unit| unit.tag == visible_enemy));
            assert!(
                raw.units.iter().all(|unit| unit.tag != hidden_enemy),
                "the out-of-sight enemy is not read"
            );
            let before = state_hash(&mut session);
            let answer = abilities_query(&mut session, dog);
            let Some(proto::query_result::Result::Abilities(own)) = answer.result else {
                panic!("the seat's own unit answers: {answer:?}");
            };
            assert_eq!(own.unit_tag, dog);
            assert_eq!(own.unit_type, "DOG");
            let rows: Vec<u32> = own.abilities.iter().map(|ability| ability.command).collect();
            assert!(
                rows.windows(2).all(|pair| pair[0] < pair[1]),
                "command-table row order: {rows:?}"
            );
            let move_row = own
                .abilities
                .iter()
                .find(|ability| ability.command == 0)
                .expect("a mobile unit's Move");
            assert_eq!(move_row.name, "Move");
            assert!(move_row.needs_point);
            let stop_row = own
                .abilities
                .iter()
                .find(|ability| ability.command == 2)
                .expect("every unit's Stop");
            assert!(!stop_row.needs_point);
            for tag in [visible_enemy, hidden_enemy, u64::MAX] {
                let answer = abilities_query(&mut session, tag);
                match answer.result {
                    Some(proto::query_result::Result::Unknown(reason)) => {
                        assert_eq!(reason, "object not readable", "tag {tag}")
                    }
                    other => panic!("tag {tag} answered {other:?}"),
                }
            }
            assert_eq!(state_hash(&mut session), before, "the query wrote nothing");
        });
    }

    /// `Observation.abilities` (RFC 0002 section 10, protocol 0.16) is the
    /// union over the seat's current selection: each selected unit's
    /// `abilities{unit}` rows with duplicates by command removed, in
    /// command-table row order.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn observation_abilities_is_the_selections_union() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 6);
            step(&mut session, 2);
            let raw = observe(&mut session).observation.unwrap().raw_data.unwrap();
            let mcv = raw
                .units
                .iter()
                .find(|unit| unit.owner == seat && unit.unit_type.ends_with("MCV"))
                .expect("the seat's MCV");
            let cell = mcv.cell.expect("the MCV's cell");
            let create = |kind: &str, cell: proto::CellPoint| proto::DebugCommand {
                command: Some(proto::debug_command::Command::CreateUnit(
                    proto::DebugCreateUnit {
                        r#type: kind.to_owned(),
                        player_id: seat,
                        cell: Some(cell),
                        count: 1,
                    },
                )),
            };
            let response = send(
                &mut session,
                true,
                request::Request::Debug(proto::RequestDebug {
                    debug: vec![
                        create(
                            "DOG",
                            proto::CellPoint {
                                x: cell.x + 3,
                                y: cell.y,
                            },
                        ),
                        create(
                            "ENGINEER",
                            proto::CellPoint {
                                x: cell.x,
                                y: cell.y + 3,
                            },
                        ),
                    ],
                }),
            );
            let Some(response::Response::Debug(debug)) = response.response else {
                panic!("debug was refused: {:?}", response.error);
            };
            let created = |index: usize| match &debug.result[index].result {
                Some(proto::debug_result::Result::Applied(applied)) => {
                    assert_eq!(applied.refused, 0);
                    applied.created[0]
                }
                other => panic!("debug command {index}: {other:?}"),
            };
            let (dog, engineer) = (created(0), created(1));
            step(&mut session, 2);
            let selection = proto::Request {
                id: 27,
                request: Some(request::Request::Action(proto::RequestAction {
                    actions: vec![proto::Action {
                        action_id: 1,
                        camera_revision: 0,
                        action: Some(proto::action::Action::Selection(proto::ActionSelection {
                            kind: proto::action_selection::Kind::Tags as i32,
                            unit_tags: vec![mcv.tag, dog, engineer],
                            additive: false,
                            group: 0,
                        })),
                    }],
                })),
            };
            let Handled::Reply(response) = session.handle(ADMIN, false, selection) else {
                panic!("a selection action does not park");
            };
            let Some(response::Response::Action(answer)) = response.response else {
                panic!("selection was refused: {:?}", response.error);
            };
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess,
                "{}",
                answer.result[0].details
            );
            step(&mut session, 1);
            let observation = observe(&mut session).observation.unwrap();
            let actual: Vec<(u32, String, bool)> = observation
                .abilities
                .iter()
                .map(|ability| (ability.command, ability.name.clone(), ability.needs_point))
                .collect();
            let mut expected = Vec::new();
            for tag in [mcv.tag, dog, engineer] {
                let answer = abilities_query(&mut session, tag);
                let Some(proto::query_result::Result::Abilities(unit)) = answer.result else {
                    panic!("unit {tag} answers: {answer:?}");
                };
                expected.extend(
                    unit.abilities
                        .into_iter()
                        .map(|ability| (ability.command, ability.name, ability.needs_point)),
                );
            }
            expected.sort_by_key(|ability| ability.0);
            expected.dedup_by_key(|ability| ability.0);
            assert_eq!(actual, expected);
            assert!(
                actual.iter().any(|ability| ability.0 == 17),
                "the engineer's CaptureBuilding: {actual:?}"
            );
            assert!(
                actual.iter().any(|ability| ability.0 == 6),
                "the MCV's DeployMcv: {actual:?}"
            );
        });
    }

    /// `ActionTaunt` (protocol 0.16): a taunt is a network message. Every
    /// seat's and the observer's observation carries it, the sender's own
    /// connection included, and the match's state, command ledger and frame
    /// ingress never see it.
    #[test]
    #[ignore = "requires the retail install: a lockstep match and an observer"]
    fn a_taunt_reaches_every_connection_but_never_enters_the_match() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 41, 0, None);
            let (first, _second) = join_two(&mut session, &created);
            join_observer(&mut session, OBSERVER, &created.observer_token);
            let before = state_hash(&mut session);
            let answer = action_on(&mut session, SEAT_A, taunt_action(1, 3));
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess,
                "{}",
                answer.result[0].details
            );
            let taunt = vec![proto::TauntMessage {
                player_id: first,
                number: 3,
            }];
            assert_eq!(observe_on(&mut session, SEAT_B).taunt, taunt);
            assert_eq!(
                observe_on(&mut session, SEAT_A).taunt,
                taunt,
                "the sender's own connection reads it too"
            );
            assert_eq!(
                observe_on(&mut session, OBSERVER).taunt.len(),
                1,
                "the observer reads every taunt"
            );
            assert_eq!(state_hash(&mut session), before, "a taunt is not a command");
            let seat = &session.game.as_ref().unwrap().seats[0];
            assert_eq!(seat.book.ledger.staged_command_count(), 0);
            assert!(seat.book.pending_frame_ingress.is_empty());
            // `TauntCommandClass::Execute 0x00536350`: one taunt every 5000 ms.
            let refused = action_on(&mut session, SEAT_A, taunt_action(2, 4));
            assert_eq!(
                refused.result[0].code(),
                proto::ActionResultCode::ActionResultRateLimited
            );
            assert!(
                observe_on(&mut session, SEAT_B).taunt.is_empty(),
                "a refused taunt is delivered to nobody"
            );
        });
    }

    /// `MODE_BEACON` is the PlaceBeacon key: refused single-player, and a
    /// lockstep entry clears only the seat's own selection and commits no
    /// command.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn a_beacon_needs_a_network_match_and_clears_only_the_seats_selection() {
        on_game_stack(|| {
            let mut offline = session(&retail_dir());
            let seat = start(&mut offline, 7);
            let mcv = seat_mcv(&observe(&mut offline), seat);
            select_on(&mut offline, ADMIN, 1, mcv);
            let answer = action_on(&mut offline, ADMIN, beacon_action(2));
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultNotPermitted
            );
            assert_eq!(
                offline.game.as_ref().unwrap().seats[0]
                    .book
                    .selection
                    .ordered(),
                &[mcv],
                "a refused key leaves the selection"
            );

            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 8, 0, None);
            let (first, _second) = join_two(&mut session, &created);
            let mcv = seat_mcv(&observe_on(&mut session, SEAT_A), first);
            select_on(&mut session, SEAT_A, 3, mcv);
            let before = state_hash(&mut session);
            let answer = action_on(&mut session, SEAT_A, beacon_action(4));
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess,
                "{}",
                answer.result[0].details
            );
            let game = session.game.as_ref().unwrap();
            assert!(game.seats[0].book.selection.ordered().is_empty());
            assert!(game.seats[1].book.selection.ordered().is_empty());
            assert_eq!(game.seats[0].book.ledger.staged_command_count(), 0);
            assert!(game.seats[0].book.pending_frame_ingress.is_empty());
            assert_eq!(state_hash(&mut session), before, "the entry is not a command");
        });
    }

    /// Two taunts in one batch cannot both pass the five-second window: the
    /// batch's provisional timestamp advances, so only one is delivered.
    #[test]
    #[ignore = "requires the retail install: a lockstep match and an observer"]
    fn a_taunt_batch_delivers_at_most_one() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 42, 0, None);
            let (first, _second) = join_two(&mut session, &created);
            join_observer(&mut session, OBSERVER, &created.observer_token);
            let request = proto::Request {
                id: 28,
                request: Some(request::Request::Action(proto::RequestAction {
                    actions: vec![taunt_action(1, 3), taunt_action(2, 4)],
                })),
            };
            let Handled::Reply(response) = session.handle(SEAT_A, false, request) else {
                panic!("action never parks");
            };
            let Some(response::Response::Action(answer)) = response.response else {
                panic!("action was answered with {:?}", response.response);
            };
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess
            );
            assert_eq!(
                answer.result[1].code(),
                proto::ActionResultCode::ActionResultRateLimited
            );
            assert_eq!(
                observe_on(&mut session, SEAT_B).taunt,
                vec![proto::TauntMessage {
                    player_id: first,
                    number: 3,
                }]
            );
            assert_eq!(observe_on(&mut session, OBSERVER).taunt.len(), 1);
        });
    }

    /// The seat's four `View1..4` slots start on the opening view, as the
    /// scenario reader fills them.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn a_seat_starts_with_its_bookmarks_on_the_opening_view() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            start(&mut session, 9);
            let game = session.game.as_ref().unwrap();
            let sim = game.scenario.sim();
            let house = sim.houses().order()[0];
            let camera = &game.seats[0].book.camera;
            let expected = vera20k_core::sim::seat_camera::opening_view(sim, house)
                .map(|(_, cell)| cell)
                .or_else(|| camera.centre_cell(sim))
                .expect("the opening view has a cell");
            for slot in 0..4 {
                assert_eq!(camera.bookmark(slot), Some(expected), "slot {slot}");
            }
        });
    }

    /// AutoLoad reads candidate targets through the seat's own boundary: a
    /// building the seat cannot see is never targeted. gamemd has no Ctrl+D
    /// (VERA convenience action); the windowed client keeps its single-player
    /// search, and this is the deliberate API anti-maphack difference.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn auto_load_never_targets_a_building_the_seat_cannot_see() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 11);
            step(&mut session, 2);
            let raw = observe(&mut session).observation.unwrap().raw_data.unwrap();
            let mcv = raw
                .units
                .iter()
                .find(|unit| unit.owner == seat && unit.unit_type.ends_with("MCV"))
                .expect("the seat's MCV");
            let cell = mcv.cell.expect("the MCV's cell");
            let enemy = 1 - seat;
            let create = |kind: &str, player_id: u32, at: proto::CellPoint| {
                proto::DebugCommand {
                    command: Some(proto::debug_command::Command::CreateUnit(
                        proto::DebugCreateUnit {
                            r#type: kind.to_owned(),
                            player_id,
                            cell: Some(at),
                            count: 1,
                        },
                    )),
                }
            };
            // An Ivan a few cells from the MCV, clear of its owner's sight.
            let ivan_cell = proto::CellPoint {
                x: cell.x + 5,
                y: cell.y,
            };
            let response = send(
                &mut session,
                true,
                request::Request::Debug(proto::RequestDebug {
                    debug: vec![create("IVAN", seat, ivan_cell)],
                }),
            );
            let Some(response::Response::Debug(debug)) = response.response else {
                panic!("debug was refused: {:?}", response.error);
            };
            let Some(proto::debug_result::Result::Applied(applied)) =
                &debug.result[0].result
            else {
                panic!("the Ivan command: {:?}", debug.result[0]);
            };
            assert_eq!(applied.refused, 0, "the Ivan spawns");
            let ivan = applied.created[0];
            step(&mut session, 2);
            let raw = observe(&mut session).observation.unwrap().raw_data.unwrap();
            let ivan_cell = raw
                .units
                .iter()
                .find(|unit| unit.tag == ivan)
                .and_then(|unit| unit.cell)
                .expect("the Ivan is in sight");
            // An enemy power plant inside the Ivan's ten-cell search but
            // past the seat's sight (the MCV is five cells behind it).
            let mut debug = Vec::new();
            for (dx, dy) in [(7i32, 0i32), (8, 0), (0, 8), (7, 3), (-8, 0), (0, -8)] {
                let (Some(x), Some(y)) = (
                    ivan_cell.x.checked_add_signed(dx),
                    ivan_cell.y.checked_add_signed(dy),
                ) else {
                    continue;
                };
                debug.push(create(
                    "GAPOWR",
                    enemy,
                    proto::CellPoint { x, y },
                ));
            }
            let response = send(
                &mut session,
                true,
                request::Request::Debug(proto::RequestDebug { debug }),
            );
            let Some(response::Response::Debug(debug)) = response.response else {
                panic!("debug was refused: {:?}", response.error);
            };
            step(&mut session, 2);
            let raw = observe(&mut session).observation.unwrap().raw_data.unwrap();
            let hidden = debug
                .result
                .iter()
                .filter_map(|result| match &result.result {
                    Some(proto::debug_result::Result::Applied(applied)) => {
                        applied.created.first().copied()
                    }
                    _ => None,
                })
                .find(|tag| raw.units.iter().all(|unit| unit.tag != *tag))
                .expect("a planted target stays out of sight");
            assert!(
                raw.units.iter().all(|unit| unit.tag != hidden),
                "the target building is hidden"
            );
            // Remove every planted target the seat can see, so the only
            // candidate left in the Ivan's search is the hidden one.
            let visible: Vec<u64> = debug
                .result
                .iter()
                .filter_map(|result| match &result.result {
                    Some(proto::debug_result::Result::Applied(applied)) => {
                        applied.created.first().copied()
                    }
                    _ => None,
                })
                .filter(|tag| raw.units.iter().any(|unit| unit.tag == *tag))
                .collect();
            if !visible.is_empty() {
                send(
                    &mut session,
                    true,
                    request::Request::Debug(proto::RequestDebug {
                        debug: vec![proto::DebugCommand {
                            command: Some(proto::debug_command::Command::KillUnit(
                                proto::DebugKillUnit { tags: visible },
                            )),
                        }],
                    }),
                );
                step(&mut session, 1);
            }
            select_on(&mut session, ADMIN, 1, ivan);
            // The offline Select is a staged command until its frame runs.
            step(&mut session, 1);
            let answer = action_on(&mut session, ADMIN, auto_load_action(2));
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess,
                "{}",
                answer.result[0].details
            );
            assert_eq!(
                session.game.as_ref().unwrap().seats[0]
                    .book
                    .ledger
                    .staged_command_count(),
                0,
                "a hidden target is never ordered"
            );
        });
    }

    fn auto_load_action(action_id: u32) -> proto::Action {
        proto::Action {
            action_id,
            camera_revision: 0,
            action: Some(proto::action::Action::AutoLoad(proto::ActionAutoLoad {})),
        }
    }

    /// A lockstep match on a four-start map: seats A and B on team A against
    /// one computer. Seat A's player id, its screen centre and an action
    /// builder aimed with its camera's revision.
    fn allied_beacon_match(
        session: &mut Session,
    ) -> (
        u32,
        proto::SpatialPoint,
        impl Fn(u32, proto::action::Action) -> proto::Action + use<>,
    ) {
        let request::Request::CreateGame(mut create) = lockstep(12, 0, None) else {
            unreachable!("lockstep builds a create_game request");
        };
        create.map = Some(request_create_game::Map::InstalledMap(
            "XMP03T4.MAP".to_owned(),
        ));
        create.player_setup = vec![
            PlayerSetup {
                team: Some(0),
                ..participant()
            },
            PlayerSetup {
                team: Some(0),
                ..participant()
            },
            PlayerSetup {
                r#type: PlayerType::Computer as i32,
                team: Some(1),
                difficulty: proto::Difficulty::Easy as i32,
                ..Default::default()
            },
        ];
        let Some(response::Response::CreateGame(created)) =
            send(session, true, request::Request::CreateGame(create)).response
        else {
            panic!("create_game was refused");
        };
        assert_eq!(created.error_details, "");
        let (first, _second) = join_two(session, &created);
        let camera = observe_on(session, SEAT_A)
            .observation
            .and_then(|observation| observation.raw_data)
            .and_then(|raw| raw.player)
            .and_then(|player| player.camera)
            .expect("the seat's camera");
        let point = proto::SpatialPoint {
            x: camera.screen_width / 2,
            y: camera.screen_height / 2,
        };
        let revision = camera.revision;
        (first, point, move |action_id, action| proto::Action {
            action_id,
            camera_revision: revision,
            action: Some(action),
        })
    }

    /// A lockstep seat's beacon (protocol 0.22): beacon mode and an empty
    /// selection's release place it at the clicked cell and leave the mode;
    /// the record reaches the allied seat's own manager, which raises radar
    /// event 0xB as `EVA_BeaconDetected`; the placer hears
    /// `EVA_BeaconPlaced`. An empty selection's click over it selects it, and
    /// the Delete key removes it from both seats. All of it is out of band:
    /// no command, no state change.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn a_seats_beacon_reaches_its_allys_manager_out_of_band() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let (first, point, spatial) = allied_beacon_match(&mut session);
            let raw = |observation: &proto::ResponseObservation| {
                observation
                    .observation
                    .as_ref()
                    .and_then(|observation| observation.raw_data.clone())
                    .expect("the seat's raw data")
            };
            let before = state_hash(&mut session);
            let answer = action_on(&mut session, SEAT_A, beacon_action(1));
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess,
                "{}",
                answer.result[0].details
            );
            let answer = action_on(
                &mut session,
                SEAT_A,
                spatial(
                    2,
                    proto::action::Action::SpatialOrder(proto::ActionSpatialOrder {
                        point: Some(point.clone()),
                        ..Default::default()
                    }),
                ),
            );
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess,
                "{}",
                answer.result[0].details
            );
            let game = session.game.as_ref().unwrap();
            assert!(
                !game.seats[0].book.order_modes.beacon(),
                "the release leaves the mode"
            );
            assert_eq!(game.seats[0].book.ledger.staged_command_count(), 0);
            let beacon_alerts = |raw: &proto::ObservationRaw| -> Vec<String> {
                raw.alerts
                    .iter()
                    .filter(|alert| alert.kind == proto::AlertKind::Beacon as i32)
                    .map(|alert| alert.eva.clone())
                    .collect()
            };
            let placer = raw(&observe_on(&mut session, SEAT_A));
            assert_eq!(beacon_alerts(&placer), ["EVA_BeaconPlaced"]);
            assert_eq!(placer.beacons.len(), 1, "{:?}", placer.beacons);
            let beacon = placer.beacons[0].clone();
            assert_eq!(
                (beacon.player_id, beacon.slot, beacon.selected),
                (first, 0, false)
            );
            let ally = raw(&observe_on(&mut session, SEAT_B));
            assert_eq!(beacon_alerts(&ally), ["EVA_BeaconDetected"]);
            assert_eq!(ally.beacons, vec![beacon.clone()], "the ally's own manager");
            assert_eq!(
                ally.alerts
                    .iter()
                    .find(|alert| alert.kind == proto::AlertKind::Beacon as i32)
                    .and_then(|alert| alert.cell.clone()),
                beacon.cell,
                "radar event 0xB at the beacon's cell"
            );

            // An empty selection's click over the beacon selects it.
            let answer = action_on(
                &mut session,
                SEAT_A,
                spatial(
                    3,
                    proto::action::Action::SelectPoint(proto::ActionSelectPoint {
                        point: Some(point.clone()),
                        mode: proto::action_select_point::Mode::Select as i32,
                    }),
                ),
            );
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess
            );
            let placer = raw(&observe_on(&mut session, SEAT_A));
            assert!(placer.beacons[0].selected, "SelectBeacon at the click");
            assert!(!raw(&observe_on(&mut session, SEAT_B)).beacons[0].selected);

            // Unselect_All's tail clears it: selecting the MCV drops it, and
            // after the right click's Unselect_All the click selects it again.
            let select_beacon = proto::action::Action::SelectPoint(proto::ActionSelectPoint {
                point: Some(point.clone()),
                mode: proto::action_select_point::Mode::Select as i32,
            });
            let mcv = seat_mcv(&observe_on(&mut session, SEAT_A), first);
            select_on(&mut session, SEAT_A, 5, mcv);
            assert!(!raw(&observe_on(&mut session, SEAT_A)).beacons[0].selected);
            for action in [
                spatial(
                    6,
                    proto::action::Action::RightClick(proto::ActionRightClick {}),
                ),
                spatial(7, select_beacon),
            ] {
                let answer = action_on(&mut session, SEAT_A, action);
                assert_eq!(
                    answer.result[0].code(),
                    proto::ActionResultCode::ActionResultSuccess
                );
            }
            assert!(raw(&observe_on(&mut session, SEAT_A)).beacons[0].selected);

            // The Delete key removes the seat's selected beacon everywhere.
            let answer = action_on(
                &mut session,
                SEAT_A,
                spatial(
                    4,
                    proto::action::Action::DeleteMarked(proto::ActionDeleteMarked {}),
                ),
            );
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess
            );
            assert!(raw(&observe_on(&mut session, SEAT_A)).beacons.is_empty());
            assert!(raw(&observe_on(&mut session, SEAT_B)).beacons.is_empty());
            let game = session.game.as_ref().unwrap();
            assert_eq!(game.seats[0].book.ledger.staged_command_count(), 0);
            assert_eq!(state_hash(&mut session), before, "beacons are out of band");
        });
    }

    /// MPlayer_Defeated's local branch: a seat whose house is out deletes its
    /// own beacons, by slot so no record is sent, and leaves beacon mode. Its
    /// ally keeps the record, which VisibleToPlayer hides now its house is
    /// defeated.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn a_defeated_seat_drops_its_beacons_and_leaves_beacon_mode() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let (_first, point, spatial) = allied_beacon_match(&mut session);
            let place = spatial(
                2,
                proto::action::Action::SpatialOrder(proto::ActionSpatialOrder {
                    point: Some(point),
                    ..Default::default()
                }),
            );
            for action in [beacon_action(1), place, beacon_action(3)] {
                let answer = action_on(&mut session, SEAT_A, action);
                assert_eq!(
                    answer.result[0].code(),
                    proto::ActionResultCode::ActionResultSuccess,
                    "{}",
                    answer.result[0].details
                );
            }
            let resign = proto::Action {
                action_id: 4,
                camera_revision: 0,
                action: Some(proto::action::Action::Resign(proto::ActionResign {})),
            };
            action_on(&mut session, SEAT_A, resign);
            let game = session.game.as_ref().unwrap();
            assert!(game.seats[0].book.order_modes.beacon());
            assert_eq!(game.seats[1].book.beacons.store.iter().count(), 1);
            for _ in 0..20 {
                step_both(&mut session, 5);
                if session.game.as_ref().unwrap().house_defeated(0) {
                    break;
                }
            }
            assert!(
                session.game.as_ref().unwrap().house_defeated(0),
                "seat A resigned"
            );
            let game = session.game.as_ref().unwrap();
            assert!(
                game.seats[0].book.beacons.store.iter().next().is_none(),
                "DeleteAllBeacons for the defeated seat"
            );
            assert!(!game.seats[0].book.order_modes.beacon(), "beacon mode off");
            assert_eq!(
                game.seats[1].book.beacons.store.iter().count(),
                1,
                "nothing is sent"
            );
            let ally = observe_on(&mut session, SEAT_B)
                .observation
                .and_then(|observation| observation.raw_data)
                .expect("the ally's raw data");
            assert!(
                ally.beacons.is_empty(),
                "a defeated house's beacon is hidden"
            );
        });
    }

    /// VERA's ferry for an API seat (protocol 0.24): with a transport
    /// selected and `MODE_FERRY` armed, a click with `MODE_FERRY_WAYPOINT`
    /// held adds a waypoint, then the spatial order is the drop click and
    /// the route is observed; the seat's frames then send its orders (the
    /// infantry at rest in the pick-up circle is told aboard), and a Stop
    /// order ends the route.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn a_seats_ferry_route_boards_its_infantry_from_its_frames() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 3);
            step(&mut session, 1);
            let mcv = seat_mcv(&observe(&mut session), seat);
            let (transport, gi, drop) = {
                let game = session.game.as_mut().unwrap();
                let owner = game
                    .scenario
                    .sim()
                    .interner()
                    .resolve(game.seats[0].house)
                    .to_owned();
                let entity = game.scenario.sim().entities().get(mcv).unwrap();
                let (mx, my) = (entity.position.rx(), entity.position.ry());
                let runtime = &mut game.scenario.runtime;
                let rules = &runtime.resources.rules;
                let transport = runtime
                    .simulation
                    .spawn_object("BFRT", &owner, mx + 2, my, 0, rules)
                    .expect("a transport");
                let gi = runtime
                    .simulation
                    .spawn_object("E1", &owner, mx + 3, my + 1, 0, rules)
                    .expect("an infantry");
                (transport, gi, (mx + 14, my))
            };
            step(&mut session, 1);
            let camera = |session: &mut Session| {
                observe(session)
                    .observation
                    .and_then(|observation| observation.raw_data)
                    .and_then(|raw| raw.player)
                    .and_then(|player| player.camera)
                    .expect("the seat's camera")
            };
            let send = |session: &mut Session, action_id: u32, revision: u64, action| {
                let answer = action_on(
                    session,
                    ADMIN,
                    proto::Action {
                        action_id,
                        camera_revision: revision,
                        action: Some(action),
                    },
                );
                assert_eq!(
                    answer.result[0].code(),
                    proto::ActionResultCode::ActionResultSuccess,
                    "{}",
                    answer.result[0].details
                );
            };
            select_on(&mut session, ADMIN, 1, transport);
            send(
                &mut session,
                2,
                0,
                proto::action::Action::CameraMove(proto::ActionCameraMove {
                    target: Some(proto::action_camera_move::Target::Center(proto::Point {
                        x: i32::from(drop.0) * 256 + 128,
                        y: i32::from(drop.1) * 256 + 128,
                        z: 0,
                    })),
                }),
            );
            send(
                &mut session,
                3,
                0,
                proto::action::Action::UiMode(proto::ActionUiMode {
                    mode: proto::action_ui_mode::Mode::Ferry as i32,
                    on: true,
                }),
            );
            let view = camera(&mut session);
            let centre = proto::action::Action::SpatialOrder(proto::ActionSpatialOrder {
                point: Some(proto::SpatialPoint {
                    x: view.screen_width / 2,
                    y: view.screen_height / 2,
                }),
                ..Default::default()
            });
            // With the waypoint key held the click is a waypoint, and the
            // drop click stays armed.
            let waypoint_key = |on| {
                proto::action::Action::UiMode(proto::ActionUiMode {
                    mode: proto::action_ui_mode::Mode::FerryWaypoint as i32,
                    on,
                })
            };
            send(&mut session, 6, 0, waypoint_key(true));
            send(&mut session, 7, view.revision, centre.clone());
            send(&mut session, 8, 0, waypoint_key(false));
            {
                let modes = &session.game.as_ref().unwrap().seats[0].book.input_modes;
                assert!(modes.ferry(), "a waypoint click keeps the drop click armed");
                assert_eq!(modes.ferry_via().len(), 1, "the waypoint is kept");
            }
            send(
                &mut session,
                4,
                view.revision,
                proto::action::Action::SpatialOrder(proto::ActionSpatialOrder {
                    point: Some(proto::SpatialPoint {
                        x: view.screen_width / 2,
                        y: view.screen_height / 2,
                    }),
                    ..Default::default()
                }),
            );
            let routes = |session: &mut Session| {
                observe(session)
                    .observation
                    .and_then(|observation| observation.raw_data)
                    .map(|raw| raw.ferry_routes)
                    .unwrap_or_default()
            };
            let given = routes(&mut session);
            assert_eq!(given.len(), 1, "the drop click gives the route");
            assert_eq!(given[0].transport_tag, transport);
            assert_eq!(given[0].leg(), proto::ferry_route::Leg::Loading);
            assert_eq!(given[0].via.len(), 1, "the route passes the waypoint");
            assert!(
                !session.game.as_ref().unwrap().seats[0]
                    .book
                    .input_modes
                    .ferry(),
                "the drop click disarms the key"
            );
            let boarding = |session: &Session| {
                let sim = session.game.as_ref().unwrap().scenario.sim();
                sim.entities().get(gi).is_some_and(|entity| {
                    entity.passenger_role().is_inside_transport()
                        || entity.mission.current().known()
                            == Some(vera20k_core::sim::mission::MissionType::Enter)
                })
            };
            assert!(!boarding(&session));
            step(&mut session, 20);
            assert!(boarding(&session), "the route's look tells the GI aboard");
            send(
                &mut session,
                5,
                0,
                proto::action::Action::Order(proto::ActionRawOrder {
                    command: 2,
                    unit_tags: vec![transport],
                    target: None,
                    value: None,
                }),
            );
            assert!(routes(&mut session).is_empty(), "Stop ends the route");
            // Stop, the key again and a drop click in one batch: the Stop ends
            // the old route where it stands, and the click gives a new one.
            let batch = proto::Request {
                id: 32,
                request: Some(request::Request::Action(proto::RequestAction {
                    actions: vec![
                        proto::Action {
                            action_id: 9,
                            camera_revision: 0,
                            action: Some(proto::action::Action::Order(proto::ActionRawOrder {
                                command: 2,
                                unit_tags: vec![transport],
                                target: None,
                                value: None,
                            })),
                        },
                        proto::Action {
                            action_id: 10,
                            camera_revision: 0,
                            action: Some(proto::action::Action::UiMode(proto::ActionUiMode {
                                mode: proto::action_ui_mode::Mode::Ferry as i32,
                                on: true,
                            })),
                        },
                        proto::Action {
                            action_id: 11,
                            camera_revision: view.revision,
                            action: Some(centre.clone()),
                        },
                    ],
                })),
            };
            let Handled::Reply(response) = session.handle(ADMIN, false, batch) else {
                panic!("an action batch does not park");
            };
            let Some(response::Response::Action(answer)) = response.response else {
                panic!("no action answer");
            };
            assert!(
                answer
                    .result
                    .iter()
                    .all(|result| result.code() == proto::ActionResultCode::ActionResultSuccess),
                "{:?}",
                answer.result
            );
            assert_eq!(
                routes(&mut session).len(),
                1,
                "the later drop click's route stays"
            );
        });
    }

    /// VERA's guard zone for an offline seat (protocol 0.25): the zone click
    /// gives the zone, whose own first look does not end it; a Stop ends it;
    /// a Stop, the key again and a zone click in one batch end the old zone
    /// where the Stop stands and keep the new one.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn a_seats_guard_zone_ends_at_its_manual_order_in_the_batch() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 3);
            step(&mut session, 1);
            let mcv = seat_mcv(&observe(&mut session), seat);
            let (tank, zone_cell) = {
                let game = session.game.as_mut().unwrap();
                let owner = game
                    .scenario
                    .sim()
                    .interner()
                    .resolve(game.seats[0].house)
                    .to_owned();
                let entity = game.scenario.sim().entities().get(mcv).unwrap();
                let (mx, my) = (entity.position.rx(), entity.position.ry());
                let runtime = &mut game.scenario.runtime;
                let rules = &runtime.resources.rules;
                let tank = runtime
                    .simulation
                    .spawn_object("E1", &owner, mx + 2, my, 0, rules)
                    .expect("an armed unit");
                (tank, (mx + 6, my))
            };
            step(&mut session, 1);
            select_on(&mut session, ADMIN, 1, tank);
            let batch = |session: &mut Session, actions: Vec<proto::Action>| {
                let request = proto::Request {
                    id: 33,
                    request: Some(request::Request::Action(proto::RequestAction { actions })),
                };
                let Handled::Reply(response) = session.handle(ADMIN, false, request) else {
                    panic!("an action batch does not park");
                };
                let Some(response::Response::Action(answer)) = response.response else {
                    panic!("no action answer");
                };
                assert!(
                    answer.result.iter().all(|result| {
                        result.code() == proto::ActionResultCode::ActionResultSuccess
                    }),
                    "{:?}",
                    answer.result
                );
            };
            let action = |action_id: u32, revision: u64, action| proto::Action {
                action_id,
                camera_revision: revision,
                action: Some(action),
            };
            batch(
                &mut session,
                vec![action(
                    2,
                    0,
                    proto::action::Action::CameraMove(proto::ActionCameraMove {
                        target: Some(proto::action_camera_move::Target::Center(proto::Point {
                            x: i32::from(zone_cell.0) * 256 + 128,
                            y: i32::from(zone_cell.1) * 256 + 128,
                            z: 0,
                        })),
                    }),
                )],
            );
            let view = observe(&mut session)
                .observation
                .and_then(|observation| observation.raw_data)
                .and_then(|raw| raw.player)
                .and_then(|player| player.camera)
                .expect("the seat's camera");
            let key = |action_id| {
                action(
                    action_id,
                    0,
                    proto::action::Action::UiMode(proto::ActionUiMode {
                        mode: proto::action_ui_mode::Mode::GuardZone as i32,
                        on: true,
                    }),
                )
            };
            let click = |action_id| {
                action(
                    action_id,
                    view.revision,
                    proto::action::Action::SpatialOrder(proto::ActionSpatialOrder {
                        point: Some(proto::SpatialPoint {
                            x: view.screen_width / 2,
                            y: view.screen_height / 2,
                        }),
                        ..Default::default()
                    }),
                )
            };
            let stop = |action_id| {
                action(
                    action_id,
                    0,
                    proto::action::Action::Order(proto::ActionRawOrder {
                        command: 2,
                        unit_tags: vec![tank],
                        target: None,
                        value: None,
                    }),
                )
            };
            let zones = |session: &mut Session| {
                observe(session)
                    .observation
                    .and_then(|observation| observation.raw_data)
                    .map(|raw| raw.guard_zones)
                    .unwrap_or_default()
            };
            batch(&mut session, vec![key(3), click(4)]);
            let given = zones(&mut session);
            assert_eq!(given.len(), 1, "the zone click gives the zone");
            assert_eq!(given[0].tag, tank);
            assert!(
                !session.game.as_ref().unwrap().seats[0]
                    .book
                    .input_modes
                    .guard_zone(),
                "the click disarms the key"
            );
            batch(&mut session, vec![stop(5)]);
            assert!(zones(&mut session).is_empty(), "Stop ends the zone");
            batch(&mut session, vec![stop(6), key(7), click(8)]);
            assert_eq!(
                zones(&mut session).len(),
                1,
                "the zone clicked after the Stop stays"
            );
        });
    }

    /// A lockstep seat's guard zone (protocol 0.25) aims with its own house's
    /// sight. Its zone beside the other seat's base holds that base's MCV and
    /// a later intruder, both under the guard's shroud and seen by the other
    /// house (the session's current house): no look aims at them, neither
    /// the click's own first look nor the seat's frames'. An intruder in the
    /// guard's sight is attacked.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn a_lockstep_seats_guard_zone_aims_with_its_own_sight() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 7, 0, None);
            let (first, second) = join_two(&mut session, &created);
            step_both(&mut session, 1);
            // The seat whose house is not the session's current house guards,
            // so another house's sight would be the current house's.
            let (guard_index, guard_conn, other_conn, other_player) = {
                let game = session.game.as_ref().unwrap();
                let current = game.scenario.sim().session().current_house();
                assert!(current.is_some(), "a lockstep match has a current house");
                if current == Some(game.seats[0].house) {
                    (1, SEAT_B, SEAT_A, first)
                } else {
                    (0, SEAT_A, SEAT_B, second)
                }
            };
            let mcv = seat_mcv(&observe_on(&mut session, other_conn), other_player);
            let spawn = |session: &mut Session, owner: &str, cell: (u16, u16)| {
                let game = session.game.as_mut().unwrap();
                let runtime = &mut game.scenario.runtime;
                runtime
                    .simulation
                    .spawn_object("E1", owner, cell.0, cell.1, 0, &runtime.resources.rules)
                    .expect("an infantry")
            };
            let (guard_owner, other_owner, mcv_cell, sight) = {
                let game = session.game.as_ref().unwrap();
                let sim = game.scenario.sim();
                let entity = sim.entities().get(mcv).unwrap();
                let sight = game
                    .scenario
                    .runtime
                    .resources
                    .rules
                    .object("E1")
                    .map(|object| i64::from(object.sight))
                    .unwrap_or(0);
                (
                    sim.interner()
                        .resolve(game.seats[guard_index].house)
                        .to_owned(),
                    sim.interner().resolve(entity.owner()).to_owned(),
                    (entity.position.rx(), entity.position.ry()),
                    sight,
                )
            };
            // Ten cells out: the MCV is beyond the guard's sight.
            let post = (mcv_cell.0 + 10, mcv_cell.1);
            let guard = spawn(&mut session, &guard_owner, post);
            step_both(&mut session, 1);
            let send = |session: &mut Session, action_id: u32, revision: u64, action| {
                let answer = action_on(
                    session,
                    guard_conn,
                    proto::Action {
                        action_id,
                        camera_revision: revision,
                        action: Some(action),
                    },
                );
                assert_eq!(
                    answer.result[0].code(),
                    proto::ActionResultCode::ActionResultSuccess,
                    "{}",
                    answer.result[0].details
                );
            };
            send(
                &mut session,
                1,
                0,
                proto::action::Action::Selection(proto::ActionSelection {
                    kind: proto::action_selection::Kind::Tags as i32,
                    unit_tags: vec![guard],
                    additive: false,
                    group: 0,
                }),
            );
            // Aimed between the guard and the MCV.
            let aim = (mcv_cell.0 + 5, mcv_cell.1);
            send(
                &mut session,
                2,
                0,
                proto::action::Action::CameraMove(proto::ActionCameraMove {
                    target: Some(proto::action_camera_move::Target::Center(proto::Point {
                        x: i32::from(aim.0) * 256 + 128,
                        y: i32::from(aim.1) * 256 + 128,
                        z: 0,
                    })),
                }),
            );
            send(
                &mut session,
                3,
                0,
                proto::action::Action::UiMode(proto::ActionUiMode {
                    mode: proto::action_ui_mode::Mode::GuardZone as i32,
                    on: true,
                }),
            );
            let view = observe_on(&mut session, guard_conn)
                .observation
                .and_then(|observation| observation.raw_data)
                .and_then(|raw| raw.player)
                .and_then(|player| player.camera)
                .expect("the seat's camera");
            send(
                &mut session,
                4,
                view.revision,
                proto::action::Action::SpatialOrder(proto::ActionSpatialOrder {
                    point: Some(proto::SpatialPoint {
                        x: view.screen_width / 2,
                        y: view.screen_height / 2,
                    }),
                    ..Default::default()
                }),
            );
            let zones = observe_on(&mut session, guard_conn)
                .observation
                .and_then(|observation| observation.raw_data)
                .map(|raw| raw.guard_zones)
                .unwrap_or_default();
            assert_eq!(zones.len(), 1, "the zone click gives the zone");
            assert_eq!(zones[0].tag, guard);
            assert_eq!(zones[0].kind(), proto::guard_zone::Kind::Ground);
            let centre = zones[0].center.clone().expect("the zone's centre");
            let centre = (centre.x as i64, centre.y as i64);
            let distance_sq = |cell: (u16, u16)| {
                (i64::from(cell.0) - centre.0).pow(2) + (i64::from(cell.1) - centre.1).pow(2)
            };
            assert!(distance_sq(mcv_cell) <= 64, "the MCV stands in the zone");
            let attacks = |session: &Session| -> Vec<u64> {
                session.game.as_ref().unwrap().seats[guard_index]
                    .book
                    .ledger
                    .staged_commands()
                    .filter_map(|command| match command {
                        Command::Attack {
                            attacker_id,
                            target_id,
                        } if *attacker_id == guard => Some(*target_id),
                        _ => None,
                    })
                    .collect()
            };
            // The targets aimed at that the guard's house does not see.
            let unseen = |session: &Session| -> Vec<u64> {
                let game = session.game.as_ref().unwrap();
                let sim = game.scenario.sim();
                let house = game.seats[guard_index].house;
                attacks(session)
                    .into_iter()
                    .filter(|&target| {
                        sim.entities().get(target).is_some_and(|entity| {
                            sim.clicked_cell_is_shrouded(
                                house,
                                (entity.position.rx(), entity.position.ry()),
                            ) == Ok(true)
                        })
                    })
                    .collect()
            };
            assert_eq!(
                unseen(&session),
                Vec::<u64>::new(),
                "the first look aims at nothing only the other house sees"
            );
            // A second intruder in the zone, on the MCV's side, out of sight.
            let hidden_cell = (mcv_cell.0 + 2, mcv_cell.1);
            assert!(distance_sq(hidden_cell) <= 64);
            let hidden = spawn(&mut session, &other_owner, hidden_cell);
            for _ in 0..4 {
                step_both(&mut session, 4);
                let aimed = unseen(&session);
                assert_eq!(
                    aimed,
                    Vec::<u64>::new(),
                    "no look aims at an intruder only the other house sees ({mcv}, {hidden})"
                );
            }
            // An intruder beside the guard, in its sight and in the zone.
            let guard_cell = {
                let sim = session.game.as_ref().unwrap().scenario.sim();
                let entity = sim.entities().get(guard).unwrap();
                (entity.position.rx(), entity.position.ry())
            };
            let seen = [(-1i32, 0i32), (0, -1), (-1, -1), (1, 0), (0, 1)]
                .into_iter()
                .map(|(dx, dy)| {
                    (
                        (i32::from(guard_cell.0) + dx) as u16,
                        (i32::from(guard_cell.1) + dy) as u16,
                    )
                })
                .filter(|&cell| distance_sq(cell) <= 64 && sight >= 1)
                .find_map(|cell| {
                    let game = session.game.as_mut().unwrap();
                    let runtime = &mut game.scenario.runtime;
                    runtime.simulation.spawn_object(
                        "E1",
                        &other_owner,
                        cell.0,
                        cell.1,
                        0,
                        &runtime.resources.rules,
                    )
                })
                .expect("an intruder beside the guard");
            let mut attacked = false;
            for _ in 0..4 {
                step_both(&mut session, 4);
                attacked |= attacks(&session).contains(&seen);
            }
            assert!(attacked, "a look attacks the intruder in sight");
        });
    }

    /// A lockstep seat's ferry (protocol 0.24): its frames run the route's
    /// look for its own house, and the orders go out with the seat's next
    /// step as the seat's own interface commands.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn a_lockstep_seats_ferry_orders_go_out_with_its_next_step() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 7, 0, None);
            let (first, _second) = join_two(&mut session, &created);
            step_both(&mut session, 1);
            let mcv = seat_mcv(&observe_on(&mut session, SEAT_A), first);
            let (transport, gi, drop) = {
                let game = session.game.as_mut().unwrap();
                let owner = game
                    .scenario
                    .sim()
                    .interner()
                    .resolve(game.seats[0].house)
                    .to_owned();
                let entity = game.scenario.sim().entities().get(mcv).unwrap();
                let (mx, my) = (entity.position.rx(), entity.position.ry());
                let runtime = &mut game.scenario.runtime;
                let rules = &runtime.resources.rules;
                let transport = runtime
                    .simulation
                    .spawn_object("BFRT", &owner, mx + 2, my, 0, rules)
                    .expect("a transport");
                let gi = runtime
                    .simulation
                    .spawn_object("E1", &owner, mx + 3, my + 1, 0, rules)
                    .expect("an infantry");
                (transport, gi, (mx + 14, my))
            };
            step_both(&mut session, 1);
            let send = |session: &mut Session, action_id: u32, revision: u64, action| {
                let answer = action_on(
                    session,
                    SEAT_A,
                    proto::Action {
                        action_id,
                        camera_revision: revision,
                        action: Some(action),
                    },
                );
                assert_eq!(
                    answer.result[0].code(),
                    proto::ActionResultCode::ActionResultSuccess,
                    "{}",
                    answer.result[0].details
                );
            };
            send(
                &mut session,
                1,
                0,
                proto::action::Action::Selection(proto::ActionSelection {
                    kind: proto::action_selection::Kind::Tags as i32,
                    unit_tags: vec![transport],
                    additive: false,
                    group: 0,
                }),
            );
            send(
                &mut session,
                2,
                0,
                proto::action::Action::CameraMove(proto::ActionCameraMove {
                    target: Some(proto::action_camera_move::Target::Center(proto::Point {
                        x: i32::from(drop.0) * 256 + 128,
                        y: i32::from(drop.1) * 256 + 128,
                        z: 0,
                    })),
                }),
            );
            send(
                &mut session,
                3,
                0,
                proto::action::Action::UiMode(proto::ActionUiMode {
                    mode: proto::action_ui_mode::Mode::Ferry as i32,
                    on: true,
                }),
            );
            let view = observe_on(&mut session, SEAT_A)
                .observation
                .and_then(|observation| observation.raw_data)
                .and_then(|raw| raw.player)
                .and_then(|player| player.camera)
                .expect("the seat's camera");
            send(
                &mut session,
                4,
                view.revision,
                proto::action::Action::SpatialOrder(proto::ActionSpatialOrder {
                    point: Some(proto::SpatialPoint {
                        x: view.screen_width / 2,
                        y: view.screen_height / 2,
                    }),
                    ..Default::default()
                }),
            );
            assert_eq!(
                session.game.as_ref().unwrap().seats[0]
                    .book
                    .automation
                    .ferry
                    .routes()
                    .len(),
                1,
                "the drop click gives the route"
            );
            let boarding = |session: &Session| {
                let sim = session.game.as_ref().unwrap().scenario.sim();
                sim.entities().get(gi).is_some_and(|entity| {
                    entity.passenger_role().is_inside_transport()
                        || entity.mission.current().known()
                            == Some(vera20k_core::sim::mission::MissionType::Enter)
                })
            };
            // The look runs within eight frames; its Enter waits for the
            // seat's next step.
            step_both(&mut session, 9);
            assert!(!boarding(&session), "nothing went out mid-step");
            assert!(
                session.game.as_ref().unwrap().seats[0]
                    .book
                    .ledger
                    .staged_command_count()
                    > 0,
                "the look's orders wait in the seat's ledger"
            );
            // Sealed by this step, it executes after the exchange's latency.
            step_both(&mut session, 15);
            assert!(boarding(&session), "the next step sent the Enter");
        });
    }

    /// `ObservationUI.selection` (protocol 0.26) is each seat's own selection,
    /// in selection order: seat A's two units in the order selected, and
    /// nothing of it in seat B's panel.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn the_selection_panel_is_the_seats_own_selection_in_order() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 7, 0, None);
            let (first, _second) = join_two(&mut session, &created);
            step_both(&mut session, 1);
            let mcv = seat_mcv(&observe_on(&mut session, SEAT_A), first);
            let gi = {
                let game = session.game.as_mut().unwrap();
                let sim = game.scenario.sim();
                let owner = sim.interner().resolve(game.seats[0].house).to_owned();
                let entity = sim.entities().get(mcv).unwrap();
                let (mx, my) = (entity.position.rx(), entity.position.ry());
                let runtime = &mut game.scenario.runtime;
                runtime
                    .simulation
                    .spawn_object("E1", &owner, mx + 3, my, 0, &runtime.resources.rules)
                    .expect("an infantry")
            };
            step_both(&mut session, 1);
            for (action_id, tag, additive) in [(1, gi, false), (2, mcv, true)] {
                let answer = action_on(
                    &mut session,
                    SEAT_A,
                    proto::Action {
                        action_id,
                        camera_revision: 0,
                        action: Some(proto::action::Action::Selection(proto::ActionSelection {
                            kind: proto::action_selection::Kind::Tags as i32,
                            unit_tags: vec![tag],
                            additive,
                            group: 0,
                        })),
                    },
                );
                assert_eq!(
                    answer.result[0].code(),
                    proto::ActionResultCode::ActionResultSuccess,
                    "{}",
                    answer.result[0].details
                );
            }
            let panel = |session: &mut Session, connection| {
                observe_on(session, connection)
                    .observation
                    .and_then(|observation| observation.ui)
                    .and_then(|ui| ui.selection)
                    .map(|selection| selection.unit_tags)
            };
            assert_eq!(panel(&mut session, SEAT_A), Some(vec![gi, mcv]));
            assert_eq!(panel(&mut session, SEAT_B), Some(Vec::new()));
        });
    }

    /// The minimap is the seat's radar picture (protocol 0.28): nothing at
    /// all while the seat has no working radar; with one, its own objects'
    /// dots in its own house, its camera window, the radar's shroud, and no
    /// enemy dot its shroud hides.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn the_minimap_is_the_seats_radar_picture() {
        fn layers(session: &mut Session) -> (bool, proto::SpatialMinimapLayers) {
            let observation = request::Request::Observation(proto::RequestObservation {
                spatial_layers: true,
                ..Default::default()
            });
            let Some(response::Response::Observation(observation)) =
                send(session, false, observation).response
            else {
                panic!("the observation was refused");
            };
            let observation = observation.observation.expect("an observation");
            let online = observation
                .player_common
                .as_ref()
                .is_some_and(|player| player.radar_online);
            let minimap = observation
                .spatial
                .and_then(|spatial| spatial.minimap)
                .expect("the minimap layers");
            (online, minimap)
        }
        fn bytes(image: &Option<proto::ImageData>) -> Vec<u8> {
            image.as_ref().expect("a layer").data.clone()
        }
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 3);
            step(&mut session, 5);
            let (online, minimap) = layers(&mut session);
            assert!(!online);
            for plane in [&minimap.player_id, &minimap.camera, &minimap.visibility_map] {
                assert!(
                    bytes(plane).iter().all(|&value| value == 0),
                    "no radar, no picture"
                );
            }
            // A radar building and the power to run it, beside the seat's MCV.
            let observation = observe(&mut session);
            let mcv = seat_mcv(&observation, seat);
            let cell = observation
                .observation
                .as_ref()
                .and_then(|observation| observation.raw_data.as_ref())
                .and_then(|raw| raw.units.iter().find(|unit| unit.tag == mcv))
                .and_then(|unit| unit.cell)
                .expect("the MCV's cell");
            for (r#type, dx) in [("GAPOWR", 4), ("GAAIRC", 8)] {
                send(
                    &mut session,
                    true,
                    request::Request::Debug(proto::RequestDebug {
                        debug: vec![proto::DebugCommand {
                            command: Some(proto::debug_command::Command::CreateUnit(
                                proto::DebugCreateUnit {
                                    r#type: r#type.into(),
                                    player_id: seat,
                                    cell: Some(proto::CellPoint {
                                        x: cell.x + dx,
                                        y: cell.y,
                                    }),
                                    count: 1,
                                },
                            )),
                        }],
                    }),
                );
            }
            step(&mut session, 120);
            let (online, minimap) = layers(&mut session);
            assert!(online, "the radar building brings the radar up");
            let own = u8::try_from(seat + 1).unwrap();
            let player_id = bytes(&minimap.player_id);
            let relative = bytes(&minimap.player_relative);
            assert!(player_id.contains(&own), "the seat's own dots");
            assert!(relative.contains(&(proto::Alliance::Self_ as u8)));
            assert!(
                !relative.contains(&(proto::Alliance::Enemy as u8)),
                "the shroud hides the enemy base"
            );
            assert!(bytes(&minimap.camera).contains(&1), "the camera window");
            let visibility = bytes(&minimap.visibility_map);
            assert!(visibility.contains(&2) && visibility.contains(&0));
        });
    }

    /// The radar's order click (protocol 0.28): offline it does nothing; with
    /// the radar up a minimap point east of the selected MCV's dot is the
    /// radar's Move there (`RadarClass::Action 0x006539D0` into
    /// `BandBox_LeftUp`), and the MCV drives off.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn the_radar_click_orders_through_the_seats_pick() {
        fn minimap_order(session: &mut Session, action_id: u32, x: u32, y: u32) {
            let request = proto::Request {
                id: 25,
                request: Some(request::Request::Action(proto::RequestAction {
                    actions: vec![proto::Action {
                        action_id,
                        camera_revision: 0,
                        action: Some(proto::action::Action::SpatialOrder(
                            proto::ActionSpatialOrder {
                                point: Some(proto::SpatialPoint { x, y }),
                                on_minimap: true,
                                modifiers: None,
                            },
                        )),
                    }],
                })),
            };
            let Handled::Reply(response) = session.handle(ADMIN, false, request) else {
                panic!("a radar click does not park");
            };
            let Some(response::Response::Action(answer)) = response.response else {
                panic!("no action answer");
            };
            assert_eq!(
                answer.result[0].code,
                proto::ActionResultCode::ActionResultSuccess as i32,
                "{}",
                answer.result[0].details
            );
        }
        fn mcv_cell(session: &mut Session, mcv: u64) -> (u32, u32) {
            let observation = observe(session);
            observation
                .observation
                .as_ref()
                .and_then(|observation| observation.raw_data.as_ref())
                .and_then(|raw| raw.units.iter().find(|unit| unit.tag == mcv))
                .and_then(|unit| unit.cell)
                .map(|cell| (cell.x, cell.y))
                .expect("the MCV's cell")
        }
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 3);
            step(&mut session, 5);
            let mcv = seat_mcv(&observe(&mut session), seat);
            select_on(&mut session, ADMIN, 1, mcv);
            let start_cell = mcv_cell(&mut session, mcv);
            minimap_order(&mut session, 2, 40, 40);
            step(&mut session, 60);
            assert_eq!(
                mcv_cell(&mut session, mcv),
                start_cell,
                "no radar, no order"
            );
            for (r#type, dx) in [("GAPOWR", 4), ("GAAIRC", 8)] {
                send(
                    &mut session,
                    true,
                    request::Request::Debug(proto::RequestDebug {
                        debug: vec![proto::DebugCommand {
                            command: Some(proto::debug_command::Command::CreateUnit(
                                proto::DebugCreateUnit {
                                    r#type: r#type.into(),
                                    player_id: seat,
                                    cell: Some(proto::CellPoint {
                                        x: start_cell.0 + dx,
                                        y: start_cell.1 + 3,
                                    }),
                                    count: 1,
                                },
                            )),
                        }],
                    }),
                );
            }
            step(&mut session, 120);
            let observation = request::Request::Observation(proto::RequestObservation {
                spatial_layers: true,
                ..Default::default()
            });
            let Some(response::Response::Observation(observation)) =
                send(&mut session, false, observation).response
            else {
                panic!("the observation was refused");
            };
            let minimap = observation
                .observation
                .and_then(|observation| observation.spatial)
                .and_then(|spatial| spatial.minimap)
                .expect("the minimap layers");
            let player_id = minimap.player_id.expect("the player plane");
            let width = player_id.size.as_ref().expect("a size").x as usize;
            let own = u8::try_from(seat + 1).unwrap();
            let dot = player_id
                .data
                .iter()
                .position(|&value| value == own)
                .expect("the seat's own dots");
            let (x, y) = ((dot % width) as u32, (dot / width) as u32);
            let before = mcv_cell(&mut session, mcv);
            select_on(&mut session, ADMIN, 3, mcv);
            minimap_order(&mut session, 4, x.saturating_sub(6), y);
            step(&mut session, 150);
            assert_ne!(
                mcv_cell(&mut session, mcv),
                before,
                "the radar's Move drives the MCV off"
            );
        });
    }

    /// Debug-build power plants and Allied radars for `player_id` beside
    /// `cell` at a few offsets: those the map takes stand, and the frames
    /// after them bring the house's radar up.
    fn build_radar(session: &mut Session, player_id: u32, cell: (u32, u32)) {
        let mut debug = Vec::new();
        for (dx, dy) in [(4i32, 3i32), (-9, 3), (4, -7), (-9, -7)] {
            for (r#type, ox) in [("GAPOWR", 0), ("GAAIRC", 3)] {
                let (Some(x), Some(y)) = (
                    cell.0.checked_add_signed(dx + ox),
                    cell.1.checked_add_signed(dy),
                ) else {
                    continue;
                };
                debug.push(proto::DebugCommand {
                    command: Some(proto::debug_command::Command::CreateUnit(
                        proto::DebugCreateUnit {
                            r#type: r#type.into(),
                            player_id,
                            cell: Some(proto::CellPoint { x, y }),
                            count: 1,
                        },
                    )),
                });
            }
        }
        send(
            session,
            true,
            request::Request::Debug(proto::RequestDebug { debug }),
        );
    }

    /// Whether seat `index`'s house has a working radar
    /// (`HouseClass::Has_Radar 0x00508DF0`).
    fn seat_radar_online(session: &Session, index: usize) -> bool {
        let game = session.game.as_ref().expect("a match");
        let sim = game.scenario.sim();
        vera20k_core::sim::radar::has_radar_for_owner(
            sim,
            &game.scenario.runtime.resources.rules,
            sim.interner().resolve(game.seats[index].house),
        )
    }

    /// The cell of the seat object `tag`.
    fn object_cell(session: &Session, tag: u64) -> (u32, u32) {
        let entity = session
            .game
            .as_ref()
            .expect("a match")
            .scenario
            .sim()
            .entities()
            .get(tag)
            .expect("the object");
        (
            u32::from(entity.position.rx()),
            u32::from(entity.position.ry()),
        )
    }

    /// Seat `index`'s radar pick at each of its minimap pixels, as
    /// `on_minimap` resolves it: the pixel, the pick's Cell and its dot.
    /// The empty pick (cell (0,0)) is left out.
    fn minimap_picks(
        session: &Session,
        index: usize,
    ) -> Vec<(proto::SpatialPoint, (u16, u16), Option<u64>)> {
        let game = session.game.as_ref().expect("a match");
        let book = &game.seats[index].book;
        let sim = game.scenario.sim();
        let rules = &game.scenario.runtime.resources.rules;
        let surface = vera20k_core::sim::seat_radar::geometry::NativeRadarSurfaceGeometry::from_playfield(
            sim.resolved_terrain().expect("terrain"),
            sim.playfield_bounds().expect("a playfield"),
        )
        .expect("a radar surface");
        let projection =
            vera20k_core::sim::seat_spatial::SpatialProjection::new(book.spatial, &book.camera);
        let (width, height) = book.spatial.minimap();
        let mut picks = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let Some(target) = book.seat_radar.pick_minimap_pixel(
                    sim,
                    rules,
                    game.seats[index].house,
                    surface,
                    &projection,
                    (x, y),
                ) else {
                    continue;
                };
                if target.cell != (0, 0) {
                    picks.push((proto::SpatialPoint { x, y }, target.cell, target.tracker_hit));
                }
            }
        }
        picks
    }

    /// A pick without a dot whose Cell is `near` cells (Chebyshev) from
    /// `cell`.
    fn minimap_pick_near(
        session: &Session,
        index: usize,
        cell: (u32, u32),
        near: std::ops::RangeInclusive<u32>,
    ) -> (proto::SpatialPoint, (u16, u16)) {
        minimap_picks(session, index)
            .into_iter()
            .find(|(_, pick, hit)| {
                hit.is_none()
                    && near.contains(
                        &u32::from(pick.0)
                            .abs_diff(cell.0)
                            .max(u32::from(pick.1).abs_diff(cell.1)),
                    )
            })
            .map(|(point, pick, _)| (point, pick))
            .expect("a minimap pixel near the cell")
    }

    fn on_minimap(action_id: u32, action: proto::action::Action) -> proto::Action {
        proto::Action {
            action_id,
            camera_revision: 0,
            action: Some(action),
        }
    }

    fn minimap_order(point: &proto::SpatialPoint) -> proto::action::Action {
        proto::action::Action::SpatialOrder(proto::ActionSpatialOrder {
            point: Some(point.clone()),
            on_minimap: true,
            modifiers: None,
        })
    }

    /// An offline radar (`HouseClass::Has_Radar 0x00508DF0`,
    /// `0x006539E6..0x00653A0A`) takes no minimap click: with nothing
    /// selected the press does not recentre the view, and with the MCV
    /// selected neither the order click nor the Move row orders it.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn an_offline_radar_takes_no_minimap_click() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 3);
            step(&mut session, 5);
            assert!(!seat_radar_online(&session, 0));
            let mcv = seat_mcv(&observe(&mut session), seat);
            let (point, _) = minimap_pick_near(&session, 0, object_cell(&session, mcv), 6..=12);
            let revision = |session: &Session| {
                session.game.as_ref().unwrap().seats[0]
                    .book
                    .camera
                    .revision()
            };
            let before = revision(&session);
            let answer = action_on(&mut session, ADMIN, on_minimap(1, minimap_order(&point)));
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess,
                "{}",
                answer.result[0].details
            );
            assert_eq!(revision(&session), before, "no radar, no recentring");
            select_on(&mut session, ADMIN, 2, mcv);
            step(&mut session, 1);
            let staged = |session: &Session| {
                session.game.as_ref().unwrap().seats[0]
                    .book
                    .ledger
                    .staged_command_count()
            };
            let before = staged(&session);
            for action in [
                on_minimap(3, minimap_order(&point)),
                on_minimap(
                    4,
                    proto::action::Action::UnitCommand(proto::ActionUnitCommand {
                        command: 0,
                        point: Some(point.clone()),
                        on_minimap: true,
                    }),
                ),
            ] {
                let answer = action_on(&mut session, ADMIN, action);
                assert_eq!(
                    answer.result[0].code(),
                    proto::ActionResultCode::ActionResultSuccess,
                    "{}",
                    answer.result[0].details
                );
            }
            assert_eq!(staged(&session), before, "no radar, no order");
        });
    }

    /// The radar's release with a building armed (`BandBox_LeftUp
    /// 0x004ABA16`): the cameo press arms it and clears the selection, so the
    /// radar has no action (`0x00653B91..0x00653BD3` exits to `0x00653D62`)
    /// and the click only recentres; with a tank selected afterwards the
    /// radar keeps its Move, and the release places the building at the
    /// pick's Cell instead of moving the tank.
    #[test]
    #[ignore = "requires the retail install: builds a power plant on a stock map"]
    fn a_radar_click_places_the_armed_building_at_its_pick() {
        use proto::debug_command::Command;
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 3);
            step(&mut session, 1);
            let mcv = mcv(&mut session);
            let base = object_cell(&session, mcv);
            deploy(&mut session, mcv);
            step(&mut session, 120);
            build_radar(&mut session, seat, base);
            let tank = (0..4)
                .find_map(|dy| {
                    let response = send(
                        &mut session,
                        true,
                        request::Request::Debug(proto::RequestDebug {
                            debug: vec![proto::DebugCommand {
                                command: Some(Command::CreateUnit(proto::DebugCreateUnit {
                                    r#type: "MTNK".into(),
                                    player_id: seat,
                                    cell: Some(proto::CellPoint {
                                        x: base.0,
                                        y: base.1 + 5 + dy,
                                    }),
                                    count: 1,
                                })),
                            }],
                        }),
                    );
                    match response.response {
                        Some(response::Response::Debug(debug)) => match &debug.result[0].result {
                            Some(proto::debug_result::Result::Applied(applied)) => {
                                applied.created.first().copied()
                            }
                            _ => None,
                        },
                        _ => None,
                    }
                })
                .expect("a tank beside the base");
            send(
                &mut session,
                true,
                request::Request::Debug(proto::RequestDebug {
                    debug: vec![proto::DebugCommand {
                        command: Some(Command::InstantBuild(proto::DebugHouseSwitch {
                            player_id: seat,
                            on: true,
                        })),
                    }],
                }),
            );
            step(&mut session, 60);
            assert!(seat_radar_online(&session, 0), "the radar is up");
            let act = |session: &mut Session, action_id: u32, action: proto::action::Action| {
                let answer = action_on(session, ADMIN, on_minimap(action_id, action));
                (answer.result[0].code(), answer.result[0].details.clone())
            };
            let queued = ["GAPOWR", "NAPOWR"].into_iter().find(|kind| {
                act(
                    &mut session,
                    1,
                    proto::action::Action::Order(proto::ActionRawOrder {
                        command: 9,
                        value: Some(proto::action_raw_order::Value::Type((*kind).into())),
                        ..Default::default()
                    }),
                )
                .0 == proto::ActionResultCode::ActionResultSuccess
            });
            let kind = queued.expect("the seat builds a power plant").to_owned();
            let ui = |session: &mut Session| {
                observe(session)
                    .observation
                    .and_then(|observation| observation.ui)
                    .expect("the seat's panels")
            };
            let mut cameo = None;
            for _ in 0..60 {
                step(&mut session, 5);
                let panel = ui(&mut session).sidebar.expect("the sidebar");
                cameo = panel.strips.iter().find_map(|strip| {
                    strip
                        .cameos
                        .iter()
                        .position(|cameo| cameo.r#type == kind && cameo.ready)
                        .map(|index| (strip.tab, index as u32))
                });
                if cameo.is_some() {
                    break;
                }
            }
            let (tab, index) = cameo.expect("the power plant becomes ready");
            assert_eq!(
                act(
                    &mut session,
                    2,
                    proto::action::Action::CameoClick(proto::ActionCameoClick {
                        tab,
                        index,
                        button: proto::CameoButton::Left as i32,
                    })
                )
                .0,
                proto::ActionResultCode::ActionResultSuccess
            );
            let armed_type = |session: &mut Session| {
                ui(session)
                    .targeting
                    .expect("the targeting panel")
                    .placement_type
            };
            assert_eq!(armed_type(&mut session), kind);

            // The minimap pixels whose pick is a Cell the seat may build on.
            let places: Vec<(proto::SpatialPoint, (u16, u16))> = {
                let game = session.game.as_ref().expect("a match");
                assert!(
                    game.seats[0].book.selection.ordered().is_empty(),
                    "arming clears the selection"
                );
                let sim = game.scenario.sim();
                let rules = &game.scenario.runtime.resources.rules;
                let house = game.seats[0].house;
                let object = rules.object(&kind).expect("the power plant's type");
                minimap_picks(&session, 0)
                    .into_iter()
                    .filter(|(_, cell, hit)| {
                        let origin = object.foundation.placement_origin_at_cursor(*cell);
                        hit.is_none()
                            && vera20k_core::sim::production::placement_preview_for_owner_with_overlays(
                                sim,
                                rules,
                                Some(house),
                                sim.interner().resolve(house),
                                &kind,
                                origin.0,
                                origin.1,
                                Some(rules.overlay_registry()),
                            )
                            .is_some_and(|preview| {
                                preview.valid && preview.in_build_area && preview.foundation_visible
                            })
                    })
                    .map(|(point, cell, _)| (point, cell))
                    .collect()
            };
            let (point, cell) = places.first().cloned().expect("a minimap pixel to build on");
            let place = |point: &proto::SpatialPoint| {
                proto::action::Action::PlaceBuilding(proto::ActionPlaceBuilding {
                    point: Some(point.clone()),
                    on_minimap: true,
                })
            };
            let revision = |session: &Session| {
                session.game.as_ref().unwrap().seats[0]
                    .book
                    .camera
                    .revision()
            };
            let before = revision(&session);
            let (code, details) = act(&mut session, 3, place(&point));
            assert_eq!(
                code,
                proto::ActionResultCode::ActionResultSuccess,
                "{details}"
            );
            assert_eq!(armed_type(&mut session), kind, "alone, the click places nothing");
            assert_ne!(revision(&session), before, "it recentres the view");

            select_on(&mut session, ADMIN, 4, tank);
            step(&mut session, 1);
            let count = |session: &mut Session| {
                observe(session)
                    .observation
                    .and_then(|observation| observation.raw_data)
                    .map(|raw| {
                        raw.units
                            .into_iter()
                            .filter(|unit| unit.owner == seat && unit.unit_type == kind)
                            .filter_map(|unit| unit.cell)
                            .map(|cell| (cell.x, cell.y))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            };
            let standing = count(&mut session);
            let (code, details) = act(&mut session, 5, place(&point));
            assert_eq!(
                code,
                proto::ActionResultCode::ActionResultSuccess,
                "{details}"
            );
            assert_eq!(armed_type(&mut session), "", "the release places it");
            step(&mut session, 5);
            let placed: Vec<_> = count(&mut session)
                .into_iter()
                .filter(|at| !standing.contains(at))
                .collect();
            assert_eq!(placed.len(), 1, "one new power plant: {placed:?}");
            let at = placed[0];
            assert!(
                at.0.abs_diff(u32::from(cell.0)) <= 2 && at.1.abs_diff(u32::from(cell.1)) <= 2,
                "the power plant stands at the pick {cell:?}: {at:?}"
            );
        });
    }

    /// The radar's release with a superweapon selected and nothing else
    /// (`0x00653B3A..0x00653C63` into SPECIAL_PLACE `0x004AC20C`): the
    /// Nuke's index keeps its action and the release launches it at the
    /// pick's Cell; the Iron Curtain's index keeps none, so its minimap
    /// target is refused.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn a_radar_click_launches_a_superweapon_the_radar_keeps() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 3);
            step(&mut session, 5);
            let mcv = seat_mcv(&observe(&mut session), seat);
            let base = object_cell(&session, mcv);
            build_radar(&mut session, seat, base);
            step(&mut session, 120);
            assert!(seat_radar_online(&session, 0), "the radar is up");
            let (point, cell) = minimap_pick_near(&session, 0, base, 6..=12);
            let arm = |session: &mut Session, section: &str| {
                let book = &mut session.game.as_mut().unwrap().seats[0].book;
                assert!(book.selection.ordered().is_empty(), "nothing is selected");
                book.targeting.select_super_weapon(section.into());
            };
            let target = |action_id: u32| {
                on_minimap(
                    action_id,
                    proto::action::Action::SuperWeaponTarget(proto::ActionSuperWeaponTarget {
                        point: Some(point.clone()),
                        on_minimap: true,
                    }),
                )
            };
            arm(&mut session, "NukeSpecial");
            let answer = action_on(&mut session, ADMIN, target(1));
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess,
                "{}",
                answer.result[0].details
            );
            let game = session.game.as_ref().unwrap();
            let nuke = game
                .scenario
                .sim()
                .interner()
                .get("NukeSpecial")
                .expect("retail's Nuke");
            let launch = vera20k_core::sim::command::Command::LaunchSuperWeapon {
                sw_type_id: nuke,
                target_rx: cell.0,
                target_ry: cell.1,
            };
            assert!(
                game.seats[0]
                    .book
                    .ledger
                    .staged_commands()
                    .any(|command| *command == launch),
                "the release launches the Nuke at the pick: {:?}",
                game.seats[0].book.ledger.staged_commands().collect::<Vec<_>>()
            );

            arm(&mut session, "IronCurtainSpecial");
            let answer = action_on(&mut session, ADMIN, target(2));
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultInvalidArgument,
                "{}",
                answer.result[0].details
            );
        });
    }

    /// VERA's minimap beacons (`InterfaceOptions.minimap_beacons`): a
    /// lockstep seat that joined with them, in beacon mode with nothing
    /// selected, places its beacon at the radar's pick and leaves the mode.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn a_minimap_beacon_lands_at_the_radars_pick() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 8, 0, None);
            let (first, _second) = join_two_with(
                &mut session,
                &created,
                Some(proto::InterfaceOptions {
                    minimap_beacons: true,
                    ..Default::default()
                }),
            );
            let mcv = seat_mcv(&observe_on(&mut session, SEAT_A), first);
            let base = object_cell(&session, mcv);
            build_radar(&mut session, first, base);
            step_both(&mut session, 120);
            assert!(seat_radar_online(&session, 0), "the radar is up");
            let answer = action_on(&mut session, SEAT_A, beacon_action(1));
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess,
                "{}",
                answer.result[0].details
            );
            let (point, cell) = minimap_pick_near(&session, 0, base, 6..=12);
            let answer = action_on(&mut session, SEAT_A, on_minimap(2, minimap_order(&point)));
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess,
                "{}",
                answer.result[0].details
            );
            assert!(
                !session.game.as_ref().unwrap().seats[0]
                    .book
                    .order_modes
                    .beacon(),
                "the placement leaves the mode"
            );
            let raw = observe_on(&mut session, SEAT_A)
                .observation
                .and_then(|observation| observation.raw_data)
                .expect("the seat's raw data");
            assert_eq!(raw.beacons.len(), 1, "{:?}", raw.beacons);
            assert_eq!(
                raw.beacons[0].cell,
                Some(proto::CellPoint {
                    x: u32::from(cell.0),
                    y: u32::from(cell.1),
                }),
                "the beacon stands at the pick"
            );
        });
    }

    /// The radar's order click picks the dot the minimap draws at the pixel
    /// (protocol 0.28). The radar surface is wider than the 64-pixel grid, so
    /// a layer pixel covers several surface pixels; an enemy tank whose dot
    /// falls on one the pixel's own sample misses is still the target of the
    /// radar Attack there.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn a_radar_click_targets_the_dot_the_minimap_draws_there() {
        fn create(session: &mut Session, kind: &str, player_id: u32, cell: (u32, u32)) -> Option<u64> {
            let response = send(
                session,
                true,
                request::Request::Debug(proto::RequestDebug {
                    debug: vec![proto::DebugCommand {
                        command: Some(proto::debug_command::Command::CreateUnit(
                            proto::DebugCreateUnit {
                                r#type: kind.into(),
                                player_id,
                                cell: Some(proto::CellPoint {
                                    x: cell.0,
                                    y: cell.1,
                                }),
                                count: 1,
                            },
                        )),
                    }],
                }),
            );
            match response.response {
                Some(response::Response::Debug(debug)) => match &debug.result[0].result {
                    Some(proto::debug_result::Result::Applied(applied)) => {
                        applied.created.first().copied()
                    }
                    _ => None,
                },
                _ => None,
            }
        }
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 3);
            step(&mut session, 5);
            let mcv = seat_mcv(&observe(&mut session), seat);
            let base = object_cell(&session, mcv);
            build_radar(&mut session, seat, base);
            let tank = (5..9)
                .find_map(|dy| create(&mut session, "MTNK", seat, (base.0, base.1 + dy)))
                .expect("a tank beside the base");
            step(&mut session, 60);
            assert!(seat_radar_online(&session, 0), "the radar is up");
            select_on(&mut session, ADMIN, 1, tank);
            step(&mut session, 1);
            let at = object_cell(&session, tank);
            // Enemy tanks in the tank's sight, until one's dot is alone in its
            // layer pixel and off that pixel's sample, where no object is.
            let enemy_player = 1 - seat;
            let mut found = None;
            for (dx, dy) in [(3, 0), (4, 0), (3, 1), (4, 1), (5, 0), (5, 1), (3, 2), (4, 2)]
                .into_iter()
                .chain([(5, 2), (2, 3), (3, 3), (4, 3), (-3, 0), (-4, 0), (-3, 1), (-4, 1)])
            {
                let (Some(x), Some(y)) = (at.0.checked_add_signed(dx), at.1.checked_add_signed(dy))
                else {
                    continue;
                };
                let Some(enemy) = create(&mut session, "MTNK", enemy_player, (x, y)) else {
                    continue;
                };
                step(&mut session, 1);
                let shown = {
                    let game = session.game.as_ref().unwrap();
                    let book = &game.seats[0].book;
                    let sim = game.scenario.sim();
                    let rules = &game.scenario.runtime.resources.rules;
                    let surface = vera20k_core::sim::seat_radar::geometry::NativeRadarSurfaceGeometry::from_playfield(
                        sim.resolved_terrain().expect("terrain"),
                        sim.playfield_bounds().expect("a playfield"),
                    )
                    .expect("a radar surface");
                    assert!(
                        surface.generated_size().0 > book.spatial.minimap().0 as i32,
                        "the surface is wider than the grid"
                    );
                    let projection = vera20k_core::sim::seat_spatial::SpatialProjection::new(
                        book.spatial,
                        &book.camera,
                    );
                    let dots = book.seat_radar.dots(sim, rules, game.seats[0].house, surface);
                    dots.iter()
                        .find(|dot| dot.stable_id == enemy)
                        .and_then(|dot| {
                            let layer = projection.surface_pixel_minimap_pixel(dot.pixel, surface)?;
                            let sample = projection.minimap_pixel_surface_pixel(layer, surface)?;
                            let alone = dots
                                .iter()
                                .filter(|other| {
                                    projection.surface_pixel_minimap_pixel(other.pixel, surface)
                                        == Some(layer)
                                })
                                .count()
                                == 1;
                            let missed = sample != dot.pixel
                                && book
                                    .seat_radar
                                    .tracker()
                                    .object_at_pixel(sample.0, sample.1)
                                    .is_none();
                            (alone && missed).then_some(layer)
                        })
                };
                if let Some(layer) = shown {
                    found = Some((layer, enemy));
                    break;
                }
                send(
                    &mut session,
                    true,
                    request::Request::Debug(proto::RequestDebug {
                        debug: vec![proto::DebugCommand {
                            command: Some(proto::debug_command::Command::KillUnit(
                                proto::DebugKillUnit { tags: vec![enemy] },
                            )),
                        }],
                    }),
                );
                step(&mut session, 1);
            }
            let ((x, y), enemy) = found.expect("an enemy dot off its pixel's sample");
            // The minimap draws the enemy at that pixel.
            let observation = request::Request::Observation(proto::RequestObservation {
                spatial_layers: true,
                ..Default::default()
            });
            let Some(response::Response::Observation(observation)) =
                send(&mut session, false, observation).response
            else {
                panic!("the observation was refused");
            };
            let player_id = observation
                .observation
                .and_then(|observation| observation.spatial)
                .and_then(|spatial| spatial.minimap)
                .and_then(|minimap| minimap.player_id)
                .expect("the player plane");
            let width = player_id.size.as_ref().expect("a size").x;
            assert_eq!(
                player_id.data[(y * width + x) as usize],
                u8::try_from(enemy_player + 1).unwrap(),
                "the minimap draws the enemy at ({x}, {y})"
            );
            // The radar Attack there targets it.
            let answer = action_on(
                &mut session,
                ADMIN,
                on_minimap(
                    2,
                    proto::action::Action::UnitCommand(proto::ActionUnitCommand {
                        command: 3,
                        point: Some(proto::SpatialPoint { x, y }),
                        on_minimap: true,
                    }),
                ),
            );
            assert_eq!(
                answer.result[0].code(),
                proto::ActionResultCode::ActionResultSuccess,
                "{}",
                answer.result[0].details
            );
            let game = session.game.as_ref().unwrap();
            assert!(
                game.seats[0].book.ledger.staged_commands().any(|command| matches!(
                    command,
                    vera20k_core::sim::command::Command::Attack { attacker_id, target_id }
                        if *attacker_id == tank && *target_id == enemy
                )),
                "the tank attacks the enemy the minimap draws there: {:?}",
                game.seats[0].book.ledger.staged_commands().collect::<Vec<_>>()
            );
        });
    }

    /// A whole-map read is no seat's: it carries no selection panel, while
    /// the seat's own read does (protocol 0.26).
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn a_whole_map_read_carries_no_selection_panel() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let request::Request::CreateGame(mut create) = skirmish(3) else {
                unreachable!("skirmish builds a create_game request");
            };
            create.allow_whole_map_view = true;
            let seat = start_request(&mut session, request::Request::CreateGame(create));
            step(&mut session, 1);
            let mcv = seat_mcv(&observe(&mut session), seat);
            select_on(&mut session, ADMIN, 1, mcv);
            let panel = |session: &mut Session, disable_fog: bool| {
                let observation = request::Request::Observation(proto::RequestObservation {
                    disable_fog,
                    ..Default::default()
                });
                match send(session, false, observation).response {
                    Some(response::Response::Observation(observation)) => observation
                        .observation
                        .and_then(|observation| observation.ui)
                        .and_then(|ui| ui.selection)
                        .map(|selection| selection.unit_tags),
                    other => panic!("observation was answered with {other:?}"),
                }
            };
            assert_eq!(panel(&mut session, false), Some(vec![mcv]));
            assert_eq!(
                panel(&mut session, true),
                None,
                "the whole map holds no selection"
            );
        });
    }

    /// PlanMgr's frame pass (`0x0063727B..0x0063728F`) runs for an API seat
    /// each frame, after the frame's events: a selection drops the retained
    /// Planning highlight. Selecting alone does not, as in the client, whose
    /// Delete key before the next frame still reaches the node.
    #[test]
    #[ignore = "requires the retail install: a stock map and its assets"]
    fn a_selection_drops_the_planning_highlight_at_the_next_frame() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let seat = start(&mut session, 3);
            step(&mut session, 1);
            session.game.as_mut().unwrap().seats[0]
                .book
                .planning
                .retain_clicked_node(7);
            let mcv = seat_mcv(&observe(&mut session), seat);
            select_on(&mut session, ADMIN, 1, mcv);
            let highlight = |session: &Session| {
                session.game.as_ref().unwrap().seats[0]
                    .book
                    .planning
                    .highlighted_node()
            };
            assert_eq!(highlight(&session), Some(7), "the selection alone keeps it");
            step(&mut session, 1);
            assert_eq!(highlight(&session), None, "the frame pass drops it");
        });
    }

    fn beacon_action(action_id: u32) -> proto::Action {
        proto::Action {
            action_id,
            camera_revision: 0,
            action: Some(proto::action::Action::Mode(proto::ActionToggleMode {
                mode: proto::action_toggle_mode::Mode::Beacon as i32,
            })),
        }
    }

    /// A followed unit ends its follow when it dies, and a camera move ends
    /// the follow too.
    #[test]
    #[ignore = "requires the retail install: two seats and an observer"]
    fn an_observer_follow_ends_when_its_unit_dies() {
        on_game_stack(|| {
            let mut session = session(&retail_dir());
            let created = create_lockstep(&mut session, 37, 0, None);
            let (first, _second) = join_two(&mut session, &created);
            join_observer(&mut session, OBSERVER, &created.observer_token);
            let result = obs_action_on(&mut session, OBSERVER, vec![perspective(first)]);
            assert_eq!(
                code(&result[0]),
                proto::ActionResultCode::ActionResultSuccess
            );
            let mcv = seat_mcv(&observe_on(&mut session, SEAT_A), first);
            let result = obs_action_on(&mut session, OBSERVER, vec![follow_units(vec![mcv])]);
            assert_eq!(
                code(&result[0]),
                proto::ActionResultCode::ActionResultSuccess
            );
            assert_eq!(
                session.game.as_ref().unwrap().observers[0].camera.follow,
                FollowTarget::Units(vec![mcv])
            );
            // A camera move ends a follow too.
            obs_action_on(&mut session, OBSERVER, vec![camera_move(10, 10)]);
            assert_eq!(
                session.game.as_ref().unwrap().observers[0].camera.follow,
                FollowTarget::None
            );
            assert_eq!(
                session.game.as_ref().unwrap().observers[0].camera.center,
                Some(proto::Point { x: 10, y: 10, z: 0 })
            );
            // Follow again, then let the unit die: the next observation ends
            // the follow.
            let result = obs_action_on(&mut session, OBSERVER, vec![follow_units(vec![mcv])]);
            assert_eq!(
                code(&result[0]),
                proto::ActionResultCode::ActionResultSuccess
            );
            debug_batch(
                &mut session,
                vec![proto::DebugCommand {
                    command: Some(proto::debug_command::Command::KillUnit(
                        proto::DebugKillUnit { tags: vec![mcv] },
                    )),
                }],
            );
            observe_on(&mut session, OBSERVER);
            assert_eq!(
                session.game.as_ref().unwrap().observers[0].camera.follow,
                FollowTarget::None
            );
        });
    }
    /// A frame's radar admission precedes that same frame's advance, as in
    /// the windowed client: `dispatch_sim_sound_events` admits at the sim tick
    /// (`MinimapRenderer::admit_radar_event`), then the drawing sync's
    /// `RadarClass::Draw` tick (`advance_to_frame`) runs for that tick. The
    /// new event therefore takes its first state step in its creation frame.
    #[test]
    #[ignore = "requires the retail install: a stock map"]
    fn an_api_frames_radar_admission_precedes_the_creation_frames_advance() {
        let mut scenario = crate::raw::fixture::alamo();
        let house = *scenario.sim().houses().order().first().expect("a house");
        let mut seat = Seat {
            token: String::new(),
            house,
            player_id: 0,
            connection: None,
            detached: false,
            pledge: None,
            step_answer: None,
            book: SeatBook::default(),
        };
        let mut output = scenario
            .runtime
            .advance_frame(
                &[],
                SIM_TICK_MS,
                TickLane::Ordinary,
                &mut FrameEffects::default(),
            )
            .expect("the frame finishes");
        let reached = scenario.sim().session().tick();
        let request = vera20k_core::sim::radar::RadarEventRequest::new(
            vera20k_core::sim::radar::RadarEventType::Combat,
            10,
            10,
        );
        output.sound_events =
            vec![vera20k_core::sim::world::SimSoundEvent::RadarEvent { radar: request }];
        keep_seat_frame(
            &scenario,
            &mut seat,
            &vera20k_core::sim::ext_modules::ClientOutbox::default(),
            &output,
            Vec::new(),
            Vec::new(),
            reached,
        );
        let saved = seat.book.radar.saved();
        assert_eq!(saved.events.len(), 1, "the event is admitted");
        let event = &saved.events[0];
        let sim = scenario.sim();
        let geometry =
            vera20k_core::sim::seat_radar::geometry::NativeRadarSurfaceGeometry::from_playfield(
                sim.resolved_terrain().expect("resolved terrain"),
                sim.playfield_bounds().expect("playfield bounds"),
            )
            .expect("a generated surface");
        let initial = vera20k_core::sim::seat_radar::geometry::native_event_initial_radius(
            event.radar_pixel,
            geometry.generated_size(),
        );
        assert!(
            f32::from_bits(event.radius) < initial as f32,
            "the creation frame ticks the event; admission must precede the advance"
        );
    }
}
