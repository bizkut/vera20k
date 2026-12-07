"""Actions as functions with typed arguments (`pysc2.lib.actions`, RFC 0002
section 22): the raw functions (`RAW_FUNCTIONS`) and the feature-layer
functions (`FUNCTIONS`).

Raw functions.

The game's command table is the server's: `RequestData.abilities` lists every
(row, value) the match's rules admit, with fixed ids for its rules hash.
`raw_functions` turns that list into functions: `no_op`, then for each
ability one function per target form it takes, named as `pysc2` names them
(`Move_pt`, `Attack_unit`, `Stop_quick`, `Produce_GAPOWR_quick`,
`Place_GAPOWR_pt`, ...). A function's arguments are its ability's: the
seat's `unit_tags` when the row takes units, then a `world` cell or a
`target_unit_tag`. `FunctionCall`s turn into `ActionRawOrder`s with
`to_order`.

Feature-layer functions. `feature_functions` builds the screen interface's
table: a general block whose ids are pinned (`GENERAL_FUNCTIONS`: camera,
selection, the sidebar, the input modes and keys, the minimap's order click
`Smart_minimap`), then a block generated from the same
`RequestData.abilities`, in ability order: each order row the seat's units
take as `<Row>_screen` (`ActionUnitCommand` at a screen point),
`<Row>_minimap` (the same at a minimap point, the radar's pick, for a row
whose target takes a cell) and `<Row>_quick` (the row for the seat's
selection), each production row as `Build_<Type>_quick`, `Hold_<Type>_quick`,
`Cancel_<Type>_quick`, `CancelAll_<Type>_quick`, and `Place_<Type>_screen` /
`Launch_<Type>_screen` through the type's sidebar cameo, with
`Launch_<Type>_minimap` for a superweapon the radar launches
(`SuperWeaponData.radar_launch`). There is no `Place_<Type>_minimap`: the
cameo press that arms a building clears the selection, and with nothing
selected and no superweapon armed the radar answers no action (its press
only recentres the view). The generated ids hold for the rules hash
the abilities came from (`ResponseData.rules_hash`): `Functions.rules_hash`
carries it, and a client checks it against the match's before reusing ids.
`to_actions` lowers a `FunctionCall` to the wire actions of one batch, with
what it needs from the last observation (`LoweringContext`).
"""
from __future__ import annotations

from typing import Any, Callable, Iterable, Iterator, Mapping, NamedTuple, Sequence

from vera20k_api import raw_pb2

# The argument kinds a raw function takes.
UNIT_TAGS = 'unit_tags'  # a list of the seat's unit tags
WORLD = 'world'  # a cell, (x, y)
TARGET_UNIT_TAG = 'target_unit_tag'  # one unit tag


class Function(NamedTuple):
    """One raw function: an ability with one target form."""
    id: int
    name: str
    ability_id: int  # -1 for no_op
    command: int
    type: str  # the row's rules-ID value, or ''
    factory_kind: int
    args: tuple[str, ...]

    def __call__(self, *arguments: Any) -> 'FunctionCall':
        return FunctionCall(self.id, list(arguments))


class FunctionCall(NamedTuple):
    """A function by id and its arguments, in the function's order."""
    function: int
    arguments: list[Any]


class Functions(Sequence[Any]):
    """Functions by id (`functions[3]`) and by name (`functions.Move_pt`).
    `rules_hash` is the rules hash a generated block was built for (0 for
    none); `argument_sizes` the sizes of the arguments that are not points
    (`ARGUMENT_SIZES`, or the match's), and `point_sizes` the points' layer
    sizes `(width, height)` when the table was built for an interface."""

    def __init__(self, functions: Iterable[Any], rules_hash: int = 0,
                 argument_sizes: Mapping[str, int] | None = None,
                 point_sizes: Mapping[str, tuple[int, int]] | None = None) -> None:
        self._list = list(functions)
        self._by_name = {function.name: function for function in self._list}
        self.rules_hash = rules_hash
        self.argument_sizes = dict(ARGUMENT_SIZES if argument_sizes is None else argument_sizes)
        self.point_sizes = dict(point_sizes or {})
        if len(self._by_name) != len(self._list):
            raise ValueError('two functions share a name')
        if any(function.id != index for index, function in enumerate(self._list)):
            raise ValueError('function ids are not their positions')

    def __getattr__(self, name: str) -> Function:
        try:
            return self.__dict__['_by_name'][name]
        except KeyError:
            raise AttributeError(name) from None

    def __getitem__(self, key: int | str) -> Any:  # type: ignore[override]
        if isinstance(key, str):
            return self._by_name[key]
        return self._list[key]

    def __len__(self) -> int:
        return len(self._list)

    def __iter__(self) -> Iterator[Any]:
        return iter(self._list)

    def __contains__(self, key: object) -> bool:
        if isinstance(key, str):
            return key in self._by_name
        return isinstance(key, int) and 0 <= key < len(self._list)

    def sizes(self) -> dict[str, tuple[int, ...]]:
        """Each argument type's sizes, `argument_sizes(screen, minimap)` for
        the interface the table was built for."""
        if not self.point_sizes:
            raise ValueError('the table was built for no interface: its points have no size')
        return argument_sizes(self.point_sizes[SCREEN], self.point_sizes[MINIMAP],
                              self.argument_sizes)


NO_OP = Function(0, 'no_op', -1, 0, '', 0, ())

_FORMS = {
    raw_pb2.ABILITY_TARGET_NONE: (('quick', ()),),
    raw_pb2.ABILITY_TARGET_CELL: (('pt', (WORLD,)),),
    raw_pb2.ABILITY_TARGET_UNIT: (('unit', (TARGET_UNIT_TAG,)),),
    raw_pb2.ABILITY_TARGET_CELL_OR_UNIT: (('pt', (WORLD,)), ('unit', (TARGET_UNIT_TAG,))),
    raw_pb2.ABILITY_TARGET_CELL_OR_NONE: (('quick', ()), ('pt', (WORLD,))),
    raw_pb2.ABILITY_TARGET_ANY: (
        ('quick', ()), ('pt', (WORLD,)), ('unit', (TARGET_UNIT_TAG,))),
}


