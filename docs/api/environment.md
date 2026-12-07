# Learning environment

`pyvera`'s environment layer over the [protocol](protocol.md), shaped after `pysc2`
([RFC 0002](../rfcs/0002-machine-api-and-rl-environment.md) sections 22, 23 and 25). One seat plays
through the raw interface, or the [feature-layer interface](#the-feature-layer-interface),
against the game's computers.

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

## The feature-layer interface

`VeraEnv(agent_interface_format=features.AgentInterfaceFormat(action_space=features.FEATURES))`
plays through the screen and the minimap instead of the raw rows, as `pysc2`'s feature layers do
([RFC 0002](../rfcs/0002-machine-api-and-rl-environment.md) sections 11, 12 and 22). The seat
joins with the format's layer sizes (`screen`, `minimap`, default 64 × 64), `viewport` and
`speed_type`, and each observation asks for the screen and minimap layers.

- **Observation:** everything the raw interface gives, plus `feature_screen` (int32
  [plane, y, x], the planes `VeraEnv.screen_features` lists with their layer, type and the
  match's scale: ten terrain planes, then the ground, bridge-deck and air object planes; the
  type, owner and health planes are scaled by the match's types, houses and largest
  strength, `features.SCREEN_FEATURES` is the order alone), `feature_minimap` (int32
  [plane, y, x], the seat's radar picture in the planes `VeraEnv.minimap_features` lists:
  height, visibility, the camera window, the dots' owner, alliance and selection, resources,
  the radar's alerts, buildable and pathable; the owner plane is scaled by the match's houses,
  `features.MINIMAP_FEATURES` is the order alone; all zero while the radar is offline),
  `available_actions`, `camera_position` and `camera_size`, `control_groups` (10 × leading type
  and count), and `single_select` / `multi_select` (the selection from `ObservationUI.selection`).
  `feature_units` is a later chain.
- **Actions:** `actions.feature_functions`: a general block whose ids are pinned
  (`actions.GENERAL_FUNCTIONS`: camera, selection, sidebar, modes and keys, and last
  `Smart_minimap`, the radar's order click), then functions generated from the match's
  abilities in ability order: `<Row>_screen` (the row for the selection at a screen point,
  `ActionUnitCommand`), `<Row>_minimap` (the same at the radar's pick, for a row whose target
  takes a cell), `<Row>_quick` (the row for the selection's tags),
  `Build_`/`Hold_`/`Cancel_`/`CancelAll_<Type>_quick`, and `Place_<Type>_screen` /
  `Launch_<SuperWeapon>_screen`, which press the type's ready cameo and release at the point in
  one batch, with `Launch_<SuperWeapon>_minimap` for a superweapon the radar launches
  (`SuperWeaponData.radar_launch`); a superweapon whose press fires it
  (`SuperWeaponData.fires_on_press`) is `Launch_<SuperWeapon>_quick`, the press alone. There
  is no `Place_<Type>_minimap`: the cameo press that arms a building clears the selection, and
  with nothing selected and no superweapon armed the radar answers no action. The minimap
  forms carry no camera stamp. The generated ids hold for the match's rules
  hash: `action_spec()[0].rules_hash` is it, and an agent that kept ids from another match
  compares it first. `action_spec()[0].sizes()` sizes every argument (a point by its layer,
  `argument_sizes` the others), with `player_id` and `cameo_id` sized by the match's houses and
  its buildable types and superweapons. A step's calls are lowered through the observation the step starts from
  and sent as one batch, admitted or refused together: a selection and an order the server
  gives to its current selection (`select_point` then `Move_screen` or `Smart_screen`) share a
  step. A call whose lowering reads what an earlier call of the step changes is refused before
  anything is sent (`actions.check_step`, one table `actions.STATE_EFFECTS`): a `_quick` order
  (the selection's tags) after a selection change, a `Place_`/`Launch_` (whether the pointer is
  armed) after a pointer change, a screen call (the camera revision) after a camera move or a
  `Smart_minimap` (whose press may recentre the view).
- **`available_actions`:** a projection of the server's answers in the observation, never a
  copy of its rules: the general block, the rows the selection's `abilities` list (both forms
  of a row whose target may be a point or none, as Guard's), the production rows the sidebar's
  cameos allow and the launches of ready superweapons; the minimap forms only while the seat's
  radar is online (`PlayerCommon.radar_online`). The server stays the judge: an available
  function may still be refused when it is issued, and the refusal arrives in `action_result`
  (with the row an order named, -1 for an interface action). A call after a state-changing call
  of the same step skips `ensure_available_actions`: the observation no longer describes it, so
  the server decides. `ensure_available_actions` (on by default) refuses a call
  the last observation did not list before it is sent.
- **Not offered:** `feature_units`, placement from the minimap (above),
  `select_unit` (the game has no multi-select panel to click), `queued` (queuing is Planning
  Mode).

A point is its bin's centre, through the game's own screen-to-cell inverse: at the stock grid
(bins of about 13 × 11 pixels, a cell 60 × 30) an object's bin names the object's own cell.

Agents: `random_agent.RandomFeatureAgent` calls one offered function a step with arguments drawn
from their sizes; `scripted_agent.MoveToBeaconFeatures` plays `MoveToBeacon` through the screen
(`select_point` on the GI and `Move_screen` at the beacon's bin in one step, the camera centred
on the GI when the beacon is off the screen). `python -m pyvera.bin.agent --action-space
features` runs them.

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
- **`pyvera.env.gym.VeraFeatureGymEnv(map_name, agent_interface_format=None, **VeraEnv
  arguments)`**: the feature-layer interface.
  - The observation is a `Dict`: `feature_screen` and `feature_minimap` (int32, each plane
    bounded by the match's scale, `screen_features` and `minimap_features`), `available_actions`
    (`MultiBinary` over the match's `FUNCTIONS`)
    and the fixed-size keys `FEATURE_KEYS` (`player`, `game_loop`, `score_cumulative`,
    `camera_position`, `camera_size`, `control_groups`, `single_select` padded to one row).
  - The action is `MultiDiscrete([function, the argument slots…])`, the slots
    `feature_action_slots` lists (`env.slots`: each point's x and y, then each other argument
    type, sized by `Functions.sizes`); the slots a function does not take are ignored.
  - A function the observation does not offer is a no-op; `info['action_mask']` is the offer
    and `info['function']` the function called.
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
| `pyvera.bin.valid_actions` | The action spec for a map and window, with the flattened action count; `--action-space features` counts `FUNCTIONS` over their arguments' sizes |
| `pyvera.bin.map_list`, `installed_maps` | The registry's maps; the installation's maps |
| `pyvera.bin.replay_info` | What a replay holds: map, seed, players, results, length, the build that recorded it |
| `pyvera.bin.replay_actions` | Replays converted to raw samples: one JSON-lines file per replay and human player. Tracked labels contain the original action and decision frame; labels without one use execution-frame alignment ([replays](protocol.md#replays)). `--action-space features` names each label's feature function (`function`, `actions.label_functions`, the inverse of the lowering, read against the sample's observation, the minimap forms included), or why it has none (`function_unrepresentable`: a raw order with a cell or unit target, chat, resign, Planning Mode nodes, a minimap placement); a placement's or launch's cameo press is `function_merged` into the release's `Place_`/`Launch_` call, its type from the recording seat's strip |

`RemoteController.save_replay`, `replay_info` and `start_replay` are the [replay
requests](protocol.md#replays): a match's replay is the game's own, and a replay plays back as
the observed player's seat would have seen the match, its labels in `actions`. A label's
`game_loop` is its execution frame; an optional `decided_game_loop` identifies the decision
frame. Its absence means execution-frame alignment, not a decision at frame zero. Interface
tracks are private per seat; replay files containing them must be handled accordingly.

Benchmarks, the leak check and the APM check come with phase 7.
