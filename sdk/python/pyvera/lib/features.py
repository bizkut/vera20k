"""Raw observations as numpy arrays (`pysc2.lib.features`, RFC 0002 section 22).

`Features` turns one `ResponseObservation` into the dict an agent reads:
fixed-width vectors and `(n, k)` tables whose columns are pinned by the
IntEnums below, all `int64`. A type is its dense `type_id` from the match's
`RequestData` (fixed for its rules hash; 0 is "none", so ids are offset by
1). Variable-length tables have `None` as their first dimension in
`observation_spec`.

Only fields the seat's gate admits reach these arrays: an absent value of
the observation (another house's unit's facing, say) is -1 in its column.
"""
from __future__ import annotations

import enum
from typing import Any, Callable, Mapping

import numpy as np

from vera20k_api import api_pb2 as pb, raw_pb2


class Player(enum.IntEnum):
    """Columns of `player`."""
    player_id = 0
    credits = 1
    power_output = 2
    power_drain = 3
    low_power = 4
    radar_online = 5
    tech_level = 6
    harvesters = 7
    refineries = 8
    idle_harvesters = 9
    idle_factories = 10
    units_lost = 11
    buildings_lost = 12
    built = 13
    units_killed = 14
    buildings_killed = 15


class ScoreCumulative(enum.IntEnum):
    """Columns of `score_cumulative`: `Score`, `score` first."""
    score = 0
    kills = 1
    units_lost = 2
    buildings_lost = 3
    built = 4
    credits = 5
    spent_credits = 6
    army_value = 7
    structure_value = 8
    killed_value_units = 9
    killed_value_structures = 10
    lost_value_units = 11
    lost_value_structures = 12
    damage_dealt = 13
    damage_taken = 14
    power_output = 15
    power_drain = 16
    low_power_frames = 17
    idle_factory_frames = 18
    idle_harvester_frames = 19


class FeatureUnit(enum.IntEnum):
    """Columns of `raw_units`: every unit field the gate admits, by tag."""
    unit_type = 0
    alliance = 1
    owner = 2
    category = 3
    health = 4
    health_max = 5
    health_percent = 6
    x = 7  # leptons
    y = 8
    z = 9
    cell_x = 10
    cell_y = 11
    facing = 12
    rank = 13
    mission = 14
    weapon_ready = 15
    ammo = 16
    cloaked = 17
    moving = 18
    deployed = 19
    under_construction = 20
    build_progress = 21
    passenger_count = 22
    transport = 23
    weapon_cooldown_frames = 24
    storage = 25
    tag = 26


class Effect(enum.IntEnum):
    """Columns of `raw_effects`."""
    kind = 0
    owner = 1
    alliance = 2
    center_x = 3
    center_y = 4
    radius_cells = 5
    frames_left = 6


class ProductionQueue(enum.IntEnum):
    """Columns of `production_queue`: one row per factory kind in
    production (`PlayerRaw.production`): the item being built, its progress,
    and how many more wait behind it."""
    unit_type = 0
    progress_percent = 1
    queued = 2
    held = 3
    ready = 4


class UnitCounts(enum.IntEnum):
    unit_type = 0
    count = 1


class Alert(enum.IntEnum):
    kind = 0
    cell_x = 1
    cell_y = 2


class ActionResult(enum.IntEnum):
    action_id = 0
    result = 1
    command = 2


_FIXED = {
    'game_loop': (1,),
    # The cell frame every cell column is in (`StartRaw.origin`, `grid_size`):
    # origin x, origin y, width, height.
    'cell_frame': (4,),
    'player': (len(Player),),
    'score_cumulative': (len(ScoreCumulative),),
}
# `map_*` keys: the `MapState` layers, each an int64 [height, width] grid of
# the cell frame, row y - origin y, column x - origin x.
_LAYERS = {
    'map_visibility': 'visibility',
    'map_ore': 'ore',
    'map_obstructed': 'obstructed',
}

_TABLES = {
    'raw_units': len(FeatureUnit),
    'raw_effects': len(Effect),
    'production_queue': len(ProductionQueue),
    'unit_counts': len(UnitCounts),
    'alerts': len(Alert),
    'action_result': len(ActionResult),
}


def observation_spec() -> dict[str, tuple]:
    """Each key and its shape; `None` is a variable dimension."""
    spec: dict[str, tuple] = dict(_FIXED)
    spec.update({key: (None, width) for key, width in _TABLES.items()})
    spec['last_actions'] = (None,)
    # The seat's map (`MapState`), [y, x] from the cell frame's origin.
    spec.update({key: (None, None) for key in _LAYERS})
    return spec


def _opt(message: Any, field: str) -> int:
    """An optional scalar of `message`, or -1 when absent."""
    if message.HasField(field):
        return int(getattr(message, field))
    return -1