def raw_functions(abilities: Iterable[raw_pb2.Ability]) -> Functions:
    """`no_op` and one function per ability and target form, ids in ability
    order: fixed for the rules hash the abilities came from."""
    functions = [NO_OP]
    for ability in abilities:
        # Rows whose value is a number name one ability per number.
        stem = ability.name
        if not ability.type and ability.factory_kind and stem in ('TakeProduct', 'CycleProducer'):
            stem = f'{stem}_{ability.factory_kind}'
        for suffix, target_args in _FORMS.get(ability.target, ()):
            args = ((UNIT_TAGS,) if ability.takes_units else ()) + target_args
            functions.append(Function(
                id=len(functions), name=f'{stem}_{suffix}', ability_id=ability.ability_id,
                command=ability.command, type=ability.type,
                factory_kind=ability.factory_kind, args=args))
    return Functions(functions)


def to_order(functions: Functions, call: FunctionCall) -> raw_pb2.ActionRawOrder | None:
    """The `ActionRawOrder` for `call`, or None for `no_op`.

    Raises ValueError when the call does not fit its function: an unknown
    id, or the wrong number or kind of arguments.
    """
    try:
        function = functions[call.function]
    except (IndexError, KeyError):
        raise ValueError(f'no raw function {call.function!r}') from None
    if function.ability_id < 0:
        return None
    if len(call.arguments) != len(function.args):
        raise ValueError(
            f'{function.name} takes {function.args}, got {len(call.arguments)} arguments')
    order = raw_pb2.ActionRawOrder(command=function.command)
    if function.type:
        order.type = function.type
    elif function.factory_kind or function.command in (27, 28, 31):
        order.factory_kind = function.factory_kind
    for kind, value in zip(function.args, call.arguments):
        if kind == UNIT_TAGS:
            order.unit_tags.extend(int(tag) for tag in value)
        elif kind == WORLD:
            x, y = value
            order.cell.x, order.cell.y = int(x), int(y)
        else:
            order.unit_tag = int(value)
    return order


# --- Feature-layer functions ------------------------------------------------

# The argument types of the feature-layer functions, by name, in the order a
# function lists them. A point is `(x, y)` in the layer's pixels; the others
# are one integer below their size.
SCREEN = 'screen'  # a screen point
MINIMAP = 'minimap'  # a minimap point
SCREEN2 = 'screen2'  # the second corner of a rectangle or line
SELECT_POINT_ACT = 'select_point_act'  # select, toggle, all of type on screen, on the map
SELECT_ADD = 'select_add'  # 0 replace, 1 add
CONTROL_GROUP_ACT = 'control_group_act'  # recall, set, append, recall and add, centre
CONTROL_GROUP_ID = 'control_group_id'  # 0..9
SIDEBAR_TAB = 'sidebar_tab'  # building, defense, infantry, vehicle
CAMEO_ID = 'cameo_id'  # a cameo of the tab's strip, in the game's order
SIDEBAR_SCROLL = 'sidebar_scroll'  # 0 up a row, 1 down a row
TOGGLE_MODE = 'toggle_mode'  # repair, sell, on-line, planning, beacon
CAMERA_SLOT = 'camera_slot'  # View1..4
SCROLL_DIRECTION = 'scroll_direction'  # up, down, left, right
UI_ON = 'ui_on'  # 0 off (released), 1 on (held)
FORMATION_BLOCK = 'formation_block'  # 0 a line, 1 a block
PLAYER_ID = 'player_id'  # a house's player id

_SELECT_POINT_MODES = (
    raw_pb2.ActionSelectPoint.MODE_SELECT, raw_pb2.ActionSelectPoint.MODE_TOGGLE,
    raw_pb2.ActionSelectPoint.MODE_ALL_TYPE_SCREEN, raw_pb2.ActionSelectPoint.MODE_ALL_TYPE_MAP)
_CONTROL_GROUP_KINDS = (
    raw_pb2.ActionSelection.KIND_GROUP_RECALL, raw_pb2.ActionSelection.KIND_GROUP_ASSIGN,
    raw_pb2.ActionSelection.KIND_GROUP_ADD, raw_pb2.ActionSelection.KIND_GROUP_RECALL_ADDITIVE,
    raw_pb2.ActionSelection.KIND_GROUP_CENTER)
_TABS = (raw_pb2.SIDEBAR_TAB_BUILDING, raw_pb2.SIDEBAR_TAB_DEFENSE,
         raw_pb2.SIDEBAR_TAB_INFANTRY, raw_pb2.SIDEBAR_TAB_VEHICLE)
_SCROLLS = ((0, -1), (0, 1), (-1, 0), (1, 0))  # up, down, left, right

# Sizes of the arguments that are not points: the lowering tables' and the
# wire enums' own lengths, and for the match-sized two the engine's bounds.
# A house index is one byte (the vision's cloak-by-house index, the screen's
# 8-bit owner plane); a native strip refuses an entry only past 75 records
# (`StripClass` +0x58, `SidebarClass::AddCameo 0x006A6300`, the core's
# `strip_rejects_entry`), so it holds 76, a limit Ares lifts. A match's
# table (`feature_functions(houses=, cameos=)`) sizes both from the match.
HOUSE_INDEX_LIMIT = 256
STRIP_RECORDS = 76
ARGUMENT_SIZES = {
    SELECT_POINT_ACT: len(_SELECT_POINT_MODES),
    SELECT_ADD: 2,
    CONTROL_GROUP_ACT: len(_CONTROL_GROUP_KINDS),
    CONTROL_GROUP_ID: 10,
    SIDEBAR_TAB: len(_TABS),
    CAMEO_ID: STRIP_RECORDS,
    SIDEBAR_SCROLL: 2,
    # Every `ActionToggleMode.Mode` but UNSPECIFIED, from 0.
    TOGGLE_MODE: len(raw_pb2.ActionToggleMode.Mode.values()) - 1,
    CAMERA_SLOT: 4,
    SCROLL_DIRECTION: len(_SCROLLS),
    UI_ON: 2,
    FORMATION_BLOCK: 2,
    PLAYER_ID: HOUSE_INDEX_LIMIT,
}
POINT_ARGUMENTS = (SCREEN, MINIMAP, SCREEN2)

# A `camera_scroll` moves the view this many world pixels.
CAMERA_SCROLL_PIXELS = 240


def argument_sizes(screen: tuple[int, int], minimap: tuple[int, int],
                   sizes: Mapping[str, int] = ARGUMENT_SIZES) -> dict[str, tuple[int, ...]]:
    """Each argument type's sizes: `(width, height)` for a point, `(n,)` for
    the others (`sizes`, a table's `Functions.argument_sizes`), for the
    seat's layer sizes."""
    spec: dict[str, tuple[int, ...]] = {
        SCREEN: tuple(screen), SCREEN2: tuple(screen), MINIMAP: tuple(minimap)}
    spec.update({name: (size,) for name, size in sizes.items()})
    return spec


