"""`VeraGymEnv`: one `VeraEnv` as a Gymnasium environment with fixed-size
spaces (RFC 0002 section 22), for learners that want arrays, not raw
tables. Needs the `gym` extra.

The observation is a stack of feature grids over a window of the map (a
mini-game's play area by default, else the whole cell frame), channels
`LAYERS`, float32 [channel, row y, column x]. The action is
`(function, y, x)` from `MultiDiscrete`: a function from the caller's short
list, called with every unit of the seat, the window cell, or the unit
nearest that cell. `point_resolution` makes the point grid coarser than the
window's cells: each point is then the centre of a block of cells. A function it cannot call (no units, nothing at the
cell) is a no-op.

    env = VeraGymEnv(map_name='MoveToBeacon', functions=('no_op', 'Move_pt'))
    observation, info = env.reset(seed=1)
    observation, reward, terminated, truncated, info = env.step(env.action_space.sample())

An episode the match ends is `terminated`; one the time limit ends is
`truncated`. `info` carries the score, the game loop and, on the last step,
`episode`: return, length in steps, score, frames, whether the match ended
it, and `match` (`VeraEnv.match_info`: build, rules hash, map digest, seed,
resolved players and interface), which `SubprocVecEnv` logs.
"""
from __future__ import annotations

from typing import Any, Sequence

import gymnasium
import numpy as np

from pyvera import maps
from pyvera.env import vera_env
from pyvera.lib import actions as actions_lib
from pyvera.lib.features import FeatureUnit, ScoreCumulative
from vera20k_api import api_pb2 as pb, raw_pb2

# The grids, in channel order. Unit channels count units per cell.
LAYERS = (
    'self',  # the seat's units
    'enemy',
    'neutral',  # a mini-game's markers
    'self_health',  # the seat's units' health percent / 100, summed per cell
    'enemy_health',
    'ore',  # 1 where ore or gems lie in sight
    'visibility',  # 0 shrouded, 0.5 explored, 1 in sight
    'obstructed',
)

_ALLIANCE_CHANNELS = {
    raw_pb2.ALLIANCE_SELF: (0, 3),
    raw_pb2.ALLIANCE_ENEMY: (1, 4),
    raw_pb2.ALLIANCE_NEUTRAL: (2, None),
}


