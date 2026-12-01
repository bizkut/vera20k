# Learning environment

`pyvera`'s environment layer over the [protocol](protocol.md), shaped after `pysc2`
([RFC 0002](../rfcs/0002-machine-api-and-rl-environment.md) sections 22, 23 and 25). One seat plays
through the raw interface against the game's computers.

A lockstep match of several seats is not an environment yet: it is played directly through
`RemoteController`, one controller (one connection) per seat, with
`remote_controller.join_seats([...], seat_tokens)` joining them at once and `step` called
concurrently by each seat (the [barrier](protocol.md#lockstep-matches)).
`pyvera/tests/test_lockstep.py` plays one.

An observer is not an environment either: `join_observer(observer_token)` watches a match, and
`obs_action` (`observer_perspective`, `observer_camera_move`, `observer_follow_player`,
`observer_follow_units`) reads a player's view or the whole map. Chat is `RemoteController.chat`
and arrives in each observation's `chat`; it changes neither the match nor a reward.
`pyvera/tests/test_observers.py` plays one.

## `VeraEnv`

```python
from pyvera.env.vera_env import VeraEnv, Agent, Bot
from pyvera.env import run_loop
from pyvera.agents.scripted_agent import MoveToBeacon

with VeraEnv(map_name='MoveToBeacon', random_seed=1) as env:
    for timesteps, actions in run_loop.run_loop([MoveToBeacon()], env, max_episodes=1):
        pass
```

`VeraEnv` owns one headless server and plays one match per episode on it.
- **Each step:** stages the agent's raw function calls, runs `step_mul` frames and observes.
- **Episode end:** the match's own result ends an episode (`terminated`); `game_steps_per_episode`
  cuts it (`truncated`, which keeps `discount` unless `discount_zero_after_timeout`).
- **`map_name`:** a [`pyvera.maps`](#maps) name, a `Map`, or an installed map's file name. A
  mini-game's defaults fill whatever the caller leaves as `None`: players, `step_mul`, episode
  length, score column and match options.
- **Rewards:** `score_index` -1 gives the outcome at the last step (+1 victory, -1 defeat), an
  index into `features.ScoreCumulative` gives that column's change each step; either is
  multiplied by `score_multiplier`.
- **Debug:** matches are created without the debug surface; `allow_debug` opts in.

| Part | What it is |
| --- | --- |
| `observation_spec()`, observations | `pyvera.lib.features`: fixed arrays (`game_loop`, `cell_frame`, `player`, `score_cumulative`), tables of fixed width (`raw_units`, `raw_effects`, `production_queue`, `unit_counts`, `alerts`, `action_result`), the map layers `map_visibility`, `map_ore`, `map_obstructed` ([y, x] from the cell frame's origin) and `_response_observation()`, the message itself |
| `action_spec()` | `pyvera.lib.actions.Functions`: `no_op` and one function per ability and target form (`Move_pt`, `Attack_unit`, `Produce_E1_quick`, ...), fixed for the rules hash |
| `services` | What agents get beyond the specs (`BaseAgent.services`): the match's static tables (`static_data`), `matchups` over them, and `query`, the read-only queries |
| `match_info` | Build and protocol, rules hash, map and its SHA-256, seed, the resolved players, interface and step settings: what an episode log records |

## Target choice

`pyvera.lib.matchups` lets agents choose targets the way the game does.

- **`focus_fire(query, shooters, candidates)`**
  - Asks the `threat` query what each shooter's Hunt scan makes of the candidates (the scan a
    unit on Hunt runs, whatever its mission now): the game's
    `Greatest_Threat`, with its weapon choice and fire checks.
  - Returns the shooters grouped by the target each prefers.
  - A unit whose scan admits none of the candidates is in no group. The stock dog's warhead
    does 0% to every vehicle and building armor, so a dog is only ever sent at infantry.
- **`Matchups`** holds the rules' damage both ways, from the static data: `damage(attacker,
  target)` (Verses), `dps`, and per-credit `counter_value` and `best_counter`. It is derived from the rules, for decisions the
  scan does not make, such as what to build.

The scripted agents use both:
- **`FocusFire`** (the combat mini-games) and the macro bot (`ScriptedRawBot`) order each group
  at its own target.
- **The macro bot** builds base defenses and a service depot, keeps two miners per refinery,
  repairs damaged buildings and vehicles, and attacks enemy engineers near its base first.
  With `raw_bot_match --counters` it also builds the counter, per credit, to the enemy types it
  has seen. Against "The Alamo" it wins 13 of 14 games against Easy AI, 9 of 14 against Normal
  and none against Hard.
- Units an agent leaves alone keep the game's own target choice.

## Maps

`pyvera.maps.get(name)` returns a `Map`: the seven [mini-games](mini_games.md) shipped in
`pyvera/maps/mini_games/`, or an installed map by file name. `python -m pyvera.bin.map_list`
prints the registry; `python -m pyvera.bin.installed_maps` lists the installation's maps.

## Gymnasium and many environments

Needs the `gym` extra (`pip install -e "sdk/python[gym]"`).

- **`pyvera.env.gym.VeraGymEnv(map_name, functions=('no_op', 'Move_pt'), point_resolution=None,
  **VeraEnv arguments)`**
  - Fixed spaces: float32 feature grids `[channel, y, x]` over the mini-game's play area (else
    the whole cell frame), channels `LAYERS`.
  - The action is `MultiDiscrete([function, y, x])`. A function is called with every unit of
    the seat, the point's cell, or the unit nearest it.
  - `point_resolution` makes the point grid coarser.
  - The last step's `info['episode']` carries the return, length, score, frames and
    `match_info`.
- **`pyvera.env.vec_env.SubprocVecEnv(make_env, count, step_timeout=60, start_timeout=180,
  log_path=None)`**
  - Runs each environment, and so each server, in its own process.
  - A worker that does not answer within `step_timeout`, or dies, is killed and replaced,
    together with the game server it started. Its episode ends with no result invented
    (`truncated`, reward 0, `info['discarded']`). The PPO learner neither trains on that step
    nor lets it reach the steps before it. Three failed replacements in a row raise.
  - `log_path` appends one JSON line per finished episode (its `info['episode']`) or discarded
    one (the reason).

## Learner

Needs the `learn` extra (torch).

`pyvera.agents.ppo` is a small PPO with a FullyConv-shaped policy: a point logit per cell, plus
a function head and a value head.

```sh
python -m pyvera.bin.train_ppo --map MoveToBeacon --envs 8 --steps 150000 \
    --step-mul 16 --point-resolution 11 --device auto --save beacon.pt
```

`--device auto` takes CUDA, then Apple's MPS, then the CPU. A policy this small is often as
fast on the CPU; measure.

## Tools

| Tool | Output |
| --- | --- |
| `pyvera.bin.agent` | Runs an agent class for some episodes; each episode's reward and score, then their mean, max and min |
| `pyvera.bin.evaluate` | The fixed evaluation ladder: an agent class, or a saved PPO policy, over the mini-games and the computer at each difficulty, the same seeds every run; `--json` keeps each match's identity |
| `pyvera.bin.train_ppo` | Trains the PPO learner; the episode log through `--log` |
| `pyvera.bin.gen_actions` | The raw function table as CSV or Python |
| `pyvera.bin.gen_data` | The static-data tables as CSV, with their rules hash |
| `pyvera.bin.valid_actions` | The action spec for a map and window, with the flattened action count |
| `pyvera.bin.map_list`, `installed_maps` | The registry's maps; the installation's maps |
| `pyvera.bin.replay_info` | What a replay holds: map, seed, players, results, length, the build that recorded it |
| `pyvera.bin.replay_actions` | Replays converted to raw samples: one JSON-lines file per replay and human player. Tracked labels contain the original action and decision frame; labels without one use execution-frame alignment ([replays](protocol.md#replays)) |

`RemoteController.save_replay`, `replay_info` and `start_replay` are the [replay
requests](protocol.md#replays): a match's replay is the game's own, and a replay plays back as
the observed player's seat would have seen the match, its labels in `actions`. A label's
`game_loop` is its execution frame; an optional `decided_game_loop` identifies the decision
frame. Its absence means execution-frame alignment, not a decision at frame zero. Interface
tracks are private per seat; replay files containing them must be handled accordingly.

Benchmarks, the leak check and the APM check come with phase 7.