class FeatureFunction(NamedTuple):
    """One feature-layer function: how it lowers (`kind`) and its typed
    arguments. Generated functions carry their order-table row."""
    id: int
    name: str
    kind: str
    args: tuple[str, ...]
    command: int = 0
    type: str = ''
    factory_kind: int = 0
    value: int = 0
    # The ability's `AbilityTarget` for a generated function, 0 otherwise.
    target: int = 0

    def __call__(self, *arguments: Any) -> FunctionCall:
        return FunctionCall(self.id, list(arguments))


def _general(rows: Sequence[tuple[str, str, tuple[str, ...], int]]) -> tuple[FeatureFunction, ...]:
    return tuple(FeatureFunction(index, name, kind, args, value=value)
                 for index, (name, kind, args, value) in enumerate(rows))


# The general block, ids pinned (a golden test holds them).
GENERAL_FUNCTIONS = _general((
    ('no_op', 'no_op', (), 0),
    ('move_camera', 'camera_minimap', (MINIMAP,), 0),
    ('move_camera_screen', 'camera_screen', (SCREEN,), 0),
    ('select_point', 'select_point', (SELECT_POINT_ACT, SCREEN), 0),
    ('select_rect', 'select_rect', (SELECT_ADD, SCREEN, SCREEN2), 0),
    ('select_control_group', 'control_group', (CONTROL_GROUP_ACT, CONTROL_GROUP_ID), 0),
    ('select_type', 'selection', (), raw_pb2.ActionSelection.KIND_TYPE),
    ('select_combatants', 'selection', (), raw_pb2.ActionSelection.KIND_COMBATANTS),
    ('select_next', 'selection', (), raw_pb2.ActionSelection.KIND_NEXT),
    ('select_previous', 'selection', (), raw_pb2.ActionSelection.KIND_PREVIOUS),
    ('select_health', 'selection', (), raw_pb2.ActionSelection.KIND_HEALTH),
    ('select_veterancy', 'selection', (), raw_pb2.ActionSelection.KIND_VETERANCY),
    ('Smart_screen', 'smart', (SCREEN,), 0),
    ('formation_line', 'formation_line', (FORMATION_BLOCK, SCREEN, SCREEN2), 0),
    ('sidebar_tab', 'sidebar_tab', (SIDEBAR_TAB,), 0),
    ('sidebar_scroll', 'sidebar_scroll', (SIDEBAR_SCROLL,), 0),
    ('cameo_click', 'cameo', (SIDEBAR_TAB, CAMEO_ID), raw_pb2.CAMEO_BUTTON_LEFT),
    ('cameo_cancel', 'cameo', (SIDEBAR_TAB, CAMEO_ID), raw_pb2.CAMEO_BUTTON_RIGHT),
    ('toggle_mode', 'toggle_mode', (TOGGLE_MODE,), 0),
    ('camera_center_base', 'camera_key', (), raw_pb2.ActionCamera.KIND_CENTER_BASE),
    ('camera_center_view', 'camera_key', (), raw_pb2.ActionCamera.KIND_CENTER_VIEW),
    ('camera_bookmark_set', 'camera_key', (CAMERA_SLOT,), raw_pb2.ActionCamera.KIND_BOOKMARK_SET),
    ('camera_bookmark_recall', 'camera_key', (CAMERA_SLOT,),
     raw_pb2.ActionCamera.KIND_BOOKMARK_RECALL),
    ('camera_radar_event', 'camera_key', (), raw_pb2.ActionCamera.KIND_RADAR_EVENT),
    ('camera_follow', 'camera_key', (), raw_pb2.ActionCamera.KIND_FOLLOW),
    ('camera_scroll', 'camera_scroll', (SCROLL_DIRECTION,), raw_pb2.ActionCamera.KIND_SCROLL),
    ('ui_formation_line', 'ui_mode', (UI_ON,), raw_pb2.ActionUiMode.MODE_FORMATION_LINE),
    ('ui_formation_lock', 'ui_mode', (UI_ON,), raw_pb2.ActionUiMode.MODE_FORMATION_LOCK),
    ('ui_ferry', 'ui_mode', (UI_ON,), raw_pb2.ActionUiMode.MODE_FERRY),
    ('ui_ferry_waypoint', 'ui_mode', (UI_ON,), raw_pb2.ActionUiMode.MODE_FERRY_WAYPOINT),
    ('ui_guard_zone', 'ui_mode', (UI_ON,), raw_pb2.ActionUiMode.MODE_GUARD_ZONE),
    ('ui_guard_support', 'ui_mode', (UI_ON,), raw_pb2.ActionUiMode.MODE_GUARD_SUPPORT),
    ('right_click', 'right_click', (), 0),
    ('delete_marked', 'delete_marked', (), 0),
    ('auto_load', 'auto_load', (), 0),
    ('cheer', 'cheer', (), 0),
    ('diplomacy', 'diplomacy', (PLAYER_ID,), 0),
    # The radar's order click at a minimap point (protocol 0.28).
    ('Smart_minimap', 'smart_minimap', (MINIMAP,), 0),
))

# Order-table rows by number (RFC 0001 appendix 8.3) the lowering names.
_ROW_PRODUCE = 9
_ROW_PLACE = 12
_ROW_LAUNCH = 19
_ROWS_BY_VALUE = (27, 28, 31)

# The generated forms of an order row the seat's units take, by its target:
# `_quick` without a point, `_screen` at the screen's pick, `_minimap` at the
# radar's pick for a row whose target takes a cell.
_UNIT_FORMS = {
    raw_pb2.ABILITY_TARGET_NONE: ('quick',),
    raw_pb2.ABILITY_TARGET_CELL: ('screen', 'minimap'),
    raw_pb2.ABILITY_TARGET_UNIT: ('screen',),
    raw_pb2.ABILITY_TARGET_CELL_OR_UNIT: ('screen', 'minimap'),
    raw_pb2.ABILITY_TARGET_CELL_OR_NONE: ('quick', 'screen', 'minimap'),
    raw_pb2.ABILITY_TARGET_ANY: ('quick', 'screen', 'minimap'),
}


