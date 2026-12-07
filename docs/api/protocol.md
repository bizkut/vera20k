# Machine API protocol

How a program plays VERA20k without the window: the wire, the roles, the match's statuses and
every request of protocol version 0.28. The design and its later phases are
[RFC 0002](../rfcs/0002-machine-api-and-rl-environment.md); the messages are
[`api/proto/vera20k_api/api.proto`](../../api/proto/vera20k_api/api.proto) and
[`raw.proto`](../../api/proto/vera20k_api/raw.proto), whose comments describe each field. A
Python client is in [`sdk/python`](../../sdk/python/README.md).

Version 0.5 runs two topologies. **OFFLINE** is the Skirmish rules: one seat and computer
houses. **LOCKSTEP** is the network rules: every participant is a seat of one server's
simulation, their commands cross in the core's per-seat exchange, and `step` is a
[decision barrier](#lockstep-matches): the match runs when every seat has stepped, to the
smallest frame they asked for. A seat plays through the [raw interface](#the-raw-interface): it
sees what its player's own screen may show, gives the game's own orders, and asks the game's
read-only questions. 0.4 added [replays](#replays): a match keeps the game's own replay, which
`save_replay` returns, `replay_info` reads and `start_replay` plays back, with the observed
player's commands as labels; 0.5 records and plays back a lockstep match the same way. 0.7
adds the raw-seat interface track and decision-frame labels. 0.3
added the seat's [score](#score), the [debug commands](#debug-commands), [quick save and
load](#quick-save-and-load), and the `threat` query with the static data's targeting inputs
([Data and queries](#data-and-queries)).

A match the server builds now starts from the world the windowed game plays from (batched path
searches and target scans, separate turn streams: `Simulation::prepare_for_play`), so its
replay plays in the game's own verifier. An 0.3 client still works against it: only fields and
request kinds were added.

## The server

`vera20k-server` is the game without a window, sound or renderer (the `vera20k-api` crate over
the engine crate alone).

```sh
python -m tools.cargo_run -- build --release -p vera20k-api
python -m tools.cargo_run --resolve vera20k-server --profile release   # prints where it is
VERA20K_API_TOKEN=<secret> <that path> --data-dir "/path/to/Yuri's Revenge" --port 0
```

| Argument | Meaning |
| --- | --- |
| `--data-dir <folder>` | The Yuri's Revenge folder. `RA2_DIR` is read when it is left out |
| `--port <port>` | Loopback port; `0` or left out takes a free one |
| `--maps-dir <folder>` | Where uploaded maps are kept. Left out: a new folder only this user can open, under the system's temporary folder, removed when the server stops |

Once it listens it prints `listening ws://127.0.0.1:<port>/veraapi` on standard output.
`VERA20K_API_TOKEN` is the administrator's token; it is read from the environment so that it
does not show in a process list. Without it the server draws one and prints
`admin-token <token>` on the next line. `RUST_LOG` sets the log level on standard error
(default `error`).

One server holds one match at a time. Training runs many servers, one for each environment.

## The wire

A client opens a WebSocket to `ws://127.0.0.1:<port>/veraapi`. Each binary message it sends is
one `Request`; the server answers each with one binary `Response`, in order. A request the server
cannot read is answered too, with `Response.error` set.

| Rule | Why |
| --- | --- |
| The server listens on `127.0.0.1` only | The API is for programs on the same machine |
| A handshake that carries an `Origin` header is refused (403) | A web page can open a WebSocket to a loopback port, and always sends `Origin`; a program does not |
| `Host` must be `127.0.0.1:<port>` or `localhost:<port>` (403 otherwise) | A name that an attacker's DNS points at loopback is not this server |
| `Authorization: Bearer <token>` with the wrong token is refused (401) | A wrong token is a mistake to report, not a seat to grant |
| At most 64 connections without the token and 8 with it, counted apart so that idle connections cannot keep the administrator out; at most 64 handshakes under way, each closed if it has not finished within 5 s; a response not taken for 30 s closes the connection | A stuck or hostile client cannot hold the server |
| A request is at most 4 MiB; the administrator's, when it carries a map or replay file, at most 32 MiB (another connection's replay bytes for `replay_info` stay within 4 MiB) | |
| One `step` runs at most 65,536 frames | The server answers one request at a time; a longer step would keep the administrator's `leave_game` or `quit` waiting |

## Roles

| Role | How a connection gets it | What it may send |
| --- | --- | --- |
| Administrator | `Authorization: Bearer <token>` in the handshake | Everything but `step`, which is the seat's |
| Seat | `join_game` with one of the tokens from `ResponseCreateGame.seat_tokens`; a lockstep match has one seat per participant, each on its own connection | `step`, `action`, `query`, `observation`, `data`, `game_info`, `leave_game`, and what anyone may |
| Observer | `join_game` with `ResponseCreateGame.observer_token`; it owns no house and never votes | `obs_action`, `observation`, `data`, `game_info`, `leave_game`, and what anyone may |
| Anyone | — | `ping`, `available_maps`, `join_game` |

Every match returns an observer token: one token for all its observers, each on its own
connection (at most 8). An observer reads committed frames only.

One connection can be both: the administrator's connection that `pyvera`'s `ServerProcess`
opens can create the match and then join its seat, as the [SDK's example](../../sdk/python/README.md#a-match)
does. A seat's token is 128 random bits drawn for that match.

## Statuses

Every `Response.status` is the server's status after the request.

| Status | Meaning |
| --- | --- |
| `STATUS_LAUNCHED` | No match |
| `STATUS_INIT_GAME` | A match is built, at frame 0, and waits for its seats to join (a lockstep match: all of them; a match with no participant is already `IN_GAME`) |
| `STATUS_IN_GAME` | The match is being played |
| `STATUS_IN_REPLAY` | A replay is being played |
| `STATUS_ENDED` | The match has its result or reached its loop limit; it can still be read |
| `STATUS_QUIT` | The server is shutting down |

## Requests

| Request | Role | Valid in | Effect |
| --- | --- | --- | --- |
| `ping` | anyone | any | The game's version, the protocol version, whether this connection is the administrator's |
| `available_maps` | anyone | any | The maps the Skirmish screen's Choose Map lists, with their start positions and modes |
| `save_map` | administrator | any | Keeps a map file in the server's map folder, where `installed_map` and `available_maps` find it, and returns the name to use: `<stem>.map`, or `<stem>-<first 8 hex digits of its SHA-256>.map` when one of the game's maps or another file already holds that name. Nothing is replaced, and the same bytes sent again reuse the kept file |
| `create_game` | administrator | `LAUNCHED`, `ENDED` | Builds the match at frame 0 and returns one seat token per participant, the observer token, the seed and the topology |
| `join_game` | holder of a token | `INIT_GAME`, or later when the seat's connection has closed | Gives this connection the seat (or, with the observer token, an observer); a connection holds at most one (`ALREADY_JOINED`). A lockstep match starts when every participant has joined; a join before that is answered then, and is refused if its connection closes first. An observer join never waits and does not start the match. The seat's `InterfaceOptions` ride on this request |
| `restart_game` | administrator | `IN_GAME`, `ENDED` | Builds the same setup again at frame 0; the seats stay joined. With no seed it is the same match again. A match still waiting for its seats (`INIT_GAME`) is refused |
| `leave_game` | a seat or administrator | a match exists | Drops the match |
| `game_info` | seat or administrator | a match exists | Map, mode, seed, options, houses, rules hash, versions, and the map at frame 0 (`start_raw`) |
| `step` | seat; the administrator in a match with no participant | `IN_GAME`, stepped matches; `IN_REPLAY` | Seals the seat's staged actions, then runs `count` frames (at most 65,536), or fewer when the match stops; returns the frame reached. In a lockstep match it runs when every seat has stepped (see [Lockstep matches](#lockstep-matches)); a match with no participant is stepped by the administrator's `step`, and an observer never steps. In a replay, runs its recorded frames |
| `action` | seat | `IN_GAME` | Checks a batch of actions and stages it for the next `step` (in a realtime match, the next frame) |
| `observation` | seat, observer or administrator | `IN_GAME`, `IN_REPLAY`, `ENDED` | What the seat sees now and its reports since its previous observation; what an observer's perspective sees and the chat it has not read; the seats that detached since it, and once the match has stopped, every playing house's result and why it stopped |
| `obs_action` | observer; a replay's connection | `IN_GAME` observers; `IN_REPLAY` | The observer's perspective and camera (see [Observers and chat](#observers-and-chat)) |
| `data` | seat or administrator | a match exists | The rules' static tables: types, weapons, warheads, superweapons, names, abilities |
| `query` | seat | `IN_GAME`, `IN_REPLAY`, `ENDED` | Pathing, placement, buildable, engage, threat, superweapon-target and cursor-action answers |
| `debug` | administrator | matches created with `allow_debug` | `state_hash` (the hash of the whole match state, and of each part of it on request) and the [debug commands](#debug-commands) |
| `quick_save` | administrator | `IN_GAME`, `ENDED`, stepped matches, no action staged | Keeps the match as it stands in the server's memory, replacing an earlier quick save; returns its frame and state hash |
| `quick_load` | administrator | a quick save exists | Returns to the quick save, which stays for another load |
| `save_replay` | administrator; seat | administrator: `IN_GAME`, `IN_REPLAY`, `ENDED`; seat: once the match has ended | The match's [replay](#replays) so far, as the game's replay file |
| `replay_info` | anyone (a path: administrator) | any | What a replay holds, without playing it |
| `start_replay` | administrator | `LAUNCHED`, `ENDED` | Rebuilds a replay's match and plays it on `step`, observed as one house's seat or as everyone |
| `quit` | administrator | any | The server answers and exits |

A request that is not allowed (wrong role, wrong status, unknown kind, a `step` over the limit)
comes back with `Response.error` filled and no response body, and changes nothing. So does a
request the server failed to carry out: `available_maps` when the game's archives cannot be read,
a `step` whose frame the simulation could not finish (the match is dropped, and the status says
so), and a waiting realtime `observation` whose match ended or restarted first. A request that
was allowed and refused for its contents (an unknown map, a setup the mode forbids) comes back
with its own response, whose `error` field names the reason and whose `error_details` says which
value was wrong.

### Setting up a match

`create_game` takes what the Skirmish screen takes:

- **A map**: `installed_map` (a file name as `available_maps` lists it), `local_map_path` (a file
  on the server's disk; administrator), or `map_data` (the file's bytes, stored in the server's
  map folder first).
- **A mode**: an id from the game's mode list (`MPModesMD.ini`); left out, Battle. Team Alliance
  needs a team on every row, and Free For All allows none, as on the screen.
- **Rows** (`player_setup`): any number of `PARTICIPANT`, `COMPUTER` and `OBSERVER` rows. An
  OFFLINE match has exactly one participant and at least one computer; a LOCKSTEP match has
  participants, computers, or both, and one seat per participant row. A LOCKSTEP match with no
  participant row is an AI-only match: the administrator steps it and observers watch it.
  An `OBSERVER` row owns no house, claims no start position and changes no simulation state;
  its country, color, start and team are ignored. Each other row may name a country, color,
  start position and team; what is left out is the screen's Random, Auto or none. Random rows
  are resolved by the screen's own rule (humans, then computers; country before color; a color
  is redrawn until free) from a stream seeded by `random_seed`. Participant names are made
  distinct from each other and from the loader's houses, so a seat can be told apart in
  `game_info`.
- **Options**: any of the screen's options; what is left out keeps the game's default.
  `game_info` reports the values the match plays with.
- **Data**: `data.mod_folder` names a folder under the game folder's `Mods`, or an absolute
  folder on the administrator's machine. An empty name selects the original game. Optional
  `ares`, `kratos`, `npatch` and `ra2_mode` choose the launch switches; omitted values use
  their defaults. `game_info` reports the selection and multiplayer rules digest. A missing
  mod returns `MOD_NOT_FOUND`; a data or rules load failure returns `RULES_LOAD_FAILED`.
- `random_seed`, `realtime`, `max_game_loops`, `allow_debug`, `allow_whole_map_view` (lets
  `observation.disable_fog` read the whole map), `action_delay_frames` (the delay `D` of
  [Timing](#timing), at most 1024; in a lockstep match it is MaxAhead) and `record_replay`
  (left out: the match keeps its [replay](#replays)).
- `topology`: `OFFLINE`, `LOCKSTEP`, or left out/`UNSPECIFIED` (one participant: OFFLINE;
  several or none: LOCKSTEP). A lockstep match also takes `seat_timeout_ms` (default 30000, 0
  for no timeout) and `lockstep_timing` (`max_ahead_frames`, default 10; `send_rate`, absent for
  every frame). `realtime` is refused for LOCKSTEP: a stepped match advances as it is stepped.

Two matches created from the same request with the same `random_seed`, on the same build and
game files, are the same match frame for frame: `debug.state_hash` shows it.

### Lockstep matches

A LOCKSTEP match runs the network rules (`ScenarioGameMode::Lan`) on one server, so several
agents train against each other with the timing a LAN match has. Its seats share one
simulation:

- **Joining.** `create_game` returns one token per participant row. Each participant joins on
  its own connection with its token; a join before the last is answered once the last arrives
  (`STATUS_INIT_GAME` until then). A connection may hold one seat.
- **The barrier.** `step` is a decision barrier. A seat's `step{count}` seals its staged
  actions into the match's exchange at the current committed frame F and pledges frame
  `F + count`; the answer waits. When every active seat has pledged, the match runs to the
  smallest pledged frame. Seats whose pledge is reached are answered with `ResponseStep
  {game_loop}`; seats that asked for a later frame stay pledged (their earlier step answers
  when the match reaches it). Requests on one connection are serialized, so a parked step is
  the only one that connection has in flight.
- **Timing.** A seat's commands are transferred on the first frame the `send_rate` policy
  sends on (every frame when absent, as the LAN minimum; otherwise on multiples of
  `send_rate`, FrameSendRate2) and stamped `T + max_ahead_frames`, where T is that transfer
  frame. They execute in the frame's tail, so the earliest their effects show is that frame
  plus one. `action_delay_frames`, when given, is MaxAhead. A command stands in the exchange
  between the step that sealed it and the transfer, as a LAN client's send stands until the
  next send boundary.
- **Per-seat reports.** Each seat has its own ledger, reports, events, alerts and score; its
  observations carry only its own actions and refusals. Every seat's sidebar strip runs at
  each frame boundary, and a unit or building it completes leaves the factory through that
  seat's own send, as each LAN client's strip does.
- **Results.** The match stops when the network completion decides it
  (`network_match_winners`: winners flagged, the houses that lost defeat) or at
  `max_game_loops`. `observation.player_result` then lists every non-passive house. A seat
  whose own house is defeated while the match runs sees `RESULT_DEFEAT` for it alone, and its
  next `step` is answered at once with the last committed frame; the other seats keep playing.
- **Detaching.** A seat's connection closing detaches it: its house stays in the match and
  takes no further commands, and its sidebar strip stops running (a detached client has none,
  so its production waits). A seat that owes a step for longer than `seat_timeout_ms` is
  detached too. The other seats' observations carry a `SeatDetached` report (player, frame,
  reason), `game_info` marks the seat `detached`, and the barrier no longer waits for it. A
  detached seat's connection can no longer send seat requests; the match may be rejoined with
  its token until the match ends, and its reports from before and during the detach are kept
  for its next observation. The native game instead treats a lost connection as a removal:
  `DestroyConnection @ 0x005DA750` sends `EVENT_REMOVEPLAYER` (`0x005DA898..0x005DA8F0`),
  which kills the house (`Flag_To_Die`) on every peer. The API keeps the house deliberately
  (RFC 0002 section 5, "a detached seat's house plays on"), so a match with one defeated seat
  and one detached seat has no network completion and stops only at `max_game_loops`.
- **Replays.** A lockstep match records the game's own replay, and `start_replay` plays it
  back; a LAN replay reaches the same state hashes (`ReplayRunner`).

### Observers and chat

`ResponseCreateGame.observer_token` joins a connection as an observer. It has no house, no
reports and no score, takes no step and sends no `action`; it reads committed frames only.

- **Perspective.** An observer reads with the core's spectator viewer (`client_reads::Viewer`):
  the whole map when the match allows it (`allow_whole_map_view`), else one human player's view,
  by default the first human player's house. `obs_action` `ActionObserverPlayerPerspective`
  switches between `player_id` (one human participant's house) and `everyone` (the whole map).
  `everyone` is refused `NOT_PERMITTED` unless the match allows the whole-map view, and a
  computer house's perspective is refused `NOT_SUPPORTED`: its fog planes are not kept (RFC 0002
  section 4, E2). A perspective is never silently replaced by the whole map. A match with no
  human player and no whole-map view shows an observer nothing, and its `observation` is
  refused rather than answered with the whole map. A perspective's `observation` reports that
  player's house and units as the read gate shows them, and its score while it is a seat's; it
  carries no reports.
- **Camera.** `ActionObserverCameraMove` stores a point; `ActionObserverCameraFollowPlayer` and
  `ActionObserverCameraFollowUnits` store a follow. A followed unit that dies or leaves the
  observer's sight ends its follow, and a camera move or perspective change ends any follow. The
  camera is API bookkeeping: it changes nothing simulated and is not part of an observation. The
  game's camera has no distance to set, so the protocol has none.
- **Replays.** `obs_action` is also valid on the connection that started a replay: it switches
  the replay's observed house, or everyone's view when the replay was started with
  `whole_map_view`, and its camera. The replay's seat reports the chosen house from the switch
  on (its reports, labels, events and score start there); the lent production strip stays the
  recording seat's, so the frames played do not change.
- **Chat.** A seat sends `ActionChat{message, scope}` in a normal `action` batch; it is delivered
  when the request is answered, not sealed by a step and never turned into a command. `scope` is
  `EVERYONE` (every participant's seat), `ALLIES` (the seats whose houses are mutually allied
  with the sender's) or `PLAYER` (one `player_id`); an observer reads every message whatever its
  scope. `ResponseObservation.chat` carries each connection's unread messages with their sender,
  committed frame, scope and (for `PLAYER`) target. A message is at most 256 UTF-8 bytes, and a
  seat may send 20 a game minute (900 frames), the messages already accepted in the same batch
  included; a longer or too-frequent message is refused `INVALID_ARGUMENT` or `RATE_LIMITED`,
  and the whole batch is rejected. Chat is a network
  message the API delivers between this server's connections: it never enters the simulation,
  the state hash or a replay.

### Time

A frame is one logic frame of the game (15 make a game second at normal speed). A stepped match
advances only on `step`, so a client decides every frame, every eighth or any other rhythm, and
the game never waits for a clock. With `realtime` the server runs the frames itself at the frame
rate the match's Game Speed gives a network match, and `observation` can wait for a frame
(`game_loop`).

### How a match stops

A Skirmish stops when the game decides the seat's house: it is defeated, or flagged to win or
lose by the game's completion rule or a map's script, or the game admits its result. The match
stops on that frame; the windowed game would go on to show the result after its announcement.
`observation.player_result` then lists every house that plays (not the map's neutral houses):

| Result | Meaning |
| --- | --- |
| `RESULT_VICTORY` | The game flagged the house as the winner |
| `RESULT_DEFEAT` | The house is defeated or flagged as the loser |
| `RESULT_UNDECIDED` | The house was still playing when the match stopped |

The game decides a Skirmish for its one player only, so when the seat is defeated the
computers left standing are `RESULT_UNDECIDED`: with several of them, none has won yet.
A LOCKSTEP match stops when its network completion decides it: the winners are
`RESULT_VICTORY` and the houses that lost `RESULT_DEFEAT`; while it runs, a seat whose own
house is defeated reads `RESULT_DEFEAT` for itself alone. `end_reason` is
`END_REASON_GAME`, or `END_REASON_LOOP_LIMIT` when `max_game_loops` cut the match short (the
seat undecided; a computer defeated earlier is `RESULT_DEFEAT`). A stopped match takes no
more steps; `restart_game`, `create_game` or `leave_game` moves on.

## The raw interface

### What a seat sees

An observation is what the game's read gate lets the seat's player read, the gate RFC 0001's
client modules read through: the API and a client module never disagree about what a player may
know. A value the seat may not read is absent, never guessed.

| Part | Contents |
| --- | --- |
| `player_common` | The seat's house: credits, power, tech level, country, side, color, score counters |
| `raw_data.player` | Its sidebar: production by factory kind, build options, ready buildings, superweapons, the timers its screen lists, its stance toward each house, counts; its camera origin, viewport, revision and layer sizes |
| `raw_data.units` | Every object the seat can read, by tag. Another house's object only in sight, with the fields its screen shows (type, owner, health, position, building state; a disguise as worn). Own objects have every field, also inside a transport or a factory: an own object off the map has no `pos` and takes no orders |
| `raw_data.map_state` | Grids in the cell frame of `start_raw`: shroud and sight, and ore, gems, overlay, obstruction, radiation and crates on cells in sight |
| `raw_data.snapshots` | Under Fog of War, the buildings the seat remembers |
| `raw_data.effects`, `projectiles` | Area effects the screen shows; projectiles in sight on request |
| `raw_data.events`, `alerts`, `actions`, `action_errors` | The seat's reports, below |
| `ui` | The seat's panels: its sidebar strips (`sidebar`), its armed pointer (`targeting`) and its selection in selection order (`selection`, 0.26: gated as `raw_data.units`, so a member the seat cannot read is left out). A replay observed as its recording house shows that seat's strip alone (0.27) |
| `abilities` | What the seat's selection can do now: the union of the selected units' `abilities` answers |

`disable_fog` reads the whole map as a spectator instead, in a match created with
`allow_whole_map_view`. It changes nothing simulated and is meant for value functions and
debugging, never for a policy's input.

### Actions

`action` carries a batch; each action has a client-chosen `action_id`. Every action is checked
now and answered in `ResponseAction.result`; the batch is staged whole or not at all, and when one
action fails its check the valid ones answer `ACTION_RESULT_BATCH_REJECTED`.

An order is a row of the game's command table (RFC 0001 appendix 8.3, rows 0 to 31), with its
target, value and units; the comment on `ActionRawOrder.command` lists the rows. A named
target must be readable by the seat now (`ACTION_RESULT_INVALID_TARGET` otherwise, whether it is
hidden, dead or never existed); the units must be the seat's. When the game executes the order, the
receiver checks it again as it checks a player's click. The house actions are `cheer`, `resign` and
`diplomacy`, which is admitted only where the seat's Diplomacy dialog offers an enabled Allies box
(a human-controlled house still playing) and the match allows changing alliances. A batch that
would not fit the frame's command list answers `ACTION_RESULT_RATE_LIMITED` whole.

`selection` is a non-spatial seat-interface action (RFC 0002 section 12). `KIND_TAGS` replaces
(or, with `additive`, adds) the selection with exactly the named seat-owned objects; the other
kinds run the game's own keyboard policy, moved to the core seat interface: `KIND_TYPE` is the T
tap, `KIND_COMBATANTS` P, `KIND_NEXT`/`KIND_PREVIOUS` N/M, `KIND_HEALTH`/`KIND_VETERANCY`
the health and veterancy navigation, and the `KIND_GROUP_*` kinds are the team keys.
`KIND_GROUP_ASSIGN` is Ctrl+digit (the slot becomes the current selection),
`KIND_GROUP_RECALL` the bare digit (clear and select the slot),
`KIND_GROUP_RECALL_ADDITIVE` Shift+digit (add the slot to the selection), and
`KIND_GROUP_ADD` appends the current selection to the slot (VERA extension: the game has no
keyboard binding for it). `group` names the slot 0..9 for those kinds. `additive` is Shift.
Recall, recall-additive and center start by turning the seat's Repair, Sell, on-line and beacon
modes off (refused while a building placement is pending) and, in an NPatch match, dropping its
selected superweapon, as the team keys do (0.21); assign and add keep them.
An OFFLINE match is the client's single-player case: assignment and add commit the same
`Command::AssignControlGroup` the Ctrl+digit path schedules, with the client's slot-to-raw
mapping, so Techno+214 receives them; recall and `control_groups` read
`projected_control_groups`, and a conversion carries the group to its successor. A LOCKSTEP
match keeps each seat's groups in its own list, because peers never see a player's local group
slot. An OFFLINE seat is the windowed client's single-player case: its selection mutation sends
the client's `Command::Select` (the selected byte gameplay reads, e.g. for an idle infantry
comment's RNG draw) through the ordinary frame ingress, and its group writes send
`Command::AssignControlGroup` as Ctrl+digit does. A LOCKSTEP seat's selection and groups are
per-seat interface state and commit nothing; they never enter the frame, the replay or the
state hash. The per-seat interface track records the `ActionSelection` entry. The windowed
client keeps its local ledger and its own `Command::Select` and `Command::AssignControlGroup`
adapters, unchanged. The spatial point and band selections are `select_point` and
`select_rect` ([Spatial actions](#spatial-actions)). `KIND_GROUP_CENTER` is Alt+digit,
a bare recall's double tap, or the command bar's Team release: it walks the group into the
selection as `CenterCamera 0x007313A0` does and moves the seat's camera onto the result. An
offline seat commits the client's `Command::Select` when the walk changes the selection; a
lockstep seat's selection is per-seat interface state and commits nothing.

A headless seat's screen stage is the simulation's display order filtered to the camera window,
with the client's 32-pixel `AddSelectable` margin at zoom 1; the windowed client keeps its
presentation-span path. `KIND_TYPE` and `KIND_COMBATANTS` start on screen and widen across the
map as those native keys do; `KIND_HEALTH` and `KIND_VETERANCY` read the camera's screen order
and do not widen to the whole map.

`plan` is the game's Planning Mode (RFC 0002 section 9, "Plan"): `unit_tags` names the seat's
units, `nodes` appends one planned order per node to their paths, `connect_cell` connects them
to a node (the loop), `delete_cell` removes a node, and `commit` issues PLANCOMMIT after the
appends. The server emits the game's own records — one planned MegaMission record per unit per
node, then the header-only commit — and applies the game's limits: the 16-node path bound and
the 128-unit accounting, counting the batch's own earlier plan actions and the plan records
already staged or waiting for their frame. A plan over a limit answers
`ACTION_RESULT_INVALID_ARGUMENT` whole (not a retryable rate limit). An append and a Planning
Mode `smart` click also run the game's press refusal (`0x00639DA0`: aircraft, buildings and
unknown objects are refused); a connect-only plan, like the game's connect `0x0063AD50`, does
not. An append fans out over every live member of the tail it extends, selected or not. A node is a
command-table row plus a cell or object, and a row the planning producer cannot carry refuses
the plan whole (`ACTION_RESULT_NOT_SUPPORTED`). `mode` toggles a seat-interface order mode:
`MODE_REPAIR`, `MODE_SELL`, `MODE_ONLINE` (Ares' TogglePower, `NOT_SUPPORTED` without Ares
`TogglePowerAllowed`), `MODE_PLANNING` and `MODE_BEACON` (the PlaceBeacon key's placement
transition; a network match only, `NOT_PERMITTED` offline exactly as the key is, and a defeated
seat is refused `VETOED`; entry needs a free slot in the seat's own beacon manager,
`CanPlaceBeacon 0x00430F30`, else the mode stays off). These are interface state, never commands: entering Planning Mode
emits nothing, leaving it emits the `PLANCOMMIT` the key emits, and a mode toggle that enables
Repair, Sell or Power clears the seat's selection as the game does, sending the offline
client's own empty `Select`, and in an NPatch match turning Repair or Sell on drops the selected
superweapon (NPExt item 89, 0.21); a lockstep beacon entry clears the seat's own selection and
commits nothing. A pending building placement refuses the Repair, Sell, on-line and beacon
transitions, as the Display setters do. Building placement and superweapon targeting are the
spatial actions `place_building` and `super_weapon_target` ([Spatial actions](#spatial-actions));
a beacon is placed by `spatial_order` in beacon mode ([Beacons](#beacons)).

`camera_move` moves the seat's camera to the tactical view's centre at one absolute lepton
coordinate (`Point`, including Z). It is interface state, never a command, and enters neither
the frame, the replay nor the state hash; a batch applies it in order, so a later selection
action reads the moved camera. The point is clamped to the map's scroll bounds exactly as the
client's `Tactical::ClampViewCenter 0x006D8640` clamps: a point off the map lands on the bound,
it is never refused. `PlayerRaw.camera` reports the battlefield's top-left in world pixels and
its size (the stock 1024 × 768 layout gives 856 × 736) for a live seat with a house; a
whole-map reader, an observer and a replay have none.

`PlayerRaw.camera.revision` is the seat's camera revision (RFC 0002 section 11). It starts at 0
and counts every committed change of the camera position or viewport — a `camera_move`, a
camera key, a follow step, a clamp after the map's bounds change — and the same value again is
not a change. A move the bounds clamp is committed once: pushing against the edge counts
nothing. The revision is monotonic per seat across a restart and a quick load, which restore the
camera one move past the revision the seat had. It is interface state and is never hashed, replayed or exchanged. `camera`
carries it beside `x`, `y`, `width` and `height` (the viewport in tactical pixels at zoom 1)
and the seat's requested `screen_width`/`screen_height` and `minimap_width`/`minimap_height`
layer sizes. A spatial action names the revision it was aimed with in
`Action.camera_revision` and is refused `ACTION_RESULT_STALE_CAMERA` when the camera has moved
since, including by a camera move earlier in its own batch; an absent or 0 stamp names no
revision, and a non-spatial action ignores the stamp.

### The spatial setup

`RequestJoinGame.interface.spatial` (`SpatialCameraSetup`) chooses the seat's feature-layer
grid (RFC 0002 section 11): the screen `(W, H)` and minimap resolution in layer pixels, and the
viewport in tactical pixels the screen layers cover. Every field is optional: an absent pair
keeps the stock value — 64 × 64 screen and minimap layers over the 856 × 736 tactical
battlefield — and the viewport becomes the seat camera's `CameraView` (the stock frame corner
and zoom 1), so clamping and the screen-scoped selection stage use it. `speed_type` names the
speed type the `pathable` layer reads (Foot, Track, Wheel, Hover, Winged, Float, Amphibious,
FloatBeach); absent or empty keeps Foot. A zero dimension, a pair given one side only, a
dimension above 4096 or an unknown speed type refuses the join with
`ResponseJoinGame.error = INVALID_INTERFACE` before the seat changes. The option is per seat and
fixed by its join; a restart carries it with the seat, like `raw_affects_selection`.

A bin `(i, j)` of a screen layer covers the half-open
`[j·vw/W, (j+1)·vw/W) × [i·vh/H, (i+1)·vh/H)` rectangle of the viewport and samples its centre,
through the game's own `screen_to_cell_tactical_inverse` (`0x006D6590`). A minimap layer pixel
is resampled onto the radar's generated primary surface and names its cell through
`RenderCellPixel 0x00655CB8`, with the radar click's viewport clamp for a camera move. The
mapping owner is `sim::seat_spatial`, whose `ScreenSampler` caches the bin → cell map per
seat for one camera revision and terrain revision; the layers are built by `api::raw::spatial`.

`RequestObservation.spatial_layers` fills `Observation.spatial.screen`
(`SpatialScreenLayers`), the seat's screen terrain layers in that grid: one `ImageData` per
layer, `[y, x]` row-major, sampled at each bin's centre with no blending (a cell can fall
between centres and vanish at low resolution). `height_map`, `land_type`, `buildable` and
`visibility_map` are reported everywhere (the first three are public map data, the last the
seat's fog planes); `resources`, `overlay`, `radiation`, `pathable` and `placement` are 0
outside current sight, as the read gate hides them. `resources` is the native tiberium value
(ore and gems are one field). `overlay` is 0 none, 1 wall, 2 bridge, 3 crate, 4 other. `effects`
is the `EffectKind` covering the cell, each effect expanded by its own sim owner's area shape.
`placement` is 0, 1 valid or 2 blocked while the seat's sidebar has a building armed, read
through the gate's `Placeable` for that building's foundation top left. Layers follow the same
read gate as `ObservationRaw`, so a layer and the raw grids never disagree. A whole-map read,
an observer and replay playback have no seat camera and answer no layers.

The object layers come as three bundles of `SpatialObjectBundle`: `ground_objects`,
`bridge_objects` and `air_objects`. They draw exactly the seat's `ObservationRaw.units`, less
the objects that are off the map (in limbo or carried) or underground; an object's bundle is its
display layer (air and top in the air, ground and surface on a bridge deck when it stands on one,
else on the ground). Each object sits in the bin its screen anchor falls in, the anchor the
game's pick tests; where anchors share a bin, the lowest pick score
(`dx² + 0.5·dy²` to the sample point, truncated) wins, and an equal score goes to the lower tag.
A ground bin no anchor fell in shows the readable building whose foundation holds the bin's
sampled cell. `unit_density` counts anchors only. Every value is the raw unit's own field, so it
is 0 wherever that field is absent: `unit_type` (the rules type handle + 1, the worn type of a
disguise), `player_id` (house index + 1, the worn house), `player_relative`, `unit_category`,
`unit_hit_points` and `unit_hit_points_ratio` (percent) for every drawn object; `rank`,
`timed_state` (1 iron curtain, 2 EMP, 3 berserk), `cloaked` and, on the ground bundle,
`build_progress` and `powered` for the seat's own objects; `active` (a building's working
animation) and `selected` (the seat's selection). There is no `cargo_ratio`, `storage_ratio` or
`placeholder` layer, and another house's detected cloaked object is not marked cloaked, because
the raw unit carries none of them.

`Observation.spatial.minimap` (`SpatialMinimapLayers`, 0.28) is the seat's radar picture,
`RadarClass` with the seat's house as the viewer, in its minimap grid: a layer pixel stands for
the generated radar-surface pixel holding its centre and that pixel's cell (the radar's own
inverse). `height_map` and `buildable` are the public terrain; `visibility_map` is 0 where the
radar's shroud test hides the cell, 1 explored, 2 in sight; `resources` and `pathable` only in
current sight. `camera` marks the radar's camera window for the seat's camera. The dots are the
seat's radar tracker's (`sim::seat_radar`, passed every frame as `TechnoClass+0x4A0` does): the
objects the seat's own radar draws (its shroud, cloak, `RadarInvisible`, sensors), each dot in the
layer pixel holding its surface pixel's centre (`SpatialProjection::surface_pixel_minimap_pixel`),
each layer pixel showing the first dot in it: `player_id` (the house the dot's colour shows + 1, a
disguised object's disguise house), `player_relative` and `selected`. `alerts` is what the radar
draws over the dots: 1 an attack outline, 2 an enemy sensed, 3 another notice (the seat's own
radar events), 4 a beacon the seat sees. There is no type layer: the radar shows no types.
While the seat's radar is offline (no radar building, low power, a jammer, the outage) every
layer is zero and `PlayerCommon.radar_online` is false. The seat's tracker also raises the
radar's EnemyObjectSensed events into the seat's own event array; like the array they are
interface state, never hashed or sent to the simulation.

`camera` is the remaining keyboard camera commands on the seat's own camera (RFC 0002
section 10, `ActionUI`): `KIND_CENTER_BASE` (the house's `Get_Base_Or_Starting_Coord
0x0050DF30` view), `KIND_CENTER_VIEW` (`CenterViewCommandClass::Execute 0x00536E00`),
`KIND_BOOKMARK_SET`/`KIND_BOOKMARK_RECALL` (`SetView1..4`/`View1..4`; `slot` 0..3),
`KIND_RADAR_EVENT` (the eight-cell review ring's next cell, `0x00734200`), `KIND_FOLLOW`
(`FollowCommandClass::Execute 0x00537A10`, latching the first selected object and driving at
the end of every frame, `LogicClass__PerTickUpdate 0x0055B6B8`), and `KIND_SCROLL` (a held
scroll key's world-pixel delta, `Scroll_Map 0x004A9840 -> 0x006D8530`). All of it is
interface state: no command, frame, replay or hash. A key that finds no base, selection,
bookmark or radar event changes nothing and still succeeds.

`ui_mode` arms the remaining `ActionUI` input modes: `MODE_FORMATION_LINE` sets the seat's held
key state; `MODE_FERRY` and `MODE_GUARD_ZONE` arm only when the selection holds a transport or
an armed, orderable unit (`sim::seat_input_modes`), and arming one disarms the other, as the
keys do; `MODE_FORMATION_LOCK` runs the client's toggle (`sim::seat_formation`): `on` locks the
selection's places or unlocks it when it is one locked formation already, fewer than two units
do nothing, and `off` unlocks. `MODE_FERRY_WAYPOINT` (0.24) is the Planning Mode key held while
the Ferry click is armed: while it is on, each `spatial_order` is a waypoint click. It holds only
while the Ferry click is armed, and dropping the click lets go of it and its waypoints.
`MODE_GUARD_SUPPORT` (0.25) is the Guard key on support buildings: `on` arms the Support click
when no selected object takes the retail Guard key's AreaGuard and a selected building has a
guard-compatible superweapon (it disarms the Ferry click), `off` drops an armed Support click.
The tactical point each armed mode completes is the phase 6 spatial action. `delete_marked` is the Delete key: it deletes the seat's retained Planning Mode
highlight (`DeleteCommand731A10`), else the seat's selected beacon (`DeleteBeacon(-1, -1)` at
`0x00731A24`, 0.22; [Beacons](#beacons)). `fire_tactical_sw` is Phobos'
FireTacticalSW1..10, which press Phobos' superweapon sidebar. That sidebar, its keys and its
toggle are unported Phobos code that no VERA build compiles ([Phobos](../phobos.md)), so the
windowed game has no such key either and the action answers `NOT_SUPPORTED`. `auto_load` is VERA's Ctrl+D
smart command: one convenience order per selected unit from the selection's common
capability, `NOT_SUPPORTED` in a lockstep match exactly as the client's key is single-player
only. `taunt` is the native taunt packet (`TauntCommandClass::Execute 0x00536350`): number 1..8,
a network match only, the sender's house still playing, and at most one every 5000 ms. It is
relayed to every seat and observer as `ResponseObservation.taunt` (`player_id`, `number`) and
is never a command, the hash or a replay.

`sidebar_tab`, `sidebar_scroll` and `cameo_click` are the sidebar's own input (RFC 0002
section 12), moved to `sim::seat_sidebar`. Each API seat keeps its own active tab, scroll rows
and retained cameo strip; `sidebar_tab` runs the strip's `HasEntries` gate and does nothing for
an empty tab, `sidebar_scroll` queues rows (positive down) that move one per frame, and
`cameo_click` presses cameo `index` of `tab` with the game's own `SelectClass::Action
0x006AAD00`; `index` addresses the whole retained strip, because scroll is presentation
only for an API seat. Left builds, resumes, arms a ready building or places a finished mobile; right
holds the running build and then cancels, as the mouse. Arming a ready building is
`HouseClass::Manual_Place 0x004FB840`: refused while a placement is pending, and on entry it
clears the cursor-mode bytes and the selection (the offline client's empty `Select`). On a
superweapon cameo, left is the game's Super click (`SelectClass::Action
0x006AAE6D..0x006AAFB8`, the decision in `sim::seat_targeting`): a superweapon that cannot fire,
cannot be paid for, or whose targeting constraints or Ares refuse it answers
`ACTION_RESULT_NOT_READY`; a type with no target action (or Ares' UseAITargeting) fires at once
at (0,0); otherwise it is selected for `super_weapon_target`, clearing the cursor modes and the
selection. Right drops the selected superweapon. The commands are the windowed client's
native records — PRODUCE (event 14), SUSPEND (15), ABANDON (16/46) and PLACE11 — built by the
same `encoded_production_command` and click owner the client uses. A press with no event (build
limit, an unlinked cameo, a refused structure strip) answers success with no command. API seats
use native click defaults: VERA's ShiftQueue modifiers are not exposed yet. `Observation.ui`
carries `sidebar` with the active tab, scroll row, and each strip's cameos in game order with
type, enabled, build limit, progress, queued count, building, held, ready and armed, and
`targeting` (`TargetingPanel`, 0.21) with the armed building's `placement_type` or the selected
superweapon's `super_weapon_type` (including the Chrono Warp a Chronosphere launch selects). It
is absent for a whole-map reader, an observer and replay playback, whose strips are not
recorded.
Residuals: (1) a headless seat also visits a factory its retained strip has no cameo for, after
the strip's own entries, so a raw semantic production ordered before the cameo reconciles (or
after it is gone) still yields its unit or ready building; frequency follows raw orders against
the strip's membership. The windowed client never takes this fallback, and raw rows do not use
the sidebar, so it is kept until raw orders consult the seat strip at issue. (2) `cameo_click`'s
index is the whole strip's; API seats have no visible window, so scroll changes presentation
only. (3) VERA's ShiftQueue click modifiers are not exposed.

`ObservationRaw.control_groups` reports a live seat's ten slots, each with its live members in
the team walk's order. An offline seat reads the simulation's keyboard projection; a lockstep
seat reads its own list. It is empty for a whole-map reader and an observer. During replay
playback it is also empty as a choice, not because data is missing: an offline replay carries
the seat's `AssignControlGroup` commands and its groups could be reconstructed by playing them,
but the API does not present that reconstruction as the observed seat's list; a lockstep replay
records no per-seat lists at all.

A seat that joins with `InterfaceOptions.raw_affects_selection` has the admitted units of its
last raw order in a batch that names units become its own selection, as if the player had boxed them. Without the
option raw orders leave selection alone. The option is per seat and is fixed by its join. Like a
selection action it changes only that seat's selection owner, never the shared local byte or a
command list. `InterfaceOptions.spatial` is the seat's spatial grid and viewport (see
[the spatial setup](#the-spatial-setup)). `InterfaceOptions.minimap_beacons` (0.28, default off)
is VERA's minimap beacon option (`[VERA] MinimapBeacons=`, see
[the radar's order click](#the-radars-order-click)); a restart carries it with the seat.

`smart` is a context click for an explicit list of seat-owned unit tags. Its target is exactly
one cell or unit tag, and `modifiers` carries the Ctrl, Shift and Alt key states. The same inputs
to `cursor_action` ask what the click would do without issuing it; its result is a `CursorAction`
value (including `DEFAULT` and `INVALID` as distinct answers), with `ares_action` present for an
Ares-specific action. A unit target that the seat cannot read is never resolved using its hidden
position: with `fallback_cell` the click is evaluated at that caller-supplied cell instead;
without it the query returns `unknown` and the action is refused as an invalid target. Supply
`fallback_cell` only with a unit target. The Python SDK builds these inputs with
`remote_controller.cursor_query` and `remote_controller.smart_action`; send them with `query`
and `smart`, respectively.

A seat plays with a sidebar strip that lists every factory it runs (`StripClass::AI
@ 0x006A8DC6`), so production behaves as for a player: completion is announced, a finished
infantry, vehicle, ship or aircraft leaves its factory by itself, and a finished building waits
for `PlaceReadyBuilding`.

### Spatial actions

Version 0.20 adds RFC 0002 section 11's screen spatial actions. A point is a
`SpatialPoint` `(x, y)` in the seat's screen grid (`x` right, `y` down, the layer pixels of its
`SpatialCameraSetup`); the game sees the bin's sample point through the seat camera's window,
the clicked cell through the tactical inverse (`ScreenPixelToCell 0x006D6590`) and the object
through the seat's own pick (`Tactical::PickObjectAtScreenPoint 0x006DA380` over the seat's fog
and ownership), so a click over an object the seat cannot see resolves as that pick does and
never reaches the object. A point outside the grid answers `ACTION_RESULT_INVALID_ARGUMENT`.
Each action is the windowed client's own input, decided by the same core owners: the selection
arm of the left release (`DisplayClass::BandBox_LeftUp 0x004AB9B0`) in `sim::seat_selection`, and
the context order in `sim::seat_click::resolve_click`. An OFFLINE seat commits the client's
`Command::Select` and the orders through the frame ingress; a LOCKSTEP seat keeps its selection
per seat and commits only the orders. Actions apply in batch order and the batch is admitted
whole, so a selection and the order that uses it may share a batch.

- `select_point` (`ActionSelectPoint`): `MODE_SELECT` is the click (replace the selection with
  the pick, clear it over nothing), `MODE_TOGGLE` the Shift click, `MODE_ALL_TYPE_SCREEN` VERA's
  double-click (every on-screen object of the pick's type the seat controls; otherwise the plain
  click), and `MODE_ALL_TYPE_MAP` the click with TypeSelect held over the whole map. It only
  selects; the release's context order is `spatial_order`.
- `select_rect` (`ActionSelectRect`): the band box over each rectangle in turn, between the two
  corner bins' sample points; `add` is Shift (adds, never removes). Whether a band caught
  anything asks the objects the seat's screen draws (a mobile whose visual character for the
  seat is Hidden, such as a fully cloaked enemy it neither owns nor senses or an `Invisible=`
  enemy, is not drawn; a mutual ally's cloaked unit outside a campaign draws translucent and is
  caught) plus the bulk-registered live buildings
  (`AppendVisibleBuildingSelectables 0x006D9CE0`, no shroud test, never an `InvisibleInGame=`
  building), so a band over only a visible enemy still clears the selection, as the game's
  does; a band that caught nothing leaves it. The seat's pick also drops a nonlocal object whose
  type has `Invisible=` (`0x0069256B`), as the client's pick does.
- `spatial_order` (`ActionSpatialOrder`, pysc2's `Smart`): the left release with the held keys
  (`modifiers`: Ctrl force fire, Alt force move, Ctrl+Alt guard area, Ctrl+Shift attack move) by
  the seat's selection. The game decides whether it moves, attacks, enters, captures, harvests,
  deploys or does nothing; where it answers Select, or leaves the click to selection, the click
  selects as `select_point` does (Shift toggles unless the answer was Select). The release's
  earlier arms come first, as `BandBox_LeftUp` takes them: an armed building takes the click
  whatever the selection (`place_building`), and with nothing selected a selected superweapon
  takes it (`super_weapon_target`); with a selection the superweapon stays selected and the click
  is the selection's. With nothing selected, Repair, Sell and on-line take the click next
  (0.23; entering one of them unselects): the seat's own pick under the point is the target
  (`sim::seat_mode_click`, DetermineAction's arms). Repair sends `ToggleRepair` for an own
  building that may be repaired (`0x006927CD..0x0069280D`); Sell sends the SELL event for an
  own building that may be sold (`0x006929F2`), with Ares for an own unit that may be
  (`SellUnit`, `10057E70`), and over no object the wall sale for an own wall on a cell the seat
  sees; on-line sends Off Line for an online building and On Line otherwise (Ares' TogglePower,
  `0x004ABFB3..0x004AC006`). Anything else, another house's building included, is an admitted
  click that sends nothing. The mode stays armed and the selection is unchanged. With the Ferry
  click armed the click is its drop click next (0.24, [Ferry](#ferry)), and with a Guard click
  armed its zone click (0.25, [Guard zone](#guard-zone)). In Planning Mode a press PlanMgr refuses (`0x0063A5A0`) arms nothing, so the click does
  nothing; over the hover node the release connects the selection's actors to it (`0x0063AD50`,
  one connect record each) or, with nothing selected, keeps the node as the seat's highlight for
  `delete_marked`; a release over a node the selection may not connect to does nothing; else the
  click is the Planning Mode click, a planned order. The node tests read the world point under
  the click, floored. With nothing selected, the beacon mode places a beacon at the clicked cell
  and leaves the mode (0x3C), else a click over a beacon selects it (0x3D)
  ([Beacons](#beacons), 0.22).
- `formation_line` (`ActionFormationLine`, 0.23): VERA's formation line drag (not in the game;
  [formation lines](../formation-line.md)). With the Formation Line key held
  (`ui_mode.MODE_FORMATION_LINE`) and two or more selected units that take a point, `path` is the
  cursor's trail from the press to the release in the screen grid, 1 to 256 points. Each point is
  its bin's sample point through the seat's camera, so the layer's resolution limits the line's
  precision; the client's own pixel rules then decide (a new node every 4 world pixels, a line
  from 30). Each unit moves to its own point on the line, or with `block` (Shift) to its place
  in the rows of a block whose front row is the drag (`sim::seat_formation_line`). The press at
  the first point decides the drag as the client's does (`left_press`, `LeftDown 0x004AC310`): a
  press PlanMgr refuses (`0x0063A5A0`) does nothing; an armed placement or superweapon, a Repair,
  Sell, on-line or beacon mode, an armed ferry or guard-zone click, or a press on the Planning
  hover node keeps the drag a click, released at the last point as `spatial_order` releases it.
  A line too short, or Planning Mode, is that release at the last point too. Without
  the key the drag is a band box: `ACTION_RESULT_NOT_PERMITTED` (use `select_rect`); fewer than
  two units: `ACTION_RESULT_INVALID_ARGUMENT`. A point outside the grid answers
  `ACTION_RESULT_INVALID_ARGUMENT` and a stale stamp `ACTION_RESULT_STALE_CAMERA`.
- `place_building` (`ActionPlaceBuilding`, 0.21): the release while a ready building is armed
  (`BandBox_LeftUp 0x004ABA16..0x004ABC67`). The foundation's top left is the clicked cell plus
  the type's offset; the house's build area (`Display 0x004A8EB0`) is recomputed there, and the
  foundation must be wholly explored by the seat (`0x004A9070`, the seat's own shroud, as a
  player's cursor resting there latches it). Either refusal is the client's CannotDeployHere
  (`0x004ABC76`): `ACTION_RESULT_CANNOT_PLACE`, the building stays armed. Otherwise the PLACE
  event is sent and the placement moves to the game's retry copy: the receiver's success drops
  it, its refusal re-arms the building. An expired product does nothing; no armed building is
  `ACTION_RESULT_INVALID_ARGUMENT`.
- `super_weapon_target` (`ActionSuperWeaponTarget`, 0.21): the release with nothing selected
  while a superweapon is selected: SPECIAL_PLACE (`0x004AC20C`) at the clicked cell, for the type
  its `Action=` names, paid two-click powers with the game's tickets. As the client reconciles
  after every input and frame, a ticket the seat's pointer no longer holds after an admitted batch
  or a frame is cancelled by the seat's own command at its next step. A Force Shield needs the
  seat's pick to be a building allied with the seat (`SuperWeaponType::GetAction 0x006CEF80`),
  else the click does nothing. The superweapon stays selected until its launch's tail drops it
  (a Chronosphere selects its Chrono Warp). With a selection, or no superweapon selected,
  `ACTION_RESULT_INVALID_ARGUMENT`.
- `right_click` (`ActionRightClick`, 0.21): the right button's release with native defaults
  (`DisplayClass::RightUp 0x004AAE47`): one armed rung (`Display::Cancel 0x004AAD30`: a ready
  building's placement, Repair or Sell, on-line, the superweapon), then the beacon mode, VERA's
  ferry and guard-zone clicks, else the selection's clear (the offline client's empty
  `Select`).
- `unit_command` (`ActionUnitCommand`): one command-table row for the seat's selected units of
  its own house at the seat's pick: the picked object for a row that takes an object (no object
  answers `ACTION_RESULT_INVALID_TARGET`), the clicked cell, clamped as the dispatch clamps it,
  for a row that takes a cell, and the object else the cell for Guard. The row is then checked as
  `order` checks it. Rows without a target, with a value or without units are refused
  `ACTION_RESULT_INVALID_ARGUMENT`.
- `camera_move.screen_point` centres the view on the bin's sample point (VERA; the game has no
  such input); `camera_move.minimap_point` is the radar's camera click at a minimap layer pixel:
  the radar inverse, its viewport clamp and the cell's centre, doing nothing while the seat's
  radar is offline or on the empty Cell (0,0), as the click does.

Raw `order` row 12 (`PlaceReadyBuilding`) is held to the same local refusal as
`place_building`: outside the build area or over unexplored cells it answers
`ACTION_RESULT_CANNOT_PLACE` and is never sent.

### The radar's order click

Version 0.28 gives the minimap forms of the spatial actions (`on_minimap`; `point` is a minimap
layer pixel) the radar's left click, `RadarClass::Action 0x006539D0`, through the seat's own radar
(`sim::seat_radar`): the click's pick (`GetObjectAtRadarPixel 0x00656750`,
`SeatRadar::pick_minimap_pixel`) is the dot the minimap draws at the pixel, with the cell its
navigation words give, else no object and the cell of the pixel's sample (the camera click's);
and its action is the
one core decision the windowed client's radar also asks (`seat_radar::action`): the armed
superweapon's index map (`0x00653B3A..0x00653C63`: Nuke, Lightning Storm, both paradrops, the
Psychic Dominator, the spy plane and the Psychic Reveal keep an action; Iron Curtain and the
Genetic Mutator are dropped; any other index leaves the click to the selection), else the
selection's What_Action on the pick through the radar's keep table (Move, NoMove, Enter,
Attack, Harvest, Capture, Sabotage, GuardArea), with Ares' `AllowMinimap` and custom
superweapon gates and the Planning gate. While the seat's radar is offline
(`HouseClass::Has_Radar 0x00508DF0`), or on the empty pick (cell (0,0)), the click does nothing.

- `spatial_order{on_minimap}` (`modifiers` as for the screen): without an action the press
  recentres the view on the pick, as `camera_move.minimap_point` does; with one its release is
  `BandBox_LeftUp`'s at the pick (`0x00653D58`): an armed building's placement at the pick's cell
  whatever the action (`0x004ABA16`), else the selection's context dispatch at the pick, which
  never selects, and for a superweapon action its SPECIAL_PLACE (`0x004AC20C`). An Ares
  superweapon's NoCursor action does nothing (hook `0x4D7524`). With
  `InterfaceOptions.minimap_beacons`, in beacon mode with nothing selected and no superweapon
  armed, where the radar answers no action, the click places the seat's beacon at the pick
  instead and leaves the mode (VERA's minimap beacon; [Beacons](#beacons)).
- `unit_command{on_minimap}`: the row at the radar's pick: the dot's object for a row that takes
  an object, else the pick's cell, checked as the screen form is.
- `place_building{on_minimap}`: the radar's release with a building armed. It places at the
  pick's cell only where the radar answers an action, so only with a selection the keep table
  keeps there; with nothing selected (and the cameo press that arms a building clears the
  selection) the radar answers none (`0x00653B91..0x00653BD3` exits to `0x00653D62`) and the
  press only recentres. No armed building is `ACTION_RESULT_INVALID_ARGUMENT`.
- `super_weapon_target{on_minimap}`: the radar's release with the superweapon selected and nothing
  else: the armed index's action launches the type its SPECIAL_PLACE names at the pick's cell.
  A type the radar keeps no action for is refused `ACTION_RESULT_INVALID_ARGUMENT`, as are a
  selection and no superweapon selected. `SuperWeaponData.radar_launch` names the types whose
  minimap launch fires the type itself.

The minimap forms carry no camera stamp: a minimap point is the radar's, whatever the view.

### Beacons

Version 0.22 gives each lockstep seat the game's multiplayer beacons (`BeaconManagerClass
0x0089C3B0`, the core owner `sim::seat_beacons` the windowed client also holds). Beacons are out
of band, as in the game: each seat keeps its own manager, three beacons per house, and no beacon
is ever a command, part of the frame, the state hash or a replay. The PlaceBeacon key exists only
in a network match, so an offline seat never has one.

- **Place.** `toggle_mode.MODE_BEACON` enters the mode (a free slot needed); `spatial_order` with
  nothing selected then places the seat's beacon at the clicked cell's centre and level and leaves
  the mode (`BandBox_LeftUp 0x004AC033..0x004AC0B9`, `PlaceBeacon 0x00430BA0`). The seat hears
  `ALERT_KIND_BEACON` with `EVA_BeaconPlaced`, and the record (`0x20`) goes to every other seat's
  manager once the batch is admitted, as a received record (`0x0048D7CB`). A seat that may see
  the beacon (`BeaconClass::VisibleToPlayer 0x004308B0`: its house and the beacon's allied both
  ways, the beacon's house not defeated) gets radar event `0xB` at the beacon's cell and, when
  its radar array admits it, `ALERT_KIND_BEACON` with `EVA_BeaconDetected`. A seat that joined
  with `InterfaceOptions.minimap_beacons` (0.28) also places it from the minimap:
  `spatial_order{on_minimap}` puts it at the radar's pick ([the radar's order
  click](#the-radars-order-click)).
- **Select.** With nothing selected, `spatial_order` or `select_point` (any mode) over a beacon,
  within 128 leptons of it, selects that beacon (`SelectBeacon 0x00430F70`, 0x3D). Every
  Unselect_All the seat's selection runs clears it again (`0x0048DCB8`).
- **Delete.** `delete_marked` with no Planning Mode highlight deletes the selected beacon
  (`DeleteBeacon 0x004311C0`): the seat's own is removed and the record (`0x21`) removes it from
  every other seat's manager; another house's is only hidden from this seat.
- **Defeat.** A seat whose house is defeated deletes its own beacons, by slot so nothing is sent,
  and leaves the mode (`MPlayer_Defeated 0x004FC1BD..0x004FC1FA`); the other seats keep the
  records, which `VisibleToPlayer` hides.
- **Observation.** `ObservationRaw.beacons` (`BeaconMarker`: house, slot, cell, selected) lists
  the seat's manager's records `VisibleToPlayer` passes for the seat, house-major. A whole-map
  reader, an observer and a replay hold no manager and see none.

A beacon's label (`EditBeaconMessage 0x00431450`, record `0x22`) is not offered yet. The windowed
client's records keep their wire format: an API seat's records travel between the seats inside
the server and never reach the network.

### Ferry

VERA's ferry ([ferry](../ferry.md), 0.24; not in the game) is the windowed client's, from one core
owner, `sim::seat_ferry`, that both hold.

- **The click.** `ui_mode.MODE_FERRY` arms it with a transport selected. `spatial_order` is then
  the drop click: each selected transport that can ferry there (`Passengers=`, the seat's own,
  the drop spot a Move click would send it to and more than seven cells from where it stands)
  gets a route through the waypoints, replacing its earlier one; the click is disarmed and sends
  nothing. With `MODE_FERRY_WAYPOINT` on, the click is a waypoint instead: a cell one of the
  selected transports can move to joins the route (eight at most) and the drop click stays armed.
  With no transport left selected the drop click is an ordinary click.
- **The routes' orders.** After each frame's events the seat's routes take one look every eighth
  game loop for the seat's own house, with the seat's control, as the client's frame pass: Enter
  for its own infantry and vehicles at rest in the four-cell pick-up circle, a Move across, the
  transport's own Unload, a Move back. They are the seat's ordinary commands: offline they reach
  the next frame as the client's do, mid-step too; a lockstep seat's go out with its next step,
  through its exchange. A step sends the seat's actions and its interface's own commands (these
  orders, a dropped paid Super pointer's cancellation, the offline Planning unselect) in the
  order they were issued, so an order issued before a Stop never runs after it. A detached seat's routes wait. Replay playback runs none.
- **The end.** A Stop order for a transport ends its route where it stands in the batch, as the
  Stop key does, so a later drop click in the same batch gives a new one; so does losing
  the transport, a new drop click for it, or the transport found away from its route.
- **Observation.** `ObservationRaw.ferry_routes` (`FerryRoute`: transport, pick-up, drop,
  waypoints, leg) lists the seat's routes. A whole-map reader, an observer and a replay hold none.
- **Sight.** Boarding reads only the seat's own units; a crossing's free drop cell reads what
  stands on the ground there, seen or not, as the windowed feature does, so it can steer around
  a unit the seat cannot see.

Routes are interface state: never hashed or exchanged, carried by a quick save with the seat's
book, and not in a save game.

### Guard zone

VERA's guard zone ([guard zone](../guard-zone.md), 0.25; not in the game) is the windowed
client's, from one core owner, `sim::seat_guard_zone`, that both hold.

- **The click.** `ui_mode.MODE_GUARD_ZONE` arms the Guard click with an armed, orderable unit or a
  production building selected; `ui_mode.MODE_GUARD_SUPPORT` arms the Support click for support
  buildings. `spatial_order` is then the zone click: it is disarmed, each selected unit guards the
  clicked cell (ground area defense, or an aircraft's patrol), each selected production building
  enrolls its new units there, and each selected support building's guard-compatible
  superweapons deploy there; the assigned units' ferry routes end. The zones' first look is the
  action's own commands, as the client sends it at once. With nothing selected that the mode
  takes it is an ordinary click.
- **The zones' orders.** After each frame's events, and after the ferry's, the zones take one look
  every fourth game loop for the seat's own house, with the seat's control: Move, AttackMove,
  Guard, Attack, Enter (rearm) and LaunchSuperWeapon, the seat's ordinary commands, offline into
  the next frame, lockstep with the seat's next step in issue order. A detached seat's zones wait.
  Replay playback runs none.
- **Sight.** Every target is chosen through the seat's own house's sight: shroud, fog, cloak and
  sensors, `InvisibleInGame`, alliances and passive houses, as the client aims with its own
  player's. Friendly-fire clearance reads the seat's own and allied objects only.
- **The end.** A manual order at its place in the batch ends the zones of the units and buildings
  it names and drops an armed Guard click: Move, Attack, AttackMove, Guard, Stop, Scatter,
  Deploy, a mission, Sell, Unload, Capture or C4; a rally point ends only a production binding.
  A ferry drop click ends its transports' zones. Losing the unit, an owner change or boarding a
  transport ends it too.
- **Observation.** `ObservationRaw.guard_zones` (`GuardZone`: tag, centre, kind) lists the seat's
  zones: units, then production buildings, then support buildings. A whole-map reader, an
  observer and a replay hold none.

Zones are interface state: never hashed or exchanged, carried by a quick save with the seat's
book, and not in a save game.

### Timing

| Frame | What happens to an action staged while the match is at frame F |
| --- | --- |
| F | `action` checks it and stages it |
| F + 1 + D | The seat's next `step` seals it for this frame; the game's command step executes it at the frame's tail, and its result is reported |
| F + 2 + D | The first frame of its effects |

`D` is the match's `action_delay_frames` (0 by default). An action is reported after it executes,
so the observation that carries it is later than the one it was decided on.

### Reports

What happened since the seat's previous observation comes in that observation:

| List | Contents |
| --- | --- |
| `actions` | The seat's actions that executed: each as it was sent, its frame, and the units it applied to |
| `action_errors` | Refusals at execution, one for each refused command: the action, the unit, the row, the receiver's reason (`ACTION_RESULT_GONE`, `NOT_READY`, `CANNOT_PLACE`, ...) and the frame |
| `raw_data.events` | The simulation events RFC 0001 forwards to a player about its own objects (commanded, order refused, damaged, killed, born, attacked), and deaths and captures the seat saw |
| `raw_data.alerts` | The announcements the seat's player hears and the radar events it sees |

Reports are numbered from 0 in the order the frames produced them; `report` gives the range an
observation carries. Only the seat's own observations take its reports. A seat that does not
observe keeps the newest 65,536; `report.history_lost` says when older ones were dropped.

### Data and queries

`data` returns the match's rules as tables whose dense ids hold for its `rules_hash`, and the
command table as one ability per command and value.

The tables also carry what the game's own target choice reads:
- **Each type:**
  - its elite and occupant weapons;
  - the five `Calculate_Threat_Score` coefficients (resolved with their `[General]` defaults);
  - `SpecialThreatValue`, `ThreatPosed`, `GuardRange`, naval and land targeting;
  - `Insignificant`, `LegalTarget`, `DetectDisguise` and passive acquisition.
- **Each weapon:** `NeverUse`.
- **Each warhead, per armor:**
  - its Verses, Ares' `Versus.<armor>` where the game reads one;
  - whether it may be fired when ordered, fired back with, and chosen by a unit's own scan.

`query` answers with the game's own owners:
- whether a unit reaches a cell, and how long its pathfinder's route is;
- which anchors a building may take;
- what the sidebar offers;
- whether a shooter can engage a target;
- whether a superweapon may strike a cell;
- `abilities`: the commands one seat-owned unit admits now, from the click-resolution code,
  independent of a target; each answer echoes the unit tag and rules ID and lists the
  command-table row, its name and whether issuing it needs a point. `Observation.abilities`
  gives the union over the current selection, in row order; both are absent for a whole-map
  reader, an observer and a replay, and both are read-only;
- `threat`: what a seat unit's Hunt scan (`TechnoClass::Greatest_Threat @ 0x006F8DF0`, the
  whole-map scan a unit on Hunt runs) makes of up to 256 candidates, 4096 over one request.
  - Each answer is admitted with its score and weapon slot, or refused.
  - The admitted candidate with the highest score is the one that scan would pick among them.
  - A candidate the seat reads as something it is not (a disguise) is refused unscored.
  - A shooter whose scan walks the rings instead (a structure, or a vehicle that stopped against
    a target it could not hit) answers `Unknown` for every candidate.

Answers that depend on objects name only objects the seat can read. The `threat` score also
tells the seat whether a visible candidate already aims at the shooter, because that flips one
of its terms. Protocol 0.3 has one profile and this is part of it; the `fair` profile of a later
version has no `threat` query.

### Score

`observation.score` is the seat's score.
- **The game's own counters:** score, kills and losses, built, credits, spent.
- **Value:** the army's and the structures' value, at the seat's own prices.
- **The server's bookkeeping from the frames it ran:**
  - killed and lost value, priced to the dead object's house;
  - damage dealt and taken;
  - frames in low power, of idle factories and of idle harvesters;
  - actions and effective actions per game minute.

`score_type` is `SCORE_TYPE_CURRICULUM` on a map with a `[VeraMiniGame]` section, whose module
keeps `score` itself, and `SCORE_TYPE_ECONOMY` otherwise. Collected credits, the collection
rate and repaired value are reserved (fields 26 to 28): the game reports none of them yet.

### Debug commands

In a match created with `allow_debug`, `debug` applies its commands in order, between frames:
- `create_unit`, `kill_unit`, `set_unit_value`, `add_credits`;
- `tech_all`, `instant_build`;
- `end_game`, `set_score`;
- `reveal_map`, `trigger_action` (any stock or atomic action);
- `test_process` (hang, crash or exit, to test a client's watchdog).

Each is a recorded service input: the match's [replay](#replays) holds it, and playing the
replay applies it again on the same frame. Results come back in `ResponseDebug`, `applied`
saying which applied. Drawing debug shapes waits for a renderer (phase 6).

### Quick save and load

`quick_save` keeps the whole match in memory, its modules' state and the seats' pending actions
and reports included. A lockstep match's quick save also has to keep the command exchange's
queues; it refuses a save taken while the barrier holds sealed commands (the exchange is not
part of the save). After `quick_load` the same actions reach the same state hash on every frame
as before, and every step parked before the load is answered at the loaded frame, so no
connection is left waiting. A seat reads an observation before it may act again. The match's replay
forks there: the frames after the quick save are dropped from it. A replay is not quick saved.
Saving a match to bytes (`save_state`, `load_state`) is reserved for a later version.

## Replays

The replay is the game's own (`sim::replay::ReplayLog`, JSON): the launch and the frame-0
world, every command the game admitted by frame, the state hash every 300 frames and on the
frame that ends the match, the debug commands between frames, and each house's result where it
ends. The windowed game writes the same file for a match it plays, and `vera20k
--replay-verify` plays either.

- **Recording.** A match keeps its replay unless created with `record_replay` false. A
  lockstep match records after it negotiates its timing, so a playback installs the same
  MaxAhead. `save_replay` returns it up to the frame reached: the administrator any time, a
  seat once the match has ended, since a running match's replay holds every player's
  commands. A match the
  game cannot replay (a map from a path the game does not share) answers `NOT_RECORDING` with
  the reason.
- **The build.** A replay names the build that recorded it: the game version, the checkout's
  source build hash (`VERA20K_SOURCE_BUILD`, `src/build_hash.rs`, the same in the game and the
  server built from one checkout) and the engine's gameplay features (`phobos`, `verax`).
  `replay_info` reports it and whether it is this one; `start_replay` refuses another build's
  replay (`WRONG_BUILD`, naming both), and one that names none.
- **Data selection.** Replays retain the selected mod and launch data. Playback refuses a
  missing mod or changed files instead of silently playing stock data; older replay starts
  without a selection use stock data. A windowed replay must be launched with matching data.
- **`replay_info`** reads a replay without playing it: map and its SHA-256, topology, mode,
  seed, the launch's rows (players with country, computers with difficulty), each house's result
  by `player_id`, its length in frames and game seconds, build and rules hash, and whether an
  interface track is present (`has_interface_track`).
- **`start_replay`** rebuilds the match with the game's own replay loader and plays its frames
  on `step`, checking every recorded hash. `observed_player_id` chooses the house whose seat
  view the observations take (with `whole_map_view`, `disable_fog` is allowed too); left out,
  the observations are everyone's: the whole map. `map_data` supplies the map when the server
  does not have it; it must be the recorded file. `obs_action` switches the observed house and
  the camera while it plays (see [Observers and chat](#observers-and-chat)). With
  `record_replay`, `save_replay` returns the replay up to the frame reached.
- **Labels.** Without a track for the observed house, replay observations' `actions` are its
  commands that executed since the previous observation (everyone's view: every house's), as
  the order table's rows, with `action_id` 0, `player_id` set and `game_loop` the execution
  frame. A windowed game player's commands are native records, read by their header as the
  command step reads them; the windowed game's sidebar also sends `TakeProduct` (row 27) by itself when a
  unit is ready, which reads as a label too. The commands of one click (one per unit, same row,
  target and value) are one label. Cheer, resign and diplomacy are their actions. A command no
  row expresses, and `SuspendProduction`, which keeps the production category and not the
  cameo clicked, name the command in `unrepresentable` instead. The built-in AI gives missions
  directly, so a computer house has no labels.
- **Interface track.** Protocol 0.7 records raw-seat inputs per seat in an optional, versioned
  replay section that is not part of the simulation hash. For a tracked observed house, its
  tracked labels replace the row labels and carry the original `action_id` and action, plus
  optional `decided_game_loop`, the frame on which the input was decided;
  `game_loop` remains the execution frame. If `decided_game_loop` is absent, only execution-frame
  alignment is known, including for older replays. Tracks are private per seat: a seat's track
  must not be exposed to another party. A replay containing tracks is therefore sensitive even
  though the simulation's commands are shared.
- **Ending.** A replay stops where the game decides the observed house, at the last frame it
  holds (`END_REASON_REPLAY_END`), or on the frame whose state hash differs from the recorded
  one (`END_REASON_DIVERGED`: that frame is not the recorded match's, and its reports are not
  delivered).

The raw-seat track captures the phase 5 selection, control-group, order-mode and plan actions as
interface entries; the camera and spatial labels await later chains. Windowed-player opt-in
recording (E12) is not built.

## Changing the protocol

Field numbers and enum values never change meaning. A later version adds fields, enum values and
request kinds; the numbers of the kinds the RFC plans are reserved in `Request` and `Response`
now. A server answers a kind it does not know with `Response.error`. Version 0.28 adds the
minimap layers (`SpatialMinimapLayers`, the seat's radar picture) and the radar's order
click: `on_minimap` on `ActionSpatialOrder`, `ActionUnitCommand`, `ActionPlaceBuilding` and
`ActionSuperWeaponTarget` picks through the seat's radar dot tracker and acts as the radar does
(no action recentres the view; offline radar or the empty pick does nothing), with the
`InterfaceOptions.minimap_beacons` join option for VERA's minimap beacon, and
`SuperWeaponData.radar_launch` for the superweapons a minimap target launches
([the radar's order click](#the-radars-order-click)). Version 0.27 shows a
replay observed as its recording house that seat's own sidebar strip (`ui.sidebar`): the strip
the played frames lend, reconciled and following each played frame's House and Sidebar facts as
the live seat's did, so a cameo's index is the one the player pressed. It is the seat's own
interface, private as its interface track: another house, the whole map and observers get no
`ui`, and since the seat's pointer is not replayed there is no `targeting` panel. Version 0.26 adds
`ObservationUI.selection` (`SelectionPanel`): a live seat's selection in selection order, gated
as its raw units (a whole-map read, an observer and a replay have none); `pyvera`'s feature-layer
functions read it to give a `_quick` order to the selection. `SuperWeaponData.fires_on_press`
names the superweapons whose cameo press fires them at once (no target `Action=`, or Ares'
`SW.UseAITargeting`). Version 0.25 adds VERA's
guard zone for a seat ([Guard zone](#guard-zone)): `spatial_order` is the armed Guard click,
`ui_mode.MODE_GUARD_SUPPORT` the Guard key on support buildings, `ObservationRaw.guard_zones`
(`GuardZone`) the zones, whose orders the seat's frames send. Version 0.24 adds VERA's
ferry for a seat ([Ferry](#ferry)): `spatial_order` is the armed Ferry click,
`ui_mode.MODE_FERRY_WAYPOINT` its waypoint key, `ObservationRaw.ferry_routes` (`FerryRoute`) the
routes, whose orders the seat's frames send; the guard-zone click still answers
`ACTION_RESULT_NOT_SUPPORTED`. Version 0.23 makes
`spatial_order` take the Repair, Sell and on-line clicks and Planning Mode's node click, and adds
`formation_line` (`ActionFormationLine`); the ferry and guard-zone clicks still answer
`ACTION_RESULT_NOT_SUPPORTED`. Version 0.22 adds lockstep
seats' multiplayer beacons ([Beacons](#beacons)): placement by `spatial_order` in beacon mode,
selection by an empty selection's click, the Delete key's beacon arm, `ALERT_KIND_BEACON` and
`ObservationRaw.beacons` (`BeaconMarker`). Version 0.21 adds building
placement and superweapon targeting ([Spatial actions](#spatial-actions)): `place_building`,
`super_weapon_target`, `right_click`, `ObservationUI.targeting`, the routing of `spatial_order`
to an armed building or selected superweapon, the Super click's checks on `cameo_click`, and the
client's local placement refusal on raw row 12. Version 0.20 adds the RFC
0002 section 11 screen spatial actions ([Spatial actions](#spatial-actions)): `select_point`,
`select_rect`, `spatial_order`, `unit_command`, the `minimap_point` and `screen_point` forms of
`camera_move`, and `ACTION_RESULT_STALE_CAMERA` for a stale `Action.camera_revision`.
Version 0.19 adds the RFC 0002
section 11 screen object layers: `SpatialScreenLayers.ground_objects`, `bridge_objects` and
`air_objects` (`SpatialObjectBundle`), the seat's raw units by display layer at their screen
anchors, nearest anchor by the pick's score per bin, with building foundations behind the
anchors. Version 0.18 adds the RFC 0002
section 11 screen terrain layers: `RequestObservation.spatial_layers`,
`Observation.spatial.screen` (`SpatialScreenLayers`, one `ImageData` per layer) and
`SpatialCameraSetup.speed_type` for the `pathable` layer. The layers sample each bin's centre
through the game's own inverse and follow the seat's read gate; the bin → cell map is cached per
seat by camera and terrain revision. Spatial actions and the minimap layers remain later chains.
Version 0.17 adds the RFC 0002
section 11 spatial metadata: `RequestJoinGame.interface.spatial` (`SpatialCameraSetup`: screen and
minimap layer sizes and the tactical viewport), `PlayerRaw.camera.revision` with the screen and
minimap sizes, and `Action.camera_revision`, the stamp a spatial action names its observation's
camera revision with. The projection owner (`sim::seat_spatial`) maps screen bins and minimap
pixels to cells and carries the radar click's camera centring; the feature layers and spatial
actions themselves remain later chains. Version 0.16 completes RFC 0002 section 10's `ActionUI` mapping (protocol 0.16): `camera`
(`ActionCamera`: center base, center view, bookmark set/recall, radar event, follow, held
scroll), `ui_mode` (`ActionUiMode`: Formation Line, Formation Lock, Ferry, Guard Zone),
`delete_marked`, `fire_tactical_sw`, `auto_load`, `taunt`, `ActionToggleMode.MODE_BEACON`,
`Observation.abilities` (the selection's admitted commands) and the `abilities` query
(`QueryAbilities`, `QueryResult.abilities`), with taunt relay in `ResponseObservation.taunt`.
The keyboard catalog test (`keyboard_catalog_test`) classifies every registered keyboard
command as one of these actions or presentation only. Version 0.15 moves radar
events and the cell ↔ radar-pixel projection to the core seat interface. It adds the `radar`
query (`QueryRadar`; `QueryResult.radar`): a cell answers its generated primary-surface pixel,
and a surface pixel answers the signed cell its inverse names, with the generated size, zoom and
140×108 aperture offset. The query reports geometry only — no object and nothing about the
seat's visibility — and changes no state. Alert delivery changes with it: radar events are now
admitted through the seat's own live `CreateRadarEvent` array, so a repeat inside its type's
dedupe distance is no longer reported, and two seats never share admission or an event.
Version 0.14 adds the camera: `camera_move` (`ActionCameraMove.center`), the
`Kind.KIND_GROUP_CENTER` selection kind, and `PlayerRaw.camera` with the seat's battlefield
origin and viewport. Version 0.13 adds the sidebar: `ActionSidebarTab`, `ActionSidebarScroll`, `ActionCameoClick`,
and `Observation.ui` (`ObservationUI.sidebar`) with each strip's cameo order and per-cameo
state. Version 0.12 adds the `plan` action (`ActionRawPlan` and its nodes) and the
`mode` action (`ActionToggleMode`): order-mode state in the core seat interface, and Planning
Mode's append, loop, delete and commit. Version 0.11 adds the
`selection` action's `KIND_GROUP_*` kinds with their `group` slot and
`ObservationRaw.control_groups`. Version 0.10 adds
`RequestJoinGame.interface` (`InterfaceOptions.raw_affects_selection`) and the `selection`
action with its non-spatial kinds. Version 0.5 adds the
lockstep topology and its barrier (`topology`, `lockstep_timing`, `seat_timeout_ms`,
`ResponseObservation.detached`, `PlayerInfo.detached`); an 0.4 client still works, since every
addition has a default that keeps the Skirmish rules.

After editing `api/proto/vera20k_api/api.proto`, regenerate the committed Rust and Python
messages and check them:

```sh
pip install -e "sdk/python[dev]"
python -m tools.api_proto --write
python -m tools.api_proto --check
```
