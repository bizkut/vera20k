"""Scripted raw-mode agents for the mini-games (`pysc2.agents.scripted_agent`,
RFC 0002 section 23): the baselines `docs/api/mini_games.md` publishes.

    python -m pyvera.bin.agent --map MoveToBeacon \
        --agent pyvera.agents.scripted_agent.MoveToBeacon --max-episodes 10

Each reads only its observation: its own units, what it sees (the neutral
markers, the enemies) and the seat's map layers. `MoveToBeaconFeatures`
plays the feature-layer interface (`--action-space features`).
"""
from __future__ import annotations

from typing import Any

import numpy as np

from pyvera.agents import base_agent
from pyvera.lib import actions, features, matchups
from pyvera.lib.features import FeatureUnit, ProductionQueue
from vera20k_api import raw_pb2

_NO_OP = actions.NO_OP


def _units(observation: dict[str, Any], alliance: int) -> np.ndarray:
    units = observation['raw_units']
    return units[units[:, FeatureUnit.alliance] == alliance]


def _cells(units: np.ndarray) -> np.ndarray:
    return units[:, [FeatureUnit.cell_x, FeatureUnit.cell_y]]


def _tags(units: np.ndarray) -> list[int]:
    return [int(tag) for tag in units[:, FeatureUnit.tag]]


def _nearest(points: np.ndarray, to: np.ndarray) -> int:
    return int(np.argmin(np.sum((points - to) ** 2, axis=1)))


class _Scripted(base_agent.BaseAgent):

    def call(self, name: str, *arguments: Any) -> actions.FunctionCall:
        assert self.action_spec is not None
        return self.action_spec[name](*arguments)


class MoveToBeacon(_Scripted):
    """Moves the GI to the beacon, again whenever the beacon moves."""

    def reset(self) -> None:
        super().reset()
        self._target: tuple[int, int] | None = None

    def step(self, obs: Any) -> list[actions.FunctionCall]:
        super().step(obs)
        own = _units(obs.observation, raw_pb2.ALLIANCE_SELF)
        beacons = _units(obs.observation, raw_pb2.ALLIANCE_NEUTRAL)
        if not len(own) or not len(beacons):
            return [_NO_OP()]
        target = tuple(int(value) for value in _cells(beacons)[0])
        if target == self._target:
            return [_NO_OP()]
        self._target = target
        return [self.call('Move_pt', _tags(own), target)]


class MoveToBeaconFeatures(_Scripted):
    """`MoveToBeacon` through the feature-layer interface (`FUNCTIONS` on
    `feature_screen`, `pysc2`'s scripted agent): selects the GI and sends
    it to the beacon's bin in one step, again whenever the beacon's bin
    changes, and centres the camera on the GI when the beacon is off the
    screen."""

    _RELATIVE = next(feature.index for feature in features.SCREEN_FEATURES
                     if feature.name == 'ground_player_relative')

    def reset(self) -> None:
        super().reset()
        self._target: tuple[int, int] | None = None

    def step(self, obs: Any) -> list[actions.FunctionCall]:
        super().step(obs)
        relative = obs.observation['feature_screen'][self._RELATIVE]
        beacon = _first_bin(relative == raw_pb2.ALLIANCE_NEUTRAL)
        if beacon is None:
            self._target = None
            return [self.call('camera_center_view')]
        if beacon == self._target:
            return [self.call('no_op')]
        self._target = beacon
        move = self.call('Move_screen', beacon)
        assert self.action_spec is not None
        if self.action_spec.Move_screen.id in obs.observation['available_actions']:
            return [move]
        gi = _first_bin(relative == raw_pb2.ALLIANCE_SELF)
        if gi is None:
            self._target = None
            return [self.call('camera_center_view')]
        # The selection and the order the server gives it share the step.
        return [self.call('select_point', 0, gi), move]


def _first_bin(mask: np.ndarray) -> tuple[int, int] | None:
    """The (x, y) of `mask`'s first bin in row order, or None."""
    ys, xs = np.nonzero(mask)
    return (int(xs[0]), int(ys[0])) if len(xs) else None


class CollectCrates(_Scripted):
    """Sends each GI to the marker nearest it that the other is not after."""

    def reset(self) -> None:
        super().reset()
        self._targets: dict[int, tuple[int, int]] = {}

    def step(self, obs: Any) -> list[actions.FunctionCall]:
        super().step(obs)
        own = _units(obs.observation, raw_pb2.ALLIANCE_SELF)
        markers = _units(obs.observation, raw_pb2.ALLIANCE_NEUTRAL)
        if not len(own) or not len(markers):
            return [_NO_OP()]
        left = {tuple(int(value) for value in cell) for cell in _cells(markers)}
        calls = []
        taken: set[tuple[int, int]] = set()
        for unit in own:
            tag = int(unit[FeatureUnit.tag])
            current = self._targets.get(tag)
            if current in left and current not in taken:
                taken.add(current)
                continue
            free = np.array([cell for cell in left if cell not in taken] or list(left))
            here = np.array([unit[FeatureUnit.cell_x], unit[FeatureUnit.cell_y]])
            target = tuple(int(value) for value in free[_nearest(free, here)])
            self._targets[tag] = target
            taken.add(target)
            calls.append(self.call('Move_pt', [tag], target))
        return calls or [_NO_OP()]


