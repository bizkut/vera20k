# Mini-games

Seven small maps for the [learning environment](environment.md), shaped after `pysc2`'s mini-games
([RFC 0002](../rfcs/0002-machine-api-and-rl-environment.md) section 23); they are not claimed to
be equivalent tasks.

```sh
python -m pyvera.bin.agent --map MoveToBeacon --agent pyvera.agents.scripted_agent.MoveToBeacon
python -m pyvera.bin.evaluate --agent pyvera.agents.random_agent.RandomAgent --rungs MoveToBeacon
```

## How they are made

Each map is a flat 64×64-cell TEMPERATE map from `tools.scale_map` with its game embedded.
- **Map section:** `[VeraMiniGame]` names the game and a 22×22-cell play area, every cell of
  it inside the playfield.
- **Module:** the mini-games module ([`sdk/examples/minigames`](../../sdk/examples/minigames)) is
  embedded as the map's `rules.wasm`.
- **Regenerating:** `python -m tools.minigame_maps --module <rules.wasm> --asset <asset tool>`
  writes the seven to `sdk/python/pyvera/maps/mini_games/`.

A match is a Skirmish of the agent (America) against one Easy computer, Short Game off.
- **First frame:** the module removes both houses' starting objects and sets up the game.
- **Score:** from then on it sets the agent's score to the game's own tally every frame; the
  observation reports it as `SCORE_TYPE_CURRICULUM`.
- **Defeat:** a `Defeat` decision keeps the computer from being defeated, so an episode ends
  only at its time limit or when the agent has nothing left.
- **Reward:** the environment's reward is the score's change (`score_index` 0).
- **Start:** the first observation is after the setup, at frame 2.

| Game | Setup | Score | Time |
| --- | --- | --- | --- |
| `MoveToBeacon` | One GI; a beacon (a parked civilian car of the neutral house) 3 to 8 cells away | +1 each time the GI comes within 1.5 cells of the beacon, which then moves | 120 s |
| `CollectCrates` | Two GIs; 20 markers (cars, in place of crates) | +1 per marker reached; 20 new ones when all are taken | 120 s |
| `FindAndDefeatDogs` | Three GIs on the near side; 25 sleeping attack dogs; shroud on | +1 per dog killed, −1 per GI lost | 180 s, or no GI left |
| `DefeatRhinos` | Nine GIs against four Rhino tanks | +10 per tank, −1 per GI lost. When all tanks die: five more GIs, the survivors back to the near side unhealed, and four new tanks | 120 s, or no GI left |
| `DefeatConscriptsAndTerrorists` | Nine GIs against six conscripts and four terrorists | +5 per kill, −1 per GI lost. When all die: four more GIs, survivors back, a new wave | 120 s, or no GI left |
| `CollectOre` | A construction yard, a refinery and a chrono miner beside an ore field | The ore's value as the miners unload it: the bales each miner's own cargo loses × `[Riparius] Value=` (25). Selling, refunds and production do not move it | 300 s |
| `BuildGIs` | A construction yard, a power plant, a barracks and the starting credits | GIs owned | 900 s |

Times are game seconds of 15 frames. Every game but `FindAndDefeatDogs` starts with the map
revealed.

## Baselines

Ten episodes each, through `pyvera.bin.evaluate` (seeds 1000 to 1009), at `step_mul` 8 with the
raw interface. The scripted agents are `pyvera.agents.scripted_agent`:
- **`MoveToBeacon`:** walks to the beacon.
- **`CollectCrates`:** each GI goes to the nearest marker the other is not after.
- **`FocusFire`:** each unit attacks the target its Hunt scan prefers
  (`pyvera.lib.matchups.focus_fire`), else the army attack-moves to explore.
- **`CollectOre`:** builds a power plant and a war factory, then two more miners.
- **`BuildGIs`:** keeps the barracks training.

| Game | Random mean (max) | Scripted mean (max) | Scripted agent |
| --- | --- | --- | --- |
| `MoveToBeacon` | 0.10 (1) | 9.10 (12) | `MoveToBeacon` |
| `CollectCrates` | 2.10 (6) | 26.50 (36) | `CollectCrates` |
| `FindAndDefeatDogs` | −0.20 (6) | 9.30 (12) | `FocusFire` |
| `DefeatRhinos` | −2.80 (7) | 4.20 (14) | `FocusFire` |
| `DefeatConscriptsAndTerrorists` | 36.00 (78) | 77.50 (116) | `FocusFire` |
| `CollectOre` | 2080.00 (4700) | 5150.00 (5500) | `CollectOre` |
| `BuildGIs` | 2.70 (5) | 51.00 (51) | `BuildGIs` |

`DefeatRhinos` is the hard one: a GI does a fraction of its damage to a Rhino's `heavy` armor,
and its spread is wide (from −8 to 14 over the ten).

## Learner

`pyvera.agents.ppo` learns `MoveToBeacon` from the score alone:

```sh
python -m pyvera.bin.train_ppo --map MoveToBeacon --envs 12 --steps 400000 \
    --step-mul 16 --point-resolution 11 --entropy 0.005 --device cpu --save beacon.pt
python -m pyvera.bin.evaluate --ppo beacon.pt --step-mul 16 --point-resolution 11 \
    --rungs MoveToBeacon
```

- **Settings:** functions `no_op` and `Move_pt`, an 11×11 point grid over the play area,
  decisions every 16 frames.
- **Cost:** 3,528 episodes over 400,000 steps, about 38 minutes on this Mac's CPU with
  twelve environments.
- **No discards:** no worker was replaced.

| Episodes | Mean score | Max |
| --- | --- | --- |
| 1–400 | 0.44 | 4 |
| 801–1,200 | 0.50 | 3 |
| 1,201–1,600 | 0.60 | 3 |
| 1,601–2,000 | 2.48 | 9 |
| 2,001–2,400 | 8.66 | 13 |
| 3,201–3,528 | 9.73 | 15 |

On the ladder's ten seeds the trained policy, still sampling its actions, scores a mean of 9.70
(max 12, min 8). The scripted agent there scores 9.10 and random 0.10. (The policy was trained
before matches started from the windowed game's play-ready world, protocol 0.4; the ladder
numbers here are measured on it.)

The reward is sparse for a learner: the GI needs several consistent decisions to reach a beacon.
Earlier runs had not improved by 120,000 to 160,000 steps. They had the beacon anywhere in the
play area, the window's full 22×22 point grid, and decisions every 8 or 24 frames.
