# Machine API protocol

How a program plays VERA20k without the window: the wire, the roles, the match's statuses and
every request of protocol version 0.1. The design and its later phases are
[RFC 0002](../rfcs/0002-machine-api-and-rl-environment.md); the messages are
[`api/proto/vera20k_api/api.proto`](../../api/proto/vera20k_api/api.proto), whose comments
describe each field. A Python client is in [`sdk/python`](../../sdk/python/README.md).

Version 0.1 runs one kind of match: a Skirmish with **one seat** and computer houses, advanced
frame by frame. It reports the match's setup, frame and result. What a seat sees of the world
and the orders it gives are later versions.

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
| A request is at most 4 MiB; the administrator's, when it carries a map file, at most 32 MiB | |
| One `step` runs at most 65,536 frames | The server answers one request at a time; a longer step would keep the administrator's `leave_game` or `quit` waiting |

## Roles

| Role | How a connection gets it | What it may send |
| --- | --- | --- |
| Administrator | `Authorization: Bearer <token>` in the handshake | Everything but `step`, which is the seat's |
| Seat | `join_game` with the seat's token from `ResponseCreateGame.seat_tokens` | `step`, `observation`, `game_info`, `leave_game`, and what anyone may |
| Anyone | — | `ping`, `available_maps`, `join_game` |

One connection can be both: the administrator's connection that `pyvera`'s `ServerProcess`
opens can create the match and then join its seat, as the [SDK's example](../../sdk/python/README.md#a-match)
does. A seat's token is 128 random bits drawn for that match.

## Statuses

Every `Response.status` is the server's status after the request.

| Status | Meaning |
| --- | --- |
| `STATUS_LAUNCHED` | No match |
| `STATUS_INIT_GAME` | A match is built, at frame 0, and waits for its seat to join |
| `STATUS_IN_GAME` | The match is being played |
| `STATUS_ENDED` | The match has its result or reached its loop limit; it can still be read |
| `STATUS_QUIT` | The server is shutting down |

## Requests

| Request | Role | Valid in | Effect |
| --- | --- | --- | --- |
| `ping` | anyone | any | The game's version, the protocol version, whether this connection is the administrator's |
| `available_maps` | anyone | any | The maps the Skirmish screen's Choose Map lists, with their start positions and modes |
| `save_map` | administrator | any | Keeps a map file in the server's map folder, where `installed_map` and `available_maps` find it, and returns the name to use: `<stem>.map`, or `<stem>-<first 8 hex digits of its SHA-256>.map` when one of the game's maps or another file already holds that name. Nothing is replaced, and the same bytes sent again reuse the kept file |
| `create_game` | administrator | `LAUNCHED`, `ENDED` | Builds the match at frame 0 and returns its seat's token, the seed and the topology |
| `join_game` | holder of the token | `INIT_GAME`, or later when the seat's connection has closed | Gives this connection the seat; the match starts |
| `restart_game` | administrator | `IN_GAME`, `ENDED` | Builds the same setup again at frame 0; the seat stays joined. With no seed it is the same match again |
| `leave_game` | seat or administrator | a match exists | Drops the match |
| `game_info` | seat or administrator | a match exists | Map, mode, seed, options, houses, rules hash, versions |
| `step` | seat | `IN_GAME`, stepped matches | Runs `count` frames (at most 65,536), or fewer when the match stops; returns the frame reached |
| `observation` | seat or administrator | `IN_GAME`, `ENDED` | The match's frame; once it has stopped, every playing house's result and why it stopped |
| `debug` | administrator | matches created with `allow_debug` | `state_hash`: the hash of the whole match state, and of each part of it on request |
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
- **Rows** (`player_setup`): exactly one `PARTICIPANT` and one or more `COMPUTER` rows. Each may
  name a country, color, start position and team; what is left out is the screen's Random, Auto
  or none. Random rows are resolved by the screen's own rule (humans, then computers; country
  before color; a color is redrawn until free) from a stream seeded by `random_seed`.
- **Options**: any of the screen's options; what is left out keeps the game's default.
  `game_info` reports the values the match plays with.
- `random_seed`, `realtime`, `max_game_loops`, `allow_debug`.

Two matches created from the same request with the same `random_seed`, on the same build and
game files, are the same match frame for frame: `debug.state_hash` shows it.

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
`end_reason` is `END_REASON_GAME`, or `END_REASON_LOOP_LIMIT` when `max_game_loops` cut the
match short (the seat undecided; a computer defeated earlier is `RESULT_DEFEAT`). A stopped
match takes no more steps; `restart_game`, `create_game` or `leave_game` moves on.

## Changing the protocol

Field numbers and enum values never change meaning. A later version adds fields, enum values and
request kinds; the numbers of the kinds the RFC plans are reserved in `Request` and `Response`
now. A server answers a kind it does not know with `Response.error`.

After editing `api/proto/vera20k_api/api.proto`, regenerate the committed Rust and Python
messages and check them:

```sh
pip install -e "sdk/python[dev]"
python -m tools.api_proto --write
python -m tools.api_proto --check
```