class FocusFire(_Scripted):
    """Each unit attacks the target its Hunt scan prefers among the enemies
    in sight (`pyvera.lib.matchups.focus_fire`, the game's `threat` query),
    so a mixed force splits its fire the way each unit's weapons call for,
    and a unit that cannot hurt any of them is not sent. Without the
    environment's queries, or with no enemy in sight, the army attack-moves:
    toward the enemies seen, else to the nearest cell it has not explored,
    and the game picks its targets. Plays `FindAndDefeatDogs`, `DefeatRhinos`
    and `DefeatConscriptsAndTerrorists`."""

    def reset(self) -> None:
        super().reset()
        self._targets: dict[int, int] = {}
        self._explore: tuple[int, int] | None = None

    def step(self, obs: Any) -> list[actions.FunctionCall]:
        super().step(obs)
        observation = obs.observation
        own = _units(observation, raw_pb2.ALLIANCE_SELF)
        enemies = _units(observation, raw_pb2.ALLIANCE_ENEMY)
        if not len(own):
            return [_NO_OP()]
        if len(enemies) and self.services is not None:
            groups = matchups.focus_fire(self.services.query, _tags(own), _tags(enemies))
            calls = []
            for target, shooters in groups.items():
                changed = [tag for tag in shooters if self._targets.get(tag) != target]
                for tag in changed:
                    self._targets[tag] = target
                if changed:
                    calls.append(self.call('Attack_unit', changed, target))
            self._explore = None
            return calls or [_NO_OP()]
        self._targets.clear()
        if len(enemies):
            goal = tuple(int(value) for value in np.median(_cells(enemies), axis=0))
        else:
            goal = self._unexplored(observation, own)
        if goal is None or goal == self._explore:
            return [_NO_OP()]
        self._explore = goal
        return [self.call('AttackMove_pt', _tags(own), goal)]

    @staticmethod
    def _unexplored(observation: dict[str, Any], own: np.ndarray) -> tuple[int, int] | None:
        origin_x, origin_y = (int(value) for value in observation['cell_frame'][:2])
        rows, columns = np.nonzero(observation['map_visibility'] == 0)
        if not len(rows):
            return None
        cells = np.stack([columns + origin_x, rows + origin_y], axis=1)
        middle = _cells(own).mean(axis=0)
        return tuple(int(value) for value in cells[_nearest(cells, middle)])


class CollectOre(_Scripted):
    """Leaves the miners to harvest on their own (an order to a working miner
    only interrupts it), builds a power plant and a war factory beside the
    construction yard, then two more miners."""

    _BUILDINGS = ('GAPOWR', 'GAWEAP')
    _MINERS = 2

    def reset(self) -> None:
        super().reset()
        self._stage = 0
        self._tries = 0
        self._miners = 0
        self._start_buildings: int | None = None

    def step(self, obs: Any) -> list[actions.FunctionCall]:
        super().step(obs)
        observation = obs.observation
        own = _units(observation, raw_pb2.ALLIANCE_SELF)
        # A finished building waiting to be placed is listed off the map,
        # at cell (0, 0), outside the cell frame.
        origin_x, origin_y = (int(value) for value in observation['cell_frame'][:2])
        buildings = own[(own[:, FeatureUnit.category] == raw_pb2.UNIT_CATEGORY_BUILDING)
                        & (own[:, FeatureUnit.cell_x] >= origin_x)
                        & (own[:, FeatureUnit.cell_y] >= origin_y)]
        if self._start_buildings is None:
            self._start_buildings = len(buildings)
        queue = observation['production_queue']
        busy = queue[queue[:, ProductionQueue.unit_type] != 0]
        if self._stage < len(self._BUILDINGS):
            name = self._BUILDINGS[self._stage]
            if len(buildings) > self._start_buildings + self._stage:
                self._stage, self._tries = self._stage + 1, 0
                return [_NO_OP()]
            if np.any(busy[:, ProductionQueue.ready] != 0):
                site = self._site(observation, buildings, self._tries)
                self._tries += 1
                return [self.call(f'Place_{name}_pt', site)] if site else [_NO_OP()]
            if not len(busy):
                return [self.call(f'Produce_{name}_quick')]
            return [_NO_OP()]
        if self._miners < self._MINERS:
            self._miners += 1
            return [self.call('Produce_CMIN_quick')]
        return [_NO_OP()]

    @staticmethod
    def _site(observation: dict[str, Any], buildings: np.ndarray,
              tries: int) -> tuple[int, int] | None:
        """The `tries`-th clear cell, ore-free and in sight, on the rings 4
        to 8 cells round the first building (the construction yard)."""
        if not len(buildings):
            return None
        origin_x, origin_y = (int(value) for value in observation['cell_frame'][:2])
        centre_x, centre_y = (int(value) for value in _cells(buildings)[0])
        visible = observation['map_visibility']
        blocked = (observation['map_obstructed'] != 0) | (observation['map_ore'] != 0)
        sites = []
        for radius in range(4, 9):
            for dx in range(-radius, radius + 1):
                for dy in range(-radius, radius + 1):
                    if max(abs(dx), abs(dy)) != radius:
                        continue
                    x, y = centre_x + dx, centre_y + dy
                    row, column = y - origin_y, x - origin_x
                    if (0 <= row < visible.shape[0] and 0 <= column < visible.shape[1]
                            and visible[row, column] == 2 and not blocked[row, column]):
                        sites.append((x, y))
        return sites[tries % len(sites)] if sites else None


class BuildGIs(_Scripted):
    """Keeps the barracks training GIs while the money lasts."""

    _QUEUE = 3

    def step(self, obs: Any) -> list[actions.FunctionCall]:
        super().step(obs)
        observation = obs.observation
        queue = observation['production_queue']
        waiting = int(np.sum(queue[:, ProductionQueue.queued])) + int(
            np.count_nonzero(queue[:, ProductionQueue.unit_type]))
        if waiting >= self._QUEUE:
            return [_NO_OP()]
        return [self.call('Produce_E1_quick')]
