"""Raw observations as numpy arrays (`pysc2.lib.features`, RFC 0002 section 22).

`Features` turns one `ResponseObservation` into the dict an agent reads:
fixed-width vectors and `(n, k)` tables whose columns are pinned by the
IntEnums below, all `int64`. A type is its dense `type_id` from the match's
`RequestData` (fixed for its rules hash; 0 is "none", so ids are offset by
1). Variable-length tables have `None` as their first dimension in
`observation_spec`.

Only fields the seat's gate admits reach these arrays: an absent value of
the observation (another house's unit's facing, say) is -1 in its column.

The feature-layer interface (`AgentInterfaceFormat` with
`action_space=FEATURES`) adds `feature_screen`, the screen layers as int32
[plane, y, x] in `SCREEN_FEATURES` order, `feature_minimap`, the seat's radar
picture as int32 [plane, y, x] in `MINIMAP_FEATURES` order (all zero while
its radar is offline), `available_actions`, `camera_position`/`camera_size`,
`control_groups`, `single_select` and `multi_select`. `available_actions` is
a projection of the server's own answers in that observation (the
selection's abilities, the sidebar's cameos, the armed pointer and whether
the radar is online): the server stays the judge of every action, and a
function listed available may still be refused when it is issued.
"""
from __future__ import annotations

import dataclasses
import enum
from typing import Any, Callable, Mapping, NamedTuple, Sequence

import numpy as np

from pyvera.lib import actions as actions_lib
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


# --- The feature-layer interface --------------------------------------------

RAW = 'raw'
FEATURES = 'features'


@dataclasses.dataclass(frozen=True)
class AgentInterfaceFormat:
    """The seat's interface (`pysc2.lib.features.AgentInterfaceFormat`).

    `action_space` RAW plays `RAW_FUNCTIONS` on the raw observation;
    FEATURES plays `FUNCTIONS` on the screen layers. `screen` and `minimap`
    are the layer sizes in pixels (`SpatialCameraSetup`), `viewport` the
    tactical pixels the screen covers (None: the stock 856 x 736),
    `speed_type` the `pathable` layer's. `ensure_available_actions` refuses a
    call whose function the last observation did not list.
    """
    action_space: str = RAW
    screen: tuple[int, int] = (64, 64)
    minimap: tuple[int, int] = (64, 64)
    viewport: tuple[int, int] | None = None
    speed_type: str = ''
    ensure_available_actions: bool = True

    def interface_options(self) -> pb.InterfaceOptions:
        """The join's `InterfaceOptions` for this format."""
        options = pb.InterfaceOptions()
        if self.action_space == FEATURES:
            spatial = options.spatial
            spatial.screen_width, spatial.screen_height = self.screen
            spatial.minimap_width, spatial.minimap_height = self.minimap
            if self.viewport is not None:
                spatial.viewport_width, spatial.viewport_height = self.viewport
            spatial.speed_type = self.speed_type
        return options


class FeatureType(enum.Enum):
    SCALAR = 1
    CATEGORICAL = 2


class Feature(NamedTuple):
    """One plane of `feature_screen`: its index, name, the `SpatialScreenLayers`
    part it comes from ('terrain', or the ground, bridge or air object
    bundle), the field there, its type and its scale (one more than the
    largest value, the categories' count for a categorical plane; 0 where
    only the match knows it)."""
    index: int
    name: str
    layer_set: str
    field: str
    type: FeatureType
    scale: int