class Features:
    """Converts observations of one match: built from its `RequestData`
    (`type_ids` from `unit_types`), its `StartRaw` and the seat's player id."""

    def __init__(self, data: raw_pb2.ResponseData, start_raw: raw_pb2.StartRaw,
                 player_id: int, action_ids: Mapping[int, int] | None = None) -> None:
        self.type_ids = {unit.name: unit.type_id + 1 for unit in data.unit_types}
        self.player_id = player_id
        self.cell_frame = np.array(
            [start_raw.origin.x, start_raw.origin.y,
             start_raw.grid_size.x, start_raw.grid_size.y], dtype=np.int64)
        # ExecutedAction ids the environment issued, to the function id each
        # carried, for `last_actions`.
        self.action_ids = action_ids if action_ids is not None else {}

    def _type(self, name: str) -> int:
        return self.type_ids.get(name, 0)

    def transform_obs(self, response: pb.ResponseObservation) -> dict[str, Any]:
        observation = response.observation
        raw = observation.raw_data
        common = observation.player_common
        player_raw = raw.player
        out: dict[str, Any] = {
            'game_loop': np.array([observation.game_loop], dtype=np.int64),
            'cell_frame': self.cell_frame.copy()}

        out['player'] = np.array([
            common.player_id, common.credits, common.power_output, common.power_drain,
            int(common.low_power), int(common.radar_online), common.tech_level,
            player_raw.harvesters, player_raw.refineries, player_raw.idle_harvesters,
            player_raw.idle_factories, common.units_lost, common.buildings_lost,
            common.built, common.units_killed, common.buildings_killed,
        ], dtype=np.int64)

        score = observation.score
        out['score_cumulative'] = np.array(
            [getattr(score, column.name) for column in ScoreCumulative], dtype=np.int64)

        rows = []
        for unit in raw.units:
            rows.append([
                self._type(unit.unit_type), unit.alliance, unit.owner, unit.category,
                _opt(unit, 'health'), _opt(unit, 'health_max'), _opt(unit, 'health_percent'),
                unit.pos.x, unit.pos.y, unit.pos.z, unit.cell.x, unit.cell.y,
                _opt(unit, 'facing'), _opt(unit, 'rank'), _opt(unit, 'mission'),
                _opt(unit, 'weapon_ready'), _opt(unit, 'ammo'), _opt(unit, 'cloaked'),
                _opt(unit, 'moving'), _opt(unit, 'deployed'), _opt(unit, 'under_construction'),
                _opt(unit, 'build_progress'), _opt(unit, 'passenger_count'),
                _opt(unit, 'transport'), _opt(unit, 'weapon_cooldown_frames'),
                _opt(unit, 'storage'), unit.tag,
            ])
        out['raw_units'] = _table(rows, len(FeatureUnit))

        out['raw_effects'] = _table([
            [effect.kind, _opt(effect, 'owner'), effect.alliance,
             effect.center.x if effect.HasField('center') else -1,
             effect.center.y if effect.HasField('center') else -1,
             effect.radius_cells, _opt(effect, 'frames_left')]
            for effect in raw.effects], len(Effect))

        queue = [
            [self._type(production.type), production.progress_percent,
             len(production.queued), int(production.held), int(production.ready)]
            for production in player_raw.production]
        out['production_queue'] = _table(queue, len(ProductionQueue))

        out['unit_counts'] = _table(
            [[self._type(count.type), count.count] for count in player_raw.type_counts],
            len(UnitCounts))
        out['alerts'] = _table([
            [alert.kind, alert.cell.x if alert.HasField('cell') else -1,
             alert.cell.y if alert.HasField('cell') else -1]
            for alert in raw.alerts], len(Alert))
        out['action_result'] = _table(
            [[error.action_id, error.result, error.command] for error in response.action_errors],
            len(ActionResult))
        out['last_actions'] = np.array(
            [self.action_ids.get(action.action_id, -1) for action in response.actions],
            dtype=np.int64)
        height, width = int(self.cell_frame[3]), int(self.cell_frame[2])
        for key, field in _LAYERS.items():
            out[key] = _grid(getattr(raw.map_state, field), height, width)
        out['_response_observation'] = _Thunk(response)
        return out


class _Thunk:
    """`obs['_response_observation']()`: the observation's message, as
    `pysc2`'s `send_observation_proto` gives it."""

    def __init__(self, response: pb.ResponseObservation) -> None:
        self._response = response

    def __call__(self) -> pb.ResponseObservation:
        return self._response


def _grid(image: raw_pb2.ImageData, height: int, width: int) -> np.ndarray:
    """An `ImageData` of the cell frame as int64 [height, width]; zeros
    when the observation left it out."""
    dtype = {8: np.uint8, 32: np.dtype('<u4')}.get(image.bits_per_pixel)
    if dtype is None or len(image.data) != height * width * np.dtype(dtype).itemsize:
        return np.zeros((height, width), dtype=np.int64)
    return np.frombuffer(image.data, dtype=dtype).reshape(height, width).astype(np.int64)


def _table(rows: list[list[int]], width: int) -> np.ndarray:
    if not rows:
        return np.zeros((0, width), dtype=np.int64)
    return np.array(rows, dtype=np.int64)


ObservationTransform = Callable[[pb.ResponseObservation], dict[str, Any]]