def feature_functions(abilities: Iterable[raw_pb2.Ability], rules_hash: int,
                      fires_on_press: Iterable[str] = (), houses: int | None = None,
                      cameos: int | None = None, screen: tuple[int, int] | None = None,
                      minimap: tuple[int, int] | None = None,
                      radar_launch: Iterable[str] = ()) -> Functions:
    """`GENERAL_FUNCTIONS`, then the functions generated from `abilities`
    (`RequestData.abilities` of the match whose rules hash is `rules_hash`),
    in ability order. A row that takes a cell but no units and is neither a
    placement nor a launch (the wall sale) has no screen function: the Sell
    mode's click is its screen input. A superweapon in `fires_on_press`
    (`SuperWeaponData.fires_on_press`: its cameo's press fires it) is
    `Launch_<Type>_quick`, the press alone; the others are
    `Launch_<Type>_screen`, and those in `radar_launch`
    (`SuperWeaponData.radar_launch`) `Launch_<Type>_minimap` too. `houses`
    (the match's house count) and `cameos` (the most cameos a strip can
    hold: its buildable types and superweapons) size the `player_id` and
    `cameo_id` arguments in place of the engine bounds; `screen` and
    `minimap` (the interface's layer sizes) size the points
    (`Functions.sizes`)."""
    functions = list(GENERAL_FUNCTIONS)
    immediate = set(fires_on_press)
    on_radar = set(radar_launch)

    def add(name: str, kind: str, args: tuple[str, ...], ability: raw_pb2.Ability) -> None:
        functions.append(FeatureFunction(
            id=len(functions), name=name, kind=kind, args=args, command=ability.command,
            type=ability.type, factory_kind=ability.factory_kind, target=ability.target))

    for ability in abilities:
        if ability.takes_units:
            if ability.type:
                continue  # a typed row the seat's units take is raw-only
            for form in _UNIT_FORMS.get(ability.target, ()):
                if form == 'quick':
                    add(f'{ability.name}_quick', 'selection_order', (), ability)
                elif form == 'screen':
                    add(f'{ability.name}_screen', 'unit_command', (SCREEN,), ability)
                else:
                    add(f'{ability.name}_minimap', 'unit_command_minimap', (MINIMAP,), ability)
        elif ability.type:
            stem = ability.name
            if ability.command == _ROW_PLACE:
                add(f'{stem}_screen', 'place', (SCREEN,), ability)
            elif ability.command == _ROW_LAUNCH and ability.type in immediate:
                add(f'{stem}_quick', 'launch_now', (), ability)
            elif ability.command == _ROW_LAUNCH:
                add(f'{stem}_screen', 'launch', (SCREEN,), ability)
                if ability.type in on_radar:
                    add(f'{stem}_minimap', 'launch_minimap', (MINIMAP,), ability)
            elif ability.target == raw_pb2.ABILITY_TARGET_NONE:
                if ability.command == _ROW_PRODUCE:
                    stem = 'Build_' + ability.type
                add(f'{stem}_quick', 'house_order', (), ability)
        elif ability.target == raw_pb2.ABILITY_TARGET_NONE:
            stem = ability.name
            if ability.command in (27, 31):
                stem = f'{stem}_{ability.factory_kind}'
            add(f'{stem}_quick', 'house_order', (), ability)
    sizes = dict(ARGUMENT_SIZES)
    if houses is not None:
        sizes[PLAYER_ID] = houses
    if cameos is not None:
        sizes[CAMEO_ID] = cameos
    points = {SCREEN: tuple(screen), SCREEN2: tuple(screen),
              MINIMAP: tuple(minimap)} if screen and minimap else None
    return Functions(functions, rules_hash, sizes, points)


def match_houses(game_info: Any) -> int:
    """The match's house count: its player ids are the house indices
    (`ResponseGameInfo.player_info`)."""
    return max((player.player_id for player in game_info.player_info), default=-1) + 1


def match_feature_functions(data: raw_pb2.ResponseData, game_info: Any,
                            screen: tuple[int, int] | None = None,
                            minimap: tuple[int, int] | None = None) -> Functions:
    """`feature_functions` for one match: its abilities, rules hash and
    superweapons (`data`, with `abilities`, `unit_types` and
    `superweapons`), its houses (`game_info`) and the interface's layers."""
    return feature_functions(
        data.abilities, data.rules_hash,
        [weapon.name for weapon in data.superweapons if weapon.fires_on_press],
        houses=match_houses(game_info), cameos=len(data.unit_types) + len(data.superweapons),
        screen=screen, minimap=minimap,
        radar_launch=[weapon.name for weapon in data.superweapons if weapon.radar_launch])


class LoweringContext(NamedTuple):
    """What lowering reads from the seat's last observation: its camera
    revision, its selection (`ObservationUI.selection`), its sidebar strips
    and its armed pointer."""
    camera_revision: int = 0
    selection: tuple[int, ...] = ()
    strips: tuple[tuple[int, tuple[Any, ...]], ...] = ()  # (tab, cameos)
    placement_type: str = ''
    super_weapon_type: str = ''

    @classmethod
    def from_observation(cls, observation: Any) -> 'LoweringContext':
        """The context of one `Observation`."""
        camera = observation.raw_data.player.camera
        ui = observation.ui
        return cls(
            camera_revision=int(camera.revision),
            selection=tuple(int(tag) for tag in ui.selection.unit_tags),
            strips=tuple((int(strip.tab), tuple(strip.cameos)) for strip in ui.sidebar.strips),
            placement_type=ui.targeting.placement_type,
            super_weapon_type=ui.targeting.super_weapon_type)

    def cameo(self, type_name: str, superweapon: bool) -> tuple[int, int] | None:
        """The (tab, index) of the cameo of `type_name`, or None."""
        for tab, cameos in self.strips:
            for index, cameo in enumerate(cameos):
                if cameo.type == type_name and bool(cameo.superweapon) == superweapon:
                    return tab, index
        return None

    def cameo_at(self, tab: int, index: int) -> Any | None:
        """The cameo at `index` of the `tab` strip (`SidebarTab`), or None."""
        for strip_tab, cameos in self.strips:
            if strip_tab == tab and 0 <= index < len(cameos):
                return cameos[index]
        return None