# `resources` is `Get_Tiberium_Value`, a type's `Value=` × (density + 1)
# with at most twelve densities (stock ore 25 × 12 = 300), and `radiation`
# a site's level, capped by its type's `RadLevelMax=`: neither rule is on the
# wire, so 65536 caps both scales.
_RESOURCE_CAP = 1 << 16
_TERRAIN = (
    ('height_map', FeatureType.SCALAR, 16),
    ('visibility_map', FeatureType.CATEGORICAL, 3),
    ('land_type', FeatureType.CATEGORICAL, 12),
    ('resources', FeatureType.SCALAR, _RESOURCE_CAP),
    ('overlay', FeatureType.CATEGORICAL, 5),
    ('radiation', FeatureType.SCALAR, _RESOURCE_CAP),
    ('effects', FeatureType.CATEGORICAL, len(raw_pb2.EffectKind.values())),
    ('buildable', FeatureType.CATEGORICAL, 2),
    ('pathable', FeatureType.CATEGORICAL, 2),
    ('placement', FeatureType.CATEGORICAL, 3),
)
# The object bundles' planes; the last three are the ground bundle's only.
# `unit_type`, `player_id` and `unit_hit_points` scales are the match's
# (`screen_features`).
_OBJECTS = (
    ('unit_type', FeatureType.CATEGORICAL, 0),
    ('player_id', FeatureType.CATEGORICAL, 0),
    ('player_relative', FeatureType.CATEGORICAL, 5),
    ('unit_category', FeatureType.CATEGORICAL, 5),
    ('unit_hit_points', FeatureType.SCALAR, 0),
    ('unit_hit_points_ratio', FeatureType.SCALAR, 101),
    ('rank', FeatureType.CATEGORICAL, 4),
    ('timed_state', FeatureType.CATEGORICAL, 4),
    ('selected', FeatureType.CATEGORICAL, 2),
    ('cloaked', FeatureType.CATEGORICAL, 2),
    ('unit_density', FeatureType.SCALAR, 256),
    ('build_progress', FeatureType.SCALAR, 101),
    ('active', FeatureType.CATEGORICAL, 2),
    ('powered', FeatureType.CATEGORICAL, 2),
)
_BUNDLES = (('ground', 'ground_objects', 14), ('bridge', 'bridge_objects', 11),
            ('air', 'air_objects', 11))


def screen_features(unit_types: int = -1, houses: int = -1,
                    max_strength: int = -1) -> tuple[Feature, ...]:
    """The planes of `feature_screen` in order: the ten terrain planes, then
    the ground, bridge-deck and air object planes (`ground_unit_type`, ...).
    The match scales three of them: `unit_types` the type plane
    (`len(ResponseData.unit_types)`), `houses` the owner plane (the match's
    houses, `len(ResponseGameInfo.player_info)`), `max_strength` the health
    plane (the largest `UnitTypeData.strength`); left out, their scale is 0.
    `VeraEnv.screen_features` is the current match's table."""
    match = {'unit_type': unit_types + 1, 'player_id': houses + 1,
             'unit_hit_points': max_strength + 1}
    planes = []
    for name, kind, scale in _TERRAIN:
        planes.append(Feature(len(planes), name, 'terrain', name, kind, scale))
    for prefix, bundle, count in _BUNDLES:
        for name, kind, scale in _OBJECTS[:count]:
            scale = match.get(name, scale)
            planes.append(Feature(len(planes), f'{prefix}_{name}', bundle, name, kind, scale))
    return tuple(planes)


# The planes' order, names and fixed scales; the match's scales are
# `VeraEnv.screen_features` (`screen_features` with its data).
SCREEN_FEATURES = screen_features()


def match_screen_features(data: raw_pb2.ResponseData, houses: int) -> tuple[Feature, ...]:
    """`screen_features` scaled by one match's static data and house count."""
    return screen_features(
        unit_types=len(data.unit_types), houses=houses,
        max_strength=max((unit.strength for unit in data.unit_types), default=0))


# The minimap planes, `SpatialMinimapLayers` in field order: the radar draws
# no object types, so there is no type plane. `player_id`'s scale is the
# match's (`minimap_features`).
_MINIMAP = (
    ('height_map', FeatureType.SCALAR, 16),
    ('visibility_map', FeatureType.CATEGORICAL, 3),
    ('camera', FeatureType.CATEGORICAL, 2),
    ('player_id', FeatureType.CATEGORICAL, 0),
    ('player_relative', FeatureType.CATEGORICAL, 5),
    ('selected', FeatureType.CATEGORICAL, 2),
    ('resources', FeatureType.SCALAR, _RESOURCE_CAP),
    ('alerts', FeatureType.CATEGORICAL, 5),
    ('buildable', FeatureType.CATEGORICAL, 2),
    ('pathable', FeatureType.CATEGORICAL, 2),
)


def minimap_features(houses: int = -1) -> tuple[Feature, ...]:
    """The planes of `feature_minimap` in order. `houses` (the match's
    houses) scales the owner plane; left out, its scale is 0.
    `VeraEnv.minimap_features` is the current match's table."""
    return tuple(Feature(index, name, 'minimap', name, kind,
                         houses + 1 if name == 'player_id' else scale)
                 for index, (name, kind, scale) in enumerate(_MINIMAP))