class VeraGymEnv(gymnasium.Env):
    metadata = {'render_modes': []}

    def __init__(self, map_name: str | maps.Map, *,
                 functions: Sequence[str] = ('no_op', 'Move_pt'),
                 window: tuple[int, int, int, int] | None = None,
                 point_resolution: int | None = None,
                 **env_kwargs: Any) -> None:
        spec = map_name if isinstance(map_name, maps.Map) else maps.get(map_name)
        self._env = vera_env.VeraEnv(map_name=spec, **env_kwargs)
        catalogue = self._env.action_spec()[0]
        missing = [name for name in functions if name not in catalogue]
        if missing:
            self._env.close()
            raise ValueError(f'no raw functions {missing} on {spec.name}')
        self._functions = [catalogue[name] for name in functions]
        self._timestep: Any = None
        first = self._env.reset()[0]
        origin_x, origin_y, width, height = (int(v) for v in first.observation['cell_frame'])
        self.window = window or spec.area() or (origin_x, origin_y, width, height)
        _, _, window_width, window_height = self.window
        self.observation_space = gymnasium.spaces.Box(
            low=0.0, high=np.inf, shape=(len(LAYERS), window_height, window_width),
            dtype=np.float32)
        # The action's point grid: the window's cells, or a coarser grid of
        # `point_resolution` a side whose points are the centres of equal
        # blocks of cells.
        self._points = (min(point_resolution or window_height, window_height),
                        min(point_resolution or window_width, window_width))
        self.action_space = gymnasium.spaces.MultiDiscrete(
            [len(self._functions), *self._points])
        self._timestep = first
        self._fresh = True
        self._return = 0.0
        self._length = 0

    @property
    def server_pid(self) -> int | None:
        """The game server's process id (`VeraEnv.server_pid`)."""
        return self._env.server_pid

    @property
    def function_names(self) -> list[str]:
        return [function.name for function in self._functions]

    @property
    def function_args(self) -> list[tuple[str, ...]]:
        """Each function's argument kinds (`pyvera.lib.actions`)."""
        return [function.args for function in self._functions]

    def reset(self, *, seed: int | None = None,
              options: dict[str, Any] | None = None) -> tuple[np.ndarray, dict[str, Any]]:
        super().reset(seed=seed)
        if seed is not None:
            self._env.reseed(seed)
            self._fresh = False
        if not self._fresh:
            self._timestep = self._env.reset()[0]
        self._fresh = False
        self._return, self._length = 0.0, 0
        return self._grids(self._timestep.observation), self._info(self._timestep)

    def step(self, action: Any) -> tuple[np.ndarray, float, bool, bool, dict[str, Any]]:
        call = self._call(np.asarray(action), self._timestep.observation)
        self._timestep = self._env.step([[call]])[0]
        reward = float(self._timestep.reward)
        self._return += reward
        self._length += 1
        info = self._info(self._timestep)
        terminated = truncated = False
        if self._timestep.last():
            end = self._timestep.observation['_response_observation']().end_reason
            truncated = end in (pb.END_REASON_UNSPECIFIED, pb.END_REASON_LOOP_LIMIT)
            terminated = not truncated
            info['episode'] = {'return': self._return, 'length': self._length,
                               'score': info['score'], 'frames': info['game_loop'],
                               'terminated': terminated, 'match': self._env.match_info}
        return self._grids(self._timestep.observation), reward, terminated, truncated, info

    def close(self) -> None:
        self._env.close()

    # --- conversions -------------------------------------------------------

    def _call(self, action: np.ndarray, observation: dict[str, Any]) -> actions_lib.FunctionCall:
        function = self._functions[int(action[0])]
        left, top, width, height = self.window
        rows, columns = self._points
        cell = (left + (2 * int(action[2]) + 1) * width // (2 * columns),
                top + (2 * int(action[1]) + 1) * height // (2 * rows))
        units = observation['raw_units']
        arguments = []
        for kind in function.args:
            if kind == actions_lib.UNIT_TAGS:
                own = units[units[:, FeatureUnit.alliance] == raw_pb2.ALLIANCE_SELF]
                if not len(own):
                    return actions_lib.NO_OP()
                arguments.append([int(tag) for tag in own[:, FeatureUnit.tag]])
            elif kind == actions_lib.WORLD:
                arguments.append(cell)
            else:
                others = units[units[:, FeatureUnit.alliance] != raw_pb2.ALLIANCE_SELF]
                if not len(others):
                    return actions_lib.NO_OP()
                where = others[:, [FeatureUnit.cell_x, FeatureUnit.cell_y]]
                nearest = int(np.argmin(np.sum((where - np.array(cell)) ** 2, axis=1)))
                arguments.append(int(others[nearest, FeatureUnit.tag]))
        return function(*arguments)

    def _grids(self, observation: dict[str, Any]) -> np.ndarray:
        left, top, width, height = self.window
        grids = np.zeros((len(LAYERS), height, width), dtype=np.float32)
        units = observation['raw_units']
        if len(units):
            columns = units[:, FeatureUnit.cell_x] - left
            rows = units[:, FeatureUnit.cell_y] - top
            inside = (columns >= 0) & (columns < width) & (rows >= 0) & (rows < height)
            health = np.clip(units[:, FeatureUnit.health_percent], 0, None) / 100.0
            for alliance, (count, health_channel) in _ALLIANCE_CHANNELS.items():
                pick = inside & (units[:, FeatureUnit.alliance] == alliance)
                np.add.at(grids[count], (rows[pick], columns[pick]), 1.0)
                if health_channel is not None:
                    np.add.at(grids[health_channel], (rows[pick], columns[pick]),
                              health[pick].astype(np.float32))
        origin_x, origin_y = (int(v) for v in observation['cell_frame'][:2])
        window = (slice(top - origin_y, top - origin_y + height),
                  slice(left - origin_x, left - origin_x + width))
        grids[5] = observation['map_ore'][window] > 0
        grids[6] = observation['map_visibility'][window] / 2.0
        grids[7] = observation['map_obstructed'][window] != 0
        return grids

    @staticmethod
    def _info(timestep: Any) -> dict[str, Any]:
        observation = timestep.observation
        return {'score': int(observation['score_cumulative'][ScoreCumulative.score]),
                'game_loop': int(observation['game_loop'][0])}
