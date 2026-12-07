# RFC 0002: Machine API and reinforcement-learning environment

| | |
| --- | --- |
| RFC version | 0.31.0 |
| Status | Draft. Phases 1 to 3 are implemented as protocol 0.3 (one seat against computers, raw interface, the `pyvera` environment and the mini-games: [protocol](../api/protocol.md), [environment](../api/environment.md), [mini-games](../api/mini_games.md)); each phase's residuals are listed below its as-built section ([2](#phase-2-as-built), [3](#phase-3-as-built)). Phase 4's replay, exchange, observers, chat, interface track and mod launches are built ([as built so far](#phase-4-as-built-so-far)); the LAN comparison is recorded below. The phase 0 budget targets remain to be measured when asked for. |
| Created | 2026-11-30 |
| APIs | `vera:api@0.16` (preview) |
| References | [s2client-proto](https://github.com/Blizzard/s2client-proto), [pysc2](https://github.com/google-deepmind/pysc2), [RFC 0001](0001-wasm-extension-modules.md) |

## Summary

VERA20k gets a machine interface of the kind and depth StarCraft II has, in three parts:

1. **The protocol** (`vera:api`, the `s2client-proto` counterpart): protobuf requests and responses over a WebSocket. It creates and joins matches, steps the simulation, returns observations (raw, spatial feature layers, interface panels, score), takes actions (raw, spatial, interface), answers queries, runs debug commands, saves and plays replays, and saves and restores state.
2. **The server**: the game itself answers the protocol. A GPU-free `vera20k-server` binary runs matches as fast as the simulation allows, with any number of agent seats in one process. The windowed game answers the same protocol with `--api-listen`, so a trained agent plays the real game: Skirmish, LAN and online rooms.
3. **`pyvera`** (the `pysc2` counterpart): a Python environment with observation and action specs, agents, run loops, replay tooling, a human renderer, mini-games and tests. On top of it sit the training facilities: vectorized environments, a converter to fixed tensors, imitation learning from replays, self-play and a league, and an evaluation ladder against the built-in AI.

Everything an agent observes or does comes from the game's logic, not from pixels: the simulation's own visibility, command, production and placement owners answer. An agent seat is held to what that seat's player could see and do in the game. A match that no API client attaches to is unchanged.

## Goals

1. **Parity with SC2's stack.** Every capability of `s2client-proto` and `pysc2` has a counterpart or a recorded reason why the game has no such thing ([parity matrix](#parity-matrix)).
2. **The game's rules decide.** Observations and actions are projections of existing simulation owners. Where the game needs new logic (a query, a missing property, a headless player interface), it goes to the owner that has that responsibility, with native evidence as [AGENTS.md](../../AGENTS.md) requires, and the windowed game uses the same code.
3. **Fair by construction.** A seat reads only what its player's own screen could show and sends only what its player's own input could send, through the same checks. Anything more (whole-map view, debug commands, state restore) is an explicit option of a match the API created, and limits that matter against people are enforced by the game, not by the agent's good manners.
4. **Deterministic and replayable.** The same build, map, settings, seed and admitted commands give the same state hash on every platform. API matches record ordinary replays, and replays play back through the API with the observations the live match gave.
5. **Fast enough to train on.** Headless matches run unthrottled, many per machine, with resets that do not reopen the game's archives or reparse its rules.
6. **One protocol, every way to play.** Training server, windowed game, replay viewer; agent against built-in AI, agent against agent, agent against human.
7. **Stock play is untouched.** Without an API client: same simulation, same network traffic, same rules digest, same performance.

## Non-goals

- Learning from rendered pixels as the main interface. A rendered-image observation is an optional last addition ([section 21](#21-rendered-interface-optional)).
- A bot that joins a match as its own network peer without running the game. A lockstep peer runs the whole deterministic simulation ([Networking](../Networking.md)), so the agent's game process is always a real VERA20k process.
- A second scripting system. In-match scripted logic stays with [Wasm modules](0001-wasm-extension-modules.md); mini-games use them.
- Changing gamemd behavior, the built-in AI, or what games and relays exchange.
- New game mechanics for the sake of SC2 parity. Where SC2 has a control the game lacks (shift-queue, autocast, idle-worker button, supply), the matrix says so; nothing is invented.
- Shipping retail data. Stock unit tables, maps and rules stay in the player's installation; tables generated from them stay in a local cache unless the maintainers decide otherwise ([open question 5](#open-questions)).
- Automation in rooms that have not agreed to it ([section 20](#20-playing-the-real-game)).

## Terms

| Term | Meaning |
| --- | --- |
| Frame | One simulation logic frame, the unit of game time (`ScenarioSession::tick`). SC2's "game loop". Fifteen frames are one game second (`RA2_LOGIC_FRAMES_PER_SECOND`). |
| House | The game's player object. A house index is the registration order of `Houses`, the native House array index, counted from 0. |
| Seat | A house whose player is an API client. One connection holds one seat. |
| Viewer | Whose eyes an observation uses: a seat's house, or a spectator. The existing `sim::ext_modules::client_reads::Viewer { house, spectator, sees_whole_map }`. |
| Tag | An object's `GameEntity::stable_id`: a creation serial, never reused. RFC 0001's object handle. |
| Cell, lepton | Map cell `(rx, ry)`; 256 leptons to a cell; height `z` in leptons, terrain level in steps. |
| Raw / spatial / interface | The three observation and action interfaces: object lists and grids in map coordinates; feature layers in screen and radar projection; the sidebar and selection panels. SC2's raw, feature-layer and UI interfaces. |
| Order | One row of RFC 0001's [command table](0001-wasm-extension-modules-api.md#83-enums): a command, a target, a value and a unit list. |
| Topology | How a match's commands travel: `Offline` (`ScenarioGameMode::Skirmish`, one local house) or `Lockstep` (`Lan` or `Wol`, a roster of sources). |
| Server match | A match the API created with `create_game`, on the headless server or in the windowed game. Every human house in it is an API seat. |
| Live match | A match with a real network transport or another party: any LAN or online room, whoever started it. Privileged requests are refused in live matches. |
| Core / client | The two crates: `vera20k-core` (`src/sim`, `rules`, `map`, `net`, `util`, headless and launch roots) and `vera20k` (`src/app`, `ui`, `render`, `audio`). |

## What exists today

Each row is a fact about the current tree. "Open" means a `pub(crate)` or private item the API crate cannot call yet.

| Building block | Where | Gap for the API |
| --- | --- | --- |
| Headless match construction from the retail install, a map, a seed and a launch | Core: `headless_scenario::{load, load_session, load_with_launch, load_with_launch_and_ini}`; the last takes a resolved launch, INI roots, game mode and an optional rules owner; `battle_session` builds one local human against computers; `skirmish_launch::SkirmishLaunchSession::from_rows` takes any list of humans | Loading a mod folder is `test-support` only. A new stock `AssetManager` per call. Launch decoding requires a local player |
| One frame per call, no wall clock inside | Core: `sim::runtime::SimRuntime::advance_frame(commands, tick_ms, lane, effects) -> SimFrameOutput`; `SimRuntime: Send` | None for stepping |
| Headless lockstep sessions without a transport | `sim-bench --lan`, `--watchers`: `load_with_launch_and_ini(…, ScenarioGameMode::Lan, …)`, `Simulation::install_session_mode`, `install_network_timing` | No source there issues commands; the in-process exchange for several seats is new |
| Player commands as data, one receiver, ownership checks | Core: `sim::command::{Command, CommandEnvelope, CommandRecord, CommandRefusal}`; `sim::control_authority` | The receiver (`apply_command_with_overlays`) is crate-private, as it should be; the API enters through the order check below |
| Published order table with issue-time checks, already used to play a house | RFC 0001 6g, 6i, appendix 8.3; core `sim::ext_modules::{check_client_order, CheckedOrder}` over the private `orders` module | Takes encoded references and an `Order`; row 15 `EjectBunker` answers `Unsupported`; row 27 takes factory kinds 2 to 5 only |
| Command observation hooks | Core: `FrameEffects::with_command_applied`, `SimFrameOutput::take_admitted_commands` | No refusal reason; fires only for commands that carry a native record |
| Command outcomes for modules | Core: `Simulation::raise_module_command_outcome` raises `Commanded` and `OrderRefused` | `pub(crate)`, and only when a module listens |
| The anti-maphack read boundary | Core: `sim::ext_modules::client_reads` (`ClientView`, `get`, `find`; lists `SEEN_OBJECT`, `PUBLIC_HOUSE`, `PUBLIC_CELL`) over `sim::world::object_seen_by` and `FogState::shows_objects_to` | `object_seen_by` and the `ReadGate` trait are `pub(crate)`; reads are one property at a time |
| Typed property table | Appendix 7; `wasm-ext/src/lib.rs`; core `sim::ext_modules::props` | Additions of [section 7](#7-raw-observations); house `Name`, `Side`, `IsCivilian`, `Kills`, `Losses` are in the appendix but not implemented |
| Production, placement and superweapon views for one house | Core: `sim::production::{build_options_for_owner, queue_view_for_owner, ready_buildings_for_owner, power_balance_for_owner, placement_preview_for_owner_with_overlays}`; `sim::superweapon::{superweapon_views_for_owner, super_timer_views}` | Open: `production::buildable_by_player`, `FactoryRegistry::owner_view` |
| Built-in AI per house, three difficulties | Core: `sim::ai_*`, `sim::team_script_vm`; `skirmish_launch::AiDifficulty` (`Easy`, `Normal`, `Hard`) | Commander personality is not a launch-row field yet |
| Diagnostic replays with verified playback | Core: `sim::replay::{ReplayLog, ReplayStartup, ReplayRunner}`; `vera20k --replay`, `--replay-verify`; written by the windowed game to `replays/`, newest 20 kept | Header has no build identity; `startup` is optional; `load_replay_start` is `pub(crate)` and loads stock data only; a blueprint needs a local player |
| Whole-simulation snapshots | Core: `sim::snapshot::GameSnapshot::{save_validated_with_presentation, load_with_resources}`; `SimRuntime::replace_simulation` | Restore needs the rules, terrain template and process state supplied; cost unmeasured |
| State hash with per-owner digests | Core: `Simulation::state_hash`, `state_hash_owners` | None |
| Deterministic write paths for scenario control | Module atomic actions `CreateObject`, `Kill`, `Damage`, `SetOwner`, `AddMoney`, `EndFor`, `SetScore`, `AddScore`; house writes `IgnorePrerequisites`, `InstantProduction`; the stock trigger actions through `trigger_runtime/untriggered.rs` | Reachable only from a module |
| Cheats | Core: `SkirmishCheat` (`Money`, `SpySat`, `Spawn`, `SpawnAt`): offline Skirmish, the local house, recorded in replays. `sim::cheats` (`CheatFlags`, `TrainerAction`): `debug-tools` builds only, never recorded | Neither is a general debug path |
| Map scripting: triggers, teams, scripts, embedded Wasm modules | Core: `sim::trigger_runtime`, `map::ext_module_pack` | None: mini-games are maps with a module |
| Random map generator | Core: `map::rmg` (`RmgOptions` with a seed); client: `vera20k --generate-map --code … --output …` | The command-line entry is in the client crate |
| Synthetic map writer | `tools/scale_map.py`, `tools/scale_battle.py`: flat, clear TEMPERATE maps with starts, ore, trees, triggers | No water, cliffs or bridges |
| External launch, version and rules probe | Client: [`-SPAWN`, `--probe`, `--version`](../spawn.md) | Launching agent games into rooms |
| Rules digest | Client: `ProcessAssets::multiplayer_rules_digest`, `rules_parts` (`pub(crate)`) | Not reachable from a core-only server |
| Room switch for automation | Core: `PersonalRules::automation_allowed`, in the personal-rules compatibility CRC and the module state hash | The lobby does not offer it yet (RFC 0001 status) |
| Player interface: click resolution, picking, selection policy, control-group policy, order modes, Planning Mode input, sidebar strips, camera, radar projection and events, announcements | Client: `app/input/*`, `app/sidebar_projection.rs`, `ui/sidebar/*`, `render/radar/*`, `app/match_runtime/{sound_dispatch, eva_producers, beacons}.rs` | All bound to the window and to the session's one local house |

What does not exist: any step/observe/act interface, a protobuf stack, a Python binding, a headless model of the player's interface, and replay stepping from outside.

## Findings

Questions earlier drafts left open, settled by reading the code. Each changes the design below. Where reading could not settle a point, it says so.

1. **Seats and topology.** Offline, ordinary sight passes cover the current house and every human house, but the scenario's initial sight and initial building sight are given to the current house only (`sim/world/{shroud_refresh, house_sight}.rs`). In lockstep every human house is represented. House result flags (`HouseState::has_won`, `has_lost`) are written for every human house in lockstep; the session's one outcome is the current house's in both topologies (`sim/world/house_defeat.rs`). So a match with several seats is a lockstep session, as the same match between people is, and results are read from the house flags ([section 4](#4-seats-houses-and-topology)).
2. **When a command takes effect.** A frame admits input before object logic and dispatches commands in its tail, after logic: "an accepted command first changes that object's AI behavior on frame N+1" (`sim/world/master_frame.rs`). Selection, control-group and offline speed commands use frame ingress, before logic (`command_uses_frame_ingress`), in house registration order (`due_command_house_order`). The tail dispatches one scan per sender, in sender order, offline and in lockstep alike; a sender is its house's index unless players share houses (`dispatch_owned_commands`). Module orders follow player commands. In lockstep a record's execute frame is stamped by `NetworkSendPolicy::execute_frame`: `max(current frame, 1)` for `Local`, the current frame plus MaxAhead for `EveryFrame`, that rounded to the send boundary for `FrameSendRate2` ([section 5](#5-time)).
3. **Game speed.** Network matches run 60, 45, 30, 20, 15, 12 and 10 frames a second for speeds 0 to 6, and 90 for VERA's speed 8 (`net::lockstep::frame_rate_for_game_speed`). Offline, speed 0 is unthrottled and speed N is N 16 ms buckets (`app/match_runtime/frame_pacer.rs`), so offline speed 1 is about 62 frames a second. Pacing is the client's; a frame is the same thing at any speed.
4. **Superweapon timers.** The on-screen timer list holds the active superweapons that were granted a timer place, which a grant gives for `SW.ShowTimer=yes` to any house that is not passive (`superweapon::super_timer_views`, which takes no viewer; `TacticalClass::DrawTimer @ 0x006D4B50`). Ares filters it by the relation to the session's local house (`ares_presentation::ares_timer_visible`). Enemy "detected" and "activated" announcements come from construction and launch events, not from sight (`app/match_runtime/eva_producers.rs`).
5. **What the screen shows of others.** For a visible object of another house the screen draws more than `SEEN_OBJECT` lets a client read: facing and turret facing (as art), rank insignia, the deployed pose, health pips when the object is hovered or selected (any discovered object can be selected), occupant pips of occupiable buildings, the repair wrench, the tints of timed effects, the psychic-detection target line, and a detected cloaked object. It does not draw passenger or ore pips, the primary tag or rally line of a non-ally. Under Fog of War the retail screen still draws objects on explored cells, darkened; the gate hides them (`props.rs` residual).
6. **Picking is logic over draw positions.** `Tactical::PickObjectAtScreenPoint @ 0x006DA380`, ported in `app/input/entity_pick.rs`: the nearest admitted object by screen-anchor distance `dx² + dy²/2 < 200`, else the head of the clicked cell's ground list, after shroud, cloak and discovery checks. A band box takes every object whose screen anchor lies in the rectangle (`Tactical::Select_These @ 0x006DA5C0`). No sprite pixels are tested. The port ranks the objects the presentation frame registered, by their draw spans (`ScreenSpan`, from `RenderPose`), and skips what VERA's translucent fog leaves undrawn. A core pick needs those spans and that concealment computed from simulation state; whether that needs more than the voxel frame counts the headless load lacks is not yet known.
7. **Planning Mode.** The plan is simulation state (`sim/world/planning.rs`). Input is one planned MegaMission record per actor per node, then a header-only PLANCOMMIT (opcode `0x2B`). A path holds 16 nodes; an append is refused after a loop; `Enter`, `Capture` and `Eaten` end a path. The 128-unit accounting is checked by the click handler (`planning_selection_has_capacity`), not by the receiver. The `Delete` key removes the highlighted node, else the selected beacon. The record builders and the mode's input state are in the client (`app/input/planning_mode.rs`). How the simulation hands each actor its next node was not traced.
8. **Not commands.** Chat is a network message, not a simulation command. Beacons are out-of-band packets held by the client (`app/match_runtime/beacons.rs`), first eight houses only, in no save or replay. `RadarEventRequest` carries no house, and one radar event kind is produced by the renderer.
9. **Loading.** The seed first enters at `prepare_stock_offline_scenario_prefix_plan`; rules processing takes no seed. Per call the headless loader reopens archives, reparses the map, reloads scenario rules, AI and theater data, and rebuilds terrain and the world. `RuleSet` is `Clone` only in test builds and is moved into the runtime. The windowed game keeps its asset manager, native rules owner and tile-variant cache for the process (`app::process_assets::ProcessAssets`), and rebuilds scenario rules and the world per match. `Simulation: Clone` serves only the presentation copy, which has no objects.
10. **Several matches in one process.** No match state was found in a process static, and `SimRuntime` is `Send`, so two runtimes should be able to tick on two threads; no code or test shows it yet. They would share rayon's global pool, which `sim::parallel::start_worker_pool` builds once per process, so a thread count is a process setting. Construction is not isolated: `map::source::{MOD_DIR, DOWNLOADED_MAPS_DIR}` and the art-problem list (`rules::art_problems`) are process-wide, `NativeRulesProcessOwner` is a process-resident registry, and `sim/ra2_all02_diagnostic.rs` holds a diagnostic static.
11. **Capabilities and the build check.** A capability is a Cargo feature no default or release build compiles ([capabilities](../capabilities.md)). Two games play together only on one build, and the build identity hashes the sources under `src/` and `services/relay-protocol/src`, the manifests, `Cargo.lock` and every enabled feature but the test groups and the browser's thread pool ([Networking](../Networking.md), "Build check"). A feature-gated listener would therefore be a different build from the one other players run ([section 2](#2-processes-and-transports)).
12. **The local house in core.** `ControlProjection`, `SkirmishCheat`, Planning Mode commit, Ares timer visibility, the stock whole-map reveal and several announcement and placement paths read the session's one local house (`session.current_house()`). A seat interface needs a per-seat form of each.

## Design

### 1. Shape

```mermaid
flowchart LR
  subgraph Python
    T[trainers, league, evaluation] --> E[pyvera env]
    A[agents] --> E
    E --> RC[remote_controller]
  end
  RC -- "vera:api protobuf\nWebSocket or in-process" --> S
  subgraph Game process
    S[api session and state machine] --> SI[seat interface]
    S --> OB[observation builders]
    S --> Q[queries, debug, replay, state]
    SI --> ING[order check and command ingress]
    OB --> G[read gate]
    ING --> SIM[(SimRuntime)]
    G --> SIM
    Q --> SIM
  end
```

| Deliverable | Counterpart | Location |
| --- | --- | --- |
| Protocol definition and documentation | `s2clientprotocol/*.proto`, `docs/protocol.md` | `api/proto/vera20k_api/*.proto`, `docs/api/protocol.md`; generated Rust (`api/src/proto.rs`) and Python are committed and checked by `tools/api_proto.py` |
| Protocol server library | SC2's in-game API | workspace crate `vera20k-api` in `api/`, depending on `vera20k-core` only |
| Headless game server | SC2 Linux package | `vera20k-server`, a binary of `vera20k-api`, on Linux, macOS and Windows |
| API in the windowed game | SC2 retail client with `-listen` | `vera20k --api-listen` |
| Generated Python protocol package | `s2clientprotocol` Python package | `sdk/python/vera20k_api` |
| Python environment | `pysc2` | `sdk/python/pyvera` |
| Tensor converter | `pysc2/env/converter` | `sdk/python/pyvera/converter` over a Rust core |
| Training facilities | none in pysc2 | `sdk/python/pyvera_train` |

The API crate depends on the engine, never the reverse. Because it depends on core only, everything it needs must be in core: [section 27](#27-engine-work-by-owner) lists what moves.

### 2. Processes and transports

**Headless server.** `vera20k-server --listen 127.0.0.1:<port> [--ra2-dir <dir>] [--mod <folder>] [--threads N]`. No window, GPU, audio or network transport. One match at a time, any number of connections. `--threads` sizes the process's worker pool before it starts. This is the training process.

**Windowed game.** `vera20k --api-listen 127.0.0.1:<port>` starts the normal game with the listener. One connection takes the local player's seat, or watches. The match is an offline Skirmish the API creates, or one the player, the lobby or a launcher (`-SPAWN`) starts. The listener is compiled into every desktop build and is off unless the flag is given: a Cargo feature would make the agent's game a different build ([finding 11](#findings)), and it must be the same build as the other players' to join their room. Adding the listener changes the build identity once, like any release; it adds no packet fields. The crate's own files under `api/` are outside the hashed paths, but its dependencies are in `Cargo.lock`, which is hashed, so a change to them changes the build. The browser build has no listener.

**In-process.** A Python extension module links `vera20k-api` and exposes one function: request bytes in, response bytes out, with the same messages and state machine. It is a transport, never a second API, and it is built only once measurements show the socket matters ([section 25](#25-training-facilities)). The crate that builds it uses `pyo3` and sits outside `default-members`.

**Wire format.** Each WebSocket binary message is one serialized `Request` or `Response`. Requests on a connection execute in arrival order; responses come in that order and echo the request `id`. Every response carries the server's `status`: one server holds one match, so every connection reads the same one. A request with no body or an unknown body is a protocol error (`Response.error`, status unchanged); a well-formed request that cannot be served returns its own typed error enum and `error_details`; warnings travel in `Response.error` beside a successful body. Enum numbers are pinned in the `.proto` files in phase 1 and never reused. Grids and layers travel as SC2's `ImageData{bits_per_pixel, size, data}`: row-major, 1, 8 or 32 bits per value.

**Endpoint and authority.** `ws://127.0.0.1:<port>/veraapi`, with exact `Host` and `Origin` checks. In `0.x` the listener binds loopback only; a remote actor runs the server beside itself or tunnels. Three roles, checked on every request:

| Role | Gets its credential | May send |
| --- | --- | --- |
| Admin | from the launcher, through the process environment | everything: `create_game`, `restart_game`, `start_replay`, `step` of a match with no participant, `debug`, state save and load, `save_replay` of a running match, file paths, `quit` |
| Seat | from `ResponseCreateGame.seat_tokens[]`, one per participant, valid for that match | `join_game` for that seat, `observation`, `action`, `step`, `query`, `data`, `game_info`, `leave_game`, `ping`; `save_replay` once the match has ended |
| Observer | from `ResponseCreateGame.observer_token`, when the match admits observers | `join_game` as observer, `observation`, `obs_action`, `data`, `game_info`, `ping` |

A seat connection cannot name another house, read another seat's observation, reach the host's files, or obtain the replay of a running match, which holds every player's commands. Map and replay bytes are bounded uploads; paths are an admin's. Uploaded maps may carry Wasm modules, which run in the engine's existing sandbox and budgets. A match's kind and a seat's profile override a role's grants: in a live match the admin credential, which belongs to the local operator, grants nothing a player lacks, and it is also what lets that operator's connection take the local player's seat with `join_game` when no `create_game` issued a token.

**Limits** (provisional, all configurable downward): 64 connections; 5 s to complete the handshake; an ordinary request at most 4 MiB; a map or replay upload, on its own request kinds, at most 32 MiB; 256 requests waiting per connection; a connection that does not drain its responses for 30 s is dropped. Sizes are checked before allocation. Every field a client sends is outside data: it is clamped or refused with a result code and never panics the game; the server fuzzes its decoder and action path.

**Dependencies.** `prost` for Rust messages, with generated code committed and regenerated by `python -m tools.api_proto --write` (`--check` in CI), so no build needs `protoc`. `tungstenite` is already in the lockfile for the lobby client.

### 3. Lifecycle

The statuses are SC2's: `launched`, `init_game`, `in_game`, `in_replay`, `ended`, `quit`, and `unknown`, which is a diagnostic value and never a state requests are valid in. The request table is this protocol's own.

| Request | Valid in | Leads to | Note |
| --- | --- | --- | --- |
| `create_game` | `launched`, `ended` | `init_game` | admin |
| `join_game` | `init_game`; `launched` on a windowed game whose match the lobby or a launcher started | `in_game` | returns the seat's `player_id`; blocks until every participant has joined, as SC2's does |
| `restart_game` | `ended`, `in_game` | `in_game` | admin |
| `start_replay` | `launched`, `ended` | `in_replay` | admin |
| `leave_game` | `in_game`, `in_replay`, `ended` | `launched` | |
| `quick_save`, `save_state` | `in_game` | — | admin; server matches |
| `quick_load`, `load_state` | `in_game`, `ended` | `in_game` | admin; server matches |
| `step` | `in_game` and `in_replay`, without realtime | same, or `ended` | returns the frame reached |
| `observation`, `game_info`, `data`, `query` | `in_game`, `in_replay`, `ended` | — | |
| `action` | `in_game`, participants | — | |
| `obs_action` | `in_game` observers, `in_replay` | — | |
| `debug`, `map_command` | `in_game`, server matches created with `allow_debug` | various | admin |
| `save_replay` | `in_game` (admin, server matches), `ended`, `in_replay` started with `record_replay` | — | |
| `replay_info`, `available_maps`, `save_map`, `generate_map`, `ping` | any | — | |
| `quit` | any | `quit` | admin; the response is sent before the process exits |

Differences from SC2's table: `restart_game` also works during a match; `leave_game` also works in a replay and after the end; `create_game` and `start_replay` work from `ended` for any match, since seats share the process; `quit` is answered before the process exits; requests are limited by role; `save_replay` during a match is the admin's. `pysc2`'s controller differs from SC2's wire in places; `pyvera`'s follows this table.

**`RequestCreateGame`** carries everything the setup screens can set, so nothing is reachable by a player but not by an agent:

- **Map**, one of: an installed map by file name (`Dustbowl.mmx`); a local path (admin); map bytes with a name; random-map options (`map::rmg::RmgOptions`, which carry their seed). Bytes win over a name given with them. An installed name that matches several sources resolves as the game's own source resolver does, and the response reports the source it chose.
- **Mode**: a mode id of the loaded mode catalog (`MPModesMD.ini` or the mod's). An offline match admits the modes the Skirmish screen lists (the Battle and Free For All classes); a lockstep match admits every mode its LAN screen does.
- **Seats** (`player_setup[]`): `Participant`, `Computer` (difficulty `Easy`, `Normal`, `Hard`), `Observer`, or `ModAi` (a mod's controller module, RFC 0001 6i). Each has country or random, color or random, start position or automatic, team, name.
- **Options**: the fields of `SkirmishLaunchOptions` that a match reads: starting credits, unit count, tech level, game speed, default AI difficulty, short game, bases, destroyable bridges, superweapons, build off ally, crates, MCV redeploy, fog of war, shroud, tiberium growth, multi-engineer, harvester truce, alliance changes, bans, room teams, and the host rules (terrain deformation, superweapon limit, building production queue).
- **Data**: mod folder, INI root profile, the launch settings that enter the rules digest (`Ares`, `Kratos`, `NPatch`, RA2 Mode, Wasm budget), and "Allow automation".
- **Match control**: `random_seed` (the 32-bit word that seeds the scenario and main streams), `topology` (`Auto`, or `Lockstep` to force it for one seat), `realtime`, `action_delay_frames`, `join_timeout`, `seat_timeout`, `allow_debug`, `allow_whole_map_view`, `profile` ([section 20](#20-playing-the-real-game)), `record_replay`.

`ResponseCreateGame` errors: `MissingMap`, `InvalidMapPath`, `InvalidMapData`, `InvalidMapName`, `UnsupportedMode`, `MissingPlayerSetup`, `InvalidPlayerSetup` (with the row and field), `TooManyPlayers`, `RulesLoadFailed`, `ModNotFound`, `NotPermitted`. On success it returns the seat and observer tokens, the topology, and the resolved setup: the countries, colors and starts that "random" and "automatic" drew.

**`RequestJoinGame`** carries the seat token, the player name and `InterfaceOptions`: which of `raw`, `score`, `feature_layer`, `ui` and `render` to produce; the spatial camera setup; `show_cloaked`, `show_placeholders`, `raw_affects_selection`, `raw_crop_to_playable_area`, `whole_map_view`, which expensive fields to compute. A match starts when every configured participant has joined; clients join in parallel, as `pysc2` does. A participant missing after `join_timeout` fails the start for all (`JoinTimeout`). There are no port sets, host addresses or shared ports: seats of one server share a process, and a windowed game's networking belongs to its lobby or launcher. Errors: `MissingParticipation`, `InvalidObservedPlayerId`, `MissingOptions`, `InvalidToken`, `SeatTaken`, `GameFull`, `AutomationNotAllowed`, `ProfileRequired`, `LaunchError`.

**`ResponseGameInfo`**: map name, source and SHA-256; mode; topology; stepped or realtime; the mod and data settings; `rules_hash` (the simulation-configuration hash replays carry) and, once its owner is in core, the multiplayer `rules_digest`; the build identity `--version` prints; the house roster with role, requested and resolved country, color, team and the viewer's relation to each; the negotiated interface options and profile; and `StartRaw` when the raw interface is on.

**`ResponsePing`**: game version, build identity, API version, and the rules hash once data is loaded.

**Maps.** `available_maps` lists installed maps by file name with player limits and modes; there is no online map cache. `save_map{name, bytes}` writes into the server's own map folder, refuses names that leave it (`InvalidMapPath`) and data that does not parse (`InvalidMapData`). `generate_map{options}` returns a random map's bytes.

**End of time.** A match that reaches `max_game_loops` ends truncated ([section 13](#13-results-score-and-rewards)). The default, 2^19 frames, is this protocol's own choice of the same size as SC2's documented end of time.

### 4. Seats, houses and topology

- **One participant** against computers is an `Offline` session, exactly the match a person starts from the Skirmish screen. The participant's house is the session's local house, so initial sight and every other local-house path behave as in the game.
- **Several participants, or none**, is a `Lockstep` session (`ScenarioGameMode::Lan`) whose command exchange is in the server process. `sim-bench --lan` and `--watchers` already run such frames, though no source there issues commands. Every human house then has its sight initialized and its result flags written, each seat is an admitted command source with its own authority (`ControlAuthority`), and the frame takes the multiplayer route with its checksum. A match with no participant seats observers as its humans, the way a VERA room of watchers does. Phase 0 builds the in-process exchange and pins it against a real two-process LAN match by state hash.
- **The two topologies are not the same match.** They differ in command timing ([section 5](#5-time)), in rule policy the game mode selects, and in which local-house paths apply. An agent is evaluated in the topology it trained in; `topology = Lockstep` lets a single seat train as it will later play other seats or people. `game_info` and the replay name the topology.
- `player_id` in every message is the house index, from 0. Civilian and special houses are in the roster with their role, so an object's `owner` always resolves. Where SC2 uses 0 for "everyone", this protocol uses an explicit `everyone` field.
- A seat's commands carry that seat's house, stamped by the server as the engine stamps a network sender. A seat cannot name another house.
- A unit `tag` is the stable id, for the life of the timeline. It survives save and load. A disguised enemy keeps its tag and reads as what it wears; an object the viewer cannot see is absent.
- Type ids are the match's rules registry indexes (`TypeHandle`), fixed for one rules hash and different between mods. A type's stable identity is its rules ID string and kind, which `ResponseData` returns ([section 14](#14-static-data)).
- Fog planes exist for the current house and human houses. An observer's perspective on a computer house is therefore not offered until planes are kept for observed houses (E2); it is never silently replaced by the whole map.

### 5. Time

**Frames.** `Observation.game_loop` is the committed frame number F. Stepping never depends on wall time.

**The decision barrier (step mode).**

- At committed frame F a participant sends `action` requests, which are staged, and then one `step{count}`, which seals them and pledges that the seat acts next at F + `count` (`count` ≥ 1, bounded).
- When every active participant has a step pending, the match advances to the smallest pledged frame. Seats whose pledge is reached get their `ResponseStep`; the others stay pledged and cannot act earlier.
- A connection with a step pending sends nothing else until it returns. Anything it does send is answered after the step, in order, and an `action` among it is refused `StepPending`.
- Observers never vote and read only committed frames. A match with no participant is stepped by the admin's `step`, or runs in realtime.
- A participant becomes due when the match stands at its pledged frame, or at frame 0. A due seat with no step pending after `seat_timeout` is detached: its staged, unsealed actions are discarded, its house stays in the match and receives no further commands, and the detachment (frame, seat, cause) is reported to every seat and written to the match log. The same happens when a connection drops.
- When the match ends, or a seat's house is defeated, the seat's pending step returns at once with the last committed frame.

Wall time thus decides only which commands exist, never what a given set of commands does.

**Order within a frame.** Commands of several seats sealed for the same frame execute in a fixed order that does not depend on arrival between connections: sender order, which is house order unless players share a house, and each seat's in the order sent ([finding 2](#findings)). A test permutes arrival and compares hashes.

**When an action takes effect, offline.** For an action sealed after the observation of frame F, with `action_delay_frames` = D:

| Frame | What happens |
| --- | --- |
| F + 1 + D, start | the action's commands are admitted; selection and control-group changes apply now, before object logic |
| F + 1 + D, tail | orders are dispatched, after that frame's object logic |
| observation of F + 1 + D | shows the order accepted: mission, target, destination, production queue; `actions[]` echoes it with this frame; a refusal appears in `action_errors[]` |
| F + 2 + D | the object first acts on the order |

So for orders the shortest observe-act-observe-effect loop is two frames; selection and control-group changes take effect in the first. `step_mul` and the converter's delay decide when the agent next looks, not when a command executes. Phase 2 pins this table with a test.

**In lockstep** a command passes issue, the next send, the stamped execute frame, tail dispatch, and the next frame's logic. The stamp is the send policy's ([finding 2](#findings)): with MaxAhead M the delay is at least M frames more than offline. The in-process exchange uses one named policy and a configured MaxAhead; `action_delay_frames` sets that MaxAhead and is not added on top. Phase 0 fixes the policy and writes the lockstep table here. An offline delay of D does not reproduce a LAN match's rules; only the lockstep topology does.

**Live matches.** The room's timing governs and `action_delay_frames` is refused.

**Realtime mode.** The pacer advances frames at the match's game speed: the client's offline pacer or the room's rate ([finding 3](#findings)). `step` is refused. `RequestObservation{game_loop}` waits until at least that frame is committed and may return a later one, or the last one if the match ended first; in step mode the field is ignored. An action that arrives after a frame closed is admitted at the next one, unless its profile refuses it as stale ([section 20](#20-playing-the-real-game)); network logic never waits for an agent.

**Waits.** The end-of-match voice wait (`OutcomeWaitBoundary`) is a client effect the server does not install, so headless frames never wait on audio.

**Decision rate.** `step` counts and `step_mul` are in logic frames, never in host ticks or wall time. `pyvera` defaults `step_mul` to 15: one decision a game second. In wall time that is three decisions a second in a room at speed 1 (45 frames a second), which is close to `pysc2`'s default at SC2's usual speed (8 loops at 22.4 a second). In game time it is half `pysc2`'s rate (8 of 16 loops a game second); an agent that needs finer control lowers it to 5 to 8. It is a default to tune, not a limit of the protocol.

### 6. What a seat may know

One rule: **a seat's observation is what the read gate lets that player's own client read, and the gate follows the player's screen.** The gate decides, not the API, so client modules and API seats can never disagree.

| Subject | Own | Another house's |
| --- | --- | --- |
| House | Everything the sidebar and score show | Public facts: country, index, defeated, human, the viewer's relation to it |
| Object in sight now | Every `own` property | The `seen` properties (`SEEN_OBJECT`): type, owner, category, health, strength, position, cell, under construction, door, animating, tint, laser trail, image override. A disguise reads as the worn type and house |
| Object not in sight | Always present, also inside a transport | Absent: under shroud, cloaked and undetected, in limbo |
| Cell | Land type, height, waypoint and zone numbers always; overlay, ore, obstruction and passability in current sight; explored and placeable for the own house | The same |
| Superweapon | Own: ready, charge, recharge time | What the timer list shows: type, owner and time for listed superweapons, under `SW.TimerVisibility` with Ares, for this viewer |

Three classes of object field follow from [finding 5](#findings):

- `own`: read for the seat's own objects only.
- `seen`: in `SEEN_OBJECT` today.
- `screen`: drawn for a visible object of another house under a native admission rule, but not readable through the gate today. Each is added to the gate at its owner, with the draw site as evidence and its admission rule kept (rank insignia under the Ares and Phobos enemy-insignia settings, occupant pips only for occupiable buildings, the wrench under `EnemyWrench=`). Until a field is added it is `own`. Art that merely reflects state is not a licence to read the state behind it.

Rules for references and results:

- **Targets.** An order may name only an object the seat can read when the order is admitted. An unreadable tag is refused with one result (`InvalidTarget`) whether the object is hidden, dead or never existed. In step mode admission sees exactly the state the seat last observed; in realtime a refusal tells no more than the next observation does. Orders already given keep running natively, as a player's do when the target walks into fog.
- **References out of sight.** An own unit's `target`, `destination`, `transport` or `parasite` that points at an object the seat cannot read now is reported as present but unreadable: no tag, no position.
- **Live terrain.** The static grids of `StartRaw` are the map at frame 0. Changes during the match (a fallen bridge, deformed ground, a new wall) are reported for cells in sight, as the screen shows them.
- **Results** of the seat's own orders carry the receiver's reason. A reason is the consequence of an order the player could give and of state the player then sees change; none is withheld.
- **Residuals, as in RFC 0001's client reads.** A creation serial's growth tells how many objects the match has made, and zone numbers are the live map's. Both are already readable by client modules. The `fair` profile closes them ([section 20](#20-playing-the-real-game)).

**Fog and shroud** follow the match options through `FogState::shows_objects_to`. Under Fog of War the engine keeps a last-seen record only for buildings; those are reported as snapshots. The retail screen also draws other objects on explored cells darkened, where the gate hides them ([open question 9](#open-questions)). Anything else the agent remembers, it remembers itself.

**Whole-map view** is an observation option that uses the spectator viewer (`spectator` and `sees_whole_map` set). It changes no simulation state and no hash, needs `allow_whole_map_view` at `create_game`, and is refused in live matches. It serves value functions, debugging and observers; it is SC2's `disable_fog`. It must never reach an actor's policy input in an evaluated match: the converter keeps privileged tensors under separate names. Revealing the map *for the house* is a different thing, a debug action that changes the simulation.

Two tests pin this. `gate_consistency_test`: for every exported property of every object, house and cell, the API's value before any profile transformation equals `client_reads::get` for the same viewer on the same frame. `paired_world_test`: two matches that differ only in state the seat cannot see give equal observations and query answers under the `fair` profile; under `training` the same holds apart from the residuals named above and the path queries of section 15.

### 7. Raw observations

`ObservationRaw` has the player's own state, the visible objects, the map's dynamic state, and what happened since the last observation. Lists are complete and ordered by tag; the protocol never truncates silently. Caps exist only in the converter, which reports what it dropped.

**Static map data** (`StartRaw`, in `ResponseGameInfo`). Grids are in the cell frame: row index `ry − origin_y`, column index `rx − origin_x`, cropped to the bounding box of the playfield, with a mask of the cells inside the map's diamond.

| Field | Source |
| --- | --- |
| `map_size`, `local_size`, `origin`, `playable_cells`, cell-array stride | `MapHeader`, `PlayfieldBounds`, `map::cell_index::CellGrid`, the playfield diamond (to open) |
| `terrain_height` (level per cell), `ramp` | `ResolvedTerrainCell` |
| `land_type` | cell `LandType` |
| `passable[SpeedType]`, 8 grids | `Passable.<SpeedType>` |
| `zone[MovementZone]`, 13 grids of connected-area numbers | `Zone.<MovementZone>` |
| `buildable` | terrain that admits buildings, before objects and build area |
| `bridges`: deck cells and the level of each | bridge facts; a deck is a second surface over its cell |
| `tunnels`: entry and exit cells of each tube | `map::tubes` |
| `start_locations`, `waypoints` | `map::waypoints` |
| `terrain_objects` (trees, ore mines) | `TerrainObjectStore` |
| `theater`, map name, author, player limits, modes | `[Basic]`, `SkirmishScenarioRecord` |

**Dynamic map state** (`MapState`, per observation, cell frame):

| Layer | Meaning | Visibility |
| --- | --- | --- |
| `visibility` | 0 shrouded, 1 explored, 2 in sight; a flag for gap-generator cover | the seat's planes |
| `ore`, `gems` | resource amount per cell | cells in sight |
| `overlay` | overlay type id; wall owner; bridge damage state | cells in sight |
| `obstructed` | building, wall or impassable overlay | cells in sight |
| `radiation` | level per cell | cells in sight; to add |
| `crate` | a crate lies on the cell | cells in sight; to add |
| `terrain_changes[]` | cells whose height, passability or zone changed | cells in sight |

**Player** (`PlayerCommon` and `PlayerRaw`):

| Field | Source |
| --- | --- |
| house index, country, side, color | house, launch |
| `credits`, `spent_credits` | `Economy` |
| `power_output`, `power_drain`, `low_power`, `radar_online` | `PowerState` |
| `tech_level` | house |
| counts by category and by type (owned, on map), factories by kind, harvesters and refineries | `HouseTracking` |
| `idle_harvesters`, `idle_factories` | derived by the server: SC2's idle-worker count has no button here, only this number |
| `kills`, `units_lost`, `buildings_lost`, `built` | `MatchStatistics` (the split of kills into units and buildings is test-only today: to open) |
| `production[kind]`: type, progress, ready, held, the factory, queue entries in order | `FactoryRegistry` views, `queue_view_for_owner` |
| `ready_buildings[]`; `buildable[]`: type, enabled, cost for this house, at build limit, reason when disabled | `ready_buildings_for_owner`, `build_options_for_owner` |
| `superweapons[]`: type, ready, charge percent, recharge frames, suspended | `superweapon_views_for_owner` |
| `superweapon_timers[]`: owner, type, frames left, for listed superweapons | `super_timer_views`, with a viewer |
| `relations[]`: this house's stance toward each house (directed) | `house_diplomacy::HouseAlliances::is_allied` |
| `camera` (when an interface owns one) | seat interface |

Supply, larva, warp gates and vespene have no counterpart.

**Units.** One message per readable techno object (infantry, vehicle, aircraft, building). "To add" marks a field with no property today.

| Field | Meaning | Class |
| --- | --- | --- |
| `tag`, `unit_type`, `owner`, `category` | identity; disguise-aware for others | seen |
| `alliance` | self, ally, neutral, enemy: the seat's relation to `owner` | derived |
| `pos` (leptons x, y, z), `cell` | where | seen |
| `sub_cell` | which infantry spot of the cell | screen; to add |
| `movement_layer` | ground, bridge deck, air, underground | screen; to add (`MovementLayer`) |
| `foundation` | a building's occupied cells from its anchor | type data |
| `health`, `health_max`, `health_percent` | | seen |
| `under_construction`, `door_open`, `animating` | building state | seen |
| `build_progress` | build-up progress | own; to add |
| `facing`, `turret_facing` | 0..255 | own; screen |
| `rank` | veterancy rank | own; screen |
| `experience` | | own |
| `mission` | which of the 32 native missions | own |
| `queued_mission`, `suspended_mission` | the mission owner's other slots | own; to add |
| `target`, `destination`, `archive_target` | TarCom, NavCom, a building's archived object: an object or a cell | own; a psychically detected enemy's target is screen |
| `weapon_ready`, `weapon_cooldown_frames` | rearm timer | own; frames to add |
| `ammo`, `storage` (ore load) | | own |
| `transport`, `passenger_count`, `space_left`, `passengers[]` (tag, type, health, health max) | cargo and garrison; capacity is type data | own; the occupant count of occupiable buildings is screen |
| `cloaked`, `deployed`, `moving`, `online`, `parasite` | state | own; deployed and detected cloak are screen |
| `disguise_type`, `disguise_owner` | what it wears | own |
| `armor`, `weapon`, `secondary_weapon` | type facts, resolved for the unit | type data; the resolved weapon is own, to add |
| `sight_range`, `sensor_range`, `detects_cloak`, `detects_disguise` | type data and the sensor counts | own; to add |
| `rally_point`, `is_primary_factory`, `repairing`, `selling` | building controls | own; to add; the wrench is screen |
| `mind_controlled_by`, `mind_controlling[]`, `spawn_count`, `slave_count` | links | own; to add; the selected link line is screen |
| `iron_curtain_frames`, `emp_frames`, `berserk_frames`, `temporal`, `force_shield` | timed states | own; to add; their tint is screen |
| `harvest_state`, `dock` | harvester cycle, docking contact | own; to add |
| `selected`, `control_group`, `on_screen` | the seat's interface state | seat interface |
| `nearby_enemy_count`, `target_in_range`, `can_fire_at_target` | derived, expensive: opt-in | own |

No counterpart: shields, energy, buffs, add-ons, burrow, hallucination; SC2's blips and "hidden" display type (an unseen object is absent); a circular radius (the game picks by anchor, and a building's extent is its foundation); order progress (only production and build-up have progress); ideal harvester counts.

**Snapshots.** `snapshots[]` lists the buildings the seat remembers under Fog of War, from the viewer's frozen records (`vision::fog_objects::FrozenBuilding` and the per-viewer `FoggedObjectFootprintRecord`): the type from the draw records, owner, position, level and occupied cells. The record's source object id is dropped: a snapshot has no tag and no health and cannot be targeted as an object.

**Projectiles and effects.** Projectiles in sight (type, position) on request. `effects[]` lists area effects the screen shows, each with kind, cells or center and radius, and owner and relation where the game shows one: lightning storm, psychic dominator, nuclear strike, chronosphere and iron curtain activations, radiation sites, psychic reveal, gap-generator cover. A kind is listed once its producer in the simulation is confirmed ([open question 12](#open-questions)). SC2's power sources and radar rings have no counterpart: power is house-wide, and sensor coverage is the `sensor_range` of own objects.

**Events** since the last observation, each with its frame: own and seen objects that died (tags); the forwarded kinds RFC 0001 defines for a player (`Commanded`, `OrderRefused`, `TakeDamage`, `Killed`, `Birth`, `AttackedBy`), with `other` empty when it is not readable; captures and ownership changes of seen objects.

**Alerts.** The announcements the player hears and the radar events the player sees, with a cell where there is one: unit lost, base under attack, ore miner under attack, ally under attack, insufficient funds, low power, construction complete, unit ready, cannot deploy here, new construction options, building captured, tech building lost, each superweapon's ready, detected and activated, player defeated, new rally point, structure sold, repairing, promoted, trigger text and timer events. The producers are in the simulation (`SimSoundEvent`, `RadarEventRequest`, `TriggerEffect`) and in the client's `eva_producers.rs`; which the local player receives is decided in `sound_dispatch.rs` and `render/radar/events.rs`. Both move to a per-viewer filter in core that the client and the API use, and `RadarEventRequest` gains the house it lacks (E6). SC2 alerts for add-ons, larva, MULEs, Nydus, research, upgrades, gas, exhausted resources and warp-in have no counterpart.

**Chat** received since the last observation: `ChatReceived{player_id, channel, text}`.

**Delivery.** Events, alerts, chat, action echoes and errors are numbered per viewer. Each observation carries the range it covers, so a repeated read or two observations of one frame are unambiguous; a range the server no longer holds is reported `HistoryLost`. Results at the end of a match stay readable in `ended`.

**Cost.** Lists are built from the store's owner and cell indexes, not by scanning every object per seat. The 20,000-unit match is a test case ([section 26](#26-determinism-safety-and-performance)).

### 8. Raw actions

`RequestAction` carries a batch of actions, each with a client-chosen `action_id` echoed in results. Every action is validated and gets its own result; the batch is then admitted whole or not at all, and when one action fails validation the valid ones answer `BatchRejected`. An empty batch is the no-op. `Action` is one of the following.

**Order.** The engine's own table, not a new vocabulary:

```proto
message ActionRawOrder {
  Command command = 1;            // appendix 8.3 number
  oneof target { Cell cell = 2; uint64 unit_tag = 3; }
  uint32 value = 4;               // type id, superweapon id or factory kind, per the row
  repeated uint64 unit_tags = 5;  // only where the row lists units
}
```

| # | Command | Target | Value | Units |
| --- | --- | --- | --- | --- |
| 0–5 | `Move`, `MoveToObject`, `Stop`, `Attack`, `AttackMove`, `Guard` | cell / object / none / object / cell / object, cell or none | — | units |
| 6–8 | `DeployMcv`, `UndeployBuilding`, `SetRally` | none / none / cell | — | MCV / building / factories |
| 9–12 | `QueueProduction`, `SuspendProduction`, `CancelProductionByType`, `PlaceReadyBuilding` | none; cell for placement | type | — |
| 13, 14, 16–18 | `SellBuilding`, `ToggleRepair`, `UnloadPassengers`, `CaptureBuilding`, `PlantC4` | none or object | — | building / transport / engineer / units |
| 15 | `EjectBunker` | | | `NotSupported`, as in the table today |
| 19 | `LaunchSuperWeapon` | cell | superweapon | — |
| 20–24 | `ToggleInfantryDeploy`, `ForceAttackCell`, `SellWallAtCell`, `Scatter`, `TogglePrimaryFactory` | none or cell | — | per row |
| 25–27 | `Enter`, `Harvest`, `TakeProduct` | object / cell / none | factory kind 2 to 5 for 27 | units / harvester / — |

The server encodes the message into the references `check_client_order` takes and maps its `Invalid` to `InvalidArgument`. Residuals of the table are the API's too and are fixed in the table, for every user of it: `Attack` also stands for the friendly interactions the native event shares (repair, defuse, Ivan bomb), raw `AttackMove` has only the cell form, and `Enter` does not ask the entry click's action rows. Rows the table lacks for a player's remaining inputs are proposed to RFC 0001's table, each from the command the game already executes:

| Proposed row | From | Notes |
| --- | --- | --- |
| `SetOnline` | `Command::SetBuildingOnLine` | the native on-line and off-line event; the power cursor that sends it is Ares' |
| `ArchiveObject` | `Command::ArchiveObject` | a building's move-click on an object |
| `CancelAllProduction` | row 11 with `all` | an encoding of the existing row, not a new command |
| `CycleProducer` | `Command::CycleProducerFocus` | which factory of a kind builds |

**Plan.** Planning Mode is the game's queued orders; SC2's `queue_command` flag has no other counterpart. `ActionRawPlan{unit_tags, nodes[], commit}` appends nodes (an order kind and a cell or object each) to those units' paths and optionally commits. The server emits the game's own records, one planned record per unit per node and then PLANCOMMIT, and applies the game's limits ([finding 7](#findings)), including the 128-unit accounting the click handler checks. A plan over a limit is refused whole. Loop and node deletion are further actions on the same owner. The record builders are in the client today, so `Plan` arrives with the seat interface (phase 5).

**House and session actions**, which are not orders:

| Action | Through | Notes |
| --- | --- | --- |
| `Diplomacy{house}` | `Command::Ally` | toggles the seat's stance; admitted only where the game's own diplomacy input admits it (the receiver has no gate of its own: [open question 4](#open-questions)) |
| `Cheer` | `Command::Cheer` | |
| `Beacon{place or remove, cell, text}` | the beacon owner | not a command and not replayed, as in the game; between seats of one server the server relays it |
| `Resign` | `Command::Destruct` | the seat's house leaves as a player who aborts; `ExitMatch` ends the whole scenario and is not a seat's |
| `Chat{channel, text}` | the game's message path in a room; relayed between seats on the server | channels: all, allies |
| `CameraMove{center}` | seat interface (phase 5) | matters only with a spatial interface or `raw_affects_selection` |

The game has no autocast; the toggles it does have (repair, primary factory, deploy, on-line) are orders.

**Checks.** Issue time: the house is the seat's; target and value kinds fit the row; every unit entry is the seat's object; a named target is readable ([section 6](#6-what-a-seat-may-know)); limits hold. Execution time: the receiver's checks against the state at that moment, exactly as for the same click. A unit that is gone or no longer the seat's drops out of the order; the rest proceed. Duplicate tags in one order count once.

**Availability in raw mode** is a mask from static signatures (which commands a type can take) and the seat's own state (what is buildable, ready, charged). It is a hint relative to its observation, not a guarantee of admission. The exact per-unit answer the cursor gives comes with the seat interface ([section 15](#15-queries)).

**Selection.** Raw orders name their units and never read the house's selection. With `raw_affects_selection` the admitted units of the last order become the seat's selection, through the game's own `Command::Select`, as if the player had boxed them; without it raw orders leave selection alone. The option arrives with the seat interface.

**Limits.** Three regimes exist: a module's `order` (256 orders and 4,096 unit entries a frame), a client module's automation (a per-unit and a per-house window), and a player's own input (the command list: 128 records natively, `0x8000` in VERA's offline and network-source bounds, `sim::command_queue`). A seat is a player: its orders are admitted like local input, and one order may name any number of the seat's units, as one click commands a whole selection. A batch that would not fit the frame's capacity in its topology is refused whole (`RateLimited`), never split. The server's own cap on actions per frame per seat is part of the profile ([section 20](#20-playing-the-real-game)).

**Abilities.** For tools that want SC2's shape, `ResponseData.abilities` expands the table into one ability per (command, value): `Move`, `Attack`, …, `Produce_<TypeID>`, `Place_<TypeID>`, `Launch_<SuperWeaponID>`, with target kind and the type involved. Ability ids are fixed for a rules hash.

### 9. Action results

- `ResponseAction.result[]` answers each action at issue time, by `action_id`: `Success`, or why it was not admitted.
- `ResponseObservation.action_errors[]` reports refusals at execution: `action_id`, the unit where there is one, the command, the reason, the frame.
- `ResponseObservation.actions[]` lists the seat's actions that executed since the last observation, each as it was sent, with its `action_id`, its frame and the units it applied to. In a replay it lists the observed player's executed commands, decoded as [section 17](#17-replays) describes. As in SC2, an action is reported after it executes, so the observation that carries it is later than the one it was decided on.

Reasons: the protocol's own `InvalidArgument`, `InvalidTarget`, `NotSupported`, `NotParticipant`, `StepPending`, `RateLimited`, `NotPermitted`; and the receiver's, from `sim::command::CommandRefusal`: `Other`, `Gone`, `IllegalTarget`, `Prerequisite`, `QueueFull`, `CannotPlace`, `NotReady`, `Vetoed`. RFC 0001's table also names `IgnoresOrders` and `CannotAfford`, which no receiver produces today. gamemd refuses most commands silently and SC2's 214 result codes describe mechanics this game lacks, so the API reports no finer reason than the receiver has. Where a query can explain a refusal (which placement cells are blocked, whether a shooter can engage), the query does. An order can also be admitted and fail later in ways that are not refusals (the unit never arrives): the agent sees that in the unit's state, as a player does.

Engine change (E4): the command step records each command's outcome for any Rust consumer, extending `FrameEffects::with_command_applied` to every command and to the refusal reason; the module events are raised from the same record.

### 10. The seat interface

The spatial and interface layers need what the windowed game's input code holds for the local player: a camera, a selection, order modes, the sidebar strips, and the rule that turns a click into commands. Today those live in the client crate, bound to the window and to the session's one local house. A headless seat cannot use them, and a second copy would be a defect.

The plan extracts a **seat interface** into core: one owner of player-interface state and decisions, with no window, GPU or audio, constructed for a named house. The windowed game holds one for the local player and feeds it mouse and key input; the API holds one per seat and feeds it API actions. Both get the same commands out.

| Part | Today (client crate) | In the seat interface |
| --- | --- | --- |
| Click resolution: selection + hovered object or cell + modifiers + order mode → action → commands | `app/input/context_order/*` over core queries (`Simulation::cell_move_action`, `entry_click_action_with`, …) and `ControlProjection` | Decision functions and command builders move to core, with a `ControlProjection` for any seat; scheduling, sound and cursor art stay as client adapters |
| Cursor action | `app::types` cursor enum, `app/input/cursor.rs` | A core enum the client maps to cursor art and the API returns from a query |
| Picking | `app/input/entity_pick.rs` ([finding 6](#findings)) | The pick and the band-box rule move to core, over draw spans the seat interface computes from simulation state; the client passes the spans of its presentation frame |
| Selection policy: point, band box, Shift, type select, next and previous, combatants, health and veterancy navigation | `app/input/{entity_pick, dispatch/selection, selection_navigation}.rs`; the selected bit and `Command::Select` are already in the simulation | Policy moves to core |
| Control groups: assign, add to selection, recall, center | `app/input/dispatch/control_groups.rs`; membership is in the simulation (`Command::AssignControlGroup`) | Policy moves to core; the client keeps the simulation's membership and command, an API seat keeps its own lists |
| Order modes: sell, repair, on-line toggle, placement, superweapon targeting, beacon, Planning Mode | `app/input/state.rs`, `app/input/planning_mode.rs`, the dispatch modules | State machine and the planned-record builders move to core |
| Sidebar: four tabs, cameo order, per-cameo state, strip scroll, what a left or right click on a cameo does | `app/sidebar_projection.rs`, `ui/sidebar/{mod, cameo_order}.rs`, `app/input/sidebar_eva.rs` | The projection and click semantics move to core; drawing, layout and sounds stay |
| Camera: position, tactical viewport, scroll bounds | `app/input/camera.rs` | Position and clamp in core, size given by the client or the API's camera setup |
| World ↔ screen projection | core `map::terrain` | Used as is |
| Radar: cell ↔ radar pixel, what the radar shows, radar events | `render/radar/{geometry, projection, visibility, events}.rs` | Projection, per-viewer visibility predicate and event admission move to core; drawing stays |
| Announcements | `app/match_runtime/{sound_dispatch, eva_producers}.rs` | The per-viewer filter moves to core |

The extraction goes one part at a time, each a chain of its own that moves the code, switches the client to it and deletes the old site. It changes no behavior of the windowed game: each chain's tests pin the commands a recorded input produces before and after. The windowed client's selection and control groups stay the simulation's, committed through the same `Command::Select` and `Command::AssignControlGroup`. An API seat keeps its own selection and control groups in the seat interface (protocols 0.10 and 0.11): they are UI state, never commands, and enter neither the frame, the replay nor the state hash. The one exception is an OFFLINE seat's group centre (protocol 0.14): it is the windowed client's own Center input, so it sends the same `Command::Select` the client sends, through the seat path.

Raw orders and raw observations need none of this.

### 11. Spatial interface

Feature layers are computed from the simulation, not rendered, and laid out the way the player's screen is, so that a click in a layer means what a click on the screen means. They serve click parity and human-like play. For learning topology the cell-frame grids of section 7 are the plainer input, and `pyvera` exposes both.

**Projection.** The **screen** layers are a camera window, at zoom 1, of the game's tactical projection (`map::terrain`: `TILE_WIDTH` 60, `TILE_HEIGHT` 30, `HEIGHT_STEP` 15 pixels). The **minimap** layers are the whole map through the radar's own cell-to-pixel mapping and its inverse (`render/radar/geometry.rs`, moved to core), at the requested resolution. Neither mapping is invertible in general: height shifts a cell up the screen, and a bridge deck and the ground under it share pixels. A spatial action uses the game's own inverse: `screen_to_cell_tactical_inverse` and then the pick on the screen, the radar's inverse on the minimap.

**Conventions.**

- A layer is an array `[y, x]` with `y` down; an action point is `(x, y)` in the same pixels. `SpatialCameraSetup` gives the resolution `(W, H)` and the viewport in tactical pixels; bin `(i, j)` covers the half-open rectangle `[j·vw/W, (j+1)·vw/W) × [i·vh/H, (i+1)·vh/H)` of the viewport, and its sample point is its centre.
- **Terrain layers** (categorical or scalar per cell) take the cell the game's inverse gives for the sample point. At low resolution a cell can fall between sample points and vanish; nothing is blended.
- **Object layers** place each readable object at its screen anchor (a building over its foundation) and come as three aligned bundles by movement layer: ground, bridge deck and air. Each bundle has its own `unit_type`, `player_relative`, `hit_points` and so on. Where several objects of a bundle fall in a bin, the one nearest the sample point by the pick's distance is shown, ties by tag.
- A layer shows what is there; **a click is resolved by the game's pick**, which returns one object or one cell and can differ from what a bundle shows where surfaces overlap. `QueryCursorAction` answers what a click at a point would do.
- **Density layers** count the anchors that fall in the bin, per bundle. Infantry sharing a cell count separately. An anti-aliased density is left out until someone needs it.
- Scalar layers carry their type and range in the spec, as `pysc2`'s `Feature` does.
- The observation carries the camera's origin, viewport and a revision number; a spatial action names the revision it was aimed with and is refused as stale if the camera has moved since.

**Camera setup.** The default viewport is the tactical area the game's layout owner yields for a 1024 × 768 window, read from that owner. `crop_to_playable_area` and `allow_cheating_layers` mean what they mean in SC2.

**Screen layers.**

| Layer | Type | Content |
| --- | --- | --- |
| `height_map` | scalar | terrain level |
| `visibility_map` | categorical | shrouded, explored, in sight |
| `land_type` | categorical | clear, road, water, rock, wall, tiberium, beach, rough, ice, railroad, tunnel, weeds |
| `resources` | scalar | ore and gem amount |
| `overlay` | categorical | wall, bridge, crate, other |
| `radiation` | scalar | level |
| `effects` | categorical | area effects of section 7 |
| `buildable`, `pathable` | flag | terrain, for the chosen speed types |
| `placement` | categorical | while a building is armed for placement: the foundation preview's valid and blocked cells, as the cursor shows |
| per bundle: `player_id`, `player_relative` | categorical | owner house; self, ally, neutral, enemy |
| per bundle: `unit_type`, `unit_category` | categorical | |
| per bundle: `selected` | flag | |
| per bundle: `unit_hit_points`, `unit_hit_points_ratio` | scalar | |
| per bundle: `rank` | categorical | where the gate admits it |
| per bundle: `unit_density` | scalar | |
| per bundle: `cloaked` | flag | own cloaked objects, and detected ones (`show_cloaked`) |
| ground bundle: `build_progress`, `active`, `powered`, `placeholder` | scalar, flag | buildings: working animation, on-line with power, and own buildings being placed (`show_placeholders`) |
| per bundle: `cargo_ratio`, `storage_ratio` | scalar | own transports and harvesters |
| per bundle: `timed_state` | categorical | iron curtain, EMP, berserk, where the gate admits it |

SC2's creep, power-field, shield, energy, hallucination, blip and buff layers have no counterpart.

**Minimap layers:** `height_map`, `visibility_map`, `camera`, `player_id`, `player_relative`, `selected`, `resources`, `alerts` (radar events and beacons), `buildable`, `pathable`, and `unit_type` only with cheating layers, because the radar shows no types.

**Radar outage.** A house without a working radar has no minimap in the game. Its minimap layers are then zero with unchanged shape, and `radar_online` is false, unless cheating layers are allowed. The raw interface is not affected: it is what the house's sight gives.

**Spatial actions** go through the seat interface, so each is the game's own input:

| Action | Game input |
| --- | --- |
| `SelectPoint{point, mode}` | click: select, toggle (Shift), all of type on screen (double-click), all of type on map (type select) |
| `SelectRect{rects[], add}` | band box; several rectangles are applied in turn |
| `Order{point, on_minimap, modifiers}` | the context click on the screen or the radar; modifiers are force fire, force move, guard, attack move |
| `UnitCommand{ability, point, on_minimap}` | a named order on the selection at a point |
| `PlaceBuilding{point}`, `SuperWeaponTarget{point}`, `SellAt`, `RepairAt`, `ToggleOnlineAt`, `BeaconAt` | the click in that order mode |
| `PlanNode{point}`, `PlanCommit`, `PlanDelete` | Planning Mode |
| `CameraMove{minimap_point}`, `CameraScroll{delta}` | radar click, edge scroll |

`Order` is the important one: the game decides whether the click attacks, moves, enters, captures, harvests, deploys or does nothing, exactly as for a player. SC2's `Smart` is this. Actions of one batch apply in order, so a selection and the order that depends on it may share a batch.

### 12. Interface observations and actions

`ObservationUI` is the state of the player's panels, from the seat interface. The panels are not exclusive: all are reported.

| Panel | Content |
| --- | --- |
| Sidebar | four tabs (buildings; defenses with the superweapon cameos; infantry; vehicles with ships and aircraft); the active tab; each strip's cameos in the game's order with type, enabled, at build limit, progress, queued count, building, held, ready, armed; scroll row |
| Superweapon timers | the on-screen list: owner, type, time |
| Top bar | credits as displayed, power output and drain, radar online |
| Modes | repair, sell, on-line toggle, placement (type), superweapon targeting (type), beacon, Planning Mode |
| Selection | single: the unit panel (type, relation, health and maximum, rank, cargo slots); multi: up to `max_selected_units` rows; cargo and garrison contents of the selection |
| Production | per factory kind: the item building and its progress, and the queue in order |
| Control groups | 10 groups: leader type and count |
| Messages | chat and trigger text lines on screen, mission timer |
| Diplomacy | each house's relation and whether an alliance change is allowed |

`ActionUI` covers the keyboard command catalog (`app/input/hotkeys/catalog.rs`: the retail `KeyboardMD.ini` commands plus VERA's, Ares' and Phobos'), so that every gameplay command a key can give has an action:

| Action | Keyboard commands |
| --- | --- |
| `ControlGroup{action, index}`: recall, set, add the group to the selection, center | `TeamSelect_*`, `TeamCreate_*`, `TeamAddSelect_*`, `TeamCenter_*` |
| `SelectType`, `SelectCombatants`, `SelectNext`, `SelectPrevious`, `SelectByHealth`, `SelectByVeterancy`, `Follow` | `TypeSelect`, `CombatantSelect`, `NextObject`, `PreviousObject`, `HealthNav`, `VeterancyNav`, `Follow` |
| `Stop`, `Guard`, `Scatter`, `Deploy`, `Cheer`, `ToggleAlliance` | `StopObject`, `GuardObject`, `ScatterObject`, `DeployObject`, `AllToCheer`, `ToggleAlliance` |
| `SidebarTab{tab}`, `SidebarScroll{rows}` | `StructureTab`, `DefenseTab`, `InfantryTab`, `UnitTab`, `SidebarUp`, `SidebarDown` |
| `CameoClick{tab, index, button}` | left: build, resume, arm placement or targeting; right: hold, then cancel. Cancelling is by cameo; the game has no cancel by queue position |
| `ToggleMode{repair, sell, online, beacon, planning}`, `DeleteMarked` | `ToggleRepair`, `ToggleSell`, `PlaceBeacon`, `PlanningMode`, Ares' power toggle; `Delete` (the highlighted plan node, else the selected beacon) |
| `Camera{center_base, center_view, bookmark set and go, center on radar event}` | `CenterBase`, `CenterView`, `View1`–`View4`, `SetView1`–`SetView4`, `CenterOnRadarEvent` |
| `MultiPanel{select, deselect, all of type, deselect all of type}` | clicks on the selection |
| `Unload` | the deploy and unload input of a transport; it unloads the whole carrier, as the game does (SC2's unload-one-passenger has no counterpart) |
| `Taunt{n}`, `FireTacticalSW{n}`, `AutoLoad`, formation line and lock, ferry, guard zone, rotate primary | their catalog entries, where the build has them and each produces a command |

Catalog commands that only change presentation (options, screenshots, statistics overlays, art toggles) have no action. SC2's select-army, select-idle-worker, select-larva and select-warp-gates, and its control-group steal modes, have no game input here; `SelectCombatants` is the nearest to select-army and is not the same thing. A parity test lists every catalog entry as mapped or presentation-only.

`Observation.abilities` lists what the current selection can do now, with whether each needs a point, from the same click-resolution code.

### 13. Results, score and rewards

**Results.** When a match ends, `ResponseObservation.player_result[]` gives each house a result, and the match an end reason:

| Field | Values |
| --- | --- |
| `result` per house | `Victory`, `Defeat`, `Tie`, `Undecided` |
| `end_reason` | `Elimination` (the house update's defeat check, with Short Game as the option sets it), `Trigger` (a map's win or lose action), `Module` (`EndFor`), `Resign`, `TimeLimit` (the episode's frame limit or `max_game_loops`), `Aborted` (an admin ended it, or the process failed) |
| `terminated`, `truncated` | `TimeLimit` and `Aborted` truncate and leave every undecided house `Undecided`; the others terminate. An ending the game reaches on the same frame as a limit wins over the limit |

Results come from the houses' own flags (`HouseState::{is_defeated, has_won, has_lost}`), not from the session's one outcome and not from the score rows, which only say who survived. Team results are the mode's, as the game decides them when the match ends. A seat whose house is eliminated while its team plays on is told so at once (`eliminated`), leaves the decision barrier, and gets its final result when the match ends; its reward is the final result. What such a seat may watch meanwhile is what the game shows a defeated player ([open question 2](#open-questions)), on an observer connection, never in the policy's input. A crashed worker yields no result: the trainer discards the episode.

**Score.** `Score` has a type and the game's own numbers first, then derived ones:

| Field | Source |
| --- | --- |
| `score` | `Economy` score (refinery deposits, kills, captures): the number the end screen starts from. It is not SC2's melee score and is not presented as one |
| `kills`, `units_lost`, `buildings_lost`, `built` | `MatchStatistics` |
| `credits`, `spent_credits` | `Economy` |
| `collected_credits`, `collection_rate` | derived from the house's income |
| `army_value`, `structure_value` | owned counts by type times the house's cost; current, not lifetime |
| `killed_value_units`, `killed_value_structures`, `lost_value_units`, `lost_value_structures` | derived from `Killed` events of readable objects; sold buildings are not losses |
| `damage_dealt`, `damage_taken`, `repaired` | derived from damage events of own objects; dealt only where the event names the attacker |
| `power_output`, `power_drain`, `low_power_frames` | `PowerState` |
| `idle_factory_frames`, `idle_harvester_frames` | derived; each idle object adds one a frame |
| `apm`, `epm`, current and average | the seat's admitted actions a game minute, and those that changed a command, counted by the server; current is over the last game minute |

Derived numbers are the server's bookkeeping from frame outputs: not simulation state, not hashed, saved only as part of the API's own checkpoint state. SC2's supply, vespene, shield and energy score rows have no counterpart.

**Curriculum score.** A mini-game's map module writes the house's score with the atomic actions `SetScore` and `AddScore`, which set the game's own `Economy` score. `Score.score` reports it with `score_type = Curriculum`. This is SC2's map-set score, with the mechanism maps already have.

**Rewards in `pyvera`**, as in `pysc2`: `score_index = -1` gives the outcome at the last step (+1, −1, 0); a non-negative index selects a column of `score_cumulative` (0 is `Score.score`) and gives its per-step change; unset takes the map's default (mini-games: 0; melee: −1). `score_multiplier` applies to either. The first step has reward 0 and discount 0. A terminated last step has discount 0; a last step by time limit keeps the discount unless `discount_zero_after_timeout` is set (default off). The Gymnasium adapter returns `terminated` and `truncated` separately with the final observation.

### 14. Static data

`RequestData` returns the categories asked for:

| Table | Fields |
| --- | --- |
| `units` (techno types) | id, rules ID, UI name key, category, cost, build time, strength, armor, speed and speed type, movement zone, sight, tech level, owner and required houses, prerequisites, build limit, build category and sidebar tab, factory kind, the type that builds it, power, foundation and height, ammo, passengers and size, weapons, cloak, sensors, what it deploys into, roles (harvester, engineer, MCV, naval, occupiable, upgrade of a host building, …), whether the map's rules allow it |
| `weapons` | id, rules ID, damage, rate of fire, range and minimum range, burst, projectile, warhead, what it can target (ground, air) |
| `warheads` | id, rules ID, verses per armor, cell spread, falloff, flags |
| `superweapons` | id, rules ID, kind, recharge time, targeting, power need, timer listed |
| `abilities` | the expansion of [section 8](#8-raw-actions): id, name, command, value, target kinds, whether a minimap point is accepted, the type produced or placed, footprint for placement |
| `armors`, `overlays`, `countries`, `sides`, `speed_types`, `movement_zones`, `land_types`, `missions`, `factory_kinds` | names and ids |
| `effects`, `alerts`, `end_reasons`, `result_codes` | kinds, with a label and, for effects, a default radius where the rules give one |

Values are the rules' parsed values, read through the production readers, so a mod's data is reported as the game plays it. SC2's upgrades and buffs tables, hotkeys and ability remapping (general and specific ids) have no counterpart: a command is already general, and its value makes it specific. Prerequisites are the rules' own groups, not SC2's tech aliases.

**Stable ids.** A type's identity is its rules ID. Dense ids are fixed for a rules hash and must never be carried across hashes. `python -m pyvera.bin.gen_data` asks a running game for `RequestData` and writes `static_data` and the `units`, `buildings`, `superweapons` enums for that hash into the user's cache; `pyvera` loads the table matching the hash `ping` reports. Models do not consume dense ids directly: the converter maps rules IDs to a versioned vocabulary ([section 24](#24-converter)).

### 15. Queries

`RequestQuery` batches read-only questions. Answers come in request order, one per question, each from an existing owner, under the seat's gate, with a work bound; a question that exceeds its bound or names an object or cell contents the seat cannot read answers `Unknown`.

| Query | Answer | Owner | Phase |
| --- | --- | --- | --- |
| `pathing{from unit or cell, to cell, movement zone}` | reachable or not (zone numbers); on request the path length in cells, or `NoPath` | `Zone.<MovementZone>`; the pathfinder through a read-only entry (to add) | 2 |
| `placement{type, cells[]}` | per cell: valid, in build area, and the foundation's per-cell validity | `placement_preview_for_owner_with_overlays` | 2 |
| `buildable{}` | types with enabled, cost, build limit, reason when disabled | `build_options_for_owner`, `buildable_by_player` | 2 |
| `engage{shooter, target}` | `Ok`, `Illegal`, `OutOfRange`, `NoDamage` | `engage_check` (`sim/world/techno_ai/target_scan.rs`, to open) | 2 |
| `threat{shooter, candidates[]}` | per candidate: whether the shooter's Hunt scan admits it, its threat score and the weapon slot it would use; `Refused` for a candidate the seat reads as something it is not (a disguise); `Unknown` for one the seat cannot read, and for every candidate of a shooter whose Hunt scan walks the rings (a structure, or a vehicle stopped against a target it could not hit). At most 256 candidates a query and 4096 a request; `engage` tells why a weapon cannot fire | `greatest_threat.rs` (`hunt_threats`: `Evaluate_Candidate @ 0x006F7CA0`, `Calculate_Threat_Score @ 0x0070CD10`, `What_Weapon_Should_I_Use @ 0x006F3330` and the `GetFireError @ 0x006FC0B0` probe), `Simulation::threat_scores_for` | 3 |
| `superweapon_target{type, cell}` | whether the cell is a legal target | superweapon owner | 2 |
| `abilities{unit}` | commands the unit admits now, with the unit and its type echoed | click-resolution code, per unit | 5 |
| `cursor_action{selection, target}` | what a click would do | seat interface | 5 |

SC2's "ignore resource requirements" flag is honored for `placement` and `buildable`, as a hypothetical answer.

The `threat` score tells the seat one thing it does not see: whether a visible candidate is already aiming at the shooter, because that flips the sign of the `TargetEffectivenessCoefficient` term. That is a named residual of the `training` profile; the `fair` profile has no `threat` query.

Object-dependent answers are given only for cells in sight, as the cursor behaves over shroud. Path answers are the one exception to "no more than sight": they come from the live map, as the unit's own pathfinder would decide, and so can reveal a change the seat has not seen, exactly as ordering a unit there does in the game. The `fair` profile has no path queries.

### 16. Debug

`RequestDebug` works only for an admin, in server matches created with `allow_debug`. Commands in one request apply in order, between frames. Every command that changes the simulation is applied as a recorded service input (a new `RecordedServiceInput` variant beside the scenario and cheat inputs), so a replay of a match with debug commands verifies. They use the deterministic write paths modules already have, opened to the host; `SkirmishCheat` (offline, local house only) and the non-recorded trainer flags of `sim::cheats` are not used.

| Command | Through |
| --- | --- |
| `create_unit{type, owner, cell, count}` | atomic action `CreateObject` |
| `kill_unit{tags}` | atomic action `Kill` |
| `set_unit_value{tag, health, ammo, rank, owner, mission}` | the property writes of `sim::ext_modules::writes` |
| `add_credits{house, amount}` | atomic action `AddMoney` |
| `reveal_map{house}` | a new recorded write for one house: the reveal flag (`admit_whole_map_reveal`) and the cell reveal (`reveal_allocated_map_cells`) for that owner. The stock reveal action serves the session's represented players only, offline the local house |
| `tech_all{house}`, `instant_build{house, kinds}` | house writes `IgnorePrerequisites`, `InstantProduction` |
| `end_game{house, result}` | atomic action `EndFor`; without a result the house loses |
| `set_score{house, value}` | atomic action `SetScore` |
| `trigger_action{kind, args}` | any stock or atomic action |
| `draw{text, lines, boxes, spheres}` | kept by the server; shown by the windowed game's overlay and `pyvera`'s renderer; no simulation effect. Text is placed in screen fractions or world leptons with a size in pixels; shapes are in leptons; colors are RGB |
| `test_process{hang, crash, exit, delay_ms}` | the server process, for robustness tests |
| `state_hash{owners}` | `Simulation::state_hash`, `state_hash_owners` |

SC2's control-enemy, free-cost, cooldown, food and upgrade cheats have no counterpart beyond the rows above; infinite power and invincibility exist only as non-recorded trainer flags and are left out until they have a recorded form.

`RequestMapCommand{data}` sends bytes to the map's module (`Command::ModuleMessage`), which is how a mini-game takes a reset or a parameter. It is an ordinary command: synchronized and replayed. A map without a module answers `NoModule`.

### 17. Replays

The replay is the game's (`ReplayLog`): the launch blueprint, every admitted command by frame, periodic state hashes and the ending. The API adds no second format, and extends the game's where it falls short:

- **Header** gains the build identity, the topology and the API-relevant settings. **Startup** is required for a replay the API will load; segments without it (generated maps, solo campaigns, restored matches today) are refused with the reason. A blueprint may have no local player. Loading honors the recorded mod and data settings, not stock data only.
- `save_replay` returns the replay of the match so far ([section 2](#2-processes-and-transports) says who may ask when). Matches the server creates record by default; one created with `record_replay` off answers `NotRecording`.
- `replay_info{path or bytes}` returns the map and its digest, mode, topology, seed, players with country and result, duration in frames and game seconds, build identity and rules hash, and whether the startup and interface track are present, without loading the match. SC2's MMR has no source here and is absent; APM is computed when the replay is processed.
- `start_replay{path or bytes, map bytes, observed_player_id or everyone, options, whole_map_view, realtime, record_replay}` rebuilds the match from the blueprint and plays the commands. The map is the override bytes if given, else the recorded source, else the installed map of that name, and its digest must match. `step` advances it; observations are built for the observed player exactly as in a live match. With `record_replay`, `save_replay` returns the replay up to the frame reached, which truncates or re-encodes it.
- A replay from a different build is refused with both identities named; nothing is downloaded. A replay whose hashes stop matching ends with `Diverged` at that frame.

**What a replay's commands are, and are not.** They are what the game admitted, not what the player intended. Some intent is lost: `SuspendProduction` keeps the category but not the cameo clicked, `Attack` also stands for repair, defuse and bomb clicks, a band box and the order that follows are separate commands, and the camera is nowhere, because lockstep does not exchange it. The built-in AI gives missions directly and leaves no commands at all. So:

- **Raw labels** exist for every player-controlled house of every loadable replay: its executed commands, decoded to raw orders where the order table can express them and marked unrepresentable where it cannot, each with its execution frame. `ResponseObservation.actions[]` carries them. A computer house yields observations but no labels.
- **The interface track** is an optional, unhashed, versioned section recorded per seat: each input with the frame it was decided on, the API action as sent, the selection before it, modifiers, camera and order mode, and links to the commands it produced or the refusal it got. The server records it for every seat. A windowed game records it for its local player when the player opts in. Spatial and interface labels exist only where the track does; a camera inferred from commands is never presented as a label. A seat's track is never given to another party.
- **Alignment.** As in `pysc2`'s replay converter, a training sample pairs the observation *before* an action with that action; the delay to the next action is recorded separately from the delay between issue and execution. With the track, the decision frame is known; without it, only the execution frame is, and the sample says so.

**Corpus.** No corpus exists yet: the game keeps the newest 20 diagnostic replays locally. Collecting human replays is opt-in, needs somewhere to send them, and is outside this RFC beyond the format; each collected replay carries a manifest (build, rules hash, map digest, provenance, track coverage, verification verdict). Skill labels are missing unless a trusted rating source exists. The first corpus is self-generated: scripted bots and agents, which act through commands.

### 18. Reset, save and load

Two different things, kept apart:

**Seeded reset** starts a new episode. `restart_game{seed}` and `create_game` build a match from launch settings and a seed. The server does not repeat what the seed cannot change ([finding 9](#findings)): it holds one asset manager and one native rules owner for the process, as the windowed game's `ProcessAssets` does, and caches the parsed map and the scenario rules products keyed by map digest, rules hash and options. That owner moves to core and is shared with the app (E9). What still runs per episode is what the seed touches: terrain variants, house and start draws, world construction, path and zone products. `pyvera`'s `reset(seed, options)` derives every random choice of an episode (map from a list, countries, starts, opponent, delay) from a master seed and the episode's id by a versioned rule, one stream per purpose, independent of the order workers finish in, and reports the requested and the resolved setup.

**Checkpoint** restores an exact state. `quick_save` / `quick_load` keep one in memory, as SC2 does; `save_state` returns bytes and `load_state` restores them.

- Eligibility: server matches in the offline topology at first. Lockstep server matches follow once the in-process exchange's state can be saved with the rest. Live matches never, as loading a save is refused in a network match today (`app/persistence`).
- A checkpoint is taken only at a committed frame with no step pending and no staged actions. It holds the `GameSnapshot`, every RNG cursor, commands sealed for later frames, the seats' interface state, the API's derived score and delivery counters, and the replay position.
- Loading requires the same build, map, rules, seats and interface options. It is atomic and starts a new timeline epoch: pending requests are cancelled, observation and action ids of the old timeline are invalid, the replay forks instead of appending rewound frames, and each seat reads a fresh observation before it may act.
- It must continue exactly: a test saves, plays N frames, loads, replays the same actions, and compares every hash and every observation. The stock load path may reseed streams for a loaded game; the API uses a snapshot kind that keeps them, or adds one.

Phase 0 measured the reset ([results](#phase-0-results)): 0.27 to 0.32 s, nearly all of it rebuilding rules, theater and world. Checkpoint cost is measured with the checkpoint entry (phase 3).

### 19. Multi-agent, built-in AI and observers

- **Agent against built-in AI.** Computer seats use the game's AI at `Easy`, `Normal` or `Hard`, with any country. VERA's commander personalities become a launch-row option where the rules define them (the row has no such field yet). The AI is the game's, with whatever knowledge the game gives it.
- **Agent against agent, and teams.** Several participants in one server process behind the decision barrier ([section 5](#5-time)). Teams, free-for-all and every mode work as the launch session defines them, up to the room limits of the map.
- **Mixed.** Participants, computers, mod AI seats and observers in one match.
- **Observers.** An observer connection has no house. It reads with the spectator viewer: the whole map where the match allows it, or one human player's view (`ActionObserverPlayerPerspective{player_id or everyone}`). `ActionObserverCameraMove`, `CameraFollowPlayer` and `CameraFollowUnits` move its camera; a followed unit that dies or leaves sight ends the follow. The game's camera has no distance to set. SC2's proto marks perspective and follow-units as unimplemented; here they are part of the protocol.
- **Separate processes.** Two windowed games with `--api-listen` in one LAN or relay room are also agent against agent, in real time, over the game's own network. That is the SC2 arrangement and needs nothing more from the protocol.

### 20. Playing the real game

The same agent code that trained against `vera20k-server` plays the windowed game:

1. **Offline Skirmish with a picture.** `vera20k --api-listen`, then `create_game` and `join_game` as on the server. The game draws the match; the API owns the clock in step mode or follows it in realtime.
2. **Against a human on LAN or online.** A launcher starts both games into a room (`-SPAWN`, or the lobby); the agent's game was started with `--api-listen`. The operator's connection sends `join_game` with no `create_game` and takes the local player's seat, and only that seat ([section 2](#2-processes-and-transports)). The match is realtime at the room's speed with the room's command delay.
3. **Watching.** An API observer in a room, or on a relay watch ticket, sees what a spectator sees.

On the windowed game the simulation runs on its own thread ([simulation thread](../sim-thread.md)). The API reads the live world there between frames, never the presentation copy, and hands commands to the same local command path the input code uses.

**Profiles.** A profile is a set of limits the *game* enforces on a seat, fixed when the seat joins and visible in `game_info`. Server matches may use either; a participant seat in a live match must use `fair` (`ProfileRequired`).

| | `training` | `fair` |
| --- | --- | --- |
| Interfaces | any | spatial and interface, with the camera bounding what is read; raw unit details only for objects in the camera view, elsewhere what the radar shows |
| Whole-map view, cheating layers, debug, checkpoints, action delay option | as `create_game` allows | refused |
| Tags | creation serials | numbered per seat in the order first seen; replays and labels keep the game's serials |
| Queries | all | placement, buildable, abilities and cursor action; no path or engage queries; static zone grids only |
| Replay of the running match | admin only | not until the match has ended |
| Actions | server cap only | budgets for actions per minute (sustained and burst), a minimum delay between an observation and the actions based on it, and camera moves counted as actions; values are [open question 7](#open-questions) |

Each action names the `game_loop` of the observation it was based on, which is what the reaction delay is measured from; an action based on an observation older than the profile allows is refused `Stale` rather than applied late.

**Automation in rooms.** In a live match an API seat is automation. It requires the room's "Allow automation" switch (`AutomationAllowed`), which every player's game agrees on through the personal-rules compatibility CRC. Without it `join_game` as a participant is refused (`AutomationNotAllowed`) and the player is told in the game. Offering the switch in the lobby is part of this work. The API seat's commands are ordinary local commands and nothing new crosses the network. A room still needs one build for every player, as today: a game of another build is refused at the build check as before, and a game rolled back to a build without the listener simply has no `--api-listen`. [Networking](../Networking.md) records this.

**Deadlines.** In realtime the agent has one frame interval to answer if it wants to act on the next frame. A late action that is not stale is admitted at the frame that is open when it arrives; nothing is replayed in a burst. The server publishes per-seat latency and missed-frame counters.

### 21. Rendered interface (optional)

SC2's third observation is rendered pixels. Here it is optional and last: `InterfaceOptions.render` returns the tactical picture and radar as images from the windowed game's GPU readback (the path `--tactical-capture` uses), and spatial actions accept its pixel coordinates. The headless server answers `NotSupported`, and `pyvera`'s `ActionSpace.RGB` is available only against a windowed game. Nothing else in this plan depends on it.

### 22. pyvera

The package mirrors `pysc2` module for module, so that code and habits carry over.

| `pysc2` | `pyvera` | Notes |
| --- | --- | --- |
| `env/environment.py` | same | `Base`, `TimeStep(step_type, reward, discount, observation)`, `StepType`; `reset`, `step`, `observation_spec`, `action_spec`, `close`, context manager; a `step` before the first `reset`, or after a last step, starts an episode and ignores its action |
| `env/sc2_env.py` (`SC2Env`) | `env/vera_env.py` (`VeraEnv`) | arguments below |
| `env/enums.py` | same | countries, difficulties, modes |
| `env/base_env_wrapper.py`, `available_actions_printer.py`, `mock_sc2_env.py` | same | |
| `env/run_loop.py` | same | `max_frames`, `max_episodes` |
| `env/lan_sc2_env.py`, `remote_sc2_env.py`, `host_remote_agent.py` | `env/remote_env.py`, `host_remote_agent.py` | attach to a running game; launch rooms through `-SPAWN` |
| `env/converter`, `converted_env.py` | same | [section 24](#24-converter) |
| — | `env/gym.py` | Gymnasium and PettingZoo adapters |
| `lib/protocol.py`, `remote_controller.py` | same | status-checked calls for every request; typed exceptions (`ConnectError`, `ProtocolError`, `RequestError`); connect timeout |
| `lib/sc_process.py` | `lib/server_process.py` | launch, readiness, clean up of process, port and temporary files; owned process or attach |
| `lib/run_parallel.py`, `portspicker.py` | same | |
| `lib/features.py` | same | observation and action specs and transforms |
| `lib/actions.py` | same | `FUNCTIONS`, `RAW_FUNCTIONS`, argument types |
| `lib/units.py`, `upgrades.py`, `buffs.py`, `static_data.py` | `lib/units.py`, `buildings.py`, `superweapons.py`, `static_data.py` | generated per rules hash; no upgrades or buffs |
| `lib/point.py`, `transform.py`, `named_array.py`, `colors.py`, `np_util.py` | same | plus cell ↔ tactical ↔ radar transforms |
| `lib/renderer_human.py`, `renderer_ascii.py`, `video_writer.py` | same | pygame viewer: feature layers and raw view side by side, overlays, action history, help, pause, save replay, zoom, speed and step controls, video capture; mouse and keyboard play through the API |
| `lib/stopwatch.py`, `metrics.py` | same | |
| `lib/replay.py`, `lib/replay/*` | same | replay info readers, observation stream (also paired perspectives, variable strides, the terminal sample, an action-frame index), replay converter |
| `lib/proto_diff.py`, `image_differencer.py` | same | test helpers |
| `run_configs/` | same | finds the game binary, the game folder and builds by identity; replay and map paths |
| `maps/` | same | registry with per-map defaults (players, episode length, `step_mul`, score index and multiplier); unknown and duplicate names are errors; [section 23](#23-maps-and-mini-games) |
| `agents/` | `base_agent`, `no_op_agent`, `random_agent`, `scripted_agent` | scripted agents choose targets the way the game does (below) |
| `lib/matchups.py` | none | target choice from the game's own threat scan, below |
| `bin/` | below | |
| `tests/` | [QA plan](#qa-plan) | |

**Target choice (`lib/matchups.py`).** The game already decides, for every kind of unit, which targets a unit may attack, with which weapon, and which it prefers. Scripted agents and bots use that decision rather than a second formula of their own. The decision lives in these owners:

- **Which weapon.** `What_Weapon_Should_I_Use @ 0x006F3330` and `GetWeapon @ 0x0070E140` (`sim/combat/combat_weapon.rs`). These give primary or secondary, the elite weapons, deploy fire, and an occupant's weapon in a garrison.
  - A warhead with Verses 0 against the target's armor gives way to the other weapon.
  - `NeverUse=` drops the secondary.
  - A high-flying target takes the weapon whose projectile is `AA=yes`.
  - Water targets follow `NavalTargeting=`; land cells follow `LandTargeting=`.
- **Whether it may fire.** `GetFireError @ 0x006FC0B0` and its per-class overrides (`sim/combat/fire_error.rs`) check:
  - air or ground by `AA=`/`AG=` (Kratos `AAOnly`), naval and land targeting, and range;
  - cloak and sensors, and mind control, capture and bomb states;
  - the target's other states.
- **Which target it prefers.**
  - Owners: `TechnoClass::Greatest_Threat @ 0x006F8DF0`, `Evaluate_Candidate @ 0x006F7CA0` and `Calculate_Threat_Score @ 0x0070CD10` (`sim/combat/greatest_threat.rs`).
  - Before scoring, a candidate must pass:
    - the passive-acquire gate on the selected warhead (Ares `Versus.<armor>.PassiveAcquire`);
    - `Insignificant=`, `InvisibleInGame=`, `LegalTarget=` and movement zone;
    - the house and mission masks;
    - the fire-error probe.
  - The score is 100000 plus five terms, each weighted by a coefficient of the scorer's type. Each coefficient defaults to the `[General]` key named after it with `Default` appended.
    - its own warhead's Verses against the candidate's armor (`MyEffectivenessCoefficient`);
    - the candidate's Verses against its armor, negative when the candidate already targets it (`TargetEffectivenessCoefficient`);
    - the candidate's `SpecialThreatValue`, plus `[General] EnemyHouseThreatBonus` for an enemy house (`TargetSpecialThreatCoefficient`);
    - the candidate's health ratio (`TargetStrengthCoefficient`);
    - its distance beyond the selected weapon's range (`TargetDistanceCoefficient`).
  - Fire suppression (`Supress=`, `[CombatDamage] FireSupress`) then halves the score near allied buildings.

So the stock dog attacks infantry and nothing else. Its weapon is `BadTeeth` with warhead `ParasiteDog`, whose Verses are 100% for `none`, `flak` and `plate` and 0% for every vehicle and building armor. Every other unit's choice follows the same owners and its own rules, mods included.

The plan:

- **Expose the inputs.** Static data (section 14) adds, per type:
  - the five coefficients, resolved with their `[General]` defaults;
  - `SpecialThreatValue`, `ThreatPosed`, `GuardRange`, `NavalTargeting`, `LandTargeting`;
  - the elite and occupant weapons;
  - `Insignificant`, `LegalTarget`, `DetectDisguise` and passive acquisition.

  Per weapon it adds `NeverUse` and the projectile's `AA`/`AG`. Per warhead it adds the Ares `Versus.*` ForceFire, Retaliate and PassiveAcquire flags.
- **Expose the decision.** The `threat` query (section 15) answers for a batch of candidates with the game's own owners, under the seat's gate and a work bound.
- **`lib/matchups.py`.**
  - It ranks the visible enemies for each of the seat's units with one batched `threat` query per decision.
  - It groups units by their chosen target, so a mixed army splits its fire the way each unit's Hunt scan would. The query scores with the Hunt scan (mask 0) whatever the unit's mission: the scan that looks at the whole map, not the Guard or Area Guard scan the unit may be running.
  - Its static effectiveness table holds Verses both ways: what a type does to an armor, and what it takes back. It is built from the exposed data, for decisions the scan does not make, such as what to build against the enemy types seen. That table is labelled as derived from the rules, not as the game's decision.
- **Agents.**
  - `FocusFire` and the macro bot order each group at its best-ranked target.
  - A unit the scan admits nothing for is not sent into the attack.
  - With `--counters`, the macro bot weighs its production against the enemy types it has seen,
    with the static table's damage per second per credit.
  - Units an agent leaves alone keep the game's own auto-acquisition, which none of this changes.

**`bin/` tools and what each produces.**

| Tool | Output |
| --- | --- |
| `agent`, `agent_remote`, `play_vs_agent` | run an importable agent for a number of frames or episodes, with profiling; host and client halves for a room |
| `play` | a person plays through `renderer_human`, or watches a replay from a chosen perspective, with optional video |
| `replay_info`, `replay_version` | one replay's details, or a folder's as CSV; a recursive scan by build identity |
| `replay_actions` | corpus statistics: action and unit histograms, invalid replays, crash reports |
| `reencode_replays` | re-recorded replays through `start_replay` with `record_replay` |
| `gen_actions`, `gen_data`, `gen_versions` | the function table as CSV and Python; static-data tables; the catalog of known builds |
| `map_list`, `installed_maps` | the registry's maps and settings; the installation's maps (replaces `battle_net_maps`; nothing is downloaded) |
| `valid_actions` | the action spec for given resolutions, with the flattened action count |
| `benchmark_observe`, `benchmark_replay` | latency by interface and resolution; replay conversion throughput |
| `compare_binaries` | observation and static-data differences between two builds |
| `mem_leak_check`, `check_apm` | memory and CPU over episodes against a ceiling; the game's APM count against scripted action rates |
| `run_tests` | test discovery |

**`VeraEnv` arguments:** `map_name` (a name, a `Map`, or a list to draw from), `players` (`Agent(country, name)`, `Bot(country, difficulty, personality)`, each country a value or a list to draw from), `agent_interface_format` (one for all agents or one each; a raw `InterfaceOptions` is passed through unchanged), `discount`, `discount_zero_after_timeout`, `visualize`, `step_mul`, `realtime`, `save_replay_episodes`, `replay_dir`, `replay_prefix`, `game_steps_per_episode`, `score_index`, `score_multiplier`, `random_seed`, `whole_map_view`, `ensure_available_actions`, `version`, and the match options of `create_game` (`game_mode`, `options`, `mod`, `topology`, `profile`). A value given to `VeraEnv` wins over the map's default. `battle_net_map` has no counterpart. The environment also exposes `game_info`, `static_data`, `send_chat_messages`, `save_replay` and the realtime delay histogram, as `SC2Env` does.

**`AgentInterfaceFormat`:** `feature_dimensions`, `rgb_dimensions`, `raw_resolution`, `action_space` (`FEATURES`, `RGB`, `RAW`), `camera_viewport`, `use_feature_units`, `use_raw_units`, `use_raw_actions`, `max_raw_actions`, `max_selected_units`, `use_unit_counts`, `use_camera_position`, `show_cloaked`, `show_placeholders`, `action_delay_fn` (a per-action delay in frames, applied by holding the action back in step mode), `send_observation_proto`, `crop_to_playable_area`, `raw_crop_to_playable_area`, `allow_cheating_layers`, `add_cargo_to_units`. No counterpart: `show_burrowed_shadows` (a tunnelling unit's surface ripple is drawn by the game and reported as its movement layer) and `hide_specific_actions` (there are no specific and general ability ids to choose between).

**Observation keys.** Axis conventions follow `pysc2`; names, widths and contents are this game's and are pinned, with dtypes, in `features.py`. `n` is variable.

| Key | Shape | Content |
| --- | --- | --- |
| `game_loop`, `map_name` | (1), (0) | |
| `player` | (k) | house, credits, power output, power drain, low power, radar online, tech level, counts, idle harvesters, idle factories |
| `score_cumulative` | (k) | the fields of [section 13](#13-results-score-and-rewards), `Score.score` first |
| `score_by_category` | (c, 2) | owned, killed and lost value; units and structures |
| `score_by_vital` | (3, 1) | damage dealt, taken and repaired; health is the only vital |
| `available_actions`, `last_actions`, `action_result`, `alerts` | (n) | `action_result` holds late errors, as in `pysc2`; raw mode has no `available_actions` |
| `single_select`, `multi_select`, `cargo` | (n, 7) | type, relation, health, health max, rank, cargo, build progress |
| `cargo_slots_available`, `control_groups` | (1), (10, 2) | |
| `build_queue`, `production_queue` | (n, 7), (n, 3) | the selected factory's queue; every factory kind's item, progress and queued count |
| `sidebar`, `superweapons`, `superweapon_timers` | (4, n, k), (n, k), (n, 3) | |
| `feature_screen`, `feature_minimap` | (planes, y, x) | |
| `rgb_screen`, `rgb_minimap` | (y, x, 3) | windowed game only |
| `feature_units`, `raw_units` | (n, k) | columns pinned in `FeatureUnit`: every unit field of section 7 the gate admits, plus `is_selected`, `is_on_screen`, screen `x`, `y`; only raw rows carry tags |
| `feature_effects`, `raw_effects`, `radar_events` | (n, k) | |
| `unit_counts` | (n, 2) | |
| `camera_position`, `camera_size` | (2) | |
| `home_country_requested`, `away_countries_requested` | (1), (n) | several opponents, unlike SC2's one |
| raw grids of section 7 | (y, x) each | cell frame |
| `_response_observation` | callable | with `send_observation_proto` |

SC2's `upgrades` and `radar` rings have no counterpart.

**Actions.** `FUNCTIONS` (spatial and interface) and `RAW_FUNCTIONS` are id- and name-indexed with typed arguments: `screen`, `minimap`, `screen2`, `control_group_act`, `control_group_id`, `select_point_act`, `select_add`, `sidebar_tab`, `cameo_id`; raw: `world`, `unit_tags`, `target_unit_tag`. SC2's `select_unit_act` and `select_unit_id` have no counterpart: they click the multi-select panel, and the game has none. Both have `no_op`. There is no `queued` argument: queuing is the plan functions. Function families:

| Family | Functions |
| --- | --- |
| Context click | `Smart_screen`, `Smart_minimap`; raw `Smart_pt`, `Smart_unit` once the seat interface exists |
| Orders | `Move`, `Attack`, `AttackMove`, `ForceFire`, `Guard`, `GuardArea`, `Stop`, `Scatter`, `Deploy`, `Enter`, `Capture`, `PlantC4`, `Harvest`, `Unload`, each as `_quick`, `_screen`, `_minimap` where it takes a point, and raw `_quick`, `_pt`, `_unit` |
| Production | per type: `Build_<Type>_quick`, `Hold_<Type>_quick`, `Cancel_<Type>_quick`, `Place_<Type>_screen`; `TakeProduct_quick`; `Rally_screen`, `Rally_minimap`; `SetPrimary_quick`; `Sell_quick`, `Repair_quick`, `SetOnline_quick` |
| Superweapons | per type: `Launch_<SuperWeapon>_screen`, `_minimap` |
| Selection and groups | `select_point`, `select_rect`, `select_control_group`, `select_type`, `select_combatants`, `select_next`, `select_previous` |
| Interface | `sidebar_tab`, `sidebar_scroll`, `cameo_click`, `toggle_mode`, `plan_node`, `plan_commit`, `plan_delete`, `move_camera`, `diplomacy`, `cheer`, `beacon` |

Per-type functions are generated from static data, with ids frozen for a rules hash. Where SC2's families map onto something the game has, the game's own input is used: morphing is `Deploy` and `UndeployBuilding`, a harvester's return is `Enter` on a refinery, and a building upgrade is placed like a building. SC2's patrol, hold position, halt, lift and land, burrow, research, cloak toggles, load-all and unload-one have no counterpart; `Guard` and `GuardArea` are the game's nearest to hold and patrol and are not the same.

### 23. Maps and mini-games

- **Melee maps** are the installation's: `available_maps` lists them with player counts and modes, and the registry names them by file. None is redistributed. There are no ladder pools to pin.
- **Synthetic maps** (`Flat32` … counterparts) come from the existing map writer and are committed: they are ours.
- **Random maps** come from the game's generator with a seed, for training on maps never seen twice.
- **Mini-games** are small maps with an embedded simulation module that spawns the scenario, keeps the score, respawns and ends the episode. The seven below are this game's targets, shaped after `pysc2`'s documented definitions; they are not claimed to be equivalent tasks. Times are game seconds (15 frames each). Unit choices are provisional and tuned in phase 3 so that a scripted agent beats a random one by a wide margin; scripted and random scores are published as baselines.

| Mini-game | After `pysc2`'s | Setup | Score | Ends |
| --- | --- | --- | --- | --- |
| `MoveToBeacon` | MoveToBeacon | one GI; a marked cell | +1 each time the GI reaches the mark, which then moves | 120 s |
| `CollectCrates` | CollectMineralShards | two GIs; 20 crates | +1 per crate; a new 20 when all are taken | 120 s |
| `FindAndDefeatDogs` | FindAndDefeatZerglings | three GIs, 25 attack dogs, shroud on; with a camera interface the camera matters | +1 per dog, −1 per GI lost | 180 s, or all GIs dead |
| `DefeatRhinos` | DefeatRoaches | nine GIs against four heavy tanks | +10 per tank, −1 per GI lost; when all tanks die, five more GIs and four new tanks, survivors moved back and not healed | 120 s, or all GIs dead |
| `DefeatConscriptsAndTerrorists` | DefeatZerglingsAndBanelings | nine GIs against six conscripts and four terrorists | +5 per kill, −1 per GI lost; when all enemies die, four more GIs and a new wave, survivors moved back and not healed | 120 s, or all GIs dead |
| `CollectOre` | CollectMineralsAndGas | a refinery, miners, a construction yard | credits collected | 300 s |
| `BuildGIs` | BuildMarines | a construction yard, power, credits; restricted actions | GIs built | 900 s |

  Ones only this game has, added after the seven: `CaptureTechBuildings` (engineers), `GarrisonAndHold`, `PlaceBaseDefense` (placement and build area), `SuperweaponTiming` (charge and target). `NavalLanding` and `BridgeChoke` need water, cliffs and bridges, which the map writer cannot produce yet: they wait for the writer to grow or for hand-made maps.

### 24. Converter

The converter turns an `Observation` into fixed-shape tensors and tensors back into actions, configured once per episode by a settings message, with the two modes `pysc2`'s has:

- **Raw mode**: `entities[N, F]` with `entity_valid[N]` and per-field validity, padded to a configured maximum in a fixed order (own actionable, other visible, own cargo, each by tag; then snapshots by cell); the player vector; minimap-frame and cell-frame layers; masks for function, value, unit selection and target; actions as (function, delay, unit selection as row pointers with an end marker, target unit as a row pointer, world position). An optional camera mode limits entities to a virtual camera, as `pysc2`'s raw converter can.
- **Visual mode**: screen and minimap feature layers (not RGB), the interface panels, `available_actions`, and actions as (function, arguments, delay), where arguments include screen or minimap points and the non-point arguments of interface functions.

Rules:

- The settings message fixes every width: `N`, `F`, selection length, layer list and resolution, vocabulary sizes, which privileged outputs exist. Specs are computed from settings alone. Each output has a pinned dtype, shape, padding value, unknown value and mask polarity (1 means allowed).
- `delay` is the number of frames until the agent wants its next observation, as in `pysc2`; it is not execution latency.
- Tags stay outside model inputs. Row pointers are valid only against the observation they were produced from, and the converter refuses others.
- Type ids are mapped from rules IDs to a versioned vocabulary file with an unknown entry. A shard and a checkpoint record the converter version, settings, vocabulary and rules hash they were made with, and loading refuses a mismatch.
- Privileged inputs for a critic (the opponent's observation, whole-map view) are separate, named outputs, never part of the actor's signature.
- Overflow beyond `N` is reported (`dropped_entities`), a label that points at a dropped row is masked, and for imitation data the share of labels that survive the cap is measured before a cap is chosen. Nothing in the format requires attention over all pairs of 20,000 entities.
- It also emits the supervised target for replay data, and can force a recorded action and delay when re-running an episode.

Legality and visibility are decided in the game; packing, normalization and vocabulary mapping in the Rust converter; batching and model transforms in the trainer. `converted_env.py` wraps it as a `dm_env` environment with per-agent converters and the turn bookkeeping for several players.

### 25. Training facilities

Built in two stages, so that nothing is engineered before it is measured.

**First stage, with the raw environment (phase 3 onward).** One game process per actor over the WebSocket, one simulation thread each; a subprocess vectorized environment; a scripted macro bot through raw actions; PPO on mini-games and against built-in AI; a fixed evaluation ladder; episode logs with build identity, rules hash, map digest, seed, resolved setup, profile and converter settings; a watchdog that replaces a crashed or hung game process and discards its episode rather than inventing a result.

**Second stage, where measurements call for it.**

| Facility | Content |
| --- | --- |
| Transport | the in-process transport and shared-memory observations, if the socket and serialization show up in the profile; one match per process until construction's process-wide state is gone ([finding 10](#findings)) |
| Inference | batched on the accelerator with a bounded wait; each trajectory records the policy version that produced it |
| Learner | queues with back-pressure from actors; policy lag reported |
| Opponents | built-in AI at each difficulty and country; scripted agents; frozen checkpoints; other learners |
| Self-play and league | matchmaking over a versioned pool of checkpoints (prioritized fictitious self-play), main agents and exploiters, payoff tables, Elo and TrueSkill |
| Imitation learning | replay corpus → filters (startup present, verifies, complete, labels supported) → `replay_actions` statistics → converted shards split by match, not by frame → supervised pretraining |
| Reference agents | an entity-list policy (transformer over units, pointer heads for unit and target selection, spatial head); a spatial policy over feature layers |
| Algorithms | supervised learning and a V-trace actor-learner beside PPO; the environment is framework-neutral |
| Evaluation | maps × countries × built-in difficulties × seeds with swapped starts and held-out maps; frozen policies; the topology and profile the agent trained in; win rates with intervals computed over matches; ties, time limits and failed episodes counted separately; mini-game score tables against the published baselines |
| Measurement | frames, decisions and samples a second; queue, serialization and inference latency percentiles; reset time; CPU and memory per worker |

### 26. Determinism, safety and performance

- **Reading never writes.** Building an observation, answering a query or attaching a client changes no simulation state. A test plays the same seed and actions with and without observations requested and compares every periodic hash.
- **Actions are commands.** Everything that changes the match enters as a command or a recorded service input. That is what makes API matches replay.
- **Process faults.** A failed frame (`FrameAdvanceError`) ends the match with an error status and keeps the process and the replay.
- **Threads.** A training process runs one match on one simulation thread. Two matches in one process are not relied on: nothing shows it works yet, and construction shares process-wide state ([finding 10](#findings)).
- **Budgets, to measure.** Phase 0 recorded the first baseline on the development machine: frames a second headless with one seat and one to seven computers, and reset time with the archives kept ([results](#phase-0-results)). Observation build time per seat for raw, spatial and interface, checkpoint save and load, memory per worker, and the targets for all of these are set as their code lands, starting with phase 3. The 20,000-unit, 30-house match must still answer observations within a stated share of its frame time. These are benchmark runs, made when asked for.
- **Idle cost.** With no client attached the listener does nothing per frame and the simulation allocates nothing for it.
- **Builds.** The API crate is not part of the browser build; a change beside it keeps the [wasm check](../wasm.md#checks).

### 27. Engine work by owner

What the game itself needs, grouped by the owner that changes. Each line is one or more chains in the sense of AGENTS.md.

| # | Owner | Change |
| --- | --- | --- |
| E1 | new `vera20k-api` crate | messages, state machine, roles, listener, `vera20k-server` |
| E2 | launch and session (`skirmish_launch`, `scenario_session`, `headless_scenario`) | lockstep sessions with an in-process exchange; launches with no local player; the commander-personality row field; fog planes for an observed computer house |
| E3 | order table (`sim::ext_modules` orders, appendix 8.3) | an order entry for a host caller; the proposed rows and the residuals of section 8; target readability at issue |
| E4 | command step (`sim/world/command_schedule.rs`, `frame_effects.rs`) | per-command outcomes with reasons for any consumer |
| E5 | read gate (`sim::ext_modules::{client_reads, props}`, appendix 7) | bulk export under the gate; new properties of section 7; the `screen` class, each field with its draw site; the unimplemented house properties; the superweapon timer list for a viewer; the Fog of War difference |
| E6 | announcements and radar events | a core per-viewer filter used by the client and the API; a house on `RadarEventRequest` |
| E7 | pathfinding, superweapons, targeting | read-only path length, target-legality and engage queries |
| E8 | replay (`sim::replay`) | build identity and topology in the header; host actions as recorded service inputs, with a one-house map reveal; the interface track; blueprints without a local player; loading with mod and data settings; a public load from a replay start |
| E9 | process assets and loading | a core owner for the asset manager, native rules owner, mod and INI-root selection and the rules digest, shared by the app and the server (today `app::process_assets`, `app::rules_parts`); production headless loading of mods and launch settings; the per-digest load cache; per-load map-source and diagnostics state; checkpoints that keep RNG streams |
| E10 | seat interface (new core module) | section 10, part by part, with the client migrated; a `ControlProjection`, Planning Mode builders and commit for any seat |
| E11 | spatial rasterizer (API crate) | section 11 |
| E12 | client (`app`) | `--api-listen`, servicing on the simulation thread, API-owned stepping in offline matches, the lobby's "Allow automation" switch, the opt-in interface track for the local player, the debug-draw overlay |
| E13 | tools | `tools/api_proto`; mini-game maps on `tools/scale_map`; the writer's water, cliffs and bridges if the later mini-games are wanted |

### 28. Project contract

- Work happens on `feature/<topic>` branches from `origin/main`, one chain per PR, with focused regression tests and, for gameplay or online changes, the critic review.
- Game behavior does not hide behind a build feature. The listener is in every desktop build and switched on at run time; it changes nothing a match plays.
- Nothing the API adds changes what a match plays, so nothing new enters the rules digest. The one setting that matters between players, automation, is already in the personal-rules CRC.
- New simulation logic (queries, properties, moved interface decisions) cites the native function it ports or the Rust owner it moves from. Moved code keeps its citations.
- New state has one owner: the seat interface owns interface state; the server's score bookkeeping is derived and says so; the simulation gains no state that only one player's game knows.
- Table rows the API needs are proposed to RFC 0001's tables, so client modules and the API share them.
- Documentation: `docs/api/protocol.md` (the protocol), `docs/api/environment.md` (observations and actions, the `pysc2` `environment.md` counterpart), `docs/api/mini_games.md`, and updates to [Networking](../Networking.md) and RFC 0001's appendix.

## Parity matrix

Every capability of the two reference projects, and what answers it here. "None" means the game has no such concept.

| SC2 / pysc2 capability | Here | Phase |
| --- | --- | --- |
| WebSocket endpoint, protobuf `Request`/`Response`, ids, ordered execution, status on every response, error and warning strings | section 2 | 1 |
| State machine and legal requests per status | section 3, with its differences listed | 1 |
| `create_game`: local map, map bytes, Battle.net cached map | installed map, path, bytes, random-map options; no online map cache | 1 |
| Player setup: participant, computer, observer; race; difficulty; AI build; name | plus country, color, start, team, mod AI seat, personality; AI build: none | 1 |
| `disable_fog`, `random_seed`, `realtime` | `whole_map_view`, `random_seed`, `realtime` | 1–2 |
| `join_game`: race, observed player, interface options, ports, host ip, player name | seat token, observed player, options, name; ports and host ip: none | 1, 8 |
| `restart_game` (with `need_hard_reset`), `leave_game`, `quit` | restart always rebuilds or restores, no hard-reset flag | 1 |
| `game_info`: map, mods, players, `StartRaw`, options | sections 3, 7 | 1–2 |
| `step` with count; synchronized stepping of several clients | the decision barrier | 1, 4 |
| `observation` with `disable_fog` and realtime `game_loop` | section 5; per-request fog override: none, it is a join option | 1, 8 |
| `PlayerCommon` (minerals, vespene, food, workers, idle workers, army, larva, warp gates) | credits, power, tech level, counts, idle harvesters and factories; vespene, food, larva, warp gates: none | 2 |
| Raw `Unit`, every field | section 7; shields, energy, buffs, add-ons, burrow, hallucination, blips, radius, order progress: none; missions, rank, garrison, disguise, mind control, timed states, movement layer, sub-cell: added | 2 |
| `MapState` visibility, creep | visibility, ore, overlay, radiation, terrain changes; creep: none | 2 |
| `Event` dead units; `Effect`; `RadarRing`; `PowerSource` | events, effects; radar rings and power sources: none | 2 |
| `PlayerRaw` camera, upgrades | camera, production, superweapons, timers; upgrades: none | 2 |
| Raw unit command with ability, target, `queue_command` | order table; Planning Mode as `Plan` | 2; plan 5 |
| Raw camera move; autocast toggle | camera move; autocast: none | 5 |
| Chat action, chat received | same | 4 |
| `ActionResult` (214 codes), immediate results and late errors | section 9 | 2 |
| Actions echoed in observations with their loop | same, with `action_id` | 2 |
| `RequestData` abilities, units, upgrades, buffs, effects | units, weapons, warheads, superweapons, abilities, effects, enums; upgrades, buffs: none | 2 |
| `stableid.json`, `buildinfo/versions.json` | generated tables per rules hash; build identity | 3 |
| `RequestQuery` pathing, abilities, placement, ignore resources | plus buildable, engage, superweapon target, cursor action | 2, 5 |
| `RequestDebug` draw, create, kill, set value, game-state cheats, end game, set score, test process | section 16 | 3 |
| `map_command` | message to the map module | 3 |
| `quick_save`, `quick_load` | same, plus `save_state`, `load_state` | 3 |
| `save_replay`, `replay_info`, `start_replay` (path, bytes, map override, observed player, record) | section 17 | 4 |
| Replay versions and binaries by version | build identity check; `run_configs` picks the build | 4 |
| `available_maps`, `save_map` | same, plus `generate_map` | 1 |
| `ping` | same | 1 |
| Observer actions: perspective, camera move, follow player, follow units | section 19 | 4 |
| Feature layers, screen and minimap | section 11 | 6 |
| Spatial actions: unit command, camera move, select point (four modes), select rect | section 11 | 6 |
| UI observation: control groups, single, multi, cargo, production panels | section 12, plus sidebar and timers | 5 |
| UI actions: control groups (with steal), select army, idle worker, larva, warp gates, multi panel, cargo unload, production cancel by index, autocast | section 12; steal, army, idle worker, larva, warp gates, unload one, cancel by index, autocast: none | 5 |
| Rendered RGB interface and RGB actions | optional, windowed game only | 9 |
| `Score` with details | section 13 | 3 |
| `SC2Env`, `AgentInterfaceFormat`, `TimeStep`, specs | section 22 | 3, 6 |
| `FUNCTIONS`, `RAW_FUNCTIONS`, argument types, `available_actions`, general and specific abilities | section 22; a command is general, its value specific | 3, 6 |
| `step_mul`, episode length, score index and multiplier, discount, action delay | same | 3 |
| `run_loop`, agents (base, no-op, random, scripted) | same | 3 |
| Mini-games with defined scores and baselines | section 23 | 3 |
| Map registry, melee and ladder maps | registry over installed, synthetic and random maps; ladder pools: none | 3 |
| `renderer_human`, `renderer_ascii`, video writer | same | 6 |
| Remote and LAN environments, host and remote agent, play against agent | sections 19, 20 | 8 |
| Converter, converted environment, replay converter | section 24 | 7 |
| Replay observation stream, replay tooling, benchmarks, leak check, APM check, binary comparison | section 22 `bin/` | 4, 7 |
| Linux headless package | `vera20k-server` | 1 |
| Test suite | QA plan | every phase |

## QA plan

The tests that define done. Rust tests follow the repository's rules (focused, through production code, retail data where INI values decide); Python tests mirror `pysc2/tests`.

| Test | Property |
| --- | --- |
| `protocol_error_test` | wrong status, wrong role, malformed and oversized messages, unknown ids: typed errors with distinct exception classes, state unchanged, process alive; `save_replay` refused when not recording |
| `authorization_test` | each role and profile against each request, including `save_replay` during a match; a seat cannot read or command another; a slow client is dropped |
| `ping_test`, `versions_test` | version, build identity, rules hash reported and consistent; repeated pings; every build `run_configs` knows creates, joins and steps |
| `determinism_test` | same seed and actions → same hashes across runs; with and without observations; step sizes 1 and N; permuted arrival order between seats |
| `timing_test` | frame progression (phase 1); the tables of section 5 for each topology: admission, dispatch, echo and first effect frames, with and without delay (phase 2) |
| `visibility_test` | a seat's observation never contains an object the gate hides: shroud, fog, cloak with and without sensors, disguise, mirage, submerged, in transport; compared against the whole-map view |
| `paired_world_test` | two matches differing only in hidden state: observations and query answers equal under `fair`, and under `training` apart from its named residuals; a target that leaves sight, dies or changes owner between decision and dispatch |
| `gate_consistency_test` | every exported property, before profile transformation, equals `client_reads::get` for the same viewer |
| `obs_spec_test`, `obs_test` | exact keys, shapes and dtypes, also for agents with different formats and for passed-through options; layer and list values for placed units; snapshots; effects; camera and action delay |
| `dummy_observation_test` | a fixture builder for observations with partial overrides, used by the feature tests |
| `actions_test`, `general_actions_test` | every function encodes and executes; it decodes to itself where the command keeps its arguments, and to its canonical form where it does not (section 17); mixed selections dispatch each unit's own form |
| `order_table_test` | every command row: admitted, executed, refused with each reason; row 15 refused `NotSupported`; duplicate and foreign tags |
| `replay_obs_test` | replay observations and actions equal the live match's, frame for frame, modulo the named limits |
| `replay_verify` | an API match's replay passes `vera20k --replay-verify`; one with debug commands too; one with no local player |
| `multi_player_test`, `multi_player_env_test` | several seats: the barrier with equal and unequal steps, nobody stepping, a seat eliminated mid-step, a disconnect, a repeated step behind a pending one, assigned ids, repeated join and leave, mixed interface formats |
| `observer_test` | an observer watches an AI match to its result while the admin steps it |
| `debug_test` | create, kill, set values, credits, end game, in one ordered batch |
| `checkpoint_test` | quick save and load, state bytes round trip, exact continuation of hashes and observations with delayed commands pending, timeline epoch invalidation |
| `step_mul_override_test`, `render_test` | step spacing, the first step's ignored action; negotiated formats, layer dimensions and non-empty content |
| `spatial_golden_test` | sample points, bundle ties, clicks against the pick, cliffs, bridges over ground, a fallen bridge, low resolution, the stale-camera refusal |
| `random_agent_test`, soak | random actions over random formats, maps and players: no crash, no refusal the table cannot explain |
| `easy_scripted_test` | scripted agents reach the published mini-game scores in raw, spatial and feature-unit variants, in the expected number of steps |
| `matchups_test` | on the retail rules: the `threat` query's best admitted candidate is the live Hunt scan's pick, and asking changes no state hash; a dog's scan admits infantry and refuses a tank; the static table's values match the rules' Verses; a scripted mixed force sends no dog at the tank (`greatest_threat::tests::the_threat_query_picks_what_the_live_hunt_scan_picks`, `session::tests::a_dogs_own_scan_admits_infantry_and_refuses_a_tank`, `pyvera/tests/test_matchups.py`) |
| `host_remote_agent_test` | agent in a windowed game against built-in AI and against another agent, both seat orders, clean teardown |
| `keyboard_catalog_test` | every catalog command is an action or listed as presentation-only |
| `seat_interface_parity` | recorded player input produces the same commands through the client before and after each extraction |
| `converter_test`, `replay_converter_test` | specs from settings alone, action round trips, delays, masks, overflow counts, pointers refused against another observation, pre-action alignment, same-frame actions |
| `scale_test` | 20,000 units: observation time within budget |
| `mem_leak_check`, `benchmark_observe`, `benchmark_replay` | memory flat over episodes; throughput recorded |
| wasm check | the browser build compiles |

## Phases and acceptance

Each phase ends with something that runs. Raw-mode training is possible from phase 3.

| Phase | Content | Accepted when |
| --- | --- | --- |
| 0. Foundations | The in-process lockstep exchange and its send policy, pinned against a two-process LAN match by hash; what a reset repeats, measured; baseline timings; checkpoint continuation; the remaining open questions | Results written into this RFC, including the lockstep timing table. [Written](#phase-0-results); the exchange with its comparison is carried to phase 4, and the checkpoint continuation test and the budget targets to phase 3, where their code is built |
| 1. Protocol and server | E1, the start of E9; lifecycle requests; roles; one participant against computers; `game_info`, `ping`, maps; `remote_controller`, `server_process`, `run_configs` | A no-op agent plays a Skirmish against Easy AI to its result, headless, twice, with equal hashes. [Built](#phase-1-as-built) |
| 2. Raw interface | E3 to E7; sections 6 to 9, 14, 15 without the click queries, `Plan` and `raw_affects_selection` | `timing_test`, `visibility_test`, `paired_world_test`, `gate_consistency_test`, `order_table_test` pass; a scripted raw bot builds a base and wins against Easy AI |
| 3. Python environment (raw) | `VeraEnv`, specs, `RAW_FUNCTIONS`, agents and their damage-effectiveness target choice (`lib/matchups.py`), the `bin` tools that need no replay or renderer, score, debug with recorded service inputs, checkpoints, the seven mini-games in raw mode and their baselines; the first stage of section 25 | `pysc2`-style agents run; `matchups_test` passes; scripted mini-game scores published; a small learner improves on `MoveToBeacon`; a restored checkpoint continues to the same hash at every frame as the match it was taken from |
| 4. Many seats and replays | E2; the barrier, observers, chat; the rest of E8; `save_replay`, `start_replay`, `replay_info`; the raw label contract; replay tools | `multi_player_test`, `replay_obs_test`, `replay_verify` pass; replays convert to raw samples; a two-process LAN match's replay driven through the exchange reaches its recorded hashes |
| 5. Seat interface | E10 part by part; interface observations and actions; `Plan`; `abilities` and `cursor_action` queries; `raw_affects_selection`; the interface track | `seat_interface_parity` for every part; `keyboard_catalog_test`; the windowed game plays unchanged |
| 6. Spatial interface | E11; layers, spatial actions, `FUNCTIONS`, human renderer; the camera variants of the mini-games | Every test of the QA plan for capabilities through this phase passes (converter, live-match and RGB cases run at their own phases); a person plays a match through `renderer_human` |
| 7. Converter and training | Section 24 and the second stage of section 25; raw mode after phase 4, visual mode after phase 6 | Imitation pretraining from a scripted corpus and self-play fine-tuning run end to end; the evaluation ladder reports |
| 8. The real game | E12; realtime | 8a, after phase 4: a raw agent plays an offline Skirmish in the windowed game. 8b, after phase 6: an agent under the `fair` profile plays a human over LAN in a room that allows automation, and a room that does not refuses with a message |
| 9. Rendered interface | Section 21 | Optional |

### Phase 1 as built

Protocol 0.1 ([`docs/api/protocol.md`](../api/protocol.md)) is the part of sections 2 to 5 and 13 that one seat against computers needs: `ping`, `available_maps`, `save_map`, `create_game`, `join_game`, `restart_game`, `leave_game`, `quit`, `game_info`, `step`, `observation` (frame and results) and `debug.state_hash`. The numbers of every later request kind are reserved. A setup with more or fewer than one participant, or with an observer, is refused with `UNSUPPORTED_PLAYER_SETUP` until the lockstep topology lands (phase 4).

| Part | Where | Note |
| --- | --- | --- |
| Protocol | `api/proto/vera20k_api/api.proto` | Generated Rust and Python are committed; `python -m tools.api_proto --check` |
| Server library | `api/` (`vera20k-api`): `launch` (setup to the Skirmish screen's launch), `session` (the match and each request), `server` (listener and roles) | Depends on `vera20k-core`, `prost`, `tungstenite`, `getrandom`, `log` |
| Headless server | `vera20k-server` | One match at a time; the session runs on its own thread with the game's stack size |
| Engine seams | `headless_scenario::load_with_launch_in` (start of E9); `ScenarioSession::outcome_request` made public | The loader with a caller-held `AssetManager`, so a server opens the archives once; the current house's admitted result, which stays after the game clears the house's win flag |
| Python | `sdk/python`: `vera20k_api`, `pyvera.lib.{protocol, remote_controller, server_process}`, `pyvera.run_configs`, `pyvera.bin.{noop_match, timing}`, tests under `pyvera/tests` | `portspicker` waits for the many-server runs that need it: a server takes port 0 and reports its port |

Acceptance: `python -m pyvera.bin.noop_match --map XMP29U2.MAP --seed 1 --repeat 2` plays "The Alamo" against one Easy computer with a seat that only steps. The computer destroys it at frame 13,481 both times, with the same state hash; the same holds on two servers (`--new-server-each-time`).

What implementing changed in the plan:

- **`generate_map` and random-map setups wait for E9.** The generator is in core, but everything that prepares its inputs (`app::random_map_file`, the start staging in `app::loading`, the process asset owner) is in the client. The field numbers are reserved.
- **E2 moves to phase 4.** Phase 1 was planned with E2 (lockstep sessions with an in-process exchange, launches with no local player). One seat against computers needs neither: the Skirmish launch has its local player. E2 is built with the many-seat work that uses it.
- **A Skirmish stops at the seat's result.** Offline, the game decides the match for its one player (`MPlayer_Defeated`'s completion flags the current house only), so the computers left standing are reported `RESULT_UNDECIDED`. With one opponent a client may read that as the opponent's win; with several it is not decided.
- **End reasons are coarse for now**: `END_REASON_GAME` and `END_REASON_LOOP_LIMIT`. Section 13's finer reasons (elimination, trigger, module, resignation) need a source the simulation does not record yet; they arrive as added enum values.
- **Realtime pace.** The windowed game paces an offline Skirmish in its own client loop. The headless server uses the frame rate the Game Speed gives a network match (`net::lockstep::frame_rate_for_game_speed`).
- **Status is the server's, not the connection's**: one server holds one match, and every connection reads the same status.
- **Random rows** are resolved by the setup screen's own state machine (`skirmish_launch::ShellRandomAssignmentState`, the port of `ProcessRandomAssignments @ 0x0069B8C0`) from a stream seeded by the match seed and a constant, so the seed alone fixes them. Cooperative, which draws countries by campaign progress in the client, is not offered.
- **Build identity** in `ping` and `game_info` is the game version and the protocol version. The network build hash is computed by the client crate's build script and is not known to the server; a replay header's build identity (E8) needs it moved or recomputed.

### Phase 2 as built

Protocol 0.2 adds the raw interface to the one-seat Skirmish: `action`, `data` and `query`;
observations with the seat's house, objects, map state, snapshots, effects, projectiles and
numbered reports; `start_raw` in `game_info`; `allow_whole_map_view` and `action_delay_frames`.
Its messages are in `api/proto/vera20k_api/raw.proto`.

| Part | Where | Note |
| --- | --- | --- |
| Observation | `api/src/raw/{observe,player,map,effects,start}.rs` | Every object, other-house and cell value through `client_reads` with the seat's view; the seat's own house and sidebar from the engine's owners |
| Actions and results | `api/src/raw/{act,ledger,reports}.rs`, `session.rs` | Issue checks through `check_client_order`; sealed by the next step for F+1+D; per-command verdicts from the receiver |
| Events and alerts | `api/src/raw/{events,alerts}.rs` | RFC 0001's forwarded `SimEvent`s through the moved player filter; announcements through the moved per-viewer filter |
| Data and queries | `api/src/raw/{data,query}.rs` | Tables from the parsed rules; queries through the game's own owners |
| Python | `pyvera.lib.remote_controller` (`act`, `actions`, `data`, `query`), `pyvera.agents.scripted_raw`, `pyvera.bin.raw_bot_match` | The scripted bot wins 6 of 7 seeds tried on "The Alamo" against Easy AI, Allied and Soviet |

Engine work, by owner:

| # | Change |
| --- | --- |
| E3 | Rows 28 `SetOnline`, 29 `ArchiveObject`, 30 `CancelAllProduction`, 31 `CycleProducer` added to RFC 0001's table; `type_ref` public for the API's value encoding |
| E4 | `FrameEffects::with_command_outcome`: every command the receiver executes, whether a player sent it, and its `CommandRefusal` (`apply_one_due_command`) |
| E5 | 26 `own` object properties (IDs 235 to 260) and the `Armor` name kind; `ClientOutbox::player_events`, the per-player `SimEvent` filter, moved from the client; `client_reads::cell_in_sight` |
| E6 | `sim::announcements`: whether a house's player hears an announcement, moved from `sound_dispatch.rs` and `eva_producers.rs`; `RadarEventRequest.house` where the producer names one |
| E7 | `Simulation::engage_check_for` (one owner with the `Engage` property) and `path_length_for` (`FootClass::Find_Path`'s search without writes) |
| Other | `FactoryRegistry::strip_visits`: the sidebar strip a seat without a window lends; the diplomacy admission gate and the dialog's Allies box moved to `house_diplomacy::{alliance_change_allowed, allies_box}`; frame-0 terrain and zones kept for `TerrainChange`; read accessors for house counts, the kills split, factories, superweapon effect state |

What implementing changed in the plan, and what phase 2 leaves:

- **The seat lends a sidebar strip.** gamemd's strip (`StripClass::AI @ 0x006A8DC6`) announces a
  completed product and sends a finished unit out of its factory. A seat without the window lends
  one listing every factory it runs, so production plays as for a player; entries within a tab are
  in category order, not cameo order. `TakeProduct` stays available.
- **Values are rules IDs**, not dense numbers, in `ActionRawOrder.type` and the tables' names;
  dense `type_id`s hold for a rules hash.
- **Reports are numbered per frame** in the order actions, refusals, events, alerts; a group
  order whose destination the formation spread rewrites (`0x0064CDA0`) is matched by unit.
- **Bulk export (E5)** is `client_reads::get_many`: one reference's property list, every answer
  the one `get` gives, with the object's read decision (owner, sight, disguise) made once. An
  observation reads an object in one call for its `seen` fields and one for its `own` fields,
  and the event stream's per-frame readability pass in one call per object. `scale_test` (dev
  profile, 20,132 objects, 11,255 listed for the seat): frame 314–356 ms, observation 238–249
  ms, event pass 23 ms per frame. Reading the `seen` and `own` property lists of every listed
  object, without building units, took 176 ms through `get_many` and 819 ms one property at a
  time through `get`. What remains is the per-property reader (about 280 ns each: name dispatch
  and a type lookup per property); dispatch by property ID and the budgets of section 26 are
  phase 3's.
- **`paired_world_test`** pins what the public engine allows: two matches from one seed observe
  alike, and a whole-map read changes nothing. Two worlds that differ only in hidden state need the
  debug writes of phase 3.
- **Not delivered**: alerts `NEW_CONSTRUCTION_OPTIONS` and `NEW_RALLY_POINT` (their producers are
  the client's sidebar and click, E10), `TIMER` (no trigger effect) and beacons (phase 4); the
  radar's deduplication was delivered in phase 5 with `sim::seat_radar`;
  `EFFECT_KIND_PSYCHIC_REVEAL` (no lifetime in the simulation) and the gap
  generator's owner; an event's previous owner; the `screen` class for other houses' objects;
  abilities' footprint and minimap fields. `RATE_LIMITED` counts one batch, not every batch staged
  for a frame.
- **Seat facts from the launch.** The seat's color comes from its launch row
  (`Game_GetLinkedColor @ 0x0069A310`); an official map's title and limits come from the Choose
  Map list.

### Phase 3 as built

Protocol 0.3 adds, to the one-seat raw interface:
- the seat's score;
- the debug commands;
- quick save and load;
- the `threat` query, and the static data's targeting inputs.

`pyvera` adds the environment (`VeraEnv`, specs, raw functions, agents, `run_loop`), the
Gymnasium adapter, `SubprocVecEnv` with its watchdog, a PPO learner, the evaluation ladder and
the tools that need no replay or renderer. The seven mini-games are maps with an embedded module.

| Part | Where | Note |
| --- | --- | --- |
| Score | `api/src/raw/score.rs` | Section 13's fields; Curriculum on a map with `[VeraMiniGame]` |
| Debug | `src/sim/debug_service.rs`, `api/src/session.rs` | `DebugServiceInput`: each command a recorded service input (`RecordedServiceInput::Debug`, `ReplayLog::apply_debug`) through the atomic actions |
| Checkpoints | `src/sim/checkpoint.rs`, `api/src/session.rs` | `Simulation::checkpoint` with every module's save form, controller, log and client outbox; `quick_save`/`quick_load` keep the seat's ledger, reports, events and score. A restored checkpoint reaches the same hash at every frame, a mini-game's module included |
| Target choice | `src/sim/combat/greatest_threat.rs` (`prepare_scan`, `hunt_threats`), `Simulation::threat_scores_for`, `api/src/raw/query.rs` | The `threat` query: the shooter's own Hunt scan over named candidates, through `Greatest_Threat`'s preamble and `Evaluate_Candidate`, read-only (its Scenario draws dropped, the cell Dummy's stamps detached) |
| Environment | `pyvera.env`, `pyvera.lib.{features,actions,matchups}`, `pyvera.maps`, `pyvera.agents`, `pyvera.bin` | [Environment](../api/environment.md) |
| Mini-games | `sdk/examples/minigames`, `tools/minigame_maps.py`, `sdk/python/pyvera/maps/mini_games/` | [Mini-games](../api/mini_games.md), with the baselines |

What implementing changed in the plan, and what phase 3 leaves:

- **Mini-games as built.** The scenario was tuned so the scripted agents beat random by a wide
  margin:
  - The beacon lies 3 to 8 cells from the GI, which walks about 0.4 cells a second.
  - Markers stand in for crates: parked civilian cars of the neutral house.
  - The dogs sleep until found.
  - The computer is kept undefeated by a `Defeat` decision, not by an object of its own.
  - Matches run with Short Game off, so a house of units alone is not defeated.
  - `CollectOre` counts the ore's value as miners unload it (bales × `[Riparius] Value=`), not
    the money, which selling, refunds and production also move.
- **Target choice is the game's.** `lib/matchups.py` asks the `threat` query instead of scoring
  Verses itself (section 22).
  - With it, `FocusFire`'s mean scores over the same ten episodes (`bin.agent --seed 7`) rose
    against focusing the weakest enemy in sight: `FindAndDefeatDogs` 5.9 → 9.4, `DefeatRhinos`
    8.7 → 14.9, `DefeatConscriptsAndTerrorists` 32.6 → 78.1.
  - The macro bot, on 14 Alamo games (seeds 1 to 7, Allied and Soviet, cut at 54,000 frames):

    | Bot | Easy | Normal | Hard |
    | --- | --- | --- | --- |
    | Fixed base, 12-unit waves, game's target choice | 11 | 2 | 0 |
    | Plus base defenses, repairs, a service depot, two miners per refinery, engineers attacked first, a second refinery before the war factory, and the starting army held home until the war factory stands | 14 | 9 | 0 |

    The opening hold made the difference against Normal: without it the same bot won 3 of 14.
  - Counter production is opt-in (`raw_bot_match --counters`). It weighs damage per second per
    credit both ways (`Matchups.best_counter`), and in practice chooses only between the tank and
    the anti-aircraft vehicle once aircraft are seen. It changed nothing measurable (Easy 13,
    Normal 9). Its first form, Verses alone, lost games the fixed choice won.
- **The `threat` query's limits.**
  - Its score tells the seat whether a visible candidate already aims at the shooter. That is
    part of 0.3's one profile; the `fair` profile has no `threat` query.
  - A disguised candidate is refused unscored, as the seat would expect of what it seems to be.
  - A shooter whose Hunt scan walks the rings answers `Unknown`: that walk is not modelled.
- **The learner** improves on `MoveToBeacon`, from a mean score of 0.44 over its first 400
  episodes to 9.73 over its last 328, in 400,000 steps. On the ladder it scores 9.60, against
  scripted 9.30 and random 0.30 ([mini-games](../api/mini_games.md#learner)).
  MoveToBeacon's reward is sparse for a learner: a GI needs many consistent decisions to reach a
  beacon. The learner trains on a coarser point grid (`point_resolution`) and longer decisions
  (`step_mul` 16).
- **Not delivered:**
  - **Collected credits, collection rate and repaired value** (score fields 26 to 28) are
    reserved. The game reports none of them: refinery income goes through `give_tiberium` and
    repairs make no event.
  - **`save_state`/`load_state`** (bytes) are reserved. The stock snapshot path reseeds the RNG
    and runs the player-load resets, so it does not continue a match exactly; quick save does.
  - **Debug `draw`** waits for a renderer (phase 6).
  - **The server writes no replay** until phase 4, so its debug commands are recorded inputs
    that no file holds yet. (Phase 4 records them; see below.)
  - **`benchmark_observe`, `mem_leak_check` and `check_apm`** stay with the replay tooling
    (phases 4 and 7), as the parity matrix places them.
  - **The `fair` profile** and the per-request profile check come with phase 8.

### Phase 4 as built so far

Phase 4 is built one chain at a time. The first, protocol 0.4, is the replay chain of section 17
and E8 for the topology that exists (one seat against computers); the exchange for several seats
(E2, the barrier, `multi_player_test`), observers and chat follow as their own chains.

| Part | Where | Note |
| --- | --- | --- |
| Play-ready world | `Simulation::prepare_for_play` | The one owner of what the App's handoff sets before frame 0 (batched path searches and target scans, presented effect anims, separate turn streams, idle objects asleep); the App, the replay verifier and recorder, and every API match call it. Before 0.4 an API match did not, so it was not the world a player's match starts from, and its replay could not be captured |
| Recording | `api/src/session/replay.rs` (`Recording`) | The windowed game's offline replay: `ReplayStartup::capture` at frame 0, each frame's admitted commands, the state hash every 300 frames (`OFFLINE_REPLAY_HASH_INTERVAL`, now core's), debug commands through `ReplayLog::apply_debug`; forked by `quick_load` |
| Build identity | `src/build_hash.rs`, `api/build.rs`, `ReplayBuild` | A replay names its build: version, the checkout's source build hash (`VERA20K_SOURCE_BUILD`, the network build's walk without features, from build.rs and api/build.rs alike) and the engine's gameplay features (`phobos`, `verax`: `VERA20K_CORE_FEATURES`, core_build.rs). `start_replay` refuses another build's replay and one that names none |
| Results | `ReplayLog::house_results` | Each non-passive house's result where the replay ends, kept in its ending, for `replay_info` |
| Playback | `headless_scenario::load_replay_start`, `ReplayPlayback` | The loader and cursor of `vera20k --replay-verify`; observations are built for the observed house as in a live match, or everyone's whole map |
| Labels | `Simulation::command_label` (`ext_modules::orders`), `api/src/raw/labels.rs` | A command as the order table reads it for `Commanded`, now also with the row's plain value (factory kind, on-line switch); a windowed player's native record read by its header first (`decode_native_command_record`); labelled with the frame it executes, read before the frame that admits it; one label per click; cheer, resign and diplomacy as their actions; the strip's own mobile PLACE left out; the rest named `unrepresentable` |
| Tools | `pyvera.bin.replay_info`, `pyvera.bin.replay_actions` | Replays to raw samples: a player's observation at a frame and the labels executed until the next |
| LAN comparison | `vera20k --replay-verify-exchange <replay.json> --ra2-dir <retail-directory>` | Reconstructs transfer boundaries using the timing active at each boundary, stages native commands by source through `SeatExchange`, checks stamps and dispatch order, and compares recorded hashes |

Tests: `an_api_match_replay_with_its_debug_commands_passes_the_games_verifier` (the API's replay,
with a debug command, verified by `ReplayRunner::verify`, the code of `vera20k --replay-verify`;
it fails without `prepare_for_play`), `a_replay_shows_the_live_seats_observations_and_labels_its_orders`
(`replay_obs_test`: the seat's units and its executed orders equal the live match's at every
observation; `replay_info`; a changed recorded hash ends `DIVERGED` on its frame),
`native_records_label_by_their_header_and_the_strips_place_is_not_one` and
`pyvera/tests/test_replay.py` (save, info, conversion to samples).

Measured again on the play-ready world, which changes movement and acquisition timing
([mini-games](../api/mini_games.md#baselines)): the trained `MoveToBeacon` policy scores 9.70
on the ladder (9.60 before), and the macro bot wins 13 of 14 Alamo games against Easy, 9 against
Normal and none against Hard (14, 9 and 0 before).

What this chain leaves:

- **A blueprint with no local player** and `replay_verify` of a match with no participant are
  admitted by the observers chain (protocol 0.6); an offline launch with no human row is still
  refused, since the Skirmish rules' local player indexes its human rows.
- **The LAN comparison** reconstructs a send boundary from each recorded execution stamp; it
  cannot recover the original input time or packet arrival. A few FRAMEINFO records stamped
  beyond the replay's end cannot execute within that recorded interval.
- **Mod and data settings** are recorded and checked by the mod-launch chain (protocol 0.8).
- **The interface track** now records raw-seat inputs (protocol 0.7); selection, modifiers,
  camera and order mode, and spatial and interface labels, wait for phases 5 and 6.
- **A replay's seat color** is empty: a replay keeps no launch row for an observed house.
- **Decision frames.** Tracked labels carry the optional decision frame as well as the execution
  frame. Without a tracked decision frame, samples are aligned by execution frame.

### The exchange chain (protocol 0.5)

The second chain of phase 4 is E2: several seats of one process, each a participant's
connection, with the decision barrier of section 5. The topology is explicit and recorded;
the core's `sim::seat_exchange` is the ingress, and the API is what a program drives it with.

| Part | Where | Note |
| --- | --- | --- |
| Topology | `api/src/launch.rs` (`request_topology`), `api/src/session.rs` (`Setup::topology`) | `RequestCreateGame.topology`, or the rows' count when it is left out; `Lockstep` loads the LAN rules (`ScenarioGameMode::Lan`), records the topology, and refuses observer rows until their chain |
| Seats | `api/src/session.rs` (`Seat`, `SeatBook`) | One per participant row with its own token, connection, ledger, reports, events, alerts, score and strip state; every seat request is routed by the connection's seat. A Skirmish and a replay hold one and behave as before |
| Join barrier | `Session::join_game`, `Session::parked_join`, `server::serve_session` | A lockstep match starts when every participant has joined; a join before that parks (`Handled::AwaitJoin`) and is answered when the last arrives |
| Decision barrier | `Session::step_lockstep`, `Session::pump`, `Session::parked_step` | `step{count}` seals the seat's ledger into the exchange at the committed frame F and pledges F + count; the match advances to the smallest pledge once every active seat has pledged, and seats whose frame is reached are answered then. A defeated seat or an ended match answers at once. The listener holds the parked reply |
| Timing | `NetworkSendPolicy`, `Session::step_lockstep` (`next_send_frame`) | MaxAhead from `lockstep_timing.max_ahead_frames` or `action_delay_frames` (default 10); `send_rate` selects FrameSendRate2. The ledger's seal tick is the transfer's `execute_frame + 1`, so outcomes match |
| Frames | `Session::advance` (`advance_lockstep`), `SeatExchange::publish_strip` / `take_frame` | Every seat's strip at the boundary, the transfer, one frame whose refusals are routed to the command's owner house, then each seat's ledger, reports, events, alerts and score. No `FrameEffects::with_production_strip` in seat mode: the exchange carries the mobile PLACE |
| Detach | `Session::connection_closed`, `Session::detach_due_seats`, `Session::seat_deadline`, `server::serve_session` | A closed connection, or a seat that owes a step for `seat_timeout_ms`, is detached: the house stays, the barrier skips it, the others read `SeatDetached` (`game_loop` says when; `game_info` marks it) |
| Results | `Simulation::network_match_winners`, `Game::ended` | The match stops when the network completion decides it, or at `max_game_loops`; each seat's own defeat shows while the match runs |
| Replays | `Recording::begin` after `install_network_timing` | A lockstep match records the game's own replay; `start_replay` installs the recorded timing and reaches the same hashes |
| Client | `sdk/python/pyvera/lib/remote_controller.py` (`join_seats`, `create_request` fields) | One controller per seat, joins at once; a lockstep test with two connections |

Tests: `a_lockstep_match_starts_when_the_last_participant_joins` (the first join parks until
the last), `a_lockstep_step_runs_when_every_seat_pledges_and_answers_at_its_pledge` (unequal
steps: the smaller pledge is answered first), `a_lockstep_action_executes_at_the_send_policy_frame_and_is_reported_to_its_seat`
(each seat's DeployMcv is reported to its own seat on the policy's frame),
`lockstep_seats_permuted_arrival_order_reach_the_same_state` (the exchange orders a frame's
records by sender), `a_seat_that_disconnects_is_detached_and_the_other_seat_keeps_stepping` and
`a_seat_that_does_not_step_within_the_timeout_is_detached` (detach, report, `game_info`),
`a_lockstep_matches_replay_passes_the_games_verifier_and_plays_back` (`ReplayRunner::verify`,
`replay_info` topology, playback to `REPLAY_END`),
`a_second_seats_trained_unit_leaves_its_barracks_through_its_own_strip` (the second seat's
barracks trains a GI; exactly one native PLACE is journaled, owned by that seat, the GI stands
on the map, and the replay verifies; it fails with the per-seat strip removed), and
`pyvera/tests/test_lockstep.py` (two connections, threads crossing the barrier, actions, a
closed seat's detach).

What this chain leaves:

- **Observers** were refused (`UNSUPPORTED_PLAYER_SETUP`) until the next chain, protocol 0.6,
  which admits them with the whole-map view and a player perspective.
- **The two-process LAN comparison** (a real LAN match's replay driven through the seats'
  exchange) is the chain's acceptance and remains open; the in-process route is pinned by the
  replay test.
- **A realtime lockstep match** is refused (`INVALID_OPTIONS`): the barrier is the stepped
  one, and no client drives a lockstep match by the clock yet.
- **A join that never arrives has no timeout**: the lockstep match waits at
  `STATUS_INIT_GAME`. Only a seat that owes a step is timed out.
- **Rejoining a detached seat** with its token is allowed until the match ends. Its
  bookkeeping is kept while it is detached, so its next observation carries the reports it
  missed (numbered from where it left off); a parked step is not kept, and the rejoined seat
  starts a new one.
- **A detached seat's house plays on.** Native connection loss sends
  `EVENT_REMOVEPLAYER` from `DestroyConnection @ 0x005DA750` (`0x005DA898..0x005DA8F0`),
  which kills the house (`Flag_To_Die`) on every peer. The API instead detaches the seat and
  keeps its house, and stops running that seat's strip (no client would take its production).
  A match with one defeated seat and one detached seat therefore has no network completion
  and ends only at `max_game_loops`.
- **The lockstep timing is not negotiated**: the request sets MaxAhead and the send policy;
  a measured LAN start's own MaxAhead waits for the lobby.

### The observers and chat chain (protocol 0.6)

The third chain of phase 4 adds observers, the AI-only match they watch, and chat (section 19,
the parity row "Chat action, chat received"). The observer connection owns no house: it is API
bookkeeping beside the seats, reads committed frames, and never votes.

| Part | Where | Note |
| --- | --- | --- |
| Rows | `api/src/launch.rs` | `OBSERVER` rows are admitted in both topologies and claim no house, start, color or team, so they change no simulation state. A lockstep launch with no participant row is admitted (the AI-only match, `network_ai_alone`). |
| Token | `api/src/session.rs` (`Setup::observer_token`), `ResponseCreateGame.observer_token` | One token per match; each observer joins on its own connection (at most 8) with `join_game`, which never parks and does not start the match. `ResponseJoinGame.observer` tells it what it joined. |
| No participant | `Session::step`, `Game::started` | A match with no participant starts at once and is stepped by the administrator's `step`; observers and seats cannot. Its recording and `ReplayRunner::verify` work (`MatchStartBlueprint::validate` admits no local player: the E8 row). |
| Reading | `Game::observer_observation`, `raw::seat_view` | The spectator viewer for the whole map (`Viewer{spectator, sees_whole_map}`), or one human house's gate for a perspective. A perspective is never replaced by the whole map; a match with neither is refused rather than shown the whole map. |
| `obs_action` | `api/src/session.rs` (`RequestObsAction`) | `ActionObserverPlayerPerspective` (`player_id` or `everyone`), `ActionObserverCameraMove`, `ActionObserverCameraFollowPlayer`, `ActionObserverCameraFollowUnits`; camera and follow live in the API's observer, never in the simulation. A follow ends when a unit dies or leaves sight, on a camera move or on a perspective change. A computer house's perspective is refused (`NOT_SUPPORTED`, the E2 residual). |
| Replays | `obs_action` on the replay's connection | Switches the replay's observed house or everyone's view (when `whole_map_view` allowed) and its camera. The replay's seat is re-pointed to the chosen house (as `start_replay` sets it), and its report book starts fresh there; the lent strip stays the recording house's, so the frames played are unchanged. |
| Chat | `raw::ActionChat`, `ResponseObservation.chat`, `Session::action` | Scopes everyone, allies and one player; observers read every message. 256 UTF-8 bytes, 20 messages a game minute; delivered by the API between the server's connections, never a command, the hash or a replay. |

Tests: `an_observer_watches_an_ai_only_match_to_its_result` (no participant, the administrator
steps it, whole map, the game's result, an observer's `step` refused),
`an_observer_switches_perspective_and_is_refused_the_whole_map` (each player's own view, the
whole map refused without `allow_whole_map_view`, no `action`), `chat_reaches_its_scope_and_never_enters_the_match`
(everyone/allies/player, length, rate, the state hash and the replay),
`an_observer_follow_ends_when_its_unit_dies` (a follow on death and on a camera move),
`observer_rows_own_no_house_and_an_ai_only_lockstep_setup_is_admitted`,
`a_no_participant_lockstep_replay_captures_and_verifies` (core, `ReplayRunner::verify`), and
`pyvera/tests/test_observers.py` (observer join, perspective, chat scopes).

What this chain leaves:

- **A computer house's perspective** is refused, not shown: fog planes are kept for the current
  house and human houses only (section 4, E2). Reading one needs planes kept for observed houses.
- **Chat is not in a replay and has no history**: it is delivered to the connections of the
  moment, bounded to 20 messages a game minute (accepted messages of one batch counted) and 256
  unread messages a connection; a message sent while a seat is detached waits in its inbox for
  its next observation. There is no observer chat (observers read, never send).
- **The observer camera is bookkeeping only**: observations do not carry it yet (the raw camera
  of section 7 is a seat's). A client that wants it keeps its own copy of what it sent.
- **A parked observer observation names its connection**, not its vector slot: an observer that
  leaves or closes while an answer waits is refused, and the listener drops its waiter.
- **A replay perspective switch starts the new house's report book at the switch**: earlier
  score and reports are the recording seat's, not reconstructed for the newly observed house.
- **A no-participant match has no winning viewpoint**: the network completion flags only human
  houses, so the computer left standing reads `RESULT_UNDECIDED` and the defeated one
  `RESULT_DEFEAT` (section 13's rule for the houses left standing). Observers see that, not a
  fabricated victory.
- **The two-process LAN comparison** remains the phase's acceptance, as the exchange chain left
  it.

### The raw-seat interface track (protocol 0.7)

The optional, versioned interface track is stored per seat in the game's replay and is not
part of the simulation hash. It records raw-seat input and its decision frame. Replay labels
carry the original input action and optional `decided_game_loop`; `game_loop` remains the
execution frame. A missing decision frame, including in an older replay, means only execution
alignment is known. `replay_info.has_interface_track` reports track presence. Tracks are private
per seat; a replay containing them is sensitive and a seat's track must not be given to another
party.

This is the raw-seat part of section 17, not the full interface track: selection before input,
modifiers, camera and order mode, and spatial and interface labels remain for phases 5 and 6.
The windowed game's local-player opt-in recording (E12) is not built.

### Mod data and replays (protocol 0.8)

`create_game.data` selects a mod folder and optional extension and RA2-mode switches.
The server reports the selection and multiplayer rules digest in `game_info`. API replay
starts retain the selection and digest; `replay_info` reports the recorded digest, and replay
loading refuses missing or changed mod files and selected INIs. Older starts use stock data.
Windowed recordings do not retain the accepted multiplayer digest, so that field is absent
for them. A windowed replay requires the game to have been launched with matching data.
Non-INI stock archive bytes are not all covered by the replay's file identity checks.

### Phase 0 results

Measured on an Apple M4 Pro (12 cores, 24 GB), macOS, retail Yuri's Revenge 1.001 files, with `python -m pyvera.bin.timing --map <map> --opponents <n> --frames 6000` against a `--release` server. One seat that does nothing; the first 6,000 frames of each match. These are single runs on one machine: a baseline to compare later work with, not a target.

| Match | First `create_game` | `restart_game` (median of 5) | Frames/s, `step(1)` | Frames/s, `step(8)` | Frames/s, `step(64)` | State hash |
| --- | --- | --- | --- | --- | --- | --- |
| The Alamo (`XMP29U2.MAP`), 1 Easy computer | 0.31 s | 0.27 s | 8,981 | 13,182 | 14,868 | 0.7 ms |
| Anytown, Amerika (`XMP03T4.MAP`), 3 Easy computers | 0.36 s | 0.30 s | 6,669 | 8,724 | 9,607 | 1.2 ms |
| A Path Beyond II (`XMP27T8.MAP`), 7 Easy computers | 0.34 s | 0.32 s | 6,167 | 7,906 | 8,354 | 3.5 ms |

A request that does no simulation work (an `observation` in protocol 0.1) takes about 40 µs there and back, which is what separates `step(1)` from `step(64)`. The server answers its first request 6 ms after it starts (0.5 s the first time a new binary runs).

**What a reset repeats.** Everything but opening the archives. With the archive owner kept (`load_with_launch_in`), a restart still reads and resolves `rulesmd.ini`, `artmd.ini` and `aimd.ini` (the rules are built twice in one load), the mode's INI, the theater's INI and tile sets, the map, the resolved terrain and the world: 0.27 to 0.32 s, of which the first load's archive opening is only about 0.03 s. At 8-frame decisions and 10,000 frames an episode, that is about a quarter of an episode's wall time on the small map. The cut E9 plans is therefore the right one: keep the resolved rules, art and theater for an unchanged setup and rebuild only the world, and after that restore a frame-0 checkpoint instead of constructing.

**Checkpoints.** Read from the code, plus one exploratory measurement:

- A player save is not a checkpoint. For a stock-rules session, loading resets the Scenario random stream and restarts cloak and object timers, as gamemd's load does (`GameSnapshot::restore_player_world`, the stock branch); only sessions with a non-stock rule policy or custom control grants keep them (`retains_snapshot_continuation`). The existing continuation test (`sim::snapshot::tests::header_and_session_tests::round_trip_preserves_state_hash`) passes by first aligning the reference stream with that reset.
- The headless loader keeps neither the processed rules nor a terrain template, which `SavedScenarioResourcesRef` and the restore need, and the restore's cache and map-authority steps are crate-private. So `save_state` and `load_state` cannot be built outside core today.
- E9 ("checkpoints that keep RNG streams") therefore adds one core entry for each direction: a checkpoint writer that needs no client resources, and a restore that always takes the continuation branch (streams, timers and continuation payload kept) into a runtime that kept its resources. Its test is the one this phase could not write: step N, checkpoint, step M, restore, step M again, equal hashes at every frame.
- Cost is not the obstacle. A scratch run of `GameSnapshot::save_validated_with_presentation` (no presentation, no resources) in an unoptimized test build wrote 1.3 MB in 7 ms for The Alamo and 2.2 MB in 12 ms for Anytown at frame 9,000. Exploratory: one run with a scratch harness, not kept.

**Lockstep in one process.** Exploratory, with the same scratch harness (unoptimized test build, not kept): two human houses that do nothing and one Easy computer on Anytown, loaded by `load_with_launch_in(…, ScenarioGameMode::Lan)` with `install_network_timing(10)` and stepped by `advance_frame_for_tooling`.

- The session is a lockstep one, every frame stores a multiplayer checksum, and two runs agree in all 3,000 checksums and in the state hash. The same rows under `ScenarioGameMode::Skirmish` load too, store no checksum and reach a different state: the topology changes the match, as section 4 says.
- Results are per seat there: the computer defeated both idle humans by frame 31,701, each got its lose flag, and `Simulation::network_match_winners` answered `Some([])`. An offline match would have stopped at the first.
- What is missing for seats is ingress, not the frame route. An ordinary `CommandEnvelope` names an owner house but no source; source grants are checked against a native record's `house_id`, and the local identity is one per process and not rebindable. The route that already feeds several sources into one simulation is the replay cursor (`take_due_replay_commands` with a boundary that answers Dispatch), which is crate-private and marks the session as a replay. E2's exchange is that route opened for live seats: per-seat records stamped by the send policy, dispatched in source order, journaled as the replay's frames.

**Lockstep timing** (read from `net::lockstep::NetworkSendPolicy`; the API's seats now use it). T is the frame whose command tail transfers a seat's records, E the frame stamped into them. A record is dispatched in frame E's tail, after that frame's object logic, and its object first acts in frame E + 1.

| Send policy | Used by | Transfers | E |
| --- | --- | --- | --- |
| `Local` | An online match whose roster had one human from the start and no relay clock | every frame | `max(T, 1)`: the offline timing of [section 5](#5-time) |
| `EveryFrame` | — | every frame | `T + MaxAhead` |
| `FrameSendRate2 { r }` | Every other LAN and online match, a LAN match of one human included | only when T is a multiple of r | `T + MaxAhead` rounded up to a multiple of r |

| Game Speed | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 8 (VERA, 90/s) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Frames a second | 60 | 45 | 30 | 20 | 15 | 12 | 10 | 90 |
| MaxAhead, online start (`wol_start_timing`) | 40 | 40 | 30 | 20 | 20 | 20 | 10 | 60 |
| Send rate r | 10 | 10 | 5 | 5 | 5 | 5 | 5 | 10 |

A LAN match starts from its measured response time instead (`initial_multiplayer_max_ahead`, protocol 2): MaxAhead is that time rounded to 5 frames, 10 at least. So an order given at a transfer frame in a LAN match on one machine executes 10 frames later, and one given just after a transfer frame up to r − 1 frames later still. A server match in lockstep topology will take the timing as part of its setup: `Local` for the least delay, or a LAN or online row to train under the delay the agent will meet.

**The two-process comparison.** The per-seat exchange has now been compared against a real two-process LAN match.

- The match: two windowed clients on one machine over the ordinary LAN service (`--shell-capture lan-live-host` and `lan-live-guest`, `--lan-isolation-seed 73`, `--lan-map XMP03T4.MAP`; [Networking](../Networking.md)), two rounds, real Move and Stop input from both players. In each round the two processes agree in all 300 recorded native frame checksums and in the 20 recorded state hashes.
- The comparison: each process wrote a replay of each round (431 ticks, 29 recorded state hashes). Both `vera20k --replay-verify <replay.json> --ra2-dir <retail-directory>` and `vera20k --replay-verify-exchange <replay.json> --ra2-dir <retail-directory>` matched every hash in all four replays. Host and guest ended each round at the same hash.
- Native records by source 0/1 were 5/94 and 7/91 in the host's two replays, and 91/7 and 93/5 in the guest's; each also had three local presentation commands. The records include network control traffic, not only player orders.
- The verifier stages native records at the transfer frame implied by the recorded stamp and timing. The exchange stamps them again and orders them by house. Recorded packet-admission order can be local-first and differ between clients; `Execute_DoList` (`0x0064C380`) scans sources in order and keeps each source's own order, so execution order is not local-first. The verifier compares against that execution order. Opcode 4 is a MegaMission gameplay command; opcode 28 is FRAMEINFO checksum/timing traffic. Original input times and packet arrivals are not reconstructed.
- Capture regression: on the #8 build the replay asset selection scanned INIs every frame, and the diagnostic failed to find a local mobile object in 3/3 paired attempts; moving selection into startup capture passed 3/3. The fix is separate (PR #9).

### Phase 5 as built so far

Protocol 0.9 began E10 with tactical cursor actions and context clicks. Core's
seat-facing click and cursor decisions accept a named-house `ControlProjection`
and explicit selection. The windowed client supplies its picked object, keys
and order mode, then schedules the resulting commands and plays the existing
cursor art and sounds. The API's `cursor_action` query and `smart` action use
the same decisions. The API checks selection ownership and target visibility;
an unreadable target can be treated as a cell only when the caller supplies
its last known cell.

Protocol 0.10 adds picking and selection policy. `sim::seat_pick` owns the
point pick (`Tactical::PickObjectAtScreenPoint @ 0x006DA380`,
`DisplayClass::ProcessClickCoords @ 0x00692300`), the band-box rule
(`Tactical::Select_These @ 0x006DA5C0`), the visibility and selectability
gates, and `ScreenSpan`, computed from simulation state for a headless seat or
taken from the client's presentation frame. The screen projection
(`visual_position`, formerly `render::locomotor_visual`) moved into core for
that span. `sim::seat_selection` owns point, band, Shift, type select,
Next/Previous, combatants, and health and veterancy navigation, plus the
native Select/Unselect_All insertion order (`ObjectClass::Select @
0x005F4520`, `0x0048DC90`, `0x00637840`). The windowed client's dispatch
supplies its encounter order and spans, then keeps scheduling, voices, camera,
sidebar feedback and redraws. Selection remains the simulation's: every path
still ends in the same `Command::Select`, so nothing is duplicated.

The API's `selection` action exposes the non-spatial actions: `KIND_TAGS`
replace/add, `KIND_TYPE`, `KIND_COMBATANTS`, `KIND_NEXT`, `KIND_PREVIOUS`,
`KIND_HEALTH` and `KIND_VETERANCY`. `RequestJoinGame.interface` carries
`raw_affects_selection`; with it the admitted units of the last raw order of a
batch that names units are selected, as if boxed. Each seat owns its selection in the core seat
interface (`sim::seat_selection::SeatSelection`): membership is validated
against the seat's control on every read, so a dead, captured or changed-owner
object drops out. A LOCKSTEP seat's selection is never a `Command::Select`, never enters the
frame or replay command lists or the state hash, and never changes the shared
simulation's local selected byte; the per-seat interface track keeps the
`ActionSelection` entry. The windowed client keeps its local ledger and `Command::Select` adapter unchanged. An
OFFLINE API seat is that single-player case and sends the same `Command::Select` for every
selection mutation, in the batch's own order (a later selection action overrides an earlier
`raw_affects_selection`) and with the same frame ingress and replay retention. The headless screen stage is the simulation's display order filtered to the seat's
camera window (protocol 0.14).

Protocol 0.11 moves control-group policy to `sim::seat_control_groups`:
the four team keys (`TeamAssign @ 0x00731060`, recall `0x007311C0`, centre
`0x007313A0`, add `0x007314C0`), the command bar's Team release
(`0x006D0680`), the double-tap centre window and the member walks. The
windowed client still reads `Simulation::projected_control_groups`, commits
Ctrl+digit as the same `Command::AssignControlGroup` and keeps the camera
centre, voices, action-line timer and key capture. The `selection` action adds
`KIND_GROUP_ASSIGN`, `KIND_GROUP_RECALL` and `KIND_GROUP_RECALL_ADDITIVE` with
a 0..9 `group` slot, plus the VERA extension `KIND_GROUP_ADD` (append the
selection to a slot; the game has no such key). An OFFLINE seat is the
windowed client's single-player case: assignment and add commit the same
`Command::AssignControlGroup`, with the client's slot-to-raw mapping, so
Techno+214 (and `Recruit6EAA90`/trigger action 84) receives the groups, while
recall and observation read `Simulation::projected_control_groups`. A LOCKSTEP
seat owns its ten lists in the core seat interface (`SeatControlGroups`), so
two seats of one simulation keep separate groups and never write the shared
local group slot. A conversion's `Deploy7397CC`/`Mission_Selling44A052` +214
copy reaches a seat list through `LifecycleOutput::ObjectReplaced`.
`ObservationRaw.control_groups` reports a live seat's live members. A
22-case corpus recorded from the pre-cutover client over the retained LAN
world pins the native viewer and a named seat, including mixed-owner groups.
The recorded parity corpora are refactor fixtures, not native goldens: they
pin the pre-move client's output so the move is shown unchanged and make no
claim about gamemd; native behavior rests on the addresses cited above.

Protocol 0.12 moves the order-mode state machine and the Planning Mode
edit policy to core. `sim::seat_order_modes` owns the Display bytes and their
transitions: Repair and Sell (`SetRepairMode 0x004AC8C0`, `SetSellMode
0x004AC660`), Power (`SetTogglePowerMode 0x004AC820`) and Beacon
(`SetPlaceBeaconMode 0x004AC960`), including the pending-placement refusal and
the shared byte clears. `sim::seat_planning` owns `SeatPlanningMode` (the
active byte, the retained highlight, the per-frame refusal latch and the help
counters) and the plan-edit policy moved from the client's `queue_orders`:
selection-wide admission (`0x004ABF7F`), the 128-unit accounting
(`0x00639130`) and the direct-versus-planned split. The record builders were
already in core. `Simulation::encode_local_command` now owns the client's
ordinary-command encoder. The windowed client keeps key and button capture,
cursor art, the hover search, help messages, sounds and the out-of-band beacon
store; every client transition calls the core owner. The API adds
`ActionRawPlan` (append one record per unit per node, then PLANCOMMIT; loop by
`connect_cell`; delete by `delete_cell`; the 16-node and 128-unit limits,
including the batch's own earlier actions and the ledger's staged records,
refuse a plan whole with `INVALID_ARGUMENT`; appends and Planning Mode smart
clicks run the press refusal `0x00639DA0`; a connect-only plan skips the
selection-wide admission as `0x0063AD50` does) and `ActionToggleMode` (Repair, Sell, Online, Planning).
Only leaving Planning Mode emits a command, the key's PLANCOMMIT. A named
seat's capacity accounting and commit eligibility are its own house's: the
stock commit no longer reads the session's one local house (finding 12), fixed
with a two-house test. The order-mode and planning parity corpus (29 cases)
pins the pre-move client's transitions for the core owner; it is a
refactor fixture, not a native golden. The sidebar's `cameo_click` index
addresses the whole retained strip, since API seats have no scrolled window;
VERA's ShiftQueue click modifiers are not exposed to API seats. Beacon placement, building placement,
superweapon targeting, the cursor clicks in those modes, and beacon transfer
to an API seat are the phase 6 spatial chain.

Protocol 0.13 moves the sidebar to `sim::seat_sidebar`. `SeatSidebar` owns
the active tab, each strip's scroll, retained cameo order and membership,
request words and predicted clocks, Factory links, prediction gates and ready
buildings; `cameo_click_with_queue` and the shared
`encoded_production_command` builder give the windowed client and the API the
same native PRODUCE/SUSPEND/ABANDON/PLACE records. The client's projection
keeps only the retained `SidebarView`, layout, hit regions, drawing, sound and
EVA. `ActionSidebarTab`, `ActionSidebarScroll` and `ActionCameoClick` update a
seat's own strip; `Observation.ui` reports the sidebar panel (section 12).
Each API seat now runs its own retained strip at the frame boundary instead of
the category-sorted `FactoryRegistry::strip_visits` lend, and a cleared cameo
request reaches its own owner. The sidebar's lifecycle producers
(`recheck_house_tech_tree`, `publish_cameo_factory_link`) now emit for every
house the session represents with a sidebar — the local house offline and every
human seat in a lockstep match — and consumers filter to the sidebar they own,
so the windowed client's local behaviour is unchanged. The non-mutating facts
(`SidebarConstructionOption`, `SidebarRecalculated`) are lifecycle outputs, not
hashed state; the strip recalculation's ABANDON records are synchronized
commands and stay under the original local-command-house gate
(`HouseClass::Update004F8440` calls the sidebar only for PlayerPtr), so peers
never duplicate them. Residual: an API lockstep seat that is not the local
command house does not generate its own strip-recalculation ABANDONs (trigger:
a tech-tree loss removes one of its cameos while a build is queued or active;
effect: the abandoned copies stay queued until normal abandonment; frequency:
rare; kept because that per-seat client path is not built). A headless seat also visits, after its strip's
own entries, any factory its retained strip has no cameo for (a raw semantic
production ordered before the cameo reconciles, or after it is gone, still
yields its unit or ready building); the windowed client never takes that
fallback, because its strip is the player's own. A headless seat's geometry is the stock
1024x768 layout (10 rows, 2 columns), pinned by a client layout test. API
seats use native click defaults: VERA's ShiftQueue modifiers are not exposed
yet (residual). A lockstep replay records commands but not per-seat strips, so
`ui.sidebar` is absent in playback, as for control groups.

Protocol 0.14 moves the camera's position and clamp to `sim::seat_camera`.
`SeatCamera` carries the client's frame-corner position convention and a
viewport (`CameraView`: battlefield corner and size, zoom); the client still
gives it the window layout and VERA's presentation zoom, while an API seat
uses the stock 1024 × 768 battlefield (origin `(0,0)`, 856 × 736) at zoom 1,
pinned by a client layout test. The moved geometry is the set-position and
clamp owner: `SetViewToCoordInstant 0x006D6070`, `UpdateViewport 0x006D8B30`,
`Tactical::ClampViewCenter 0x006D8640`, the cell-centre projection and the
selection centroid (`CenterViewCommandClass::Execute 0x00536E00 ->
0x004AE290`). The client keeps input capture, frame and screen projection,
scheduling and presentation; its camera state remains its local input state.
An API seat's camera lives in `SeatBook` (protocol 0.14), unhashed and cloned
by a quick save; it opens on the seat house's native opening view
(`CenterCameraOnPlayerTechnos 0x004AC4F0`, factored into a named-house arm
`opening_view_on_house`, and `HouseClass::Get_Base_Or_Starting_Coord
0x0050DF30`) and clamps with the same rectangle. `ActionCameraMove` moves it
(off-map points clamp, never refuse), `PlayerRaw.camera` reports its
battlefield origin and size, and `KIND_GROUP_CENTER` is the client's
`CenterCamera 0x007313A0` walk plus centring (an offline seat commits the
client's `Command::Select`; a lockstep seat's selection is its own). The
headless screen stage now filters the simulation's display order to the
camera window with `AddSelectable 0x006D9EF0`'s 32-pixel margin at zoom 1;
the client's presentation-span path is unchanged. Residuals: a headless seat
orders its selection membership by entity-store order because the simulation
holds only the selected bit (the windowed client passes its native ledger
order); result codes for a navigation with no candidate are `INVALID_TARGET`,
where the windowed game simply does nothing; the pick's `IsVeinhole` anchor
residual and the 32-pixel building registration margin are unchanged from
finding 6. `KIND_GROUP_ADD` has no native policy to record. Protocol 0.14 adds the group centre (`KIND_GROUP_CENTER`). In a lockstep match an
API seat's groups are per-seat and unhashed; its peers' local groups never
reach Techno+214 either. `control_groups` is empty for observers and
whole-map readers, and during replay playback by choice: an offline replay
carries the `AssignControlGroup` commands and could reconstruct the seat's
groups by playing them, but the API does not present that reconstruction as
the observed seat's list; a lockstep replay records no per-seat lists.

Protocol 0.15 completes section 10 with radar and announcements. `sim::seat_radar`
owns the generated surface's cell ↔ pixel projection (`CellToRadarPixel
0x006550C0`, its inverse `0x00655CB8..0x00655D03`, `FUN_006557F0`,
`RebuildRadarSurfaces 0x00654650`), the per-viewer registration predicate
(`Techno+0x324 0x0070D1D0`, `Building+0x324 0x00457020`, the `RenderCellPixel
0x00655C50` pixel test) and the per-viewer `CreateRadarEvent 0x0065FA70`
array (dedupe, `InitRadarEvent 0x0065FC32`, `TickRadarEvent 0x0065FE00`,
`CleanupExpiredEvents 0x006603B0`, review ring, save form). The windowed
client calls the same owner: it keeps the captured `RadarFacts`, the retained
tracker cache, colours, the draw pass and the sounds, and its `dispatch` admits
at the sim tick before `MinimapRenderer::sync` advances the same tick. The API
keeps one `RadarEvents` per seat in `SeatBook`, advances it each frame and
admits every radar-gated alert through that seat's array, so a repeat inside a
type's dedupe distance is no longer reported and one seat's event never
reaches another. An offline seat is the local house's client path. `QueryRadar`
answers the projection in both directions with the generated size, zoom and
aperture offset; it is geometry only, has no visibility or object content and
changes no state. The move was pinned by corpora recorded from the pre-move
client: four retail maps including odd raw sizes (XMP03T4 140×154, GoldSt
198×146, Arena 140×140, invasion 152×142), 1,200 mobile/building fact
combinations, and two event sequences (stock and constructor configs) with
full live-state snapshots. They are refactor-parity fixtures, not native
goldens. Residuals: the minimap's feature layers, radar dots, beacons layer
and radar spatial actions (minimap `Order`, `CameraMove{minimap_point}`,
radar-click centring) are phase 6; the API does not expose the radar's dots
yet; admitted event types without an alert kind (combat, non-combat, silent
impacts) are recorded in the seat's array but only the kinds section 7 lists
are reported; type-5 enemy-sensed events remain renderer-produced. Section
10's table is now complete.

### Phase 5 acceptance (protocol 0.16)

The acceptance chain closes phase 5. `seat_interface_parity` is one named
suite in `sim::seat_click::seat_interface_parity_tests`: it runs every
extracted part's existing corpus — clicks, selection, control groups, order
modes and planning for the native viewer and a named seat; camera, sidebar
and radar refactor corpora once — with no new goldens. `keyboard_catalog_test`
matches every registered keyboard command exhaustively to the core
`SeatInterfaceAction` vocabulary or to presentation-only, so a new catalog
command cannot go unclassified. Protocol 0.16 adds the rest of section 10's
`ActionUI`: `ActionCamera` (center base, center view, bookmark set/recall,
radar event, follow, held scroll), `ActionUiMode` (Formation Line, Formation
Lock, Ferry, Guard Zone), `ActionDeleteMarked`, `ActionAutoLoad`,
`ActionTaunt` relayed as `ResponseObservation.taunt`, and
`ActionToggleMode.MODE_BEACON`; the point each armed mode completes stays
phase 6. `ActionFireTacticalSw` is the one refused row: the key presses Phobos'
superweapon sidebar, which is unported Phobos code (`cfg(feature = "phobos")`,
which no build compiles, [Phobos](../phobos.md)), so no VERA build has the key
and the action answers `NOT_SUPPORTED`. Porting that sidebar into every build
behind the Phobos switch is a Phobos chain of its own, not a phase 6 one. `abilities{unit}` (`QueryAbilities`, `QueryResult.abilities`) answers
one seat-owned unit's command rows from the click-resolution predicates with
`needs_point`, and `Observation.abilities` is the union over the current
selection. The windowed game was measured unchanged: a fresh paired LAN
capture on this branch and on `1e8e82e56` produced identical 300-frame native
checksum arrays and identical 15-frame simulation hashes for both peers and
both rounds, each binary replayed the other's streams to the same state, and
all old and new LAN replays verified to every recorded hash. Residuals:
beacon placement and deletion (the PlaceBeacon key itself is a network match
only, as in the client), building/superweapon placement, ferry and guard-zone clicks, formation-line drags and a UseAI
superweapon's shared-selector launch are the phase 6 spatial actions;
`AutoLoad` and taunts keep the client's network/single-player gates; the `abilities` rows
that need private type gates (PlantC4, Ares archive) and wall/ready-building
rows are omitted as named residuals.

### Phase 6, chain 1 as built (protocol 0.17)

The first spatial chain builds the projection metadata and the camera revision, without
layers or spatial actions. `SpatialCameraSetup` rides on `RequestJoinGame.interface.spatial`
and is per seat: screen `(W, H)` and minimap resolutions in layer pixels and the viewport in
tactical pixels. Every field is optional; an absent pair keeps the default. The viewport
becomes the seat camera's `CameraView` (stock frame corner, zoom 1), so the clamp and the
screen-scoped selection stage use it. Zero, incomplete and absurd dimensions (over 4096)
refuse the join with `INVALID_INTERFACE` before the seat changes; a restart carries the setup
with the seat like `raw_affects_selection`.

`sim::seat_spatial` is the one owner of the projection. A screen bin's half-open tactical-pixel
rectangle, its centre sample and the world sample through the camera window are computed there;
the cell is the game's own `screen_to_cell_tactical_inverse` (`0x006D6590`). A minimap layer
pixel is resampled onto the radar's generated primary surface and resolved by
`RenderCellPixel 0x00655CB8`; for a camera move the radar click's viewport clamp
(`0x00653D7A..0x00653E66`) moved from `render/radar/interaction.rs` into
`sim::seat_radar::geometry`, and `focus_camera_on_radar_pixel`/`radar_click_camera_target` are
the shared centring owner (`Get_Center_Coords 0x00480A30`, ground Z, then the camera clamp). The
windowed client's radar camera path calls `radar_click_camera_target` for the same cell and lepton
coordinate, then applies it to its presentation camera; `focus_camera_on_radar_pixel` is the
headless-seat composition with `SeatCamera`. The client's presentation camera, zoom, tracker and
drawing stay in the client.

`SeatCamera` carries a revision that counts every committed change of the position or the
viewport: a `camera_move`, Home, a follow step, a group centre, a bookmark recall, a scroll, and
a clamp that moves after the map bounds change. A move that a bound corrects is committed once,
so pushing against the edge counts nothing and a real move counts exactly once. Identical values
do not count, and the revision is unhashed interface state. It is monotonic per seat across
interface discontinuities: a restart and a quick load restore the camera one move past the
revision the seat had, so a stamp from before either is stale. `PlayerRaw.camera` reports it beside the origin, viewport and the
screen and minimap layer sizes. The action envelope has `Action.camera_revision` (absent/0: no
stamp); `SeatCamera::admits_revision` is the stale check, tested in core and wired by the
spatial-actions chain.

Ambiguities resolved here: the RFC names the default viewport (the stock 856 × 736 battlefield)
but not the default layer sizes; the screen and minimap default to pysc2's 64 × 64, and the
client may ask any checked size. The RFC does not name a refusal code for a stale stamp; the
check returns a boolean and the spatial-actions chain picks the wire code. Residuals: the feature
layers, the spatial actions (including `CameraMove{minimap_point}`) and the radar's own dots and
beacons layer remain later phase 6 chains.

### Phase 6, chain 2 as built (protocol 0.18)

The screen terrain layers are built from one cached sampling. `sim::seat_spatial::ScreenSampler`
runs the game's `screen_to_cell_tactical_inverse` (`0x006D6590`) once per bin for one setup, camera
revision, playfield revision and terrain `cell_revision`, and stores the bin → cell map. The seat
keeps it in its book; a repeat observation reads one cell per bin instead of inverting per layer,
and a moved camera or changed terrain rebuilds it. `ResolvedTerrainGrid::cell_revision` moves in
every writer that changes a field a projection or layer reads — the level writer, the runtime
bridge flag stamps and gap-flag write, overlay/land recalc, deformation, cliffs and ice — including
the writers that index `cells` directly and therefore do not move the movement plane's
`mutation_epoch`. It is a derived cache key: never serialized, hashed or exchanged. Height, land type and the terrain's own
buildable flag are cached as bytes by the same key. `api::raw::spatial` fills all layers in one
pass over the map: a missing bin is 0, an off-map cell is 0, and every value comes through the
same `client_reads::get` the raw grids use, so `gate_consistency_test` holds for the layers too.
`height_map`, `land_type` and `buildable` are the live grid through the owners `StartRaw`
reports at frame 0; `visibility_map` is the seat's fog planes (0 shrouded, 1 explored, 2 in sight, exactly
`MapState.visibility`); `resources` is `CellClass::Get_Tiberium_Value` (ore and gems are one
native value, not a sum), and `overlay`, `radiation` and `pathable` are readable only in current
sight, as the gate decides. `pathable` follows `SpatialCameraSetup.speed_type` (default Foot);
`SpatialCameraSetup` keeps that per seat and refuses an unknown name with `INVALID_INTERFACE`.
`placement` is the armed sidebar building's `Placeable` per cell as the foundation's top left
(1 valid, 2 blocked, 0 not armed or not in sight); the gate's own `is_within_build_area` and
`can_place_building_at` decide it, which is also the cursor preview's owner. `effects` paints each
effect's own sim area: `splash_cells` for a nuclear strike, the radiation site's positive field
over its spread for a site, the gap plane's cells for gap cover, and the centre for every other
effect. Every area is gated to current sight except gap cover: it is the seat's own per-viewer
plane (`MapState.gap_cover` reads the same owner), and those are exactly the cells
`cell_in_sight` conceals, so they are painted without the sight filter.

`RequestObservation.spatial_layers` opts in; `Observation.spatial.screen`
(`SpatialScreenLayers`) carries one `ImageData` per layer, `[y, x]` row-major in the requested
screen size. A whole-map read, an observer and replay playback have no seat camera and answer no
layers. The bin → cell map is also the basis the spatial actions will use.

Ambiguities resolved here: the RFC names a chosen speed type but no field, so the setup gained
`speed_type` (default Foot); `resources` is the one native tiberium value; `placement` is an
anchor-validity map because no cursor exists until the spatial-action chain; overlapping effect
areas take the later effect in the report's order. Residuals: the minimap layers, the spatial
actions (including `PlaceBuilding` and the foundation preview painted at a cursor), whole-map and
observer layers, and a LightningStorm, PsychicDominator, Iron Curtain or Chronosphere area beyond
its centre cell (those owners keep only a cell). Those four remain centre-only.

### Phase 6, chain 3 as built (protocol 0.19)

The screen object layers. `SpatialScreenLayers` gains three `SpatialObjectBundle`s,
`ground_objects`, `bridge_objects` and `air_objects`, filled by `api::raw::spatial` in one pass
over the seat's raw units after the terrain layers. The objects are exactly
`ObservationRaw.units` for the seat — the list the read gate already built — so a bundle never
shows what the raw interface does not: an enemy under shroud or fog is absent, and a disguised
enemy is drawn as the type and house it wears. Of those units, an object in limbo (a factory, a
transport, a launcher) or carried (`PassengerRole::is_inside_transport`) is not on the map and is
not drawn, nor is an underground one.

The bundle is the object's display layer, read through a new public core accessor,
`Simulation::entity_display_layer` (the `In_Which_Layer` owner `world::entity_layer` the picture,
the pick and the gate's `Layer` read share): air and top are the air bundle; ground and surface are
the bridge-deck bundle when the object stands on a deck (`on_bridge`, as the occupancy list choice
`cell_list_layer_for_entity` reads it) and the ground bundle otherwise; underground is skipped. So
a landed aircraft is on the ground and a flying one in the air.

Each object's anchor is `visual_position::screen_position`, the anchor the point pick tests, and
it falls in one bin through `SpatialProjection::screen_world_point_bin`, the inverse of
`screen_bin_rect` over the same `f64` half-open edges (an edge belongs to the bin that starts
there). Where anchors share a bin the object with the lowest pick score wins:
`seat_pick::pick_distance`, now public, is the pick's `dx² + 0.5·dy²` truncated to an integer as
`pick_object_at_point` compares it, measured to the bin's world sample point; an equal score goes to
the lower tag. A building is drawn over its foundation the way the pick falls back from its anchor
pass to the cell: a ground bin that no anchor won shows the readable building that is first on the
bin's sampled cell's ground list (`OccupancyGrid::first_building_on_layer`), one lookup per bin.
`unit_density` counts anchors only, saturating at 255.

The fields carry the RFC's names, and each is the raw unit's own gated field, resolved once per
object: `unit_type` is the rules type handle + 1 (0 none), `player_id` the house index + 1,
`player_relative` the `Alliance`, `unit_category` the `UnitCategory`, `unit_hit_points` the
health and `unit_hit_points_ratio` its percentage of strength (`HealthPercent`); for the seat's
own objects `rank` (1 rookie, 2 veteran, 3 elite), `timed_state` (1 iron curtain, 2 EMP,
3 berserk, the first that holds) and `cloaked`; `selected` is the seat's selection. The ground
bundle also has `build_progress` and `powered` (own buildings) and `active` (a building's
working animation, the public `Animating`). The core change is read-only: the accessor, the
point → bin inverse and a public name for the pick's existing score; no simulation state or
command changes, so the recorded LAN replays are unaffected.

Ambiguities resolved here: "the pick's distance" is its integer score, measured to the bin's
sample point; `player_id` and `rank` are shifted by one so 0 stays none; the RFC's single
`hit_points` scalar is `unit_hit_points`, and its ratio is the gate's percentage rather than a
second read. Residuals: `cargo_ratio` and `storage_ratio` are left out, because the raw unit
carries the space left and the ore carried but not the object's capacity (a garrison's differs
from its cargo hold); `placeholder` is left out, because no raw unit reports a building being
placed (`show_placeholders`); `cloaked` marks only the seat's own objects, because the gate's
`Cloaked` is an `own` property, so a detected enemy cloaked object is not marked
(`show_cloaked`); and `rank` and `timed_state` are likewise own-only. The minimap layers, the
spatial actions and the cursor-time placement preview remain later chains.

### Phase 6, chain 4a as built (protocol 0.20)

The screen spatial actions: `SelectPoint` (`ActionSelectPoint`), `SelectRect`
(`ActionSelectRect`), `Order` (`ActionSpatialOrder`), `UnitCommand` (`ActionUnitCommand`) and
the `minimap_point` and `screen_point` forms of `CameraMove`. A point is a `SpatialPoint` in the
seat's screen grid; the action sees its bin's sample point through the camera window
(`SpatialProjection::screen_bin_world_sample`), the clicked cell through `ScreenPixelToCell
0x006D6590` as the client's cursor takes it, and the object through the seat's own pick
(`Tactical::PickObjectAtScreenPoint 0x006DA380` with the seat's fog and ownership), so a point
over an object the seat cannot see resolves as that pick does: the object is never reached.

Every decision is an existing core owner the windowed client's `tactical_left_up`
(`DisplayClass::BandBox_LeftUp 0x004AB9B0`) already calls; the API adds the composition in
`api::raw::act::spatial`. `SelectPoint` is the release's click selection
(`seat_selection::compute_click_selection_snapshot_with_playfield`; Shift is `MODE_TOGGLE`),
VERA's double-click (`compute_double_click_type_select_with_playfield`, `MODE_ALL_TYPE_SCREEN`)
and the held-TypeSelect click over the map scope
(`compute_type_select_click_mutation_with_playfield`, `MODE_ALL_TYPE_MAP`). `SelectRect` is the
band (`compute_box_selection_snapshot_with_playfield`) over each rectangle in turn, between the
corner bins' sample points. `Order` is the context click (`seat_click::resolve_click` with the
client's release mode: friendly clicks left to selection) and, where DetermineAction answers
Select or leaves the click to selection, the click selection, Shift toggling unless the answer was
Select; the click's commands go through the same dispatch as `ActionSmart`. `UnitCommand` is one
command-table row for the selection's own units, its object or cell target taken from the pick
(the cell clamped as `Selection__DispatchMultiUnitOrder 0x004AE77E` clamps it), and checked by
the raw order's own check. Selections commit through the shared `apply_selection_mutation`
(offline: the client's `Command::Select`; lockstep: the seat's own selection), inside the batch
draft. `CameraMove{minimap_point}` is the radar's camera click
(`seat_spatial::focus_camera_on_minimap_pixel`), doing nothing while the seat's radar is offline
(`0x006539E6..0x00653A0A`) or on the empty Cell (0,0) (`0x00653D84`); `screen_point` (VERA)
centres on the bin's sample point.

The stale stamp is `ACTION_RESULT_STALE_CAMERA` (18), checked before the action against the
batch's draft camera, so a camera move earlier in the batch makes an older stamp stale and the
batch is refused whole with nothing staged. Stamp 0 is never stale, and non-spatial actions
ignore the stamp.

Two pieces moved to one owner. The client's duplicate of the click-cell resolution,
`app::match_runtime::sim_tick::world_point_to_cell`, is gone: every caller uses
`sim::seat_pick::world_point_to_cell` (`ScreenPixelToCell 0x006D6590`, rounded and clamped at
zero), with an identical body. The band's caught-anything list for a headless seat,
`SeatCamera::band_preflight_order`, takes the display members the seat's screen draws: a
mobile whose visual character for the seat (`Simulation::seat_screen_visual_character`, the
existing `GetVisualState 0x00703860` owner) is Hidden (5) is not on it, so a fully cloaked,
unsensed enemy is left out while a mutual ally's cloaked unit outside a campaign (3) is caught.
It adds the live buildings outside the Display vectors that `AppendVisibleBuildingSelectables
0x006D9CE0` registers in bulk without a shroud test, as the client's presentation list does.
The type gates of the pick, `Invisible=` (`ProcessClickCoords 0x0069256B`) and a building's
`InvisibleInGame=` (`0x006D9D5E`), are one rule (`seat_pick::object_type_invisible`,
`object_invisible_in_game_building`) the client's presented world and a seat's `SeatWorld`
both read. A refused `UnitCommand` reports its row in `ActionError.command`. No simulation
state, command encoding or hashed field changes.

Ambiguities resolved here: the RFC's `UnitCommand{ability}` is a command-table row
(`ActionRawOrder.command`), so the pysc2 order functions map onto rows; `Order`'s modifiers are
the held keys, which the game turns into force fire, force move, guard area and attack move;
`SelectPoint`'s four modes are the RFC's four; a band that catches nothing leaves the selection,
and its native fall-through click at the release point is the agent's own `SelectPoint` or
`Order`. Residuals: the minimap forms of `Order` and `UnitCommand` (radar `Order`, `Rally` and
the order functions' `_minimap`) answer `NOT_SUPPORTED` until the minimap chain moves the radar's
object pick (`GetObjectAtRadarPixel 0x00656750`, the dot tracker in `render/radar/tracker.rs`)
and its keep table (`0x00653F04`, `app/input/radar.rs`, with Ares' `AllowMinimap 0x653CA6` gate
in `app/input/ares_cursor.rs`) into core; an `Order` while the seat has a placement or
superweapon armed, a repair/sell/on-line mode, a ferry or guard-zone click, Planning Mode or an
empty selection's beacon mode answers `NOT_SUPPORTED`, because the release would be that mode's
click (chains 4b and 4c, and Planning Mode's node click); the double-click's pairing of two
clicks in time is the caller's choice of `MODE_ALL_TYPE_SCREEN`; the headless screen list keeps
phase 5's simulation anchors instead of the client's painted anchors and does not leave out a
deploying unit (`0x0073CF46`), as `KIND_TYPE` already does.

### Phase 6, chain 4b as built (protocol 0.21)

Building placement and superweapon targeting. The armed tactical pointer moved to one core
owner, `sim::seat_targeting::SeatTargeting`: the ready building waiting to be placed and the
selected Super (`0x008809A0`), with the placement transaction the windowed client kept in its
input state — `HouseClass::Manual_Place 0x004FB840` and its refusal while a placement is pending
(`0x004FB852..0x004FB859`), the submit to the one retry copy (`BandBox_LeftUp
0x004ABBD7..0x004ABC5D`), the receiver's retry, success and abandon facts (`HouseClass::Place
0x004FB0E0`, `0x004FB328`, `0x004FB395..0x004FB49A`), product expiry (`0x007258D0`,
`0x006DA57D`), the cancel rungs (`Display::Cancel 0x004AAD30`) and DetermineAction's
empty-selection Super arm (`0x00692610..0x00692673`, `0x00692B06..0x00692B24`). The Super click
(`SelectClass::Action 0x006AAE6D..0x006AAFB8`: CanFire, the cost, Ares' constraint and AutoFire
refusals, the immediate launch of an action-less or UseAI type at (0,0)), SPECIAL_PLACE's type
(`0x004AC20C..0x004AC21A`, Ares hook `0x4AC20C`), the Force Shield pointer gate
(`SuperWeaponType::GetAction 0x006CEF80`), the paid two-click tickets and the launch tails'
selection writes (Chrono Warp `0x006CC46E`, the clears, revoke `0x0050AF10`) moved with it, out of
`app/input/{state, commands, superweapon_cameo}.rs` and `app/match_runtime/super_selection.rs`.
The placement branch's decision (`0x004ABA16..0x004ABC67`: the type's offset, the fresh
proximity +0x1180, the visibility +0x1181, CannotDeployHere `0x004ABC76`) is
`SeatTargeting::click_placement`; the client passes its latched visibility, an API seat its own
shroud at the clicked origin. The windowed client holds one owner and keeps the cursor preview,
art, EVA, sounds and messages; each API seat holds one in its book, follows its own launches'
tails and placement facts every frame, and `SeatSidebar` no longer keeps an armed cameo of its
own. Finding 12, here: the placement preview read the session's current house as the shroud
viewer and "local owner"; it now takes the viewer (`placement_preview_for_owner_with_overlays`),
so a lockstep seat's preview, query and click are its own.

Protocol 0.21 adds `ActionPlaceBuilding`, `ActionSuperWeaponTarget`, `ActionRightClick` and
`ObservationUI.targeting`. `ActionSpatialOrder` is now the release's full order: an armed
building takes the click whatever the selection, a selected Super takes it with nothing selected,
and with a selection the Super stays selected and the click is the selection's. A local placement
refusal answers `CANNOT_PLACE` and stays armed. `ActionCameoClick` on a ready building arms the
placement and clears the cursor modes and selection (offline the client's empty `Select`), and on
a Super runs the Super click, refusing `NOT_READY`. `ActionRightClick` is `DisplayClass::RightUp
0x004AAE47` with native defaults. Raw row 12 is held to the client's local refusal, so a seat can
neither build outside its area nor probe its shroud with placements. The toggle modes read the
seat's pending placement. NPatch's Super drop (NPExt item 89) on the Repair/Sell turn-on and the
Recall, AddTeam and Center keys, with those keys' map-mode clears, is one core decision
(`SeatTargeting::npatch_drop_super_weapon`, `team_key_clear_modes`) for the client and every seat.
The client's paid-pointer reconcile (`reconcile_paid_super_weapon_cursor`, after every input and
frame) runs for an API seat after each admitted batch and each frame: a ticket its pointer no
longer holds is cancelled by the seat's own command, projected past the commands the seat issued
that the game has not executed (`projected_paid_super_weapon_selection_after`). A paid source
click allocates its ticket sequence past the same unexecuted commands and the batch's earlier
ones, so a source re-targeted before the seat steps is never the stale twin of its cancelled
first click.

Ambiguities resolved here: a refused local placement is an issue-time `CANNOT_PLACE` (the player
hears CannotDeployHere); an API seat's +0x1181 is its shroud at the clicked origin, which a cursor
resting at the point latches; an API seat's paid-ticket cancellation rides beside its actions,
untracked like an interface `Select`, and is sealed at its next step. Residuals: the minimap's placement and
superweapon releases wait for the radar's keep table and pick (the radar placement's visibility
is the last tactical latch, which a headless seat lacks); beacons are the next chain (below); the
repair, sell and on-line clicks,
ferry, guard-zone and formation-line clicks remain chain 4c (below); FireTacticalSW is a Phobos residual
(above). The PowersUpBuilding proximity arm (`0x004ABA64..0x004ABA9D`) stays dormant as in the
client.

### Phase 6, beacons as built (protocol 0.22)

The multiplayer beacons moved to one core owner, `sim::seat_beacons`: `BeaconManagerClass`
(`0x0089C3B0`) with its records, `PlaceBeacon 0x00430BA0` (slot, registry bound and the
presentation gate `0x00430CD4..0x00430CF3`), `CanPlaceBeacon 0x00430F30`, `DeleteBeacon
0x004311C0` (the search, the hide of another house's beacon, the record it sends),
`DeleteAllBeacons 0x00431410`, the shared search `0x00431090`, `SelectBeacon 0x00430F70`,
`EditBeaconMessage`'s record half `0x00431450`, `BeaconClass::VisibleToPlayer 0x004308B0` and the
clicked Cell's coordinate (`0x004AC05A..0x004AC09A`), out of `app/match_runtime/beacons.rs` and
`app/input/beacon.rs`. The windowed client keeps the transport (records `0x20`/`0x21`/`0x22`,
byte-identical), the help lines, the EVA lines, the placement sound, its minimap's radar
admission, the label editor and the draw; it holds one manager and calls the owner. Each API
seat holds its own manager in its book, as each client does. A seat's actions write its manager
in the batch draft and queue its records; once the batch is admitted the session hands them to
the other seats' managers as received records (`0x0048D798..0x0048D7EF`), with each receiver's
own radar event `0xB` and alert. The seat's selection owner records each Unselect_All, whose
tail clears the beacon selection (`0x0048DCB8`). A defeated seat deletes its own beacons by slot
and leaves the mode (`MPlayer_Defeated 0x004FC1BD..0x004FC1FA`).

Protocol 0.22: the release's beacon arms (`spatial_order` with nothing selected: 0x3C places in
beacon mode, `0x004AC033..0x004AC0B9`, else 0x3D selects, `0x006927B4..0x006927C5`,
`0x004ABE88..0x004ABED7`), the same select on `select_point`, the Delete key's beacon arm
(`0x00731A10`, `0x00731A24`), the mode entry's `CanPlaceBeacon`, `ALERT_KIND_BEACON` and
`ObservationRaw.beacons` (`BeaconMarker`, only through `VisibleToPlayer` for the seat). Beacons
stay out of band: no command, frame, hash or replay; an offline match has none, as the key is
refused there. The network protocol is unchanged: the client's records keep their bytes, and an
API seat's records travel inside the server.

Ambiguities resolved here: a seat's own placement is reported as `ALERT_KIND_BEACON` with
`EVA_BeaconPlaced` (the client speaks it and posts help lines a seat cannot read); the records go
to the other seats when the batch is admitted, the moment the client sends them, not at a frame.
Residuals: the beacon's label (`ActionBeaconText`, `EditBeaconMessage` and record `0x22`) is not
offered; the minimap's beacon release waits for the radar pick (as the other minimap releases);
DetermineAction's 0x3D owner/cloak and type `+0xC9A` gates (`0x00692677..0x006926D9`) are not
applied, as in the windowed client (a beacon over a cloaked enemy is selected rather than
nothing); the search compares the exact squared distance with 128² where the game truncates
`Sqrt_Approx`, which can differ only at the 128-lepton edge.

### Phase 6, chain 4c as built (protocol 0.23)

The clicks a mode owns. The Repair, Sell and Power decision moved to one core owner,
`sim::seat_mode_click`: DetermineAction's repair (`0x006927CD..0x0069280D`), sell (`0x006929F2`),
Ares SellUnit (`10057E70`, hook `0x6929FC`), wall sale (a visible own wall Cell, not (0,0)) and
power arms (`0x00692815..0x00692893`, Ares `1005C790` hook `0x0069281E`), with the commands
`BandBox_LeftUp 0x004AB9B0` queues for them (ToggleRepair, SELL, SellWall, Off/On Line
`0x004ABFB3..0x004AC006`), out of `app/input/commands.rs` and `app/input/power_mode.rs`. The
windowed client's cursor feedback and release and an API seat's `spatial_order` call it with
their own pick, Cell, control projection and viewer. VERA's formation line moved to
`sim::seat_formation_line`: the drawn trail (`FormationPath`, its 4-pixel node spacing and
30-pixel line length), the block rows, the least-travel matching and the orders (each unit's
plain Cell click, its move flash first), out of `app/input/formation_line.rs` and
`app/input/context_order/formation.rs`; the client keeps the held key and the drag. Planning
Mode's node click uses the simulation's PlanMgr owners already in core (press refusal
`0x0063A5A0`, hover node `0x00638E60`, release `0x0063A8E0`, connect `0x0063AD50`); the
selection's planning actors moved to `seat_planning::planning_actors`.

Protocol 0.23: `spatial_order` takes the Repair, Sell and on-line clicks and Planning Mode's node
click; `ActionFormationLine` is the formation line drag, its path in screen-layer bins, each
mapped to its bin's sample point before the client's pixel rules, so the layer's resolution
limits the line's precision. Commands are the client's, through the batch: offline through the
frame ingress, lockstep through the exchange. The mode click's target is the seat's own pick
(fog and VisualCharacter as chain 4a), only the seat's own objects take it, and a wall needs a
Cell the seat sees, so a click reveals nothing the player would not see.

Ambiguities resolved here: a mode click over nothing it takes is an admitted click with no
command, as the client's; a refused Planning press is an admitted no-op; a formation line
without the key held is `NOT_PERMITTED` (it would be a band box, `select_rect`), and with fewer
than two units `INVALID_ARGUMENT` (the press would arm a band box too). Residuals: the ferry and
guard-zone clicks need their per-frame drivers in core, run per seat (chain 4d); the Planning
node tests read the seat camera's world sample where the client rounds its camera first, which
can differ by a pixel at a node's edge; a formation line uses the plain Move order mode, as the
API has no attack-move mode key.

### Phase 6, chain 4d as built (protocol 0.24)

VERA's ferry for every seat. The routes and their driver moved out of `app/input/ferry.rs` to one
core owner, `sim::seat_ferry` (`FerryRoutes`): the route legs and their timers, the boarders,
`check` (the boarding pick, the drop zone's free cell, the Move and Unload orders through the
click's own goal resolver and self-click unload), `route_for` and the drop click's routes
(`drop_routes`, `waypoint_accepted`), taking the simulation, rules, the caller's control
projection, the owner and the frame. The client keeps the Ferry key, the held waypoint key, the
pending waypoints, the preview, the marks and the sounds, and holds a `FerryRoutes`; its frame
pass and an API seat's call the same `FerryRoutes::frame_pass` (every eighth game loop, after
the frame's events). The held waypoint key and its waypoints are `SeatInputModes`' for a seat.

Protocol 0.24: `spatial_order` with the Ferry click armed is its drop click (routes for the
selected transports through the waypoints, the click disarmed, no command), or with
`ui_mode.MODE_FERRY_WAYPOINT` on a waypoint click; `ObservationRaw.ferry_routes` reports the
seat's routes. The driver runs per live seat after its frame bookkeeping, for the seat's own
house with the seat's control: offline its orders reach the next frame, as the client's
`try_schedule_command` does, mid-step too; a lockstep seat's are its interface commands, sent
with its next step through the exchange, as a lockstep client sends its input. Detached seats
send nothing and replay playback runs none. A step seals the seat's actions and its interface's
own commands (route orders, the paid Super pointer's cancellation, the offline Planning
unselect) in one queue, in issue order, as a client's input queue sends them. A Stop order the
batch admits ends that transport's route at its place in the batch, as the client's Stop key;
the other ends are the driver's own. Determinism: the driver
reads simulation state only, with no randomness, and its orders are the house's ordinary
commands, so each seat's driver runs for its own house alone.

Ambiguities resolved here: a drop click with no transport left selected is an ordinary click,
as the client's left-button tool passes it on; the waypoint key holds only while the Ferry click
is armed. Residuals: a crossing's free drop cell reads the ground occupancy of every object in
the drop zone, seen or not, as the windowed feature always has, so a route can steer around a
unit its player cannot see (recorded in `docs/ferry.md`); a lockstep seat's orders go out up to
one step later than a windowed lockstep client's, as all its input; the client's Stop key ends
the selected transports' routes where an API seat's Stop order ends the ordered ones. The guard
zone with its driver is chain 4e (below).

### Phase 6, chain 4e as built (protocol 0.25)

VERA's guard zone for every seat. The zones and their driver moved out of `app/input/guard_zone.rs`
(with its `targeting` and `buildings` parts) to one core owner, `sim::seat_guard_zone`
(`GuardZones`): the ground and air leg machines and their timers, the production and support
bindings, the owned units already seen, `check`, `assignment_for`, the target scans, the
support launches, the candidates (`candidate`, `support_key_arms`), the click (`assign`) and the
manual-order table (`cancel_for_commands`), taking the simulation, rules, the caller's control
projection, the owner, the viewer whose sight aims every target, and the frame. The client keeps
the armed click, the previews, the rings, the voice and sounds, and passes its session's current
house as the viewer, as before; its frame pass and an API seat's call the same
`GuardZones::frame_pass` (every fourth game loop, after the ferry's). A seat's armed Guard or
Support click is `SeatInputModes`'.

Protocol 0.25: `spatial_order` with a Guard click armed is the zone click (the zones, the
assigned units' ferry routes ended, the first look as the action's commands);
`ui_mode.MODE_GUARD_SUPPORT` is the Guard key on support buildings; `ObservationRaw.guard_zones`
reports the zones. The driver runs per live seat after the ferry's, for the seat's own house with
the seat's control and the seat's own house as viewer, so no target is chosen with another
house's sight; its orders take the ferry's delivery (offline next frame, lockstep with the next
step in issue order). A manual order ends the zones it names at its place in the batch with the
client's table, and drops an armed Guard click; the zone click's own first look is not one. A
ferry drop click ends its transports' zones and a zone click its units' routes, as in the
client.

Ambiguities resolved here: a zone click with nothing selected that the armed mode takes is an
ordinary click, as the client passes it on; `MODE_GUARD_SUPPORT` with a selection that takes
retail AreaGuard arms nothing (the API's Guard key is then the `order` row). Residuals: the
client's Stop, Guard, Scatter and Deploy keys end the zones of every selected object where an
API seat's orders end those of the objects their commands name; a lockstep seat's orders go
out up to one step later than a windowed client's.

### Phase 6, chain 5a as built (protocol 0.26)

The feature-layer interface in `pyvera`. The wire adds one panel, `ObservationUI.selection`
(`SelectionPanel`): the seat's selection in selection order, gated as its raw units (a member the
seat cannot read is left out), only for a live seat's own read; and
`SuperWeaponData.fires_on_press`, from the press's one rule (`seat_targeting::fires_on_press`:
no target `Action=` or Ares' `SW.UseAITargeting`, `0x006AAF10`). Everything else is `pyvera`:

- `actions.feature_functions`: a general block whose ids are pinned by a golden test
  (`GENERAL_FUNCTIONS`: `no_op`, `move_camera` (minimap) and `move_camera_screen`, `select_point`,
  `select_rect`, `select_control_group`, the selection keys, `Smart_screen`, `formation_line`,
  the sidebar's tab, scroll and cameo presses, `toggle_mode`, the camera keys, the input-mode
  keys, `right_click`, `delete_marked`, `auto_load`, `cheer`, `diplomacy`), then a block
  generated from `RequestData.abilities` in ability order: each row the seat's units take as
  `<Row>_screen` (`ActionUnitCommand` at the point) and `<Row>_quick` (the row with the
  selection's tags), the production rows as `Build_`, `Hold_`, `Cancel_` and
  `CancelAll_<Type>_quick`, and `Place_<Type>_screen` / `Launch_<SuperWeapon>_screen`, which
  press the type's ready cameo (dropping another armed pointer with the right button first) and
  release at the point in one batch; a superweapon its press fires is `Launch_<Type>_quick`,
  the press alone. The generated ids are deterministic for the rules hash,
  which the table carries (`Functions.rules_hash`); a client compares it with the match's
  `ResponseData.rules_hash` before reusing ids. The table also carries its argument sizes
  (`Functions.argument_sizes`): the enum-like ones are the lowering tables' and wire enums'
  lengths, and the match sizes `player_id` (its houses, from `ResponseGameInfo.player_info`) and
  `cameo_id` (its buildable types and superweapons); without a match they are the engine's
  bounds, a one-byte house index (256) and the native strip's 76 entries (`AddCameo` refuses past 75).
- `features`: `AgentInterfaceFormat` (layer sizes, viewport, speed type, `action_space`
  RAW|FEATURES, `ensure_available_actions`); `feature_screen` as int32 [plane, y, x] in the pinned
  order of `SCREEN_FEATURES` (ten terrain planes, then the ground, bridge-deck and air object
  planes, each with its type and scale; the type, owner and health scales are the match's,
  `VeraEnv.screen_features`, and resources and radiation are capped at 65536 because their
  rules are not on the wire); `available_actions`, `camera_position`/`camera_size`,
  `control_groups`, `single_select`/`multi_select`.
- `available_actions` projects the server's own answers in the observation (the general block,
  the rows `Observation.abilities` lists, both forms of a row whose target may be a point or
  none, the production rows the sidebar's cameos allow, ready
  superweapons): no Python copy of the admission rules. The server stays the judge, an
  available function may still be refused at issue, and `VeraEnv` reports an issue-time
  refusal in the next observation's `action_result`.
- `VeraEnv(agent_interface_format=...)` joins with the format's `SpatialCameraSetup`, observes
  with `spatial_layers`, and lowers a step's calls through the observation the step starts
  from into one batch, all admitted or none, so a selection and the order the server gives to
  its current selection share a step (section 8's batch rule). `actions.check_step` refuses,
  before sending, a call whose lowering reads state an earlier call of the step changes, from
  one table (`STATE_EFFECTS`: what each lowering kind changes and reads of the selection, the
  armed pointer and the camera); a call after a state change skips the local
  `ensure_available_actions` check. An issue-time refusal is reported with the order's row, or
  -1 for an interface action.

Ambiguities resolved here: `_quick` orders send the row with the selection's tags (option A); the
alternative, the client's own Stop, Scatter, Deploy and Guard keys acting on the server-side
selection (moving `app/input/dispatch/unit_orders.rs`'s key owners to core behind a target-less
`ActionUnitCommand`), stays a possible later chain. A point is its bin's centre through
`screen_to_cell_tactical_inverse`: at the stock grid an object's anchor bin names the object's
own cell (a GI, a car, a tank and a power plant on The Alamo each did). `MoveToBeacon`'s marker
is a parked car: a GI sent to its cell stops in a free cell beside it, and a diagonal stop
(452 leptons from the car) lies outside the mini-game's 384-lepton reach until the car makes
way, for the raw scripted agent as for a screen one. `select_unit` is dropped (above). Residuals: the minimap forms of the orders and
`feature_minimap` (chain 6), `feature_units` (a per-unit screen anchor from the server), the
Gymnasium feature environment, feature agents and the action-count tool (chain 5b, below).

### Phase 6, chain 5b as built (protocol 0.27)

The learner's side of the feature-layer interface, all in `pyvera`:

- `env.gym.VeraFeatureGymEnv`: a `Dict` observation of `feature_screen` (int32, each plane's
  bound its match scale minus one, from `VeraEnv.screen_features`), `available_actions`
  (`MultiBinary(len(FUNCTIONS))`) and the fixed-size non-spatial keys (`FEATURE_KEYS`: `player`,
  `game_loop`, `score_cumulative`, `camera_position`, `camera_size`, `control_groups`,
  `single_select` padded to one row; the variable tables stay with `VeraEnv`); a
  `MultiDiscrete([function, slots…])` action whose slots (`feature_action_slots`) are each
  point's x and y and each other argument type, sized by `Functions.sizes()` (the interface's
  layer sizes and the match's `argument_sizes`), the slots a function does not take ignored. A
  function the observation does not offer is a no-op; `info['action_mask']` is the offer. Its
  episode ending is `VeraGymEnv`'s.
- Agents: `random_agent.RandomFeatureAgent` (one offered function a step, arguments uniform over
  their sizes) and `scripted_agent.MoveToBeaconFeatures` (`select_point` on the GI and
  `Move_screen` at the beacon's bin in one step; `camera_center_view` when the beacon is off the
  screen), run by `bin.agent --action-space features`; the scripted one scores on `MoveToBeacon`
  as the raw one does.
- `bin.valid_actions --action-space features`: each function's flattened count, the product of
  its arguments' sizes (`feature_counts`).
- `bin.replay_actions --action-space features`: each label names its feature function or why
  it has none, by `actions.label_functions`, the inverse of `to_actions` in one table
  (`actions.INVERSE`, by `Action` kind) read against the sample's observation. A feature
  session's tracked labels carry the interface actions themselves: `unit_command` is its
  `<Row>_screen` at the point, `cameo_click` `cameo_click`/`cameo_cancel` by button (a Super its
  press fires, its `Launch_<Type>_quick`), the selection, camera, sidebar, mode, key and spatial
  kinds their general functions; a cameo press followed in its batch by `place_building` or
  `super_weapon_target` (and a right click just before it) is one `Place_<Type>_screen` /
  `Launch_<Type>_screen` call on the release, the type read from the recording seat's strip
  (protocol 0.27), the press `function_merged`; a release alone is the armed type's. A raw
  order with no target is its `_quick` function (the label's units the selection); a raw order
  with a cell or unit target, chat, taunt, resign, Planning Mode nodes, a selection by tags,
  the minimap forms and FireTacticalSW have none, each with its reason.
- Protocol 0.27: a replay observed as its recording house shows that seat's sidebar strip, the
  one owner the played frames lend (the replay's own `SeatSidebar`, reconciled before each
  played frame with the live seat's string table, whose names break the cameos' sort ties, and
  following its House and Sidebar facts as `keep_seat_frame` does for a live seat; it was the
  factories' bare visits before), and no one else's view gets it. The pointer
  is not replayed, so no targeting panel.
- `actions.match_feature_functions` builds one match's table (abilities, rules hash,
  superweapons, houses, layer sizes) for `VeraEnv` and the replay tool alike.

Residuals: feature labels for raw orders with a cell or unit target (a recorded camera; chain 6
below gives the minimap forms their labels, but a raw order's cell is no minimap pixel's pick).

### Phase 6, chain 6 as built (protocol 0.28)

The minimap: the seat's radar picture and the radar's order click, from the owners the windowed
client's radar now shares.

- **The seat's radar.** The radar's dot tracker (`RetainedRadarTracker`, `RadarClass+0x1258`),
  its once-per-pass object pass (stale entries, action 40's Building tail, `TechnoClass+0x4A0` in
  logic order), the Building brush and the pick (`GetObjectAtRadarPixel 0x00656750`) moved from
  `render/radar` to `sim::seat_radar::{tracker, pick}`, the radar facts to `facts`, the camera
  window (`RadarClass::Update 0x00656F5E..0x00657117`) to `geometry`. The client keeps colours,
  the combat flash and textures and drives the core pass from its presentation frame. Each API
  seat holds a `SeatRadar` (its house the viewer) passed every frame in `keep_seat_frame`,
  reusing its records and stale list; its EnemyObjectSensed events reach only the seat's own
  radar event array. Interface state: never the simulation, the hash, a frame or a replay.
- **`Observation.spatial.minimap`** (`SpatialMinimapLayers`): the radar picture in the seat's
  minimap grid (terrain, the radar's shroud, the camera window, the dots by the house their
  colour shows, alliance and selection, the radar's event outlines and beacons), all zero while
  the radar is offline (`HouseClass::Has_Radar 0x00508DF0`). One rule places a dot, event or
  beacon and picks: a surface pixel belongs to the layer pixel holding its centre
  (`SpatialProjection::surface_pixel_minimap_pixel`), a layer pixel shows its first dot, and the
  radar's order click there picks that dot (`SeatRadar::pick_minimap_pixel`), else the cell of
  the pixel's sample, which on a surface at least as large as the grid is one of the pixel's own
  (the camera click's sample, so the camera window and the click agree).
- **The radar's click decision in core** (`sim::seat_radar::action`, `RadarClass::Action
  0x006539D0`): the armed superweapon's index map (`0x00653B3A..0x00653C63`), the selection's
  What_Action through the keep table, Ares' `AllowMinimap` (`100583F0`) and custom superweapon
  gate (`10034D00`), the Planning gate and VERA's minimap beacon; the client draws the cursor and
  hands the release to its `BandBox_LeftUp` port, the API to the seat's release owners. Under
  Ares the armed type's action also carries the index map's (`vanilla`) only where SPECIAL_PLACE
  (hook `0x4AC20C`) names the armed type through both, so the client's equal-frames path launches
  the same type.
- **The radar's order click for API seats:** `on_minimap` on `ActionSpatialOrder`,
  `ActionUnitCommand`, `ActionPlaceBuilding` and `ActionSuperWeaponTarget` ([protocol](../api/protocol.md#the-radars-order-click)):
  the seat's radar pick and the core action; without one the press recentres the view, with one
  the release is `BandBox_LeftUp`'s at the pick (placement, minimap beacon, the selection's
  dispatch, which never selects, SPECIAL_PLACE). An offline radar or the empty pick does
  nothing. `InterfaceOptions.minimap_beacons` is the client's `[VERA] MinimapBeacons=`, off by
  default and kept across restarts. `SuperWeaponData.radar_launch`
  (`seat_radar::action::radar_launches_super_weapon`) names the types whose minimap launch fires
  the type itself: the index map keeps an action (or Ares' launch cursor has radar frames) and
  its SPECIAL_PLACE names the armed type (retail: Nuke, Lightning Storm, both paradrops, the
  Psychic Dominator, the spy plane, the Psychic Reveal).
- **`pyvera`:** `feature_minimap` (int32 [plane, y, x] in the pinned `MINIMAP_FEATURES` order,
  the owner plane scaled by the match's houses, `VeraEnv.minimap_features`) in `VeraEnv`'s
  FEATURES mode and `VeraFeatureGymEnv` (a bounded `Box` key); `Smart_minimap` appended to the
  general block (the earlier ids unchanged), `<Row>_minimap` for each unit row whose target takes
  a cell, `Launch_<Type>_minimap` for each `radar_launch` superweapon (the cameo press and the
  minimap release in one batch); the minimap forms carry no camera stamp, read no camera in
  `STATE_EFFECTS` (`Smart_minimap` may change the camera and the pointer), are offered only while
  `PlayerCommon.radar_online`, and their labels read back through `INVERSE`.

Tests: the core decision suite and `radar_launches_super_weapon`; the API's offline radar (no
order, no recentring), placement at the pick with a kept selection (and none alone), the Nuke's
launch at the pick and the Iron Curtain's refusal, and the minimap beacon in a lockstep match;
`pyvera`'s table, lowering, availability, `check_step` and label round trip offline and a
`Move_minimap` match end to end with its replay label.

Residuals:

- **Placement from the minimap.** The cameo press that arms a building clears the seat's
  selection (chain 4b), and with nothing selected and no superweapon armed the radar answers no
  action (`0x00653B91..0x00653BD3` exits to `0x00653D62`), so the press only recentres: a
  building armed alone cannot be placed from the minimap, only after a later selection the keep
  table keeps. `place_building{on_minimap}` takes that case; `pyvera` offers no
  `Place_<Type>_minimap`, and such a label has no function.
- **Cost.** Each seat's radar pass is O(units) every frame, serial across seats.
- **Layers.** No `unit_type` layer (the radar shows no types) and no cheat layers.
- **EnemyObjectSensed** is the seat's own radar state only, never the simulation or the hash.
- `move_camera` stays in the always-offered general block although an offline radar ignores it.

## Risks

| Risk | Effect | Answer |
| --- | --- | --- |
| The seat-interface extraction touches the input code every player uses | A regression in the windowed game | Part-by-part chains, input-to-command parity tests, no behavior change allowed in those PRs |
| The in-process exchange differs from a real LAN match | Multi-seat training diverges from the game | Recorded two-process LAN commands reached all hashes through the exchange; original send-time decisions and other maps remain untested by this comparison |
| Offline and lockstep matches differ in timing and rules | An agent trained in one is weaker in the other | The topology is explicit, forced on request, recorded, and matched in evaluation |
| Reset reloads rules and map every episode | Training too slow to be useful | The process-assets owner and load cache (E9), measured in phase 0 |
| Observation cost at scale | Frames slow down in big matches | Index-driven lists, opt-in expensive fields, a scale test with a budget |
| The gate hides what the screen shows, or shows what it does not | Agents weaker or stronger than a player | The three classes of section 6; every widening carries native evidence; the paired-world test |
| Replays differ between builds | Old corpora stop loading | Build identity in every replay; `run_configs` keeps builds; converted shards are versioned on their own |
| A listener in every desktop build | Attack surface, binary size | Off unless the flag is given; loopback only; roles; fuzzing; if the maintainers prefer a feature, it must be excluded from the network build hash |
| A large additive subsystem in someone else's repository | Review load, or rejection | An RFC first; an additive crate; engine seams that are useful on their own (command outcomes, bulk gate, per-viewer filters, core process assets); a fork carries it until accepted |
| Automation in public rooms | Unfair matches | The room switch, refused by default, visible to every player; the `fair` profile enforced by the game |

## Open questions

1. **The in-process exchange.** Answered for reconstructed transfer boundaries. [Phase 0](#phase-0-results) pinned the lockstep frame route and the exchange reproduces both clients' recorded hashes. A replay does not retain enough input timing to compare the original send-time decisions independently.
2. **A defeated seat.** Answered. `HouseClass::MPlayer_Defeated @ 0x004FC0B0` reveals the defeated house's own map (`reveal_entire_map`, the call at `0x004FC20F`) and turns its radar on; in a network match this holds for each defeated human house, and the player stays in the match until its result is decided. That reveal is the house's map plane, not other houses' sight. The separate LAN observer view (Observe in the abort dialog, offered only while two undefeated humans remain) sees the whole map. So a defeated seat keeps its connection and reads through its own house's planes, now revealed; it gets no spectator view. A Skirmish offers no Observe and stops at the seat's result. `ShortGame` changes when a house counts as defeated, not what it sees. Engine work this needs (E2): VERA's `reveal_entire_map` reveals for the current house only, and another defeated house gets only its map-clear flag; with several seats in one process only one house is current, so each seat's reveal must be kept for its own house.
3. **Planning Mode through the API.** Answered in part. The plan is simulation state (`sim::world::planning`: shared nodes, a path of at most 16 nodes for each actor). Appends are MegaMission records (opcode `0x04`) with planning flag 1; connecting an actor to a node of its own path (`0x2a`) makes the loop; the commit (`0x2b`) is a bare header, starts each eligible actor and publishes flag-2 copies after the DoList pass, stamped for the next send boundary (`ScenarioSession::generated_event_frame`), not a fixed number of frames ahead. An append fans out over every live member of the tail it extends, selected or not. In a lockstep match a frame's local records pass through the 128-record OutList (`command_queue::OUT_LIST_CAPACITY`), so a plan of N units by K nodes is not sure to be admitted in one frame there: `Plan` must be staged over frames, and the action must express append, connect, delete and commit without the client's cursor and highlight state. Open: the action's exact shape (phase 5).
4. **Diplomacy's input gate.** Answered. The gate is on the input side, in the client (`app::input::diplomacy::ally`, the port of gamemd's `Ally @ 0x00731840..0x00731877`, which checks before it queues `EVENT_ALLY`): the rule policy's manual alliances, the scenario's FixedAlliance, the rules' `AlliesAllowed` and `AllyChangeAllowed`, and the room's alliance-change option, before `Command::Ally` is queued. The mode's `must_ally` and Cooperative's shared victory act at setup and at the result, not here. The seat interface (E10) therefore moves this check into core, where the window and the API both call it.
5. **Generated tables.** May unit and building id tables for stock Yuri's Revenge be committed, or do they stay in the user's cache? ([LEGAL](../../LEGAL.md).)
6. **Where the Python packages live.** In this repository under `sdk/python`, beside the Rust and TypeScript SDKs, or in a repository of their own as `pysc2` is.
7. **Fair-profile numbers.** Actions per minute, burst, reaction delay and the camera rule for matches against people.
8. **Throughput targets.** Frames a second, observation time, reset and checkpoint time and memory on the reference machine: benchmark runs to be asked for.
9. **Fog of War.** Whether objects on explored cells that the retail screen draws darkened become readable (the gate changes for client modules too), or the difference stays a recorded residual.
10. **The listener in release builds.** Always compiled and off by default (this draft), or a feature excluded from the network build hash.
11. **Protocol versioning.** `0.x` while the tables move; whether `1.0` freezes after the `fair` profile has played live matches (phase 8b) or as a named subset earlier, and whether the order and property tables freeze with RFC 0001's.
12. **Effects.** Answered in part. The simulation holds queryable state for the lightning storm (`sim::superweapon::lightning_storm`: active, deferment, duration, cell, owner), the Psychic Dominator (status, cell, owner), the nuclear missile (a projectile; its target on the silo's house), radiation sites (`sim::radiation`: cell, radius, level, frames left), gap cover (`sim::world::gap_generator`: per building and viewer) and timed invulnerability (per object). Psychic Reveal, the Genetic Mutator and the EMP pulse are operations with an animation, not fields with a lifetime: they appear as events. Only gap cover was found to be per viewer; for the others no per-player gate was found in the drawing code, which is not yet proof that there is none. Open: the screen's gate for each effect, by reading its draw path.
13. **Picking headless.** Answered. The pick tests a screen anchor and a vertical span (`ScreenSpan`, from `RenderPose`), never sprite pixels. Position, height, locomotor state, facing, fog, occupancy and `PixelSelectionBracketDelta` are core state. The span itself is computed in the client (`app::presentation::render_pose` through `render::locomotor_visual`), so E10 moves that projection into core; exact SHP frame bounds and voxel geometry are not needed for the pick.

## Process

1. **Draft.** This document, revised until the questions that block phase 1 are answered.
2. **Phase 0.** Foundations and measurements, written back here.
3. **Acceptance.** The maintainers accept a version, or the work proceeds on a fork with the same structure.
4. **Preview.** `vera:api@0.x`: breaking changes allowed and logged, tables growing by phase.
5. **Freeze.** `vera:api@1`, with every table entry implemented, tested and reported truthfully by `data` ([open question 11](#open-questions)).

## Revision history

| Version | Date | Change |
| --- | --- | --- |
| 0.31.0 | 2026-12-07 | Phase 6, chain 6 (protocol 0.28): the radar's dot tracker, pick and click decision moved to `sim::seat_radar` for the client and every seat; `Observation.spatial.minimap`; `on_minimap` order, unit-command, placement and superweapon releases through the seat's radar, `InterfaceOptions.minimap_beacons`, `SuperWeaponData.radar_launch`; `pyvera`'s `feature_minimap`, `Smart_minimap`, `<Row>_minimap` and `Launch_<Type>_minimap`. Residuals: no placement from the minimap with nothing selected (the radar answers no action), the per-seat radar pass's cost. |
| 0.30.2 | 2026-12-07 | Phase 6, chain 5b (protocol 0.27): feature-session replay labels read back as their `FUNCTIONS` (`actions.label_functions`, one inverse table), and a replay observed as its recording house shows that seat's own sidebar strip, the one the played frames lend. |
| 0.30.1 | 2026-12-07 | Phase 6, chain 5b: `VeraFeatureGymEnv` (Dict observation, masked `MultiDiscrete` action), `RandomFeatureAgent` and `MoveToBeaconFeatures`, `valid_actions` and `replay_actions` for the feature-layer `FUNCTIONS`. |
| 0.30.0 | 2026-12-07 | Phase 6, chain 5a (protocol 0.26): `ObservationUI.selection`; `pyvera`'s feature-layer `FUNCTIONS` (pinned general block, rules-hash-keyed generated block), `feature_screen`, `available_actions` as a projection of the server's answers, and `VeraEnv`'s feature-layer interface. `select_unit` dropped: the game has no multi-select panel. |
| 0.29.0 | 2026-12-06 | Phase 6, chain 4e (protocol 0.25): VERA's guard zone moved to `sim::seat_guard_zone` for the client and every seat; `spatial_order` is the armed Guard click, `ui_mode.MODE_GUARD_SUPPORT`, `ObservationRaw.guard_zones`; the driver runs per seat for its own house with its own sight as viewer; manual orders end zones at their place in the batch. |
| 0.28.0 | 2026-12-06 | Phase 6, chain 4d (protocol 0.24): VERA's ferry routes and their driver moved to `sim::seat_ferry` for the client and every seat; `spatial_order` is the armed Ferry click, `ui_mode.MODE_FERRY_WAYPOINT` its waypoint key, `ObservationRaw.ferry_routes`; the driver runs per seat for its own house (offline frame ingress, lockstep interface commands). Residuals: the drop cell's unseen-occupancy read, the guard zone (chain 4e). |
| 0.27.0 | 2026-12-06 | Phase 6, chain 4c (protocol 0.23): the Repair, Sell and Power click decision moved to `sim::seat_mode_click` for the client cursor, the client release and the API; the formation line moved to `sim::seat_formation_line`; `spatial_order` takes the mode clicks and Planning Mode's node click; `ActionFormationLine`. Residuals: ferry and guard-zone clicks with their drivers (chain 4d). |
| 0.26.0 | 2026-12-06 | Phase 6 beacons (protocol 0.22). `BeaconManagerClass` and its placement, delete, select and visibility owners moved to `sim::seat_beacons` for the client and every seat; one manager per seat, records relayed between seats as received records; the release's beacon arms, the Delete key's beacon arm, `ALERT_KIND_BEACON` and `ObservationRaw.beacons`. Out of band; the client's records are unchanged. Residuals: the beacon label, the minimap beacon release. |
| 0.25.0 | 2026-12-06 | Phase 6, chain 4b: building placement and superweapon targeting (protocol 0.21). The armed pointer and placement transaction moved to `sim::seat_targeting` for the client and every seat; `PlaceBuilding`, `SuperWeaponTarget`, `RightClick`, `ObservationUI.targeting`; `Order` routes to the armed mode; raw row 12 takes the client's local refusal; the placement preview takes its viewer (finding 12). FireTacticalSW recorded as a Phobos residual: the Phobos superweapon sidebar is in no build. Residuals: minimap forms, beacons (next chain), chain 4c clicks. |
| 0.24.0 | 2026-12-06 | Phase 6, chain 4a: the screen spatial actions (protocol 0.20). `SelectPoint`, `SelectRect`, `Order` and `UnitCommand` at a `SpatialPoint` through the seat's pick and the client's own release owners, `CameraMove{minimap_point, screen_point}`, and `ACTION_RESULT_STALE_CAMERA` for a stale stamp. The click-cell resolution has one owner (`seat_pick::world_point_to_cell`) and the headless band preflight registers live buildings in bulk. Residuals: the minimap order forms (radar object pick and keep table), and the mode clicks of chains 4b and 4c. |
| 0.23.0 | 2026-12-06 | Phase 6, chain 3: the screen object layers (protocol 0.19). `SpatialScreenLayers` gains ground, bridge-deck and air `SpatialObjectBundle`s drawn from exactly the seat's raw units by their display layer (`Simulation::entity_display_layer`), anchored where the pick tests them (`SpatialProjection::screen_world_point_bin`), nearest by the pick's integer score (`seat_pick::pick_distance`) with ties to the lower tag, and building foundations in the bins no anchor won. Residuals: `cargo_ratio`, `storage_ratio`, `placeholder` and enemy cloaked objects. |
| 0.22.0 | 2026-12-03 | Phase 6, chain 2: the screen terrain layers (protocol 0.18). `ScreenSampler` caches the bin → cell map per camera, setup and terrain revision; `RequestObservation.spatial_layers` fills `Observation.spatial.screen`, and `SpatialCameraSetup.speed_type` chooses the `pathable` row. Every value follows the read gate; `placement` reads the armed building through `Placeable`, and the `effects` area uses each sim owner's shape. Minimap layers and spatial actions remain later chains. |
| 0.21.0 | 2026-12-03 | Phase 6 begins: `SpatialCameraSetup` on the join, the spatial projection owner (`sim::seat_spatial`), the radar click clamp and camera centring moved to core, and the per-seat camera revision with `PlayerRaw.camera` reporting it and `Action.camera_revision` (protocol 0.17). Layers and spatial actions remain later chains. |
| 0.20.0 | 2026-12-03 | Phase 5 acceptance: `seat_interface_parity` as one suite over every part, `keyboard_catalog_test`, the remaining `ActionUI` kinds, the `abilities` query and `Observation.abilities`, and the windowed-game-unchanged LAN comparison. Protocol 0.16. |
| 0.19.0 | 2026-12-03 | Phase 5 completes section 10: radar projection, per-viewer visibility and event admission in core (`sim::seat_radar`), the client switched, per-seat radar events and deduped alerts, `QueryRadar`, and the pre-move parity corpora; phase 5's remaining acceptance items are named. |
| 0.18.0 | 2026-12-02 | Phase 5 continues: the camera position and clamp in core (`sim::seat_camera`), the client switched, per-seat cameras, `ActionCameraMove`, `KIND_GROUP_CENTER`, `PlayerRaw.camera`, and the screen-scoped selection stage closed. |
| 0.17.0 | 2026-12-02 | Phase 5 continues: the sidebar in core (`sim::seat_sidebar`), per-seat strips and cameo clicks, `ObservationUI.sidebar`, and the shared native production command builder. |
| 0.16.0 | 2026-12-02 | Phase 5 continues: order-mode state and Planning Mode edit policy in core, `ActionRawPlan` and `ActionToggleMode`, the client switched, the per-seat capacity and commit fix, and the recorded order-mode parity. |
| 0.15.0 | 2026-12-02 | Phase 5 continues: control-group policy in core, the client switched, the per-seat control-group actions and observation, and the recorded control-group parity. |
| 0.13.0 | 2026-12-02 | Phase 5 begins: seat-specific tactical cursor and click decisions, `cursor_action` and `smart`. |
| 0.14.0 | 2026-12-02 | Phase 5 continues: picking and selection policy in core, the client switched, the non-spatial selection actions and `raw_affects_selection`, and the recorded selection parity. |
| 0.12.0 | 2026-12-02 | Two-process LAN recordings verified through the per-seat exchange; recorded admission and send-time limits distinguished. |
| 0.1.0 | 2026-11-30 | First draft |
| 0.2.0 | 2026-11-30 | After review against the code and the references. Added Findings. Lockstep topology for several seats. The decision barrier and the frame table. Roles and limits on the listener. The `screen` class and side-channel rules. Planning Mode, diplomacy, beacons, chat and resign taken out of the order table. Debug through recorded host actions. Results apart from score rows. Seeded reset apart from checkpoints. Replay labels and the interface track. Spatial conventions and bundles. Profiles enforced by the game. Converter contract. The listener in every desktop build. Corrected paths, visibilities and game-speed rows |
| 0.3.0 | 2026-11-30 | Second review. Server match and live match defined, and privileged requests keyed on them. Topology explicit, forceable and recorded; the frame table limited to offline, the lockstep table left to phase 0. The barrier made total: staging, sealing, due seats, ended matches, admin-stepped matches. Replays of a running match kept from seats. Findings 1, 4, 6, 7 and 10 narrowed to what the code shows. Snapshots, mission slots and sensor fields corrected. `Plan`, `raw_affects_selection` and click queries moved to the seat interface phase. Results: time limits leave houses undecided, elimination apart from the final team result. Checkpoint eligibility. Object layers by anchor, clicks by the pick. Fair profile narrowed and its queries listed. `pyvera` keys, rewards, tools and function families corrected against `pysc2`. Training in two stages |
| 0.3.1 | 2026-11-30 | Final pass. Command dispatch order stated as one rule. Build identity wording. The local operator's credential for the windowed seat. Batch validation apart from admission. Scope of the two visibility tests. One-house map reveal named. Phase gates for tools, tests and the raw camera |
| 0.4.0 | 2026-12-01 | Phases 0 and 1. Protocol 0.1 implemented: the `vera20k-api` crate, `vera20k-server`, `sdk/python` (`vera20k_api`, `pyvera`). Phase 0 results added: timings, what a reset repeats, snapshot cost, the lockstep route in one process compared with a two-process LAN match, and the send-policy table. Open questions 2, 4 and 13 answered, 1, 3 and 12 in part. Phase gates moved: E2 and the exchange's LAN comparison to phase 4; the checkpoint continuation test and the budget targets to phase 3. Changes found by implementing: the protocol folder is `api/proto/vera20k_api`; `generate_map` and random-map setups wait for the process-assets owner (E9); a stopped match reports `END_REASON_GAME` or `END_REASON_LOOP_LIMIT` until the finer reasons have a source; realtime uses the network frame-rate rows; an uploaded map never replaces another map's name |
| 0.5.0 | 2026-12-02 | Phase 2. Protocol 0.2: the raw interface for one seat (`raw.proto`; `action`, `data`, `query`; observations, reports, `start_raw`). Engine work E3 to E7 as built, the seat's sidebar strip, and the residuals [listed](#phase-2-as-built) |
| 0.11.0 | 2026-12-01 | Protocol 0.8: mod and launch data selection for API matches, rules digest reporting, and mod-aware replay reconstruction and file checks. Windowed replay playback requires a matching launch. |
| 0.10.0 | 2026-12-01 | Protocol 0.7: optional unhashed per-seat raw interface tracks, original input actions and optional decision-frame replay labels; execution-frame fallback and remaining interface and windowed-player work. [As built](#the-raw-seat-interface-track-protocol-07) |
| 0.9.0 | 2026-12-05 | Phase 4, the observers and chat chain. Protocol 0.6: `OBSERVER` rows, `ResponseCreateGame.observer_token`, observer joins, `obs_action` (perspective, camera move, follow player, follow units), an AI-only match stepped by the administrator, a replay launch with no local player, `ActionChat` and `ResponseObservation.chat`. [As built](#the-observers-and-chat-chain-protocol-06) |
| 0.8.1 | 2026-12-05 | Exchange-chain review fixes: a quick load answers parked steps at the loaded frame and a quick save refuses a barrier-held exchange; one connection holds one seat; a lockstep replay decides on the network completion; detached seats run no strip, and the native removal-versus-detach choice is recorded; a parked join whose connection closes frees its seat; restart is refused until the match starts; stale "exchange not built" and rejoin claims corrected |
| 0.8.0 | 2026-12-05 | Phase 4, the exchange chain. Protocol 0.5: `RequestCreateGame.topology`, `lockstep_timing`, `seat_timeout_ms`; a lockstep match starts when every participant joins and steps by the decision barrier to the smallest pledge; per-seat bookkeeping and actions; detach on a closed connection or a seat timeout, reported as `SeatDetached` and `PlayerInfo.detached`; lockstep replays recorded and verified; `pyvera.join_seats`. [As built](#the-exchange-chain-protocol-05) |
| 0.7.0 | 2026-12-04 | Phase 4, the replay chain. Protocol 0.4: `save_replay`, `replay_info`, `start_replay`, raw labels, `END_REASON_REPLAY_END` and `END_REASON_DIVERGED`; API matches start from the App's play-ready world; replays name their build. Tools `replay_info` and `replay_actions`. Baselines re-measured. [As built so far](#phase-4-as-built-so-far) |
| 0.6.0 | 2026-12-03 | Phase 3. Protocol 0.3: score, debug commands as recorded service inputs, quick save and load, the `threat` query and the static data's targeting inputs. `pyvera`'s environment, Gymnasium adapter, vector environment with watchdog, PPO learner, evaluation ladder and tools; the seven mini-games with baselines. Target choice by the game's own scan (`lib/matchups.py`) added to the plan and built. Residuals [listed](#phase-3-as-built) |