# The planes' order, names and fixed scales; the match's scales are
# `VeraEnv.minimap_features` (`minimap_features` with its houses).
MINIMAP_FEATURES = minimap_features()


class SelectUnit(enum.IntEnum):
    """Columns of `single_select` and `multi_select`: the seat's selection,
    in its order, from its raw units."""
    unit_type = 0
    alliance = 1
    health = 2
    health_max = 3
    rank = 4
    passenger_count = 5
    build_progress = 6


class ControlGroupColumn(enum.IntEnum):
    """Columns of `control_groups`: one row per slot 0..9, its leading
    member's type and its live member count (`pysc2`'s order: type, count)."""
    leading_type = 0
    count = 1


def feature_observation_spec(screen: tuple[int, int],
                             minimap: tuple[int, int]) -> dict[str, tuple]:
    """The keys the feature-layer interface adds, and their shapes."""
    width, height = screen
    minimap_width, minimap_height = minimap
    return {
        'feature_screen': (len(SCREEN_FEATURES), height, width),
        'feature_minimap': (len(MINIMAP_FEATURES), minimap_height, minimap_width),
        'available_actions': (None,),
        'camera_position': (2,),
        'camera_size': (2,),
        'control_groups': (10, len(ControlGroupColumn)),
        'single_select': (None, len(SelectUnit)),
        'multi_select': (None, len(SelectUnit)),
    }


def _plane(image: raw_pb2.ImageData, height: int, width: int) -> np.ndarray:
    """One screen `ImageData` as int32 [height, width]; zeros when absent."""
    dtype = {8: np.uint8, 32: np.dtype('<u4')}.get(image.bits_per_pixel)
    if dtype is None or len(image.data) != height * width * np.dtype(dtype).itemsize:
        return np.zeros((height, width), dtype=np.int32)
    return np.frombuffer(image.data, dtype=dtype).reshape(height, width).astype(np.int32)


def feature_screen(observation: Any, screen: tuple[int, int]) -> np.ndarray:
    """`Observation.spatial.screen` as int32 [plane, y, x] in `SCREEN_FEATURES`
    order; a plane the observation left out is zeros."""
    width, height = screen
    layers = observation.spatial.screen
    out = np.zeros((len(SCREEN_FEATURES), height, width), dtype=np.int32)
    for feature in SCREEN_FEATURES:
        part = layers if feature.layer_set == 'terrain' else getattr(layers, feature.layer_set)
        out[feature.index] = _plane(getattr(part, feature.field), height, width)
    return out


def feature_minimap(observation: Any, minimap: tuple[int, int]) -> np.ndarray:
    """`Observation.spatial.minimap` as int32 [plane, y, x] in
    `MINIMAP_FEATURES` order; a plane the observation left out is zeros."""
    width, height = minimap
    layers = observation.spatial.minimap
    out = np.zeros((len(MINIMAP_FEATURES), height, width), dtype=np.int32)
    for feature in MINIMAP_FEATURES:
        out[feature.index] = _plane(getattr(layers, feature.field), height, width)
    return out


