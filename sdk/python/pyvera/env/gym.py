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

`VeraFeatureGymEnv` is the feature-layer interface's (RFC 0002 section 11):
its observation a `Dict` of `feature_screen` and `feature_minimap` (int32,
each plane bounded by the match's scale), `available_actions`
(`MultiBinary` over the match's `FUNCTIONS`) and the fixed-size non-spatial
keys (`FEATURE_KEYS`); its
action `MultiDiscrete([function, the argument slots…])`, one slot per point
axis and per argument type (`FeatureActionSlots`), the slots a function does
not take ignored. A function the observation does not offer is a no-op;
`info['action_mask']` is the offer.

    env = VeraFeatureGymEnv(map_name='MoveToBeacon')
    observation, info = env.reset(seed=1)
    action = env.action_space.sample(mask=...)  # or any; masked functions are no-ops
"""
from __future__ import annotations

from typing import Any, Sequence

import gymnasium
import numpy as np

from pyvera import maps
from pyvera.env import vera_env
from pyvera.lib import actions as actions_lib
from pyvera.lib import features as features_lib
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
        return self._grids(self._timestep.observation), _info(self._timestep)

    def step(self, action: Any) -> tuple[np.ndarray, float, bool, bool, dict[str, Any]]:
        call = self._call(np.asarray(action), self._timestep.observation)
        self._timestep = self._env.step([[call]])[0]
        reward = float(self._timestep.reward)
        self._return += reward
        self._length += 1
        info = _info(self._timestep)
        terminated, truncated = _ending(self._env, self._timestep, self._return, self._length, info)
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


def _info(timestep: Any) -> dict[str, Any]:
    observation = timestep.observation
    return {'score': int(observation['score_cumulative'][ScoreCumulative.score]),
            'game_loop': int(observation['game_loop'][0])}


def _ending(env: vera_env.VeraEnv, timestep: Any, episode_return: float, length: int,
            info: dict[str, Any]) -> tuple[bool, bool]:
    """(terminated, truncated) for `timestep`; on the last step `info` gains
    `episode`."""
    if not timestep.last():
        return False, False
    end = timestep.observation['_response_observation']().end_reason
    truncated = end in (pb.END_REASON_UNSPECIFIED, pb.END_REASON_LOOP_LIMIT)
    terminated = not truncated
    info['episode'] = {'return': episode_return, 'length': length, 'score': info['score'],
                       'frames': info['game_loop'], 'terminated': terminated,
                       'match': env.match_info}
    return terminated, truncated


# The non-spatial keys of `VeraFeatureGymEnv`'s observation: the fixed-size
# ones of the feature interface. `single_select` is padded to one row (zeros
# with nothing selected); the variable-length tables (`raw_units`, ...) and
# `multi_select` stay with `VeraEnv`.
FEATURE_KEYS = ('player', 'game_loop', 'score_cumulative', 'camera_position', 'camera_size',
                'control_groups', 'single_select')


def feature_action_slots(functions: actions_lib.Functions) -> list[tuple[str, int, int]]:
    """The argument slots after the function in `VeraFeatureGymEnv`'s action:
    `(argument type, axis, size)`, a point's x then y, then each other
    argument type in `ARGUMENT_SIZES` order."""
    sizes = functions.sizes()
    slots = []
    for kind in actions_lib.POINT_ARGUMENTS:
        width, height = sizes[kind]
        slots += [(kind, 0, width), (kind, 1, height)]
    slots += [(kind, 0, sizes[kind][0]) for kind in actions_lib.ARGUMENT_SIZES]
    return slots


class VeraFeatureGymEnv(gymnasium.Env):
    metadata = {'render_modes': []}

    def __init__(self, map_name: str | maps.Map, *,
                 agent_interface_format: features_lib.AgentInterfaceFormat | None = None,
                 **env_kwargs: Any) -> None:
        interface = agent_interface_format or features_lib.AgentInterfaceFormat(
            action_space=features_lib.FEATURES)
        if interface.action_space != features_lib.FEATURES:
            raise ValueError('VeraFeatureGymEnv plays the feature-layer interface (FEATURES)')
        spec = map_name if isinstance(map_name, maps.Map) else maps.get(map_name)
        self._env = vera_env.VeraEnv(map_name=spec, agent_interface_format=interface,
                                     **env_kwargs)
        first = self._env.reset()[0]
        self.functions = self._env.action_spec()[0]
        self.slots = feature_action_slots(self.functions)
        self._slot = {(kind, axis): index + 1
                      for index, (kind, axis, _) in enumerate(self.slots)}

        def bounds(planes: Sequence[features_lib.Feature],
                   size: tuple[int, int]) -> np.ndarray:
            width, height = size
            return np.broadcast_to(
                np.array([max(plane.scale - 1, 0) for plane in planes],
                         dtype=np.int32)[:, None, None], (len(planes), height, width))

        self._high = bounds(self._env.screen_features, interface.screen)
        self._minimap_high = bounds(self._env.minimap_features, interface.minimap)
        spec_shapes = self._env.observation_spec()[0]
        wide = np.iinfo(np.int64)
        space = {
            'feature_screen': gymnasium.spaces.Box(
                low=0, high=self._high, shape=self._high.shape, dtype=np.int32),
            'feature_minimap': gymnasium.spaces.Box(
                low=0, high=self._minimap_high, shape=self._minimap_high.shape,
                dtype=np.int32),
            'available_actions': gymnasium.spaces.MultiBinary(len(self.functions)),
        }
        for key in FEATURE_KEYS:
            shape = tuple(1 if size is None else size for size in spec_shapes[key])
            space[key] = gymnasium.spaces.Box(wide.min, wide.max, shape, dtype=np.int64)
        self.observation_space = gymnasium.spaces.Dict(space)
        self.action_space = gymnasium.spaces.MultiDiscrete(
            [len(self.functions), *(size for _, _, size in self.slots)])
        self._timestep = first
        self._fresh = True
        self._return = 0.0
        self._length = 0

    @property
    def server_pid(self) -> int | None:
        return self._env.server_pid

    @property
    def screen_features(self) -> tuple[features_lib.Feature, ...]:
        """The planes of `feature_screen` with the match's scales."""
        return self._env.screen_features

    @property
    def minimap_features(self) -> tuple[features_lib.Feature, ...]:
        """The planes of `feature_minimap` with the match's scales."""
        return self._env.minimap_features

    def reset(self, *, seed: int | None = None,
              options: dict[str, Any] | None = None) -> tuple[dict[str, np.ndarray], dict[str, Any]]:
        super().reset(seed=seed)
        if seed is not None:
            self._env.reseed(seed)
            self._fresh = False
        if not self._fresh:
            self._timestep = self._env.reset()[0]
        self._fresh = False
        self._return, self._length = 0.0, 0
        return self._observation(), self._step_info()

    def step(self, action: Any) -> tuple[dict[str, np.ndarray], float, bool, bool, dict[str, Any]]:
        call = self.call(np.asarray(action))
        self._timestep = self._env.step([[call]])[0]
        reward = float(self._timestep.reward)
        self._return += reward
        self._length += 1
        info = self._step_info()
        info['function'] = self.functions[call.function].name
        terminated, truncated = _ending(self._env, self._timestep, self._return, self._length,
                                        info)
        return self._observation(), reward, terminated, truncated, info

    def close(self) -> None:
        self._env.close()

    def call(self, action: np.ndarray) -> actions_lib.FunctionCall:
        """The call `action` names: its function with the slots it takes, or
        `no_op` when the current observation does not offer the function."""
        function = self.functions[int(action[0])]
        if not self._mask()[function.id]:
            return self.functions.no_op()
        arguments = []
        for kind in function.args:
            if kind in actions_lib.POINT_ARGUMENTS:
                arguments.append((int(action[self._slot[kind, 0]]),
                                  int(action[self._slot[kind, 1]])))
            else:
                arguments.append(int(action[self._slot[kind, 0]]))
        return function(*arguments)

    def _mask(self) -> np.ndarray:
        mask = np.zeros(len(self.functions), dtype=bool)
        mask[self._timestep.observation['available_actions']] = True
        return mask

    def _step_info(self) -> dict[str, Any]:
        info = _info(self._timestep)
        info['action_mask'] = self._mask()
        return info

    def _observation(self) -> dict[str, np.ndarray]:
        observation = self._timestep.observation
        result = {
            'feature_screen': np.clip(observation['feature_screen'], 0, self._high)
            .astype(np.int32),
            'feature_minimap': np.clip(observation['feature_minimap'], 0, self._minimap_high)
            .astype(np.int32),
            'available_actions': self._mask().astype(np.int8),
        }
        for key in FEATURE_KEYS:
            value = np.asarray(observation[key], dtype=np.int64)
            shape = self.observation_space[key].shape
            padded = np.zeros(shape, dtype=np.int64)
            padded[tuple(slice(0, size) for size in value.shape)] = value[
                tuple(slice(0, size) for size in shape)]
            result[key] = padded
        return result