# What a call does to the state its lowering reads from the last
# observation, and which of that state its own lowering reads: the seat's
# selection (a `_quick` order's tags), its armed pointer (whether a placement
# or launch presses its cameo first) and its camera (the revision a spatial
# action is stamped with). One table, by lowering kind. A step's calls share
# the observation the step starts from, so a call that reads what an earlier
# call of the step changes cannot be lowered (`check_step`).
SELECTION = 'selection'
POINTER = 'pointer'
CAMERA = 'camera'
STATE_EFFECTS: dict[str, tuple[frozenset[str], frozenset[str]]] = {
    # kind: (what it changes, what its lowering reads)
    'no_op': (frozenset(), frozenset()),
    'camera_minimap': (frozenset({CAMERA}), frozenset()),
    'camera_screen': (frozenset({CAMERA}), frozenset({CAMERA})),
    'select_point': (frozenset({SELECTION}), frozenset({CAMERA})),
    'select_rect': (frozenset({SELECTION}), frozenset({CAMERA})),
    # Recall and centre; `control_group_changes` names the acts.
    'control_group': (frozenset({SELECTION, CAMERA}), frozenset()),
    'selection': (frozenset({SELECTION}), frozenset()),
    # A release may select, place the armed building or fire the Super.
    'smart': (frozenset({SELECTION, POINTER}), frozenset({CAMERA})),
    'formation_line': (frozenset({SELECTION, POINTER}), frozenset({CAMERA})),
    'sidebar_tab': (frozenset(), frozenset()),
    'sidebar_scroll': (frozenset(), frozenset()),
    # A left press on a ready building arms it and clears the selection.
    'cameo': (frozenset({SELECTION, POINTER}), frozenset()),
    # Entering Repair, Sell or on-line unselects; any mode drops the pointer.
    'toggle_mode': (frozenset({SELECTION, POINTER}), frozenset()),
    'camera_key': (frozenset({CAMERA}), frozenset()),
    'camera_scroll': (frozenset({CAMERA}), frozenset()),
    'ui_mode': (frozenset(), frozenset()),
    # The last rung: Unselect_All when nothing is armed.
    'right_click': (frozenset({SELECTION, POINTER}), frozenset()),
    'delete_marked': (frozenset(), frozenset()),
    'auto_load': (frozenset(), frozenset()),
    'cheer': (frozenset(), frozenset()),
    'diplomacy': (frozenset(), frozenset()),
    'unit_command': (frozenset(), frozenset({CAMERA})),
    'selection_order': (frozenset(), frozenset({SELECTION})),
    'house_order': (frozenset(), frozenset()),
    'place': (frozenset({SELECTION, POINTER}), frozenset({POINTER, CAMERA})),
    'launch': (frozenset({SELECTION, POINTER}), frozenset({POINTER, CAMERA})),
    # A press that fires at once arms no pointer and keeps the selection
    # (`SuperWeaponClick::Launch` adds only the launch command).
    'launch_now': (frozenset(), frozenset()),
    # The minimap forms read no camera: a minimap point is the radar's,
    # whatever the view. The radar's order click never selects; without an
    # action it recentres the view, with one its release may place the armed
    # building or fire the Super.
    'smart_minimap': (frozenset({CAMERA, POINTER}), frozenset()),
    'unit_command_minimap': (frozenset(), frozenset()),
    'launch_minimap': (frozenset({SELECTION, POINTER}), frozenset({POINTER})),
}


def _changes(function: FeatureFunction, arguments: Sequence[Any]) -> frozenset[str]:
    changes, _ = STATE_EFFECTS[function.kind]
    if function.name == 'camera_bookmark_set':
        return frozenset()
    if function.kind == 'control_group' and arguments:
        act = int(arguments[0])
        # Set and append change the group, not the selection; centre also
        # moves the camera.
        return frozenset() if act in (1, 2) else (
            changes if act == 4 else frozenset({SELECTION}))
    return changes


def check_step(functions: Functions, calls: Sequence[FunctionCall]) -> list[bool]:
    """Check that each of a step's calls can be lowered through the
    observation the step starts from: one whose lowering reads the selection,
    the armed pointer or the camera that an earlier call of the step changes
    is refused (ValueError, nothing sent). Returns, per call, whether an
    earlier call changed any of that state: such a call's availability is the
    server's to decide, not the observation's."""
    changed: set[str] = set()
    after_change = []
    for call in calls:
        try:
            function = functions[call.function]
        except (IndexError, KeyError):
            raise ValueError(f'no function {call.function!r}') from None
        _, reads = STATE_EFFECTS[function.kind]
        stale = reads & changed
        if stale:
            raise ValueError(
                f'{function.name} reads the {", ".join(sorted(stale))} an earlier call of this '
                'step changes: issue it in the next step')
        after_change.append(bool(changed))
        changed |= _changes(function, call.arguments)
    return after_change


def _point(value: Any) -> raw_pb2.SpatialPoint:
    x, y = value
    return raw_pb2.SpatialPoint(x=int(x), y=int(y))


def _enum(value: Any, size: int, name: str) -> int:
    index = int(value)
    if not 0 <= index < size:
        raise ValueError(f'{name} {index} is out of range 0..{size - 1}')
    return index


