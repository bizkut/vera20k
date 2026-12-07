# pyvera

Python client for VERA20k's machine API ([RFC 0002](../../docs/rfcs/0002-machine-api-and-rl-environment.md),
[protocol](../../docs/api/protocol.md)): start a headless game server, set up a match, observe
it, give orders and read its result. It is to VERA20k what `pysc2`'s `lib` and `run_configs` are to
StarCraft II.

This is the raw interface, or the feature-layer one, for one seat against computer houses, with a `pysc2`-style
environment over it ([environment](../../docs/api/environment.md)) and seven
[mini-games](../../docs/api/mini_games.md).

| Package | Contents |
| --- | --- |
| `vera20k_api` | The protocol's messages, generated from `api/proto/vera20k_api/{api,raw}.proto` and committed |
| `pyvera.lib.protocol` | One connection: a request out, its response back, the game's status |
| `pyvera.lib.remote_controller` | Every request as a method, with typed errors; `raw_order` builds a command row by name |
| `pyvera.lib.server_process` | Starts `vera20k-server` and holds the administrator's connection |
| `pyvera.run_configs` | Finds the server program and the game folder |
| `pyvera.env` | `VeraEnv`, `run_loop`, the Gymnasium adapters (`gym`, the `gym` extra: `VeraGymEnv` raw, `VeraFeatureGymEnv` feature-layer) and `SubprocVecEnv` with its watchdog |
| `pyvera.lib.features`, `actions` | The observation arrays, the screen and minimap feature layers and `available_actions`; the raw function table and the feature-layer `FUNCTIONS` (screen points and the radar's minimap clicks) |
| `pyvera.lib.matchups` | Target choice by the game's own threat scan (`focus_fire`), and the rules' Verses both ways |
| `pyvera.maps` | The map registry: the seven mini-games (shipped in `pyvera/maps/mini_games/`) and installed maps |
| `pyvera.agents` | `base_agent`, `no_op_agent`, `random_agent` (raw and `RandomFeatureAgent`), the mini-games' `scripted_agent`s (and `MoveToBeaconFeatures` through the screen) and the PPO learner (`ppo`, the `learn` extra) |
| `pyvera.agents.scripted_raw` | A scripted raw bot: builds a base from what its seat sees, trains tanks and infantry, and attacks with each unit at the target its Hunt scan prefers |
| `pyvera.bin.noop_match` | Plays a match in which the seat does nothing, then plays it again (`restart_game`, or a new server) and checks both end in the same state |
| `pyvera.bin.raw_bot_match` | Plays the scripted bot against a computer and exits 0 when it wins |
| `pyvera.bin.timing` | Times server start, match creation, restart and stepping |
| `pyvera.bin.agent`, `evaluate`, `train_ppo` | Runs an agent; the fixed evaluation ladder; trains the PPO learner |
| `pyvera.bin.gen_actions`, `gen_data`, `valid_actions`, `map_list`, `installed_maps` | The function table, the static data, the action count, the registry and the installation's maps |

## Setup

Build the server once, from the checkout:

```sh
python -m tools.cargo_run -- build --release -p vera20k-api
```

Install the package (Python 3.10 or newer) and name the game folder:

```sh
pip install -e sdk/python            # add "[dev]" for the tests and for regenerating vera20k_api
export RA2_DIR="/path/to/Yuri's Revenge"
```

`pyvera.run_configs.get()` uses the checkout's most recent server build, whatever its profile
(it asks `tools.cargo_run --resolve`). `VERA20K_SERVER` names another one.

## A match

```python
from pyvera import run_configs
from pyvera.lib import remote_controller
from vera20k_api import api_pb2 as pb

players = [
    remote_controller.player_setup(pb.PLAYER_TYPE_PARTICIPANT, name="Agent"),
    remote_controller.player_setup(pb.PLAYER_TYPE_COMPUTER, difficulty=pb.DIFFICULTY_EASY),
]
with run_configs.get().start() as server:
    game = server.controller                      # the administrator's connection
    maps = game.available_maps().maps
    created = game.create_game(
        remote_controller.create_request(maps[0].file_name, players, random_seed=1))
    game.join_game(created.seat_tokens[0])       # the same connection takes the seat
    seen = game.observe().observation             # what the seat's player may see
    mcv = next(u for u in seen.raw_data.units if u.unit_type.endswith("MCV"))
    game.act(remote_controller.raw_order("DeployMcv", unit_tags=[mcv.tag]))
    while game.status == pb.STATUS_IN_GAME:
        game.step(8)                              # the first step seals the order
    print(game.observe())                         # results and why the match stopped
    game.restart()                                # the same match again, from frame 0
```

A country, color, start position or team left out of `player_setup` is the setup screen's
Random, Auto or none; the same `random_seed` resolves them the same way and plays the same match.

## Tests

```sh
pip install -e "sdk/python[dev]"
cd sdk/python && python -m pytest
```

Tests that need the server program or the game folder skip without them. With
`VERA20K_REQUIRE_RETAIL_ASSETS=1` a missing one fails instead.