def available_actions(observation: Any, functions: Sequence[Any]) -> list[int]:
    """The function ids the observation offers, in id order: the general
    block (camera, selection, sidebar, modes, keys: the server answers them
    whatever the state), each generated row the selection's
    `Observation.abilities` lists (`_screen` when it needs a point, `_quick`
    when not), each production row its type's sidebar cameo allows (Build:
    enabled and not at its limit; Hold: building; Cancel and CancelAll:
    building, held, queued or ready; Place: ready), each launch its ready
    superweapon cameo, and the house-wide rows that name no type. The
    minimap forms (`Smart_minimap`, `<Row>_minimap`, `Launch_<Type>_minimap`)
    also need the seat's radar online (`PlayerCommon.radar_online`): an
    offline radar takes no click. Only the server's answers are read: an
    available function may still be refused when it is issued."""
    abilities: dict[int, set[str]] = {}
    for ability in observation.abilities:
        abilities.setdefault(int(ability.command), set()).add(
            'unit_command' if ability.needs_point else 'selection_order')
    # A row whose target may be a point or none (Guard) offers both forms
    # once the selection lists it, whichever form its answer names.
    both = (raw_pb2.ABILITY_TARGET_ANY, raw_pb2.ABILITY_TARGET_CELL_OR_NONE)
    cameos: dict[tuple[str, bool], Any] = {}
    for strip in observation.ui.sidebar.strips:
        for cameo in strip.cameos:
            cameos[(cameo.type, bool(cameo.superweapon))] = cameo
    radar = bool(observation.player_common.radar_online)
    available = []
    for function in functions:
        kind = function.kind
        if kind in _MINIMAP_KINDS and not radar:
            continue
        if isinstance(function, actions_lib.FeatureFunction) and function.id < len(
                actions_lib.GENERAL_FUNCTIONS):
            available.append(function.id)
            continue
        if kind in ('unit_command', 'unit_command_minimap', 'selection_order'):
            forms = abilities.get(function.command, ())
            form = 'unit_command' if kind == 'unit_command_minimap' else kind
            if form in forms or (forms and function.target in both):
                available.append(function.id)
        elif kind == 'house_order' and not function.type:
            available.append(function.id)
        elif kind in ('house_order', 'place', 'launch', 'launch_minimap', 'launch_now'):
            cameo = cameos.get((function.type, kind != 'house_order' and kind != 'place'))
            if cameo is not None and _cameo_allows(function, cameo):
                available.append(function.id)
    return available


# The lowering kinds of the radar's clicks.
_MINIMAP_KINDS = ('smart_minimap', 'unit_command_minimap', 'launch_minimap')


def _cameo_allows(function: Any, cameo: Any) -> bool:
    if function.kind in ('place', 'launch', 'launch_minimap', 'launch_now'):
        return bool(cameo.ready)
    if function.command == 9:  # Produce: Build_<Type>_quick
        return bool(cameo.enabled) and not cameo.at_build_limit
    if function.command == 10:  # Hold
        return bool(cameo.building) and not cameo.held
    # Cancel, CancelAll
    return bool(cameo.building or cameo.held or cameo.queued_count or cameo.ready)


class FeatureLayers:
    """The feature-layer keys of one match's observations."""

    def __init__(self, screen: tuple[int, int], minimap: tuple[int, int],
                 functions: Sequence[Any], type_ids: Mapping[str, int],
                 screen_features: Sequence[Feature],
                 minimap_features: Sequence[Feature]) -> None:
        self.screen = screen
        self.minimap = minimap
        self.functions = functions
        self.type_ids = type_ids
        # The planes with the match's scales.
        self.screen_features = tuple(screen_features)
        self.minimap_features = tuple(minimap_features)

    def transform(self, response: pb.ResponseObservation) -> dict[str, Any]:
        observation = response.observation
        raw = observation.raw_data
        camera = raw.player.camera
        units = {unit.tag: unit for unit in raw.units}
        out: dict[str, Any] = {
            'feature_screen': feature_screen(observation, self.screen),
            'feature_minimap': feature_minimap(observation, self.minimap),
            'available_actions': np.array(
                available_actions(observation, self.functions), dtype=np.int64),
            'camera_position': np.array([camera.x, camera.y], dtype=np.float32),
            'camera_size': np.array([camera.width, camera.height], dtype=np.int64),
        }
        groups = np.zeros((10, len(ControlGroupColumn)), dtype=np.int64)
        for group in raw.control_groups:
            if 0 <= group.index < 10:
                members = [units[tag] for tag in group.unit_tags if tag in units]
                groups[group.index] = [
                    self.type_ids.get(members[0].unit_type, 0) if members else 0, len(members)]
        out['control_groups'] = groups
        selected = [units[tag] for tag in observation.ui.selection.unit_tags if tag in units]
        rows = [[
            self.type_ids.get(unit.unit_type, 0), unit.alliance, _opt(unit, 'health'),
            _opt(unit, 'health_max'), _opt(unit, 'rank'), _opt(unit, 'passenger_count'),
            _opt(unit, 'build_progress')] for unit in selected]
        out['single_select'] = _table(rows if len(rows) == 1 else [], len(SelectUnit))
        out['multi_select'] = _table(rows if len(rows) > 1 else [], len(SelectUnit))
        return out