def to_actions(functions: Functions, call: FunctionCall,
               context: LoweringContext) -> list[raw_pb2.Action]:
    """The wire actions for `call`, without ids, in batch order: empty for
    `no_op`. Spatial actions carry the context's camera revision; the
    minimap forms carry none (a minimap point is the radar's). A
    `Place_`/`Launch_` call is its cameo's press and the release together,
    so one batch takes or refuses both.

    Raises ValueError when the call does not fit its function: an unknown
    id, the wrong number of arguments, or an argument out of range; or when
    the cameo a placement or launch needs is not in the sidebar.
    """
    try:
        function = functions[call.function]
    except (IndexError, KeyError):
        raise ValueError(f'no function {call.function!r}') from None
    if len(call.arguments) != len(function.args):
        raise ValueError(
            f'{function.name} takes {function.args}, got {len(call.arguments)} arguments')
    args = dict(zip(function.args, call.arguments))
    for kind, value in args.items():
        if kind in functions.argument_sizes:
            _enum(value, functions.argument_sizes[kind], kind)
    spatial = context.camera_revision

    def action(revision: int = 0, **fields: Any) -> raw_pb2.Action:
        return raw_pb2.Action(camera_revision=revision, **fields)

    kind = function.kind
    if kind == 'no_op':
        return []
    if kind == 'camera_minimap':
        return [action(camera_move=raw_pb2.ActionCameraMove(minimap_point=_point(args[MINIMAP])))]
    if kind == 'camera_screen':
        return [action(spatial, camera_move=raw_pb2.ActionCameraMove(
            screen_point=_point(args[SCREEN])))]
    if kind == 'select_point':
        return [action(spatial, select_point=raw_pb2.ActionSelectPoint(
            point=_point(args[SCREEN]), mode=_SELECT_POINT_MODES[int(args[SELECT_POINT_ACT])]))]
    if kind == 'select_rect':
        return [action(spatial, select_rect=raw_pb2.ActionSelectRect(
            rects=[raw_pb2.SpatialRect(p0=_point(args[SCREEN]), p1=_point(args[SCREEN2]))],
            add=bool(args[SELECT_ADD])))]
    if kind == 'control_group':
        return [action(selection=raw_pb2.ActionSelection(
            kind=_CONTROL_GROUP_KINDS[int(args[CONTROL_GROUP_ACT])],
            group=int(args[CONTROL_GROUP_ID])))]
    if kind == 'selection':
        return [action(selection=raw_pb2.ActionSelection(kind=function.value))]
    if kind == 'smart':
        return [action(spatial, spatial_order=raw_pb2.ActionSpatialOrder(
            point=_point(args[SCREEN])))]
    if kind == 'smart_minimap':
        return [action(spatial_order=raw_pb2.ActionSpatialOrder(
            point=_point(args[MINIMAP]), on_minimap=True))]
    if kind == 'formation_line':
        return [action(spatial, formation_line=raw_pb2.ActionFormationLine(
            path=[_point(args[SCREEN]), _point(args[SCREEN2])],
            block=bool(args[FORMATION_BLOCK])))]
    if kind == 'sidebar_tab':
        return [action(sidebar_tab=raw_pb2.ActionSidebarTab(tab=_TABS[int(args[SIDEBAR_TAB])]))]
    if kind == 'sidebar_scroll':
        return [action(sidebar_scroll=raw_pb2.ActionSidebarScroll(
            rows=-1 if int(args[SIDEBAR_SCROLL]) == 0 else 1))]
    if kind == 'cameo':
        return [action(cameo_click=raw_pb2.ActionCameoClick(
            tab=_TABS[int(args[SIDEBAR_TAB])], index=int(args[CAMEO_ID]),
            button=function.value))]
    if kind == 'toggle_mode':
        return [action(mode=raw_pb2.ActionToggleMode(mode=int(args[TOGGLE_MODE]) + 1))]
    if kind == 'camera_key':
        return [action(camera=raw_pb2.ActionCamera(
            kind=function.value, slot=int(args.get(CAMERA_SLOT, 0))))]
    if kind == 'camera_scroll':
        dx, dy = _SCROLLS[int(args[SCROLL_DIRECTION])]
        return [action(camera=raw_pb2.ActionCamera(
            kind=function.value, dx=dx * CAMERA_SCROLL_PIXELS, dy=dy * CAMERA_SCROLL_PIXELS))]
    if kind == 'ui_mode':
        return [action(ui_mode=raw_pb2.ActionUiMode(mode=function.value, on=bool(args[UI_ON])))]
    if kind == 'right_click':
        return [action(right_click=raw_pb2.ActionRightClick())]
    if kind == 'delete_marked':
        return [action(delete_marked=raw_pb2.ActionDeleteMarked())]
    if kind == 'auto_load':
        return [action(auto_load=raw_pb2.ActionAutoLoad())]
    if kind == 'cheer':
        return [action(cheer=raw_pb2.ActionCheer())]
    if kind == 'diplomacy':
        return [action(diplomacy=raw_pb2.ActionDiplomacy(player_id=int(args[PLAYER_ID])))]
    if kind == 'unit_command':
        return [action(spatial, unit_command=raw_pb2.ActionUnitCommand(
            command=function.command, point=_point(args[SCREEN])))]
    if kind == 'unit_command_minimap':
        return [action(unit_command=raw_pb2.ActionUnitCommand(
            command=function.command, point=_point(args[MINIMAP]), on_minimap=True))]
    if kind in ('selection_order', 'house_order'):
        order = raw_pb2.ActionRawOrder(command=function.command)
        if function.type:
            order.type = function.type
        elif function.factory_kind or function.command in _ROWS_BY_VALUE:
            order.factory_kind = function.factory_kind
        if kind == 'selection_order':
            order.unit_tags.extend(context.selection)
        return [action(order=order)]
    if kind == 'launch_now':
        cameo = context.cameo(function.type, True)
        if cameo is None:
            raise ValueError(f'{function.name}: no {function.type} cameo in the sidebar')
        tab, index = cameo
        # The press fires it: no target click follows.
        return [action(cameo_click=raw_pb2.ActionCameoClick(
            tab=tab, index=index, button=raw_pb2.CAMEO_BUTTON_LEFT))]
    if kind in ('place', 'launch', 'launch_minimap'):
        superweapon = kind != 'place'
        armed = context.super_weapon_type if superweapon else context.placement_type
        batch = []
        if armed != function.type:
            cameo = context.cameo(function.type, superweapon)
            if cameo is None:
                raise ValueError(f'{function.name}: no {function.type} cameo in the sidebar')
            if context.placement_type or context.super_weapon_type:
                # Another armed pointer refuses the press: the right button
                # drops it first, as the player's would.
                batch.append(action(right_click=raw_pb2.ActionRightClick()))
            tab, index = cameo
            batch.append(action(cameo_click=raw_pb2.ActionCameoClick(
                tab=tab, index=index, button=raw_pb2.CAMEO_BUTTON_LEFT)))
        if kind == 'launch_minimap':
            # The radar's release: a minimap point, no camera revision.
            batch.append(action(super_weapon_target=raw_pb2.ActionSuperWeaponTarget(
                point=_point(args[MINIMAP]), on_minimap=True)))
            return batch
        point = _point(args[SCREEN])
        if superweapon:
            batch.append(action(spatial, super_weapon_target=raw_pb2.ActionSuperWeaponTarget(
                point=point)))
        else:
            batch.append(action(spatial, place_building=raw_pb2.ActionPlaceBuilding(point=point)))
        return batch
    raise ValueError(f'{function.name}: unknown lowering {kind!r}')


# --- Labels back to functions ----------------------------------------------

class LabelFunction(NamedTuple):
    """A replay label's action as a feature-layer call: `call`, or None and
    `reason`; `merged` marks a cameo press (or the right click before it)
    that the next label's `Place_`/`Launch_` call already covers."""
    call: FunctionCall | None
    reason: str = ''
    merged: bool = False


def _unpoint(point: raw_pb2.SpatialPoint) -> tuple[int, int]:
    return int(point.x), int(point.y)


def _unenum(table: Sequence[Any], value: Any) -> int | None:
    return table.index(value) if value in table else None


def _general_by(functions: Functions, kind: str, value: int) -> FeatureFunction | None:
    return next((function for function in functions
                 if function.kind == kind and function.value == value), None)


def _order_forms(functions: Functions, command: int, type_name: str = '',
                 factory_kind: int = 0) -> list[FeatureFunction]:
    return [function for function in functions
            if function.command == command and function.type == type_name
            and function.factory_kind == factory_kind
            and function.kind in ('selection_order', 'house_order', 'launch_now',
                                  'unit_command', 'unit_command_minimap', 'place', 'launch',
                                  'launch_minimap')]


def _no(reason: str) -> LabelFunction:
    return LabelFunction(None, reason)


def _call(function: FeatureFunction | None, *arguments: Any, why: str = '') -> LabelFunction:
    return LabelFunction(function(*arguments)) if function is not None else _no(why)


def _inverse_camera_move(functions: Functions, move: Any, context: Any) -> LabelFunction:
    if move.HasField('screen_point'):
        return LabelFunction(functions.move_camera_screen(_unpoint(move.screen_point)))
    if move.HasField('minimap_point'):
        return LabelFunction(functions.move_camera(_unpoint(move.minimap_point)))
    return _no('camera_move: a world centre, not a screen or minimap point')


def _inverse_select_point(functions: Functions, select: Any, context: Any) -> LabelFunction:
    act = _unenum(_SELECT_POINT_MODES, select.mode)
    return _call(functions.select_point if act is not None else None, act, _unpoint(select.point),
                 why=f'select_point: mode {select.mode} has no select_point_act')


def _inverse_select_rect(functions: Functions, select: Any, context: Any) -> LabelFunction:
    if len(select.rects) != 1:
        return _no(f'select_rect: {len(select.rects)} rectangles, select_rect takes one')
    rect = select.rects[0]
    return LabelFunction(functions.select_rect(int(select.add), _unpoint(rect.p0),
                                               _unpoint(rect.p1)))


def _inverse_selection(functions: Functions, selection: Any, context: Any) -> LabelFunction:
    act = _unenum(_CONTROL_GROUP_KINDS, selection.kind)
    if act is not None:
        return LabelFunction(functions.select_control_group(act, int(selection.group)))
    if selection.kind == raw_pb2.ActionSelection.KIND_TAGS:
        return _no('selection: selecting by tags; the screen selects by point or rectangle')
    function = _general_by(functions, 'selection', selection.kind)
    if function is None:
        return _no(f'selection: kind {selection.kind} names no selection')
    if selection.additive:
        return _no(f'selection: the additive {function.name}, which no feature function sends')
    return LabelFunction(function())


def _inverse_spatial_order(functions: Functions, order: Any, context: Any) -> LabelFunction:
    name = 'Smart_minimap' if order.on_minimap else 'Smart_screen'
    held = order.modifiers
    if held.ctrl or held.shift or held.alt:
        return _no(f'spatial_order: held modifiers, which {name} does not take')
    return LabelFunction(functions[name](_unpoint(order.point)))


def _inverse_formation_line(functions: Functions, line: Any, context: Any) -> LabelFunction:
    if len(line.path) != 2:
        return _no(f'formation_line: a path of {len(line.path)} points, formation_line takes two')
    return LabelFunction(functions.formation_line(int(line.block), _unpoint(line.path[0]),
                                                  _unpoint(line.path[1])))


def _inverse_sidebar_tab(functions: Functions, tab: Any, context: Any) -> LabelFunction:
    index = _unenum(_TABS, tab.tab)
    return _call(functions.sidebar_tab if index is not None else None, index,
                 why=f'sidebar_tab: tab {tab.tab} has no strip')


def _inverse_sidebar_scroll(functions: Functions, scroll: Any, context: Any) -> LabelFunction:
    direction = {-1: 0, 1: 1}.get(int(scroll.rows))
    return _call(functions.sidebar_scroll if direction is not None else None, direction,
                 why=f'sidebar_scroll: {scroll.rows} rows, sidebar_scroll moves one')


def _inverse_cameo_click(functions: Functions, click: Any, context: Any) -> LabelFunction:
    tab = _unenum(_TABS, click.tab)
    if tab is None:
        return _no(f'cameo_click: tab {click.tab} has no strip')
    if click.index >= functions.argument_sizes[CAMEO_ID]:
        return _no(f'cameo_click: cameo {click.index} is past the table\'s {CAMEO_ID} size')
    if click.button == raw_pb2.CAMEO_BUTTON_LEFT and context is not None:
        # A press on a Super its press fires is that launch.
        cameo = context.cameo_at(click.tab, click.index)
        if cameo is not None and cameo.superweapon:
            pressed = [function for function in _order_forms(functions, _ROW_LAUNCH, cameo.type)
                       if function.kind == 'launch_now']
            if pressed:
                return LabelFunction(pressed[0]())
    function = _general_by(functions, 'cameo', click.button)
    return _call(function, tab, int(click.index),
                 why=f'cameo_click: button {click.button} is neither press')


def _inverse_mode(functions: Functions, mode: Any, context: Any) -> LabelFunction:
    return LabelFunction(functions.toggle_mode(int(mode.mode) - 1)) if mode.mode else \
        _no('mode: no mode named')


def _inverse_camera(functions: Functions, camera: Any, context: Any) -> LabelFunction:
    if camera.kind == raw_pb2.ActionCamera.KIND_SCROLL:
        steps = (int(camera.dx) // CAMERA_SCROLL_PIXELS, int(camera.dy) // CAMERA_SCROLL_PIXELS)
        direction = _unenum(_SCROLLS, steps) if (
            abs(int(camera.dx)) + abs(int(camera.dy)) == CAMERA_SCROLL_PIXELS) else None
        return _call(functions.camera_scroll if direction is not None else None, direction,
                     why=f'camera: a scroll of ({camera.dx}, {camera.dy}); camera_scroll moves '
                         f'{CAMERA_SCROLL_PIXELS} pixels along one axis')
    function = _general_by(functions, 'camera_key', camera.kind)
    if function is None:
        return _no(f'camera: kind {camera.kind} has no function')
    return LabelFunction(function(int(camera.slot)) if function.args else function())


def _inverse_ui_mode(functions: Functions, mode: Any, context: Any) -> LabelFunction:
    return _call(_general_by(functions, 'ui_mode', mode.mode), int(mode.on),
                 why=f'ui_mode: mode {mode.mode} has no function')


def _inverse_diplomacy(functions: Functions, diplomacy: Any, context: Any) -> LabelFunction:
    player_id = int(diplomacy.player_id)
    if player_id >= functions.argument_sizes[PLAYER_ID]:
        return _no(f'diplomacy: house {player_id} is past the table\'s {PLAYER_ID} size')
    return LabelFunction(functions.diplomacy(player_id))


def _inverse_unit_command(functions: Functions, command: Any, context: Any) -> LabelFunction:
    kind, form = ('unit_command_minimap', '_minimap') if command.on_minimap else (
        'unit_command', '_screen')
    forms = [function for function in _order_forms(functions, command.command)
             if function.kind == kind]
    return _call(forms[0] if forms else None, _unpoint(command.point),
                 why=f'unit_command: row {command.command} has no {form} function')


def _inverse_order(functions: Functions, order: Any, context: Any) -> LabelFunction:
    value = order.WhichOneof('value')
    forms = _order_forms(functions, order.command, order.type if value == 'type' else '',
                         order.factory_kind if value == 'factory_kind' else 0)
    if not forms:
        return _no(f'order: row {order.command} has no feature function')
    # A Super its press fires names its own cell: the press alone sends it.
    pressed = [function for function in forms if function.kind == 'launch_now']
    if pressed:
        return LabelFunction(pressed[0]())
    if order.WhichOneof('target') is None:
        quick = [function for function in forms
                 if function.kind in ('selection_order', 'house_order')]
        return _call(quick[0] if quick else None, why=f'{forms[0].name}: the row needs a target')
    return _no(f'{forms[0].name}: a raw order names a cell or unit; its screen point needs the '
               'camera, which a replay records none of')


def _release_kind(which: str, release: Any) -> str | None:
    """The function kind of a `place_building` / `super_weapon_target`
    release; None for the minimap placement, which no function sends."""
    if which == 'super_weapon_target':
        return 'launch_minimap' if release.on_minimap else 'launch'
    return None if release.on_minimap else 'place'


def _inverse_release(which: str) -> Callable[[Functions, Any, Any], LabelFunction]:
    """`place_building` / `super_weapon_target` alone: the release of the
    pointer the observation shows armed (a press in the same batch is
    merged by `label_functions`)."""
    superweapon = which == 'super_weapon_target'

    def inverse(functions: Functions, release: Any, context: Any) -> LabelFunction:
        kind = _release_kind(which, release)
        if kind is None:
            return _no('place_building: the minimap form has no function (a cameo press that '
                       'arms a building clears the selection, and with nothing selected the '
                       'radar answers no action)')
        armed = (context.super_weapon_type if superweapon else context.placement_type) \
            if context is not None else ''
        return _release(functions, kind, armed, release.point)
    return inverse


def _release(functions: Functions, kind: str, armed: str, point: Any) -> LabelFunction:
    if not armed:
        return _no(f'{kind}: no armed type is known (no press in its batch, none armed)')
    forms = [function for function in _order_forms(
        functions, _ROW_PLACE if kind == 'place' else _ROW_LAUNCH, armed)
        if function.kind == kind]
    return _call(forms[0] if forms else None, _unpoint(point),
                 why=f'{kind}: {armed} has no {kind} function')


def _fixed(name: str) -> Callable[[Functions, Any, Any], LabelFunction]:
    return lambda functions, message, context: LabelFunction(functions[name]())


def _none(reason: str) -> Callable[[Functions, Any, Any], LabelFunction]:
    return lambda functions, message, context: _no(reason)


# The inverse of `to_actions`, by `Action` kind: what call a label's action
# is. One entry per wire kind; the composite placement and launch are
# merged across labels by `label_functions`.
INVERSE: dict[str, Callable[[Functions, Any, Any], LabelFunction]] = {
    'order': _inverse_order,
    'cheer': _fixed('cheer'),
    'resign': _none('resign: no feature function resigns'),
    'diplomacy': _inverse_diplomacy,
    'chat': _none('chat: messages are not feature functions'),
    'smart': _none('smart: the raw Smart order names a cell or unit; Smart_screen is the '
                   'screen form'),
    'selection': _inverse_selection,
    'plan': _none('plan: Planning Mode nodes have no feature function (toggle_mode enters it)'),
    'mode': _inverse_mode,
    'sidebar_tab': _inverse_sidebar_tab,
    'sidebar_scroll': _inverse_sidebar_scroll,
    'cameo_click': _inverse_cameo_click,
    'camera_move': _inverse_camera_move,
    'camera': _inverse_camera,
    'ui_mode': _inverse_ui_mode,
    'taunt': _none('taunt: messages are not feature functions'),
    'delete_marked': _fixed('delete_marked'),
    'fire_tactical_sw': _none('fire_tactical_sw: the Phobos superweapon sidebar has no feature '
                              'function'),
    'auto_load': _fixed('auto_load'),
    'select_point': _inverse_select_point,
    'select_rect': _inverse_select_rect,
    'spatial_order': _inverse_spatial_order,
    'unit_command': _inverse_unit_command,
    'place_building': _inverse_release('place_building'),
    'super_weapon_target': _inverse_release('super_weapon_target'),
    'right_click': _fixed('right_click'),
    'formation_line': _inverse_formation_line,
}


def label_functions(functions: Functions, labels: Sequence[raw_pb2.Action],
                    context: LoweringContext | None = None) -> list[LabelFunction]:
    """Each of one frame's label actions (`ExecutedAction.action`, in order)
    as a call of `functions`, the inverse of `to_actions`: `context` is the
    observation the actions were decided on (its strips name a pressed
    cameo's type, its targeting the armed pointer). A cameo press followed in
    its batch (the next `action_id`) by the release is one `Place_`/`Launch_`
    call, given to the release, with the press (and a right click just
    before it) `merged`; without the press's type, each stays its own."""
    results = []
    for action in labels:
        which = action.WhichOneof('action')
        if which is None:
            results.append(_no('no action'))
            continue
        results.append(INVERSE[which](functions, getattr(action, which), context))
    by_id: dict[int, list[int]] = {}
    for index, action in enumerate(labels):
        if action.action_id:
            by_id.setdefault(int(action.action_id), []).append(index)
    for index, action in enumerate(labels):
        which = action.WhichOneof('action')
        if which not in ('place_building', 'super_weapon_target') or context is None \
                or not action.action_id:
            continue
        release = getattr(action, which)
        kind = _release_kind(which, release)
        if kind is None:
            continue
        presses = [i for i in by_id.get(int(action.action_id) - 1, ())
                   if labels[i].WhichOneof('action') == 'cameo_click'
                   and labels[i].cameo_click.button == raw_pb2.CAMEO_BUTTON_LEFT]
        if not presses:
            continue
        click = labels[presses[0]].cameo_click
        cameo = context.cameo_at(click.tab, click.index)
        if cameo is None or bool(cameo.superweapon) != (kind != 'place'):
            continue
        merged = _release(functions, kind, cameo.type, release.point)
        if merged.call is None:
            continue
        for i in by_id[int(action.action_id)]:
            results[i] = merged
        dropped = list(presses) + [i for i in by_id.get(int(action.action_id) - 2, ())
                                   if labels[i].WhichOneof('action') == 'right_click']
        for i in dropped:
            results[i] = LabelFunction(None, '', merged=True)
    return results
