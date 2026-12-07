from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Alliance(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ALLIANCE_UNSPECIFIED: _ClassVar[Alliance]
    ALLIANCE_SELF: _ClassVar[Alliance]
    ALLIANCE_ALLY: _ClassVar[Alliance]
    ALLIANCE_NEUTRAL: _ClassVar[Alliance]
    ALLIANCE_ENEMY: _ClassVar[Alliance]

class UnitCategory(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    UNIT_CATEGORY_UNSPECIFIED: _ClassVar[UnitCategory]
    UNIT_CATEGORY_INFANTRY: _ClassVar[UnitCategory]
    UNIT_CATEGORY_VEHICLE: _ClassVar[UnitCategory]
    UNIT_CATEGORY_AIRCRAFT: _ClassVar[UnitCategory]
    UNIT_CATEGORY_BUILDING: _ClassVar[UnitCategory]

class EventKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    EVENT_KIND_UNSPECIFIED: _ClassVar[EventKind]
    EVENT_KIND_COMMANDED: _ClassVar[EventKind]
    EVENT_KIND_ORDER_REFUSED: _ClassVar[EventKind]
    EVENT_KIND_TAKE_DAMAGE: _ClassVar[EventKind]
    EVENT_KIND_KILLED: _ClassVar[EventKind]
    EVENT_KIND_BIRTH: _ClassVar[EventKind]
    EVENT_KIND_ATTACKED_BY: _ClassVar[EventKind]
    EVENT_KIND_SEEN_DIED: _ClassVar[EventKind]
    EVENT_KIND_OWNER_CHANGED: _ClassVar[EventKind]

class AlertKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ALERT_KIND_UNSPECIFIED: _ClassVar[AlertKind]
    ALERT_KIND_UNIT_LOST: _ClassVar[AlertKind]
    ALERT_KIND_BASE_UNDER_ATTACK: _ClassVar[AlertKind]
    ALERT_KIND_HARVESTER_UNDER_ATTACK: _ClassVar[AlertKind]
    ALERT_KIND_ALLY_UNDER_ATTACK: _ClassVar[AlertKind]
    ALERT_KIND_INSUFFICIENT_FUNDS: _ClassVar[AlertKind]
    ALERT_KIND_LOW_POWER: _ClassVar[AlertKind]
    ALERT_KIND_CONSTRUCTION_COMPLETE: _ClassVar[AlertKind]
    ALERT_KIND_UNIT_READY: _ClassVar[AlertKind]
    ALERT_KIND_CANNOT_DEPLOY_HERE: _ClassVar[AlertKind]
    ALERT_KIND_NEW_CONSTRUCTION_OPTIONS: _ClassVar[AlertKind]
    ALERT_KIND_BUILDING_CAPTURED: _ClassVar[AlertKind]
    ALERT_KIND_TECH_BUILDING_LOST: _ClassVar[AlertKind]
    ALERT_KIND_SUPERWEAPON_READY: _ClassVar[AlertKind]
    ALERT_KIND_SUPERWEAPON_DETECTED: _ClassVar[AlertKind]
    ALERT_KIND_SUPERWEAPON_ACTIVATED: _ClassVar[AlertKind]
    ALERT_KIND_PLAYER_DEFEATED: _ClassVar[AlertKind]
    ALERT_KIND_NEW_RALLY_POINT: _ClassVar[AlertKind]
    ALERT_KIND_STRUCTURE_SOLD: _ClassVar[AlertKind]
    ALERT_KIND_REPAIRING: _ClassVar[AlertKind]
    ALERT_KIND_PROMOTED: _ClassVar[AlertKind]
    ALERT_KIND_TRIGGER_TEXT: _ClassVar[AlertKind]
    ALERT_KIND_TIMER: _ClassVar[AlertKind]
    ALERT_KIND_OTHER: _ClassVar[AlertKind]
    ALERT_KIND_BEACON: _ClassVar[AlertKind]

class EffectKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    EFFECT_KIND_UNSPECIFIED: _ClassVar[EffectKind]
    EFFECT_KIND_LIGHTNING_STORM: _ClassVar[EffectKind]
    EFFECT_KIND_PSYCHIC_DOMINATOR: _ClassVar[EffectKind]
    EFFECT_KIND_NUCLEAR_STRIKE: _ClassVar[EffectKind]
    EFFECT_KIND_CHRONOSPHERE: _ClassVar[EffectKind]
    EFFECT_KIND_IRON_CURTAIN: _ClassVar[EffectKind]
    EFFECT_KIND_RADIATION_SITE: _ClassVar[EffectKind]
    EFFECT_KIND_PSYCHIC_REVEAL: _ClassVar[EffectKind]
    EFFECT_KIND_GAP_GENERATOR: _ClassVar[EffectKind]

class SidebarTab(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    SIDEBAR_TAB_UNSPECIFIED: _ClassVar[SidebarTab]
    SIDEBAR_TAB_BUILDING: _ClassVar[SidebarTab]
    SIDEBAR_TAB_DEFENSE: _ClassVar[SidebarTab]
    SIDEBAR_TAB_INFANTRY: _ClassVar[SidebarTab]
    SIDEBAR_TAB_VEHICLE: _ClassVar[SidebarTab]

class CameoButton(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    CAMEO_BUTTON_UNSPECIFIED: _ClassVar[CameoButton]
    CAMEO_BUTTON_LEFT: _ClassVar[CameoButton]
    CAMEO_BUTTON_RIGHT: _ClassVar[CameoButton]

class ActionResultCode(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ACTION_RESULT_UNSPECIFIED: _ClassVar[ActionResultCode]
    ACTION_RESULT_SUCCESS: _ClassVar[ActionResultCode]
    ACTION_RESULT_INVALID_ARGUMENT: _ClassVar[ActionResultCode]
    ACTION_RESULT_INVALID_TARGET: _ClassVar[ActionResultCode]
    ACTION_RESULT_NOT_SUPPORTED: _ClassVar[ActionResultCode]
    ACTION_RESULT_NOT_PARTICIPANT: _ClassVar[ActionResultCode]
    ACTION_RESULT_STEP_PENDING: _ClassVar[ActionResultCode]
    ACTION_RESULT_RATE_LIMITED: _ClassVar[ActionResultCode]
    ACTION_RESULT_NOT_PERMITTED: _ClassVar[ActionResultCode]
    ACTION_RESULT_BATCH_REJECTED: _ClassVar[ActionResultCode]
    ACTION_RESULT_OTHER: _ClassVar[ActionResultCode]
    ACTION_RESULT_GONE: _ClassVar[ActionResultCode]
    ACTION_RESULT_ILLEGAL_TARGET: _ClassVar[ActionResultCode]
    ACTION_RESULT_PREREQUISITE: _ClassVar[ActionResultCode]
    ACTION_RESULT_QUEUE_FULL: _ClassVar[ActionResultCode]
    ACTION_RESULT_CANNOT_PLACE: _ClassVar[ActionResultCode]
    ACTION_RESULT_NOT_READY: _ClassVar[ActionResultCode]
    ACTION_RESULT_VETOED: _ClassVar[ActionResultCode]
    ACTION_RESULT_STALE_CAMERA: _ClassVar[ActionResultCode]

class ChatScope(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    CHAT_SCOPE_UNSPECIFIED: _ClassVar[ChatScope]
    CHAT_SCOPE_EVERYONE: _ClassVar[ChatScope]
    CHAT_SCOPE_ALLIES: _ClassVar[ChatScope]
    CHAT_SCOPE_PLAYER: _ClassVar[ChatScope]

class AbilityTarget(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ABILITY_TARGET_UNSPECIFIED: _ClassVar[AbilityTarget]
    ABILITY_TARGET_NONE: _ClassVar[AbilityTarget]
    ABILITY_TARGET_CELL: _ClassVar[AbilityTarget]
    ABILITY_TARGET_UNIT: _ClassVar[AbilityTarget]
    ABILITY_TARGET_CELL_OR_UNIT: _ClassVar[AbilityTarget]
    ABILITY_TARGET_CELL_OR_NONE: _ClassVar[AbilityTarget]
    ABILITY_TARGET_ANY: _ClassVar[AbilityTarget]

class CursorAction(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    CURSOR_ACTION_UNSPECIFIED: _ClassVar[CursorAction]
    CURSOR_ACTION_DEFAULT: _ClassVar[CursorAction]
    CURSOR_ACTION_SELECT: _ClassVar[CursorAction]
    CURSOR_ACTION_MOVE: _ClassVar[CursorAction]
    CURSOR_ACTION_ATTACK_MOVE: _ClassVar[CursorAction]
    CURSOR_ACTION_GUARD_AREA: _ClassVar[CursorAction]
    CURSOR_ACTION_FRIENDLY_UNIT: _ClassVar[CursorAction]
    CURSOR_ACTION_FRIENDLY_STRUCTURE: _ClassVar[CursorAction]
    CURSOR_ACTION_ENEMY_UNIT: _ClassVar[CursorAction]
    CURSOR_ACTION_ENEMY_STRUCTURE: _ClassVar[CursorAction]
    CURSOR_ACTION_ENEMY_OUT_OF_RANGE: _ClassVar[CursorAction]
    CURSOR_ACTION_HARVEST: _ClassVar[CursorAction]
    CURSOR_ACTION_INVALID: _ClassVar[CursorAction]
    CURSOR_ACTION_DEPLOY: _ClassVar[CursorAction]
    CURSOR_ACTION_NO_DEPLOY: _ClassVar[CursorAction]
    CURSOR_ACTION_ENTER: _ClassVar[CursorAction]
    CURSOR_ACTION_ENTER_TUNNEL: _ClassVar[CursorAction]
    CURSOR_ACTION_GRIND: _ClassVar[CursorAction]
    CURSOR_ACTION_NO_ENTER: _ClassVar[CursorAction]
    CURSOR_ACTION_TOTE: _ClassVar[CursorAction]
    CURSOR_ACTION_HEAL: _ClassVar[CursorAction]
    CURSOR_ACTION_ENGINEER_DAMAGE: _ClassVar[CursorAction]
    CURSOR_ACTION_REPAIR: _ClassVar[CursorAction]
    CURSOR_ACTION_NO_REPAIR: _ClassVar[CursorAction]
    CURSOR_ACTION_DEMOLISH: _ClassVar[CursorAction]
    CURSOR_ACTION_WEAPON_DEMOLISH: _ClassVar[CursorAction]
    CURSOR_ACTION_AIR_STRIKE: _ClassVar[CursorAction]
    CURSOR_ACTION_IVAN_BOMB: _ClassVar[CursorAction]
    CURSOR_ACTION_NO_IVAN_BOMB: _ClassVar[CursorAction]
    CURSOR_ACTION_DISARM_BOMB: _ClassVar[CursorAction]
    CURSOR_ACTION_DETONATE: _ClassVar[CursorAction]
    CURSOR_ACTION_ARES_ACTION: _ClassVar[CursorAction]

class EngageCode(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ENGAGE_CODE_UNSPECIFIED: _ClassVar[EngageCode]
    ENGAGE_CODE_OK: _ClassVar[EngageCode]
    ENGAGE_CODE_ILLEGAL: _ClassVar[EngageCode]
    ENGAGE_CODE_OUT_OF_RANGE: _ClassVar[EngageCode]
    ENGAGE_CODE_NO_DAMAGE: _ClassVar[EngageCode]

class ThreatVerdict(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    THREAT_VERDICT_UNSPECIFIED: _ClassVar[ThreatVerdict]
    THREAT_VERDICT_ADMITTED: _ClassVar[ThreatVerdict]
    THREAT_VERDICT_REFUSED: _ClassVar[ThreatVerdict]
    THREAT_VERDICT_UNKNOWN: _ClassVar[ThreatVerdict]
ALLIANCE_UNSPECIFIED: Alliance
ALLIANCE_SELF: Alliance
ALLIANCE_ALLY: Alliance
ALLIANCE_NEUTRAL: Alliance
ALLIANCE_ENEMY: Alliance
UNIT_CATEGORY_UNSPECIFIED: UnitCategory
UNIT_CATEGORY_INFANTRY: UnitCategory
UNIT_CATEGORY_VEHICLE: UnitCategory
UNIT_CATEGORY_AIRCRAFT: UnitCategory
UNIT_CATEGORY_BUILDING: UnitCategory
EVENT_KIND_UNSPECIFIED: EventKind
EVENT_KIND_COMMANDED: EventKind
EVENT_KIND_ORDER_REFUSED: EventKind
EVENT_KIND_TAKE_DAMAGE: EventKind
EVENT_KIND_KILLED: EventKind
EVENT_KIND_BIRTH: EventKind
EVENT_KIND_ATTACKED_BY: EventKind
EVENT_KIND_SEEN_DIED: EventKind
EVENT_KIND_OWNER_CHANGED: EventKind
ALERT_KIND_UNSPECIFIED: AlertKind
ALERT_KIND_UNIT_LOST: AlertKind
ALERT_KIND_BASE_UNDER_ATTACK: AlertKind
ALERT_KIND_HARVESTER_UNDER_ATTACK: AlertKind
ALERT_KIND_ALLY_UNDER_ATTACK: AlertKind
ALERT_KIND_INSUFFICIENT_FUNDS: AlertKind
ALERT_KIND_LOW_POWER: AlertKind
ALERT_KIND_CONSTRUCTION_COMPLETE: AlertKind
ALERT_KIND_UNIT_READY: AlertKind
ALERT_KIND_CANNOT_DEPLOY_HERE: AlertKind
ALERT_KIND_NEW_CONSTRUCTION_OPTIONS: AlertKind
ALERT_KIND_BUILDING_CAPTURED: AlertKind
ALERT_KIND_TECH_BUILDING_LOST: AlertKind
ALERT_KIND_SUPERWEAPON_READY: AlertKind
ALERT_KIND_SUPERWEAPON_DETECTED: AlertKind
ALERT_KIND_SUPERWEAPON_ACTIVATED: AlertKind
ALERT_KIND_PLAYER_DEFEATED: AlertKind
ALERT_KIND_NEW_RALLY_POINT: AlertKind
ALERT_KIND_STRUCTURE_SOLD: AlertKind
ALERT_KIND_REPAIRING: AlertKind
ALERT_KIND_PROMOTED: AlertKind
ALERT_KIND_TRIGGER_TEXT: AlertKind
ALERT_KIND_TIMER: AlertKind
ALERT_KIND_OTHER: AlertKind
ALERT_KIND_BEACON: AlertKind
EFFECT_KIND_UNSPECIFIED: EffectKind
EFFECT_KIND_LIGHTNING_STORM: EffectKind
EFFECT_KIND_PSYCHIC_DOMINATOR: EffectKind
EFFECT_KIND_NUCLEAR_STRIKE: EffectKind
EFFECT_KIND_CHRONOSPHERE: EffectKind
EFFECT_KIND_IRON_CURTAIN: EffectKind
EFFECT_KIND_RADIATION_SITE: EffectKind
EFFECT_KIND_PSYCHIC_REVEAL: EffectKind
EFFECT_KIND_GAP_GENERATOR: EffectKind
SIDEBAR_TAB_UNSPECIFIED: SidebarTab
SIDEBAR_TAB_BUILDING: SidebarTab
SIDEBAR_TAB_DEFENSE: SidebarTab
SIDEBAR_TAB_INFANTRY: SidebarTab
SIDEBAR_TAB_VEHICLE: SidebarTab
CAMEO_BUTTON_UNSPECIFIED: CameoButton
CAMEO_BUTTON_LEFT: CameoButton
CAMEO_BUTTON_RIGHT: CameoButton
ACTION_RESULT_UNSPECIFIED: ActionResultCode
ACTION_RESULT_SUCCESS: ActionResultCode
ACTION_RESULT_INVALID_ARGUMENT: ActionResultCode
ACTION_RESULT_INVALID_TARGET: ActionResultCode
ACTION_RESULT_NOT_SUPPORTED: ActionResultCode
ACTION_RESULT_NOT_PARTICIPANT: ActionResultCode
ACTION_RESULT_STEP_PENDING: ActionResultCode
ACTION_RESULT_RATE_LIMITED: ActionResultCode
ACTION_RESULT_NOT_PERMITTED: ActionResultCode
ACTION_RESULT_BATCH_REJECTED: ActionResultCode
ACTION_RESULT_OTHER: ActionResultCode
ACTION_RESULT_GONE: ActionResultCode
ACTION_RESULT_ILLEGAL_TARGET: ActionResultCode
ACTION_RESULT_PREREQUISITE: ActionResultCode
ACTION_RESULT_QUEUE_FULL: ActionResultCode
ACTION_RESULT_CANNOT_PLACE: ActionResultCode
ACTION_RESULT_NOT_READY: ActionResultCode
ACTION_RESULT_VETOED: ActionResultCode
ACTION_RESULT_STALE_CAMERA: ActionResultCode
CHAT_SCOPE_UNSPECIFIED: ChatScope
CHAT_SCOPE_EVERYONE: ChatScope
CHAT_SCOPE_ALLIES: ChatScope
CHAT_SCOPE_PLAYER: ChatScope
ABILITY_TARGET_UNSPECIFIED: AbilityTarget
ABILITY_TARGET_NONE: AbilityTarget
ABILITY_TARGET_CELL: AbilityTarget
ABILITY_TARGET_UNIT: AbilityTarget
ABILITY_TARGET_CELL_OR_UNIT: AbilityTarget
ABILITY_TARGET_CELL_OR_NONE: AbilityTarget
ABILITY_TARGET_ANY: AbilityTarget
CURSOR_ACTION_UNSPECIFIED: CursorAction
CURSOR_ACTION_DEFAULT: CursorAction
CURSOR_ACTION_SELECT: CursorAction
CURSOR_ACTION_MOVE: CursorAction
CURSOR_ACTION_ATTACK_MOVE: CursorAction
CURSOR_ACTION_GUARD_AREA: CursorAction
CURSOR_ACTION_FRIENDLY_UNIT: CursorAction
CURSOR_ACTION_FRIENDLY_STRUCTURE: CursorAction
CURSOR_ACTION_ENEMY_UNIT: CursorAction
CURSOR_ACTION_ENEMY_STRUCTURE: CursorAction
CURSOR_ACTION_ENEMY_OUT_OF_RANGE: CursorAction
CURSOR_ACTION_HARVEST: CursorAction
CURSOR_ACTION_INVALID: CursorAction
CURSOR_ACTION_DEPLOY: CursorAction
CURSOR_ACTION_NO_DEPLOY: CursorAction
CURSOR_ACTION_ENTER: CursorAction
CURSOR_ACTION_ENTER_TUNNEL: CursorAction
CURSOR_ACTION_GRIND: CursorAction
CURSOR_ACTION_NO_ENTER: CursorAction
CURSOR_ACTION_TOTE: CursorAction
CURSOR_ACTION_HEAL: CursorAction
CURSOR_ACTION_ENGINEER_DAMAGE: CursorAction
CURSOR_ACTION_REPAIR: CursorAction
CURSOR_ACTION_NO_REPAIR: CursorAction
CURSOR_ACTION_DEMOLISH: CursorAction
CURSOR_ACTION_WEAPON_DEMOLISH: CursorAction
CURSOR_ACTION_AIR_STRIKE: CursorAction
CURSOR_ACTION_IVAN_BOMB: CursorAction
CURSOR_ACTION_NO_IVAN_BOMB: CursorAction
CURSOR_ACTION_DISARM_BOMB: CursorAction
CURSOR_ACTION_DETONATE: CursorAction
CURSOR_ACTION_ARES_ACTION: CursorAction
ENGAGE_CODE_UNSPECIFIED: EngageCode
ENGAGE_CODE_OK: EngageCode
ENGAGE_CODE_ILLEGAL: EngageCode
ENGAGE_CODE_OUT_OF_RANGE: EngageCode
ENGAGE_CODE_NO_DAMAGE: EngageCode
THREAT_VERDICT_UNSPECIFIED: ThreatVerdict
THREAT_VERDICT_ADMITTED: ThreatVerdict
THREAT_VERDICT_REFUSED: ThreatVerdict
THREAT_VERDICT_UNKNOWN: ThreatVerdict

class Size2D(_message.Message):
    __slots__ = ("x", "y")
    X_FIELD_NUMBER: _ClassVar[int]
    Y_FIELD_NUMBER: _ClassVar[int]
    x: int
    y: int
    def __init__(self, x: _Optional[int] = ..., y: _Optional[int] = ...) -> None: ...

class CellPoint(_message.Message):
    __slots__ = ("x", "y")
    X_FIELD_NUMBER: _ClassVar[int]
    Y_FIELD_NUMBER: _ClassVar[int]
    x: int
    y: int
    def __init__(self, x: _Optional[int] = ..., y: _Optional[int] = ...) -> None: ...

class Point(_message.Message):
    __slots__ = ("x", "y", "z")
    X_FIELD_NUMBER: _ClassVar[int]
    Y_FIELD_NUMBER: _ClassVar[int]
    Z_FIELD_NUMBER: _ClassVar[int]
    x: int
    y: int
    z: int
    def __init__(self, x: _Optional[int] = ..., y: _Optional[int] = ..., z: _Optional[int] = ...) -> None: ...

class SpatialPoint(_message.Message):
    __slots__ = ("x", "y")
    X_FIELD_NUMBER: _ClassVar[int]
    Y_FIELD_NUMBER: _ClassVar[int]
    x: int
    y: int
    def __init__(self, x: _Optional[int] = ..., y: _Optional[int] = ...) -> None: ...

class ImageData(_message.Message):
    __slots__ = ("bits_per_pixel", "size", "data")
    BITS_PER_PIXEL_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    bits_per_pixel: int
    size: Size2D
    data: bytes
    def __init__(self, bits_per_pixel: _Optional[int] = ..., size: _Optional[_Union[Size2D, _Mapping]] = ..., data: _Optional[bytes] = ...) -> None: ...

class StartRaw(_message.Message):
    __slots__ = ("map_size", "origin", "grid_size", "in_map", "terrain_height", "land_type", "buildable", "passable", "zones", "start_locations", "waypoints", "terrain_objects", "theater", "local_size", "ramp", "bridges", "tunnels", "map_name", "author", "min_players", "max_players", "modes")
    MAP_SIZE_FIELD_NUMBER: _ClassVar[int]
    ORIGIN_FIELD_NUMBER: _ClassVar[int]
    GRID_SIZE_FIELD_NUMBER: _ClassVar[int]
    IN_MAP_FIELD_NUMBER: _ClassVar[int]
    TERRAIN_HEIGHT_FIELD_NUMBER: _ClassVar[int]
    LAND_TYPE_FIELD_NUMBER: _ClassVar[int]
    BUILDABLE_FIELD_NUMBER: _ClassVar[int]
    PASSABLE_FIELD_NUMBER: _ClassVar[int]
    ZONES_FIELD_NUMBER: _ClassVar[int]
    START_LOCATIONS_FIELD_NUMBER: _ClassVar[int]
    WAYPOINTS_FIELD_NUMBER: _ClassVar[int]
    TERRAIN_OBJECTS_FIELD_NUMBER: _ClassVar[int]
    THEATER_FIELD_NUMBER: _ClassVar[int]
    LOCAL_SIZE_FIELD_NUMBER: _ClassVar[int]
    RAMP_FIELD_NUMBER: _ClassVar[int]
    BRIDGES_FIELD_NUMBER: _ClassVar[int]
    TUNNELS_FIELD_NUMBER: _ClassVar[int]
    MAP_NAME_FIELD_NUMBER: _ClassVar[int]
    AUTHOR_FIELD_NUMBER: _ClassVar[int]
    MIN_PLAYERS_FIELD_NUMBER: _ClassVar[int]
    MAX_PLAYERS_FIELD_NUMBER: _ClassVar[int]
    MODES_FIELD_NUMBER: _ClassVar[int]
    map_size: Size2D
    origin: CellPoint
    grid_size: Size2D
    in_map: ImageData
    terrain_height: ImageData
    land_type: ImageData
    buildable: ImageData
    passable: _containers.RepeatedCompositeFieldContainer[SpeedTypeGrid]
    zones: _containers.RepeatedCompositeFieldContainer[ZoneGrid]
    start_locations: _containers.RepeatedCompositeFieldContainer[CellPoint]
    waypoints: _containers.RepeatedCompositeFieldContainer[Waypoint]
    terrain_objects: _containers.RepeatedCompositeFieldContainer[TerrainObject]
    theater: str
    local_size: Rect
    ramp: ImageData
    bridges: _containers.RepeatedCompositeFieldContainer[BridgeDeck]
    tunnels: _containers.RepeatedCompositeFieldContainer[Tunnel]
    map_name: str
    author: str
    min_players: int
    max_players: int
    modes: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, map_size: _Optional[_Union[Size2D, _Mapping]] = ..., origin: _Optional[_Union[CellPoint, _Mapping]] = ..., grid_size: _Optional[_Union[Size2D, _Mapping]] = ..., in_map: _Optional[_Union[ImageData, _Mapping]] = ..., terrain_height: _Optional[_Union[ImageData, _Mapping]] = ..., land_type: _Optional[_Union[ImageData, _Mapping]] = ..., buildable: _Optional[_Union[ImageData, _Mapping]] = ..., passable: _Optional[_Iterable[_Union[SpeedTypeGrid, _Mapping]]] = ..., zones: _Optional[_Iterable[_Union[ZoneGrid, _Mapping]]] = ..., start_locations: _Optional[_Iterable[_Union[CellPoint, _Mapping]]] = ..., waypoints: _Optional[_Iterable[_Union[Waypoint, _Mapping]]] = ..., terrain_objects: _Optional[_Iterable[_Union[TerrainObject, _Mapping]]] = ..., theater: _Optional[str] = ..., local_size: _Optional[_Union[Rect, _Mapping]] = ..., ramp: _Optional[_Union[ImageData, _Mapping]] = ..., bridges: _Optional[_Iterable[_Union[BridgeDeck, _Mapping]]] = ..., tunnels: _Optional[_Iterable[_Union[Tunnel, _Mapping]]] = ..., map_name: _Optional[str] = ..., author: _Optional[str] = ..., min_players: _Optional[int] = ..., max_players: _Optional[int] = ..., modes: _Optional[_Iterable[str]] = ...) -> None: ...

class Rect(_message.Message):
    __slots__ = ("x", "y", "width", "height")
    X_FIELD_NUMBER: _ClassVar[int]
    Y_FIELD_NUMBER: _ClassVar[int]
    WIDTH_FIELD_NUMBER: _ClassVar[int]
    HEIGHT_FIELD_NUMBER: _ClassVar[int]
    x: int
    y: int
    width: int
    height: int
    def __init__(self, x: _Optional[int] = ..., y: _Optional[int] = ..., width: _Optional[int] = ..., height: _Optional[int] = ...) -> None: ...

class BridgeDeck(_message.Message):
    __slots__ = ("cell", "level")
    CELL_FIELD_NUMBER: _ClassVar[int]
    LEVEL_FIELD_NUMBER: _ClassVar[int]
    cell: CellPoint
    level: int
    def __init__(self, cell: _Optional[_Union[CellPoint, _Mapping]] = ..., level: _Optional[int] = ...) -> None: ...

class Tunnel(_message.Message):
    __slots__ = ("entry", "exit")
    ENTRY_FIELD_NUMBER: _ClassVar[int]
    EXIT_FIELD_NUMBER: _ClassVar[int]
    entry: CellPoint
    exit: CellPoint
    def __init__(self, entry: _Optional[_Union[CellPoint, _Mapping]] = ..., exit: _Optional[_Union[CellPoint, _Mapping]] = ...) -> None: ...

class SpeedTypeGrid(_message.Message):
    __slots__ = ("speed_type", "grid")
    SPEED_TYPE_FIELD_NUMBER: _ClassVar[int]
    GRID_FIELD_NUMBER: _ClassVar[int]
    speed_type: str
    grid: ImageData
    def __init__(self, speed_type: _Optional[str] = ..., grid: _Optional[_Union[ImageData, _Mapping]] = ...) -> None: ...

class ZoneGrid(_message.Message):
    __slots__ = ("movement_zone", "grid")
    MOVEMENT_ZONE_FIELD_NUMBER: _ClassVar[int]
    GRID_FIELD_NUMBER: _ClassVar[int]
    movement_zone: str
    grid: ImageData
    def __init__(self, movement_zone: _Optional[str] = ..., grid: _Optional[_Union[ImageData, _Mapping]] = ...) -> None: ...

class Waypoint(_message.Message):
    __slots__ = ("index", "cell")
    INDEX_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    index: int
    cell: CellPoint
    def __init__(self, index: _Optional[int] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ...) -> None: ...

class TerrainObject(_message.Message):
    __slots__ = ("type", "cell")
    TYPE_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    type: str
    cell: CellPoint
    def __init__(self, type: _Optional[str] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ...) -> None: ...

class PlayerCommon(_message.Message):
    __slots__ = ("player_id", "credits", "power_output", "power_drain", "low_power", "tech_level", "kills", "losses", "country", "side", "color", "spent_credits", "radar_online", "units_lost", "buildings_lost", "built", "units_killed", "buildings_killed")
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    CREDITS_FIELD_NUMBER: _ClassVar[int]
    POWER_OUTPUT_FIELD_NUMBER: _ClassVar[int]
    POWER_DRAIN_FIELD_NUMBER: _ClassVar[int]
    LOW_POWER_FIELD_NUMBER: _ClassVar[int]
    TECH_LEVEL_FIELD_NUMBER: _ClassVar[int]
    KILLS_FIELD_NUMBER: _ClassVar[int]
    LOSSES_FIELD_NUMBER: _ClassVar[int]
    COUNTRY_FIELD_NUMBER: _ClassVar[int]
    SIDE_FIELD_NUMBER: _ClassVar[int]
    COLOR_FIELD_NUMBER: _ClassVar[int]
    SPENT_CREDITS_FIELD_NUMBER: _ClassVar[int]
    RADAR_ONLINE_FIELD_NUMBER: _ClassVar[int]
    UNITS_LOST_FIELD_NUMBER: _ClassVar[int]
    BUILDINGS_LOST_FIELD_NUMBER: _ClassVar[int]
    BUILT_FIELD_NUMBER: _ClassVar[int]
    UNITS_KILLED_FIELD_NUMBER: _ClassVar[int]
    BUILDINGS_KILLED_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    credits: int
    power_output: int
    power_drain: int
    low_power: bool
    tech_level: int
    kills: int
    losses: int
    country: str
    side: str
    color: str
    spent_credits: int
    radar_online: bool
    units_lost: int
    buildings_lost: int
    built: int
    units_killed: int
    buildings_killed: int
    def __init__(self, player_id: _Optional[int] = ..., credits: _Optional[int] = ..., power_output: _Optional[int] = ..., power_drain: _Optional[int] = ..., low_power: _Optional[bool] = ..., tech_level: _Optional[int] = ..., kills: _Optional[int] = ..., losses: _Optional[int] = ..., country: _Optional[str] = ..., side: _Optional[str] = ..., color: _Optional[str] = ..., spent_credits: _Optional[int] = ..., radar_online: _Optional[bool] = ..., units_lost: _Optional[int] = ..., buildings_lost: _Optional[int] = ..., built: _Optional[int] = ..., units_killed: _Optional[int] = ..., buildings_killed: _Optional[int] = ...) -> None: ...

class SpatialObservation(_message.Message):
    __slots__ = ("screen", "minimap")
    SCREEN_FIELD_NUMBER: _ClassVar[int]
    MINIMAP_FIELD_NUMBER: _ClassVar[int]
    screen: SpatialScreenLayers
    minimap: SpatialMinimapLayers
    def __init__(self, screen: _Optional[_Union[SpatialScreenLayers, _Mapping]] = ..., minimap: _Optional[_Union[SpatialMinimapLayers, _Mapping]] = ...) -> None: ...

class SpatialMinimapLayers(_message.Message):
    __slots__ = ("height_map", "visibility_map", "camera", "player_id", "player_relative", "selected", "resources", "alerts", "buildable", "pathable")
    HEIGHT_MAP_FIELD_NUMBER: _ClassVar[int]
    VISIBILITY_MAP_FIELD_NUMBER: _ClassVar[int]
    CAMERA_FIELD_NUMBER: _ClassVar[int]
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    PLAYER_RELATIVE_FIELD_NUMBER: _ClassVar[int]
    SELECTED_FIELD_NUMBER: _ClassVar[int]
    RESOURCES_FIELD_NUMBER: _ClassVar[int]
    ALERTS_FIELD_NUMBER: _ClassVar[int]
    BUILDABLE_FIELD_NUMBER: _ClassVar[int]
    PATHABLE_FIELD_NUMBER: _ClassVar[int]
    height_map: ImageData
    visibility_map: ImageData
    camera: ImageData
    player_id: ImageData
    player_relative: ImageData
    selected: ImageData
    resources: ImageData
    alerts: ImageData
    buildable: ImageData
    pathable: ImageData
    def __init__(self, height_map: _Optional[_Union[ImageData, _Mapping]] = ..., visibility_map: _Optional[_Union[ImageData, _Mapping]] = ..., camera: _Optional[_Union[ImageData, _Mapping]] = ..., player_id: _Optional[_Union[ImageData, _Mapping]] = ..., player_relative: _Optional[_Union[ImageData, _Mapping]] = ..., selected: _Optional[_Union[ImageData, _Mapping]] = ..., resources: _Optional[_Union[ImageData, _Mapping]] = ..., alerts: _Optional[_Union[ImageData, _Mapping]] = ..., buildable: _Optional[_Union[ImageData, _Mapping]] = ..., pathable: _Optional[_Union[ImageData, _Mapping]] = ...) -> None: ...

class SpatialObjectBundle(_message.Message):
    __slots__ = ("unit_type", "player_id", "player_relative", "unit_category", "unit_hit_points", "unit_hit_points_ratio", "rank", "timed_state", "selected", "cloaked", "unit_density", "build_progress", "active", "powered")
    UNIT_TYPE_FIELD_NUMBER: _ClassVar[int]
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    PLAYER_RELATIVE_FIELD_NUMBER: _ClassVar[int]
    UNIT_CATEGORY_FIELD_NUMBER: _ClassVar[int]
    UNIT_HIT_POINTS_FIELD_NUMBER: _ClassVar[int]
    UNIT_HIT_POINTS_RATIO_FIELD_NUMBER: _ClassVar[int]
    RANK_FIELD_NUMBER: _ClassVar[int]
    TIMED_STATE_FIELD_NUMBER: _ClassVar[int]
    SELECTED_FIELD_NUMBER: _ClassVar[int]
    CLOAKED_FIELD_NUMBER: _ClassVar[int]
    UNIT_DENSITY_FIELD_NUMBER: _ClassVar[int]
    BUILD_PROGRESS_FIELD_NUMBER: _ClassVar[int]
    ACTIVE_FIELD_NUMBER: _ClassVar[int]
    POWERED_FIELD_NUMBER: _ClassVar[int]
    unit_type: ImageData
    player_id: ImageData
    player_relative: ImageData
    unit_category: ImageData
    unit_hit_points: ImageData
    unit_hit_points_ratio: ImageData
    rank: ImageData
    timed_state: ImageData
    selected: ImageData
    cloaked: ImageData
    unit_density: ImageData
    build_progress: ImageData
    active: ImageData
    powered: ImageData
    def __init__(self, unit_type: _Optional[_Union[ImageData, _Mapping]] = ..., player_id: _Optional[_Union[ImageData, _Mapping]] = ..., player_relative: _Optional[_Union[ImageData, _Mapping]] = ..., unit_category: _Optional[_Union[ImageData, _Mapping]] = ..., unit_hit_points: _Optional[_Union[ImageData, _Mapping]] = ..., unit_hit_points_ratio: _Optional[_Union[ImageData, _Mapping]] = ..., rank: _Optional[_Union[ImageData, _Mapping]] = ..., timed_state: _Optional[_Union[ImageData, _Mapping]] = ..., selected: _Optional[_Union[ImageData, _Mapping]] = ..., cloaked: _Optional[_Union[ImageData, _Mapping]] = ..., unit_density: _Optional[_Union[ImageData, _Mapping]] = ..., build_progress: _Optional[_Union[ImageData, _Mapping]] = ..., active: _Optional[_Union[ImageData, _Mapping]] = ..., powered: _Optional[_Union[ImageData, _Mapping]] = ...) -> None: ...

class SpatialScreenLayers(_message.Message):
    __slots__ = ("height_map", "visibility_map", "land_type", "resources", "overlay", "radiation", "effects", "buildable", "pathable", "placement", "ground_objects", "bridge_objects", "air_objects")
    HEIGHT_MAP_FIELD_NUMBER: _ClassVar[int]
    VISIBILITY_MAP_FIELD_NUMBER: _ClassVar[int]
    LAND_TYPE_FIELD_NUMBER: _ClassVar[int]
    RESOURCES_FIELD_NUMBER: _ClassVar[int]
    OVERLAY_FIELD_NUMBER: _ClassVar[int]
    RADIATION_FIELD_NUMBER: _ClassVar[int]
    EFFECTS_FIELD_NUMBER: _ClassVar[int]
    BUILDABLE_FIELD_NUMBER: _ClassVar[int]
    PATHABLE_FIELD_NUMBER: _ClassVar[int]
    PLACEMENT_FIELD_NUMBER: _ClassVar[int]
    GROUND_OBJECTS_FIELD_NUMBER: _ClassVar[int]
    BRIDGE_OBJECTS_FIELD_NUMBER: _ClassVar[int]
    AIR_OBJECTS_FIELD_NUMBER: _ClassVar[int]
    height_map: ImageData
    visibility_map: ImageData
    land_type: ImageData
    resources: ImageData
    overlay: ImageData
    radiation: ImageData
    effects: ImageData
    buildable: ImageData
    pathable: ImageData
    placement: ImageData
    ground_objects: SpatialObjectBundle
    bridge_objects: SpatialObjectBundle
    air_objects: SpatialObjectBundle
    def __init__(self, height_map: _Optional[_Union[ImageData, _Mapping]] = ..., visibility_map: _Optional[_Union[ImageData, _Mapping]] = ..., land_type: _Optional[_Union[ImageData, _Mapping]] = ..., resources: _Optional[_Union[ImageData, _Mapping]] = ..., overlay: _Optional[_Union[ImageData, _Mapping]] = ..., radiation: _Optional[_Union[ImageData, _Mapping]] = ..., effects: _Optional[_Union[ImageData, _Mapping]] = ..., buildable: _Optional[_Union[ImageData, _Mapping]] = ..., pathable: _Optional[_Union[ImageData, _Mapping]] = ..., placement: _Optional[_Union[ImageData, _Mapping]] = ..., ground_objects: _Optional[_Union[SpatialObjectBundle, _Mapping]] = ..., bridge_objects: _Optional[_Union[SpatialObjectBundle, _Mapping]] = ..., air_objects: _Optional[_Union[SpatialObjectBundle, _Mapping]] = ...) -> None: ...

class ObservationRaw(_message.Message):
    __slots__ = ("player", "units", "map_state", "snapshots", "events", "alerts", "effects", "projectiles", "control_groups", "beacons", "ferry_routes", "guard_zones")
    PLAYER_FIELD_NUMBER: _ClassVar[int]
    UNITS_FIELD_NUMBER: _ClassVar[int]
    MAP_STATE_FIELD_NUMBER: _ClassVar[int]
    SNAPSHOTS_FIELD_NUMBER: _ClassVar[int]
    EVENTS_FIELD_NUMBER: _ClassVar[int]
    ALERTS_FIELD_NUMBER: _ClassVar[int]
    EFFECTS_FIELD_NUMBER: _ClassVar[int]
    PROJECTILES_FIELD_NUMBER: _ClassVar[int]
    CONTROL_GROUPS_FIELD_NUMBER: _ClassVar[int]
    BEACONS_FIELD_NUMBER: _ClassVar[int]
    FERRY_ROUTES_FIELD_NUMBER: _ClassVar[int]
    GUARD_ZONES_FIELD_NUMBER: _ClassVar[int]
    player: PlayerRaw
    units: _containers.RepeatedCompositeFieldContainer[Unit]
    map_state: MapState
    snapshots: _containers.RepeatedCompositeFieldContainer[Snapshot]
    events: _containers.RepeatedCompositeFieldContainer[Event]
    alerts: _containers.RepeatedCompositeFieldContainer[Alert]
    effects: _containers.RepeatedCompositeFieldContainer[Effect]
    projectiles: _containers.RepeatedCompositeFieldContainer[Projectile]
    control_groups: _containers.RepeatedCompositeFieldContainer[ControlGroup]
    beacons: _containers.RepeatedCompositeFieldContainer[BeaconMarker]
    ferry_routes: _containers.RepeatedCompositeFieldContainer[FerryRoute]
    guard_zones: _containers.RepeatedCompositeFieldContainer[GuardZone]
    def __init__(self, player: _Optional[_Union[PlayerRaw, _Mapping]] = ..., units: _Optional[_Iterable[_Union[Unit, _Mapping]]] = ..., map_state: _Optional[_Union[MapState, _Mapping]] = ..., snapshots: _Optional[_Iterable[_Union[Snapshot, _Mapping]]] = ..., events: _Optional[_Iterable[_Union[Event, _Mapping]]] = ..., alerts: _Optional[_Iterable[_Union[Alert, _Mapping]]] = ..., effects: _Optional[_Iterable[_Union[Effect, _Mapping]]] = ..., projectiles: _Optional[_Iterable[_Union[Projectile, _Mapping]]] = ..., control_groups: _Optional[_Iterable[_Union[ControlGroup, _Mapping]]] = ..., beacons: _Optional[_Iterable[_Union[BeaconMarker, _Mapping]]] = ..., ferry_routes: _Optional[_Iterable[_Union[FerryRoute, _Mapping]]] = ..., guard_zones: _Optional[_Iterable[_Union[GuardZone, _Mapping]]] = ...) -> None: ...

class GuardZone(_message.Message):
    __slots__ = ("tag", "center", "kind")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[GuardZone.Kind]
        KIND_GROUND: _ClassVar[GuardZone.Kind]
        KIND_AIR: _ClassVar[GuardZone.Kind]
        KIND_FACTORY_GROUND: _ClassVar[GuardZone.Kind]
        KIND_FACTORY_AIR: _ClassVar[GuardZone.Kind]
        KIND_SUPPORT: _ClassVar[GuardZone.Kind]
    KIND_UNSPECIFIED: GuardZone.Kind
    KIND_GROUND: GuardZone.Kind
    KIND_AIR: GuardZone.Kind
    KIND_FACTORY_GROUND: GuardZone.Kind
    KIND_FACTORY_AIR: GuardZone.Kind
    KIND_SUPPORT: GuardZone.Kind
    TAG_FIELD_NUMBER: _ClassVar[int]
    CENTER_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    tag: int
    center: CellPoint
    kind: GuardZone.Kind
    def __init__(self, tag: _Optional[int] = ..., center: _Optional[_Union[CellPoint, _Mapping]] = ..., kind: _Optional[_Union[GuardZone.Kind, str]] = ...) -> None: ...

class FerryRoute(_message.Message):
    __slots__ = ("transport_tag", "pickup", "drop", "via", "leg")
    class Leg(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        LEG_UNSPECIFIED: _ClassVar[FerryRoute.Leg]
        LEG_LOADING: _ClassVar[FerryRoute.Leg]
        LEG_TO_DROP: _ClassVar[FerryRoute.Leg]
        LEG_UNLOADING: _ClassVar[FerryRoute.Leg]
        LEG_TO_PICKUP: _ClassVar[FerryRoute.Leg]
    LEG_UNSPECIFIED: FerryRoute.Leg
    LEG_LOADING: FerryRoute.Leg
    LEG_TO_DROP: FerryRoute.Leg
    LEG_UNLOADING: FerryRoute.Leg
    LEG_TO_PICKUP: FerryRoute.Leg
    TRANSPORT_TAG_FIELD_NUMBER: _ClassVar[int]
    PICKUP_FIELD_NUMBER: _ClassVar[int]
    DROP_FIELD_NUMBER: _ClassVar[int]
    VIA_FIELD_NUMBER: _ClassVar[int]
    LEG_FIELD_NUMBER: _ClassVar[int]
    transport_tag: int
    pickup: CellPoint
    drop: CellPoint
    via: _containers.RepeatedCompositeFieldContainer[CellPoint]
    leg: FerryRoute.Leg
    def __init__(self, transport_tag: _Optional[int] = ..., pickup: _Optional[_Union[CellPoint, _Mapping]] = ..., drop: _Optional[_Union[CellPoint, _Mapping]] = ..., via: _Optional[_Iterable[_Union[CellPoint, _Mapping]]] = ..., leg: _Optional[_Union[FerryRoute.Leg, str]] = ...) -> None: ...

class BeaconMarker(_message.Message):
    __slots__ = ("player_id", "slot", "cell", "selected")
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    SLOT_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    SELECTED_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    slot: int
    cell: CellPoint
    selected: bool
    def __init__(self, player_id: _Optional[int] = ..., slot: _Optional[int] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ..., selected: _Optional[bool] = ...) -> None: ...

class ControlGroup(_message.Message):
    __slots__ = ("index", "unit_tags")
    INDEX_FIELD_NUMBER: _ClassVar[int]
    UNIT_TAGS_FIELD_NUMBER: _ClassVar[int]
    index: int
    unit_tags: _containers.RepeatedScalarFieldContainer[int]
    def __init__(self, index: _Optional[int] = ..., unit_tags: _Optional[_Iterable[int]] = ...) -> None: ...

class PlayerRaw(_message.Message):
    __slots__ = ("production", "build_options", "ready_buildings", "superweapons", "superweapon_timers", "relations", "type_counts", "category_counts", "factories", "harvesters", "refineries", "idle_harvesters", "idle_factories", "camera")
    PRODUCTION_FIELD_NUMBER: _ClassVar[int]
    BUILD_OPTIONS_FIELD_NUMBER: _ClassVar[int]
    READY_BUILDINGS_FIELD_NUMBER: _ClassVar[int]
    SUPERWEAPONS_FIELD_NUMBER: _ClassVar[int]
    SUPERWEAPON_TIMERS_FIELD_NUMBER: _ClassVar[int]
    RELATIONS_FIELD_NUMBER: _ClassVar[int]
    TYPE_COUNTS_FIELD_NUMBER: _ClassVar[int]
    CATEGORY_COUNTS_FIELD_NUMBER: _ClassVar[int]
    FACTORIES_FIELD_NUMBER: _ClassVar[int]
    HARVESTERS_FIELD_NUMBER: _ClassVar[int]
    REFINERIES_FIELD_NUMBER: _ClassVar[int]
    IDLE_HARVESTERS_FIELD_NUMBER: _ClassVar[int]
    IDLE_FACTORIES_FIELD_NUMBER: _ClassVar[int]
    CAMERA_FIELD_NUMBER: _ClassVar[int]
    production: _containers.RepeatedCompositeFieldContainer[Production]
    build_options: _containers.RepeatedCompositeFieldContainer[BuildOption]
    ready_buildings: _containers.RepeatedScalarFieldContainer[str]
    superweapons: _containers.RepeatedCompositeFieldContainer[SuperWeaponState]
    superweapon_timers: _containers.RepeatedCompositeFieldContainer[SuperWeaponTimer]
    relations: _containers.RepeatedCompositeFieldContainer[Relation]
    type_counts: _containers.RepeatedCompositeFieldContainer[TypeCount]
    category_counts: _containers.RepeatedCompositeFieldContainer[CategoryCount]
    factories: _containers.RepeatedCompositeFieldContainer[FactoryCount]
    harvesters: int
    refineries: int
    idle_harvesters: int
    idle_factories: int
    camera: Camera
    def __init__(self, production: _Optional[_Iterable[_Union[Production, _Mapping]]] = ..., build_options: _Optional[_Iterable[_Union[BuildOption, _Mapping]]] = ..., ready_buildings: _Optional[_Iterable[str]] = ..., superweapons: _Optional[_Iterable[_Union[SuperWeaponState, _Mapping]]] = ..., superweapon_timers: _Optional[_Iterable[_Union[SuperWeaponTimer, _Mapping]]] = ..., relations: _Optional[_Iterable[_Union[Relation, _Mapping]]] = ..., type_counts: _Optional[_Iterable[_Union[TypeCount, _Mapping]]] = ..., category_counts: _Optional[_Iterable[_Union[CategoryCount, _Mapping]]] = ..., factories: _Optional[_Iterable[_Union[FactoryCount, _Mapping]]] = ..., harvesters: _Optional[int] = ..., refineries: _Optional[int] = ..., idle_harvesters: _Optional[int] = ..., idle_factories: _Optional[int] = ..., camera: _Optional[_Union[Camera, _Mapping]] = ...) -> None: ...

class Camera(_message.Message):
    __slots__ = ("x", "y", "width", "height", "revision", "screen_width", "screen_height", "minimap_width", "minimap_height")
    X_FIELD_NUMBER: _ClassVar[int]
    Y_FIELD_NUMBER: _ClassVar[int]
    WIDTH_FIELD_NUMBER: _ClassVar[int]
    HEIGHT_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    SCREEN_WIDTH_FIELD_NUMBER: _ClassVar[int]
    SCREEN_HEIGHT_FIELD_NUMBER: _ClassVar[int]
    MINIMAP_WIDTH_FIELD_NUMBER: _ClassVar[int]
    MINIMAP_HEIGHT_FIELD_NUMBER: _ClassVar[int]
    x: float
    y: float
    width: int
    height: int
    revision: int
    screen_width: int
    screen_height: int
    minimap_width: int
    minimap_height: int
    def __init__(self, x: _Optional[float] = ..., y: _Optional[float] = ..., width: _Optional[int] = ..., height: _Optional[int] = ..., revision: _Optional[int] = ..., screen_width: _Optional[int] = ..., screen_height: _Optional[int] = ..., minimap_width: _Optional[int] = ..., minimap_height: _Optional[int] = ...) -> None: ...

class CategoryCount(_message.Message):
    __slots__ = ("category", "owned", "on_map")
    CATEGORY_FIELD_NUMBER: _ClassVar[int]
    OWNED_FIELD_NUMBER: _ClassVar[int]
    ON_MAP_FIELD_NUMBER: _ClassVar[int]
    category: UnitCategory
    owned: int
    on_map: int
    def __init__(self, category: _Optional[_Union[UnitCategory, str]] = ..., owned: _Optional[int] = ..., on_map: _Optional[int] = ...) -> None: ...

class FactoryCount(_message.Message):
    __slots__ = ("factory_kind", "count")
    FACTORY_KIND_FIELD_NUMBER: _ClassVar[int]
    COUNT_FIELD_NUMBER: _ClassVar[int]
    factory_kind: str
    count: int
    def __init__(self, factory_kind: _Optional[str] = ..., count: _Optional[int] = ...) -> None: ...

class Production(_message.Message):
    __slots__ = ("factory_kind", "type", "progress_percent", "ready", "queued", "held", "factory")
    FACTORY_KIND_FIELD_NUMBER: _ClassVar[int]
    TYPE_FIELD_NUMBER: _ClassVar[int]
    PROGRESS_PERCENT_FIELD_NUMBER: _ClassVar[int]
    READY_FIELD_NUMBER: _ClassVar[int]
    QUEUED_FIELD_NUMBER: _ClassVar[int]
    HELD_FIELD_NUMBER: _ClassVar[int]
    FACTORY_FIELD_NUMBER: _ClassVar[int]
    factory_kind: str
    type: str
    progress_percent: int
    ready: bool
    queued: _containers.RepeatedScalarFieldContainer[str]
    held: bool
    factory: int
    def __init__(self, factory_kind: _Optional[str] = ..., type: _Optional[str] = ..., progress_percent: _Optional[int] = ..., ready: _Optional[bool] = ..., queued: _Optional[_Iterable[str]] = ..., held: _Optional[bool] = ..., factory: _Optional[int] = ...) -> None: ...

class BuildOption(_message.Message):
    __slots__ = ("type", "enabled", "cost", "at_build_limit", "reason", "factory_kind")
    TYPE_FIELD_NUMBER: _ClassVar[int]
    ENABLED_FIELD_NUMBER: _ClassVar[int]
    COST_FIELD_NUMBER: _ClassVar[int]
    AT_BUILD_LIMIT_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    FACTORY_KIND_FIELD_NUMBER: _ClassVar[int]
    type: str
    enabled: bool
    cost: int
    at_build_limit: bool
    reason: str
    factory_kind: str
    def __init__(self, type: _Optional[str] = ..., enabled: _Optional[bool] = ..., cost: _Optional[int] = ..., at_build_limit: _Optional[bool] = ..., reason: _Optional[str] = ..., factory_kind: _Optional[str] = ...) -> None: ...

class SuperWeaponState(_message.Message):
    __slots__ = ("type", "ready", "charge_percent", "recharge_frames", "suspended")
    TYPE_FIELD_NUMBER: _ClassVar[int]
    READY_FIELD_NUMBER: _ClassVar[int]
    CHARGE_PERCENT_FIELD_NUMBER: _ClassVar[int]
    RECHARGE_FRAMES_FIELD_NUMBER: _ClassVar[int]
    SUSPENDED_FIELD_NUMBER: _ClassVar[int]
    type: str
    ready: bool
    charge_percent: int
    recharge_frames: int
    suspended: bool
    def __init__(self, type: _Optional[str] = ..., ready: _Optional[bool] = ..., charge_percent: _Optional[int] = ..., recharge_frames: _Optional[int] = ..., suspended: _Optional[bool] = ...) -> None: ...

class SuperWeaponTimer(_message.Message):
    __slots__ = ("player_id", "type", "frames_left")
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    TYPE_FIELD_NUMBER: _ClassVar[int]
    FRAMES_LEFT_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    type: str
    frames_left: int
    def __init__(self, player_id: _Optional[int] = ..., type: _Optional[str] = ..., frames_left: _Optional[int] = ...) -> None: ...

class Relation(_message.Message):
    __slots__ = ("player_id", "alliance")
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    ALLIANCE_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    alliance: Alliance
    def __init__(self, player_id: _Optional[int] = ..., alliance: _Optional[_Union[Alliance, str]] = ...) -> None: ...

class TypeCount(_message.Message):
    __slots__ = ("type", "count")
    TYPE_FIELD_NUMBER: _ClassVar[int]
    COUNT_FIELD_NUMBER: _ClassVar[int]
    type: str
    count: int
    def __init__(self, type: _Optional[str] = ..., count: _Optional[int] = ...) -> None: ...

class Target(_message.Message):
    __slots__ = ("tag", "cell", "unreadable")
    TAG_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    UNREADABLE_FIELD_NUMBER: _ClassVar[int]
    tag: int
    cell: CellPoint
    unreadable: bool
    def __init__(self, tag: _Optional[int] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ..., unreadable: _Optional[bool] = ...) -> None: ...

class Unit(_message.Message):
    __slots__ = ("tag", "unit_type", "owner", "category", "alliance", "pos", "cell", "health", "health_max", "health_percent", "under_construction", "door_open", "animating", "facing", "turret_facing", "rank", "experience", "mission", "target", "destination", "weapon_ready", "ammo", "storage", "transport", "passenger_count", "transport_space_left", "cloaked", "moving", "deployed", "online", "parasite", "disguise_type", "disguise_owner", "layer", "armor", "sub_cell", "build_progress", "queued_mission", "suspended_mission", "archive_target", "weapon_cooldown_frames", "passengers", "weapon", "secondary_weapon", "sight_range", "sensor_range", "detects_cloak", "detects_disguise", "rally_point", "primary_factory", "repairing", "selling", "mind_controlled_by", "mind_controlling", "spawn_count", "slave_count", "iron_curtain_frames", "emp_frames", "berserk_frames", "temporal", "force_shield_frames", "harvest_state", "dock")
    TAG_FIELD_NUMBER: _ClassVar[int]
    UNIT_TYPE_FIELD_NUMBER: _ClassVar[int]
    OWNER_FIELD_NUMBER: _ClassVar[int]
    CATEGORY_FIELD_NUMBER: _ClassVar[int]
    ALLIANCE_FIELD_NUMBER: _ClassVar[int]
    POS_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    HEALTH_FIELD_NUMBER: _ClassVar[int]
    HEALTH_MAX_FIELD_NUMBER: _ClassVar[int]
    HEALTH_PERCENT_FIELD_NUMBER: _ClassVar[int]
    UNDER_CONSTRUCTION_FIELD_NUMBER: _ClassVar[int]
    DOOR_OPEN_FIELD_NUMBER: _ClassVar[int]
    ANIMATING_FIELD_NUMBER: _ClassVar[int]
    FACING_FIELD_NUMBER: _ClassVar[int]
    TURRET_FACING_FIELD_NUMBER: _ClassVar[int]
    RANK_FIELD_NUMBER: _ClassVar[int]
    EXPERIENCE_FIELD_NUMBER: _ClassVar[int]
    MISSION_FIELD_NUMBER: _ClassVar[int]
    TARGET_FIELD_NUMBER: _ClassVar[int]
    DESTINATION_FIELD_NUMBER: _ClassVar[int]
    WEAPON_READY_FIELD_NUMBER: _ClassVar[int]
    AMMO_FIELD_NUMBER: _ClassVar[int]
    STORAGE_FIELD_NUMBER: _ClassVar[int]
    TRANSPORT_FIELD_NUMBER: _ClassVar[int]
    PASSENGER_COUNT_FIELD_NUMBER: _ClassVar[int]
    TRANSPORT_SPACE_LEFT_FIELD_NUMBER: _ClassVar[int]
    CLOAKED_FIELD_NUMBER: _ClassVar[int]
    MOVING_FIELD_NUMBER: _ClassVar[int]
    DEPLOYED_FIELD_NUMBER: _ClassVar[int]
    ONLINE_FIELD_NUMBER: _ClassVar[int]
    PARASITE_FIELD_NUMBER: _ClassVar[int]
    DISGUISE_TYPE_FIELD_NUMBER: _ClassVar[int]
    DISGUISE_OWNER_FIELD_NUMBER: _ClassVar[int]
    LAYER_FIELD_NUMBER: _ClassVar[int]
    ARMOR_FIELD_NUMBER: _ClassVar[int]
    SUB_CELL_FIELD_NUMBER: _ClassVar[int]
    BUILD_PROGRESS_FIELD_NUMBER: _ClassVar[int]
    QUEUED_MISSION_FIELD_NUMBER: _ClassVar[int]
    SUSPENDED_MISSION_FIELD_NUMBER: _ClassVar[int]
    ARCHIVE_TARGET_FIELD_NUMBER: _ClassVar[int]
    WEAPON_COOLDOWN_FRAMES_FIELD_NUMBER: _ClassVar[int]
    PASSENGERS_FIELD_NUMBER: _ClassVar[int]
    WEAPON_FIELD_NUMBER: _ClassVar[int]
    SECONDARY_WEAPON_FIELD_NUMBER: _ClassVar[int]
    SIGHT_RANGE_FIELD_NUMBER: _ClassVar[int]
    SENSOR_RANGE_FIELD_NUMBER: _ClassVar[int]
    DETECTS_CLOAK_FIELD_NUMBER: _ClassVar[int]
    DETECTS_DISGUISE_FIELD_NUMBER: _ClassVar[int]
    RALLY_POINT_FIELD_NUMBER: _ClassVar[int]
    PRIMARY_FACTORY_FIELD_NUMBER: _ClassVar[int]
    REPAIRING_FIELD_NUMBER: _ClassVar[int]
    SELLING_FIELD_NUMBER: _ClassVar[int]
    MIND_CONTROLLED_BY_FIELD_NUMBER: _ClassVar[int]
    MIND_CONTROLLING_FIELD_NUMBER: _ClassVar[int]
    SPAWN_COUNT_FIELD_NUMBER: _ClassVar[int]
    SLAVE_COUNT_FIELD_NUMBER: _ClassVar[int]
    IRON_CURTAIN_FRAMES_FIELD_NUMBER: _ClassVar[int]
    EMP_FRAMES_FIELD_NUMBER: _ClassVar[int]
    BERSERK_FRAMES_FIELD_NUMBER: _ClassVar[int]
    TEMPORAL_FIELD_NUMBER: _ClassVar[int]
    FORCE_SHIELD_FRAMES_FIELD_NUMBER: _ClassVar[int]
    HARVEST_STATE_FIELD_NUMBER: _ClassVar[int]
    DOCK_FIELD_NUMBER: _ClassVar[int]
    tag: int
    unit_type: str
    owner: int
    category: UnitCategory
    alliance: Alliance
    pos: Point
    cell: CellPoint
    health: int
    health_max: int
    health_percent: int
    under_construction: bool
    door_open: bool
    animating: bool
    facing: int
    turret_facing: int
    rank: int
    experience: int
    mission: int
    target: Target
    destination: Target
    weapon_ready: bool
    ammo: int
    storage: int
    transport: int
    passenger_count: int
    transport_space_left: int
    cloaked: bool
    moving: bool
    deployed: bool
    online: bool
    parasite: int
    disguise_type: str
    disguise_owner: int
    layer: int
    armor: str
    sub_cell: int
    build_progress: int
    queued_mission: int
    suspended_mission: int
    archive_target: Target
    weapon_cooldown_frames: int
    passengers: _containers.RepeatedCompositeFieldContainer[Passenger]
    weapon: str
    secondary_weapon: str
    sight_range: int
    sensor_range: int
    detects_cloak: bool
    detects_disguise: bool
    rally_point: Target
    primary_factory: bool
    repairing: bool
    selling: bool
    mind_controlled_by: int
    mind_controlling: _containers.RepeatedScalarFieldContainer[int]
    spawn_count: int
    slave_count: int
    iron_curtain_frames: int
    emp_frames: int
    berserk_frames: int
    temporal: bool
    force_shield_frames: int
    harvest_state: int
    dock: int
    def __init__(self, tag: _Optional[int] = ..., unit_type: _Optional[str] = ..., owner: _Optional[int] = ..., category: _Optional[_Union[UnitCategory, str]] = ..., alliance: _Optional[_Union[Alliance, str]] = ..., pos: _Optional[_Union[Point, _Mapping]] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ..., health: _Optional[int] = ..., health_max: _Optional[int] = ..., health_percent: _Optional[int] = ..., under_construction: _Optional[bool] = ..., door_open: _Optional[bool] = ..., animating: _Optional[bool] = ..., facing: _Optional[int] = ..., turret_facing: _Optional[int] = ..., rank: _Optional[int] = ..., experience: _Optional[int] = ..., mission: _Optional[int] = ..., target: _Optional[_Union[Target, _Mapping]] = ..., destination: _Optional[_Union[Target, _Mapping]] = ..., weapon_ready: _Optional[bool] = ..., ammo: _Optional[int] = ..., storage: _Optional[int] = ..., transport: _Optional[int] = ..., passenger_count: _Optional[int] = ..., transport_space_left: _Optional[int] = ..., cloaked: _Optional[bool] = ..., moving: _Optional[bool] = ..., deployed: _Optional[bool] = ..., online: _Optional[bool] = ..., parasite: _Optional[int] = ..., disguise_type: _Optional[str] = ..., disguise_owner: _Optional[int] = ..., layer: _Optional[int] = ..., armor: _Optional[str] = ..., sub_cell: _Optional[int] = ..., build_progress: _Optional[int] = ..., queued_mission: _Optional[int] = ..., suspended_mission: _Optional[int] = ..., archive_target: _Optional[_Union[Target, _Mapping]] = ..., weapon_cooldown_frames: _Optional[int] = ..., passengers: _Optional[_Iterable[_Union[Passenger, _Mapping]]] = ..., weapon: _Optional[str] = ..., secondary_weapon: _Optional[str] = ..., sight_range: _Optional[int] = ..., sensor_range: _Optional[int] = ..., detects_cloak: _Optional[bool] = ..., detects_disguise: _Optional[bool] = ..., rally_point: _Optional[_Union[Target, _Mapping]] = ..., primary_factory: _Optional[bool] = ..., repairing: _Optional[bool] = ..., selling: _Optional[bool] = ..., mind_controlled_by: _Optional[int] = ..., mind_controlling: _Optional[_Iterable[int]] = ..., spawn_count: _Optional[int] = ..., slave_count: _Optional[int] = ..., iron_curtain_frames: _Optional[int] = ..., emp_frames: _Optional[int] = ..., berserk_frames: _Optional[int] = ..., temporal: _Optional[bool] = ..., force_shield_frames: _Optional[int] = ..., harvest_state: _Optional[int] = ..., dock: _Optional[int] = ...) -> None: ...

class Passenger(_message.Message):
    __slots__ = ("tag", "unit_type", "health", "health_max")
    TAG_FIELD_NUMBER: _ClassVar[int]
    UNIT_TYPE_FIELD_NUMBER: _ClassVar[int]
    HEALTH_FIELD_NUMBER: _ClassVar[int]
    HEALTH_MAX_FIELD_NUMBER: _ClassVar[int]
    tag: int
    unit_type: str
    health: int
    health_max: int
    def __init__(self, tag: _Optional[int] = ..., unit_type: _Optional[str] = ..., health: _Optional[int] = ..., health_max: _Optional[int] = ...) -> None: ...

class MapState(_message.Message):
    __slots__ = ("visibility", "ore", "overlay", "obstructed", "gems", "radiation", "crate", "terrain_changes", "gap_cover")
    VISIBILITY_FIELD_NUMBER: _ClassVar[int]
    ORE_FIELD_NUMBER: _ClassVar[int]
    OVERLAY_FIELD_NUMBER: _ClassVar[int]
    OBSTRUCTED_FIELD_NUMBER: _ClassVar[int]
    GEMS_FIELD_NUMBER: _ClassVar[int]
    RADIATION_FIELD_NUMBER: _ClassVar[int]
    CRATE_FIELD_NUMBER: _ClassVar[int]
    TERRAIN_CHANGES_FIELD_NUMBER: _ClassVar[int]
    GAP_COVER_FIELD_NUMBER: _ClassVar[int]
    visibility: ImageData
    ore: ImageData
    overlay: ImageData
    obstructed: ImageData
    gems: ImageData
    radiation: ImageData
    crate: ImageData
    terrain_changes: _containers.RepeatedCompositeFieldContainer[TerrainChange]
    gap_cover: ImageData
    def __init__(self, visibility: _Optional[_Union[ImageData, _Mapping]] = ..., ore: _Optional[_Union[ImageData, _Mapping]] = ..., overlay: _Optional[_Union[ImageData, _Mapping]] = ..., obstructed: _Optional[_Union[ImageData, _Mapping]] = ..., gems: _Optional[_Union[ImageData, _Mapping]] = ..., radiation: _Optional[_Union[ImageData, _Mapping]] = ..., crate: _Optional[_Union[ImageData, _Mapping]] = ..., terrain_changes: _Optional[_Iterable[_Union[TerrainChange, _Mapping]]] = ..., gap_cover: _Optional[_Union[ImageData, _Mapping]] = ...) -> None: ...

class TerrainChange(_message.Message):
    __slots__ = ("cell", "height", "land_type", "zones")
    CELL_FIELD_NUMBER: _ClassVar[int]
    HEIGHT_FIELD_NUMBER: _ClassVar[int]
    LAND_TYPE_FIELD_NUMBER: _ClassVar[int]
    ZONES_FIELD_NUMBER: _ClassVar[int]
    cell: CellPoint
    height: int
    land_type: int
    zones: _containers.RepeatedScalarFieldContainer[int]
    def __init__(self, cell: _Optional[_Union[CellPoint, _Mapping]] = ..., height: _Optional[int] = ..., land_type: _Optional[int] = ..., zones: _Optional[_Iterable[int]] = ...) -> None: ...

class Event(_message.Message):
    __slots__ = ("sequence", "game_loop", "kind", "subject", "other", "value", "value2", "cell", "unit_type", "owner")
    SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    SUBJECT_FIELD_NUMBER: _ClassVar[int]
    OTHER_FIELD_NUMBER: _ClassVar[int]
    VALUE_FIELD_NUMBER: _ClassVar[int]
    VALUE2_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    UNIT_TYPE_FIELD_NUMBER: _ClassVar[int]
    OWNER_FIELD_NUMBER: _ClassVar[int]
    sequence: int
    game_loop: int
    kind: EventKind
    subject: int
    other: int
    value: int
    value2: int
    cell: CellPoint
    unit_type: str
    owner: int
    def __init__(self, sequence: _Optional[int] = ..., game_loop: _Optional[int] = ..., kind: _Optional[_Union[EventKind, str]] = ..., subject: _Optional[int] = ..., other: _Optional[int] = ..., value: _Optional[int] = ..., value2: _Optional[int] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ..., unit_type: _Optional[str] = ..., owner: _Optional[int] = ...) -> None: ...

class Alert(_message.Message):
    __slots__ = ("sequence", "game_loop", "kind", "cell", "unit_type", "player_id", "text", "eva")
    SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    UNIT_TYPE_FIELD_NUMBER: _ClassVar[int]
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    EVA_FIELD_NUMBER: _ClassVar[int]
    sequence: int
    game_loop: int
    kind: AlertKind
    cell: CellPoint
    unit_type: str
    player_id: int
    text: str
    eva: str
    def __init__(self, sequence: _Optional[int] = ..., game_loop: _Optional[int] = ..., kind: _Optional[_Union[AlertKind, str]] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ..., unit_type: _Optional[str] = ..., player_id: _Optional[int] = ..., text: _Optional[str] = ..., eva: _Optional[str] = ...) -> None: ...

class Effect(_message.Message):
    __slots__ = ("kind", "cells", "center", "radius_cells", "owner", "alliance", "frames_left")
    KIND_FIELD_NUMBER: _ClassVar[int]
    CELLS_FIELD_NUMBER: _ClassVar[int]
    CENTER_FIELD_NUMBER: _ClassVar[int]
    RADIUS_CELLS_FIELD_NUMBER: _ClassVar[int]
    OWNER_FIELD_NUMBER: _ClassVar[int]
    ALLIANCE_FIELD_NUMBER: _ClassVar[int]
    FRAMES_LEFT_FIELD_NUMBER: _ClassVar[int]
    kind: EffectKind
    cells: _containers.RepeatedCompositeFieldContainer[CellPoint]
    center: CellPoint
    radius_cells: int
    owner: int
    alliance: Alliance
    frames_left: int
    def __init__(self, kind: _Optional[_Union[EffectKind, str]] = ..., cells: _Optional[_Iterable[_Union[CellPoint, _Mapping]]] = ..., center: _Optional[_Union[CellPoint, _Mapping]] = ..., radius_cells: _Optional[int] = ..., owner: _Optional[int] = ..., alliance: _Optional[_Union[Alliance, str]] = ..., frames_left: _Optional[int] = ...) -> None: ...

class Projectile(_message.Message):
    __slots__ = ("type", "pos", "owner")
    TYPE_FIELD_NUMBER: _ClassVar[int]
    POS_FIELD_NUMBER: _ClassVar[int]
    OWNER_FIELD_NUMBER: _ClassVar[int]
    type: str
    pos: Point
    owner: int
    def __init__(self, type: _Optional[str] = ..., pos: _Optional[_Union[Point, _Mapping]] = ..., owner: _Optional[int] = ...) -> None: ...

class Snapshot(_message.Message):
    __slots__ = ("unit_type", "owner", "cell")
    UNIT_TYPE_FIELD_NUMBER: _ClassVar[int]
    OWNER_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    unit_type: str
    owner: int
    cell: CellPoint
    def __init__(self, unit_type: _Optional[str] = ..., owner: _Optional[int] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ...) -> None: ...

class RequestAction(_message.Message):
    __slots__ = ("actions",)
    ACTIONS_FIELD_NUMBER: _ClassVar[int]
    actions: _containers.RepeatedCompositeFieldContainer[Action]
    def __init__(self, actions: _Optional[_Iterable[_Union[Action, _Mapping]]] = ...) -> None: ...

class Action(_message.Message):
    __slots__ = ("action_id", "camera_revision", "order", "cheer", "resign", "diplomacy", "chat", "smart", "selection", "plan", "mode", "sidebar_tab", "sidebar_scroll", "cameo_click", "camera_move", "camera", "ui_mode", "taunt", "delete_marked", "fire_tactical_sw", "auto_load", "select_point", "select_rect", "spatial_order", "unit_command", "place_building", "super_weapon_target", "right_click", "formation_line")
    ACTION_ID_FIELD_NUMBER: _ClassVar[int]
    CAMERA_REVISION_FIELD_NUMBER: _ClassVar[int]
    ORDER_FIELD_NUMBER: _ClassVar[int]
    CHEER_FIELD_NUMBER: _ClassVar[int]
    RESIGN_FIELD_NUMBER: _ClassVar[int]
    DIPLOMACY_FIELD_NUMBER: _ClassVar[int]
    CHAT_FIELD_NUMBER: _ClassVar[int]
    SMART_FIELD_NUMBER: _ClassVar[int]
    SELECTION_FIELD_NUMBER: _ClassVar[int]
    PLAN_FIELD_NUMBER: _ClassVar[int]
    MODE_FIELD_NUMBER: _ClassVar[int]
    SIDEBAR_TAB_FIELD_NUMBER: _ClassVar[int]
    SIDEBAR_SCROLL_FIELD_NUMBER: _ClassVar[int]
    CAMEO_CLICK_FIELD_NUMBER: _ClassVar[int]
    CAMERA_MOVE_FIELD_NUMBER: _ClassVar[int]
    CAMERA_FIELD_NUMBER: _ClassVar[int]
    UI_MODE_FIELD_NUMBER: _ClassVar[int]
    TAUNT_FIELD_NUMBER: _ClassVar[int]
    DELETE_MARKED_FIELD_NUMBER: _ClassVar[int]
    FIRE_TACTICAL_SW_FIELD_NUMBER: _ClassVar[int]
    AUTO_LOAD_FIELD_NUMBER: _ClassVar[int]
    SELECT_POINT_FIELD_NUMBER: _ClassVar[int]
    SELECT_RECT_FIELD_NUMBER: _ClassVar[int]
    SPATIAL_ORDER_FIELD_NUMBER: _ClassVar[int]
    UNIT_COMMAND_FIELD_NUMBER: _ClassVar[int]
    PLACE_BUILDING_FIELD_NUMBER: _ClassVar[int]
    SUPER_WEAPON_TARGET_FIELD_NUMBER: _ClassVar[int]
    RIGHT_CLICK_FIELD_NUMBER: _ClassVar[int]
    FORMATION_LINE_FIELD_NUMBER: _ClassVar[int]
    action_id: int
    camera_revision: int
    order: ActionRawOrder
    cheer: ActionCheer
    resign: ActionResign
    diplomacy: ActionDiplomacy
    chat: ActionChat
    smart: ActionSmart
    selection: ActionSelection
    plan: ActionRawPlan
    mode: ActionToggleMode
    sidebar_tab: ActionSidebarTab
    sidebar_scroll: ActionSidebarScroll
    cameo_click: ActionCameoClick
    camera_move: ActionCameraMove
    camera: ActionCamera
    ui_mode: ActionUiMode
    taunt: ActionTaunt
    delete_marked: ActionDeleteMarked
    fire_tactical_sw: ActionFireTacticalSw
    auto_load: ActionAutoLoad
    select_point: ActionSelectPoint
    select_rect: ActionSelectRect
    spatial_order: ActionSpatialOrder
    unit_command: ActionUnitCommand
    place_building: ActionPlaceBuilding
    super_weapon_target: ActionSuperWeaponTarget
    right_click: ActionRightClick
    formation_line: ActionFormationLine
    def __init__(self, action_id: _Optional[int] = ..., camera_revision: _Optional[int] = ..., order: _Optional[_Union[ActionRawOrder, _Mapping]] = ..., cheer: _Optional[_Union[ActionCheer, _Mapping]] = ..., resign: _Optional[_Union[ActionResign, _Mapping]] = ..., diplomacy: _Optional[_Union[ActionDiplomacy, _Mapping]] = ..., chat: _Optional[_Union[ActionChat, _Mapping]] = ..., smart: _Optional[_Union[ActionSmart, _Mapping]] = ..., selection: _Optional[_Union[ActionSelection, _Mapping]] = ..., plan: _Optional[_Union[ActionRawPlan, _Mapping]] = ..., mode: _Optional[_Union[ActionToggleMode, _Mapping]] = ..., sidebar_tab: _Optional[_Union[ActionSidebarTab, _Mapping]] = ..., sidebar_scroll: _Optional[_Union[ActionSidebarScroll, _Mapping]] = ..., cameo_click: _Optional[_Union[ActionCameoClick, _Mapping]] = ..., camera_move: _Optional[_Union[ActionCameraMove, _Mapping]] = ..., camera: _Optional[_Union[ActionCamera, _Mapping]] = ..., ui_mode: _Optional[_Union[ActionUiMode, _Mapping]] = ..., taunt: _Optional[_Union[ActionTaunt, _Mapping]] = ..., delete_marked: _Optional[_Union[ActionDeleteMarked, _Mapping]] = ..., fire_tactical_sw: _Optional[_Union[ActionFireTacticalSw, _Mapping]] = ..., auto_load: _Optional[_Union[ActionAutoLoad, _Mapping]] = ..., select_point: _Optional[_Union[ActionSelectPoint, _Mapping]] = ..., select_rect: _Optional[_Union[ActionSelectRect, _Mapping]] = ..., spatial_order: _Optional[_Union[ActionSpatialOrder, _Mapping]] = ..., unit_command: _Optional[_Union[ActionUnitCommand, _Mapping]] = ..., place_building: _Optional[_Union[ActionPlaceBuilding, _Mapping]] = ..., super_weapon_target: _Optional[_Union[ActionSuperWeaponTarget, _Mapping]] = ..., right_click: _Optional[_Union[ActionRightClick, _Mapping]] = ..., formation_line: _Optional[_Union[ActionFormationLine, _Mapping]] = ...) -> None: ...

class ActionCamera(_message.Message):
    __slots__ = ("kind", "slot", "dx", "dy")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[ActionCamera.Kind]
        KIND_CENTER_BASE: _ClassVar[ActionCamera.Kind]
        KIND_CENTER_VIEW: _ClassVar[ActionCamera.Kind]
        KIND_BOOKMARK_SET: _ClassVar[ActionCamera.Kind]
        KIND_BOOKMARK_RECALL: _ClassVar[ActionCamera.Kind]
        KIND_RADAR_EVENT: _ClassVar[ActionCamera.Kind]
        KIND_FOLLOW: _ClassVar[ActionCamera.Kind]
        KIND_SCROLL: _ClassVar[ActionCamera.Kind]
    KIND_UNSPECIFIED: ActionCamera.Kind
    KIND_CENTER_BASE: ActionCamera.Kind
    KIND_CENTER_VIEW: ActionCamera.Kind
    KIND_BOOKMARK_SET: ActionCamera.Kind
    KIND_BOOKMARK_RECALL: ActionCamera.Kind
    KIND_RADAR_EVENT: ActionCamera.Kind
    KIND_FOLLOW: ActionCamera.Kind
    KIND_SCROLL: ActionCamera.Kind
    KIND_FIELD_NUMBER: _ClassVar[int]
    SLOT_FIELD_NUMBER: _ClassVar[int]
    DX_FIELD_NUMBER: _ClassVar[int]
    DY_FIELD_NUMBER: _ClassVar[int]
    kind: ActionCamera.Kind
    slot: int
    dx: int
    dy: int
    def __init__(self, kind: _Optional[_Union[ActionCamera.Kind, str]] = ..., slot: _Optional[int] = ..., dx: _Optional[int] = ..., dy: _Optional[int] = ...) -> None: ...

class ActionUiMode(_message.Message):
    __slots__ = ("mode", "on")
    class Mode(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        MODE_UNSPECIFIED: _ClassVar[ActionUiMode.Mode]
        MODE_FORMATION_LINE: _ClassVar[ActionUiMode.Mode]
        MODE_FORMATION_LOCK: _ClassVar[ActionUiMode.Mode]
        MODE_FERRY: _ClassVar[ActionUiMode.Mode]
        MODE_GUARD_ZONE: _ClassVar[ActionUiMode.Mode]
        MODE_FERRY_WAYPOINT: _ClassVar[ActionUiMode.Mode]
        MODE_GUARD_SUPPORT: _ClassVar[ActionUiMode.Mode]
    MODE_UNSPECIFIED: ActionUiMode.Mode
    MODE_FORMATION_LINE: ActionUiMode.Mode
    MODE_FORMATION_LOCK: ActionUiMode.Mode
    MODE_FERRY: ActionUiMode.Mode
    MODE_GUARD_ZONE: ActionUiMode.Mode
    MODE_FERRY_WAYPOINT: ActionUiMode.Mode
    MODE_GUARD_SUPPORT: ActionUiMode.Mode
    MODE_FIELD_NUMBER: _ClassVar[int]
    ON_FIELD_NUMBER: _ClassVar[int]
    mode: ActionUiMode.Mode
    on: bool
    def __init__(self, mode: _Optional[_Union[ActionUiMode.Mode, str]] = ..., on: _Optional[bool] = ...) -> None: ...

class ActionTaunt(_message.Message):
    __slots__ = ("number",)
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    number: int
    def __init__(self, number: _Optional[int] = ...) -> None: ...

class ActionDeleteMarked(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ActionFireTacticalSw(_message.Message):
    __slots__ = ("index",)
    INDEX_FIELD_NUMBER: _ClassVar[int]
    index: int
    def __init__(self, index: _Optional[int] = ...) -> None: ...

class ActionAutoLoad(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ActionCameraMove(_message.Message):
    __slots__ = ("center", "minimap_point", "screen_point")
    CENTER_FIELD_NUMBER: _ClassVar[int]
    MINIMAP_POINT_FIELD_NUMBER: _ClassVar[int]
    SCREEN_POINT_FIELD_NUMBER: _ClassVar[int]
    center: Point
    minimap_point: SpatialPoint
    screen_point: SpatialPoint
    def __init__(self, center: _Optional[_Union[Point, _Mapping]] = ..., minimap_point: _Optional[_Union[SpatialPoint, _Mapping]] = ..., screen_point: _Optional[_Union[SpatialPoint, _Mapping]] = ...) -> None: ...

class ActionSelectPoint(_message.Message):
    __slots__ = ("point", "mode")
    class Mode(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        MODE_UNSPECIFIED: _ClassVar[ActionSelectPoint.Mode]
        MODE_SELECT: _ClassVar[ActionSelectPoint.Mode]
        MODE_TOGGLE: _ClassVar[ActionSelectPoint.Mode]
        MODE_ALL_TYPE_SCREEN: _ClassVar[ActionSelectPoint.Mode]
        MODE_ALL_TYPE_MAP: _ClassVar[ActionSelectPoint.Mode]
    MODE_UNSPECIFIED: ActionSelectPoint.Mode
    MODE_SELECT: ActionSelectPoint.Mode
    MODE_TOGGLE: ActionSelectPoint.Mode
    MODE_ALL_TYPE_SCREEN: ActionSelectPoint.Mode
    MODE_ALL_TYPE_MAP: ActionSelectPoint.Mode
    POINT_FIELD_NUMBER: _ClassVar[int]
    MODE_FIELD_NUMBER: _ClassVar[int]
    point: SpatialPoint
    mode: ActionSelectPoint.Mode
    def __init__(self, point: _Optional[_Union[SpatialPoint, _Mapping]] = ..., mode: _Optional[_Union[ActionSelectPoint.Mode, str]] = ...) -> None: ...

class SpatialRect(_message.Message):
    __slots__ = ("p0", "p1")
    P0_FIELD_NUMBER: _ClassVar[int]
    P1_FIELD_NUMBER: _ClassVar[int]
    p0: SpatialPoint
    p1: SpatialPoint
    def __init__(self, p0: _Optional[_Union[SpatialPoint, _Mapping]] = ..., p1: _Optional[_Union[SpatialPoint, _Mapping]] = ...) -> None: ...

class ActionSelectRect(_message.Message):
    __slots__ = ("rects", "add")
    RECTS_FIELD_NUMBER: _ClassVar[int]
    ADD_FIELD_NUMBER: _ClassVar[int]
    rects: _containers.RepeatedCompositeFieldContainer[SpatialRect]
    add: bool
    def __init__(self, rects: _Optional[_Iterable[_Union[SpatialRect, _Mapping]]] = ..., add: _Optional[bool] = ...) -> None: ...

class ActionSpatialOrder(_message.Message):
    __slots__ = ("point", "on_minimap", "modifiers")
    POINT_FIELD_NUMBER: _ClassVar[int]
    ON_MINIMAP_FIELD_NUMBER: _ClassVar[int]
    MODIFIERS_FIELD_NUMBER: _ClassVar[int]
    point: SpatialPoint
    on_minimap: bool
    modifiers: CursorModifiers
    def __init__(self, point: _Optional[_Union[SpatialPoint, _Mapping]] = ..., on_minimap: _Optional[bool] = ..., modifiers: _Optional[_Union[CursorModifiers, _Mapping]] = ...) -> None: ...

class ActionUnitCommand(_message.Message):
    __slots__ = ("command", "point", "on_minimap")
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    POINT_FIELD_NUMBER: _ClassVar[int]
    ON_MINIMAP_FIELD_NUMBER: _ClassVar[int]
    command: int
    point: SpatialPoint
    on_minimap: bool
    def __init__(self, command: _Optional[int] = ..., point: _Optional[_Union[SpatialPoint, _Mapping]] = ..., on_minimap: _Optional[bool] = ...) -> None: ...

class ActionPlaceBuilding(_message.Message):
    __slots__ = ("point", "on_minimap")
    POINT_FIELD_NUMBER: _ClassVar[int]
    ON_MINIMAP_FIELD_NUMBER: _ClassVar[int]
    point: SpatialPoint
    on_minimap: bool
    def __init__(self, point: _Optional[_Union[SpatialPoint, _Mapping]] = ..., on_minimap: _Optional[bool] = ...) -> None: ...

class ActionSuperWeaponTarget(_message.Message):
    __slots__ = ("point", "on_minimap")
    POINT_FIELD_NUMBER: _ClassVar[int]
    ON_MINIMAP_FIELD_NUMBER: _ClassVar[int]
    point: SpatialPoint
    on_minimap: bool
    def __init__(self, point: _Optional[_Union[SpatialPoint, _Mapping]] = ..., on_minimap: _Optional[bool] = ...) -> None: ...

class ActionRightClick(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ActionFormationLine(_message.Message):
    __slots__ = ("path", "block")
    PATH_FIELD_NUMBER: _ClassVar[int]
    BLOCK_FIELD_NUMBER: _ClassVar[int]
    path: _containers.RepeatedCompositeFieldContainer[SpatialPoint]
    block: bool
    def __init__(self, path: _Optional[_Iterable[_Union[SpatialPoint, _Mapping]]] = ..., block: _Optional[bool] = ...) -> None: ...

class ActionSidebarTab(_message.Message):
    __slots__ = ("tab",)
    TAB_FIELD_NUMBER: _ClassVar[int]
    tab: SidebarTab
    def __init__(self, tab: _Optional[_Union[SidebarTab, str]] = ...) -> None: ...

class ActionSidebarScroll(_message.Message):
    __slots__ = ("rows",)
    ROWS_FIELD_NUMBER: _ClassVar[int]
    rows: int
    def __init__(self, rows: _Optional[int] = ...) -> None: ...

class ActionCameoClick(_message.Message):
    __slots__ = ("tab", "index", "button")
    TAB_FIELD_NUMBER: _ClassVar[int]
    INDEX_FIELD_NUMBER: _ClassVar[int]
    BUTTON_FIELD_NUMBER: _ClassVar[int]
    tab: SidebarTab
    index: int
    button: CameoButton
    def __init__(self, tab: _Optional[_Union[SidebarTab, str]] = ..., index: _Optional[int] = ..., button: _Optional[_Union[CameoButton, str]] = ...) -> None: ...

class ActionSelection(_message.Message):
    __slots__ = ("kind", "unit_tags", "additive", "group")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[ActionSelection.Kind]
        KIND_TAGS: _ClassVar[ActionSelection.Kind]
        KIND_TYPE: _ClassVar[ActionSelection.Kind]
        KIND_COMBATANTS: _ClassVar[ActionSelection.Kind]
        KIND_NEXT: _ClassVar[ActionSelection.Kind]
        KIND_PREVIOUS: _ClassVar[ActionSelection.Kind]
        KIND_HEALTH: _ClassVar[ActionSelection.Kind]
        KIND_VETERANCY: _ClassVar[ActionSelection.Kind]
        KIND_GROUP_ASSIGN: _ClassVar[ActionSelection.Kind]
        KIND_GROUP_ADD: _ClassVar[ActionSelection.Kind]
        KIND_GROUP_RECALL: _ClassVar[ActionSelection.Kind]
        KIND_GROUP_RECALL_ADDITIVE: _ClassVar[ActionSelection.Kind]
        KIND_GROUP_CENTER: _ClassVar[ActionSelection.Kind]
    KIND_UNSPECIFIED: ActionSelection.Kind
    KIND_TAGS: ActionSelection.Kind
    KIND_TYPE: ActionSelection.Kind
    KIND_COMBATANTS: ActionSelection.Kind
    KIND_NEXT: ActionSelection.Kind
    KIND_PREVIOUS: ActionSelection.Kind
    KIND_HEALTH: ActionSelection.Kind
    KIND_VETERANCY: ActionSelection.Kind
    KIND_GROUP_ASSIGN: ActionSelection.Kind
    KIND_GROUP_ADD: ActionSelection.Kind
    KIND_GROUP_RECALL: ActionSelection.Kind
    KIND_GROUP_RECALL_ADDITIVE: ActionSelection.Kind
    KIND_GROUP_CENTER: ActionSelection.Kind
    KIND_FIELD_NUMBER: _ClassVar[int]
    UNIT_TAGS_FIELD_NUMBER: _ClassVar[int]
    ADDITIVE_FIELD_NUMBER: _ClassVar[int]
    GROUP_FIELD_NUMBER: _ClassVar[int]
    kind: ActionSelection.Kind
    unit_tags: _containers.RepeatedScalarFieldContainer[int]
    additive: bool
    group: int
    def __init__(self, kind: _Optional[_Union[ActionSelection.Kind, str]] = ..., unit_tags: _Optional[_Iterable[int]] = ..., additive: _Optional[bool] = ..., group: _Optional[int] = ...) -> None: ...

class ActionToggleMode(_message.Message):
    __slots__ = ("mode",)
    class Mode(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        MODE_UNSPECIFIED: _ClassVar[ActionToggleMode.Mode]
        MODE_REPAIR: _ClassVar[ActionToggleMode.Mode]
        MODE_SELL: _ClassVar[ActionToggleMode.Mode]
        MODE_ONLINE: _ClassVar[ActionToggleMode.Mode]
        MODE_PLANNING: _ClassVar[ActionToggleMode.Mode]
        MODE_BEACON: _ClassVar[ActionToggleMode.Mode]
    MODE_UNSPECIFIED: ActionToggleMode.Mode
    MODE_REPAIR: ActionToggleMode.Mode
    MODE_SELL: ActionToggleMode.Mode
    MODE_ONLINE: ActionToggleMode.Mode
    MODE_PLANNING: ActionToggleMode.Mode
    MODE_BEACON: ActionToggleMode.Mode
    MODE_FIELD_NUMBER: _ClassVar[int]
    mode: ActionToggleMode.Mode
    def __init__(self, mode: _Optional[_Union[ActionToggleMode.Mode, str]] = ...) -> None: ...

class ActionRawPlanNode(_message.Message):
    __slots__ = ("command", "cell", "unit_tag")
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    UNIT_TAG_FIELD_NUMBER: _ClassVar[int]
    command: int
    cell: CellPoint
    unit_tag: int
    def __init__(self, command: _Optional[int] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ..., unit_tag: _Optional[int] = ...) -> None: ...

class ActionRawPlan(_message.Message):
    __slots__ = ("unit_tags", "nodes", "commit", "connect_cell", "delete_cell")
    UNIT_TAGS_FIELD_NUMBER: _ClassVar[int]
    NODES_FIELD_NUMBER: _ClassVar[int]
    COMMIT_FIELD_NUMBER: _ClassVar[int]
    CONNECT_CELL_FIELD_NUMBER: _ClassVar[int]
    DELETE_CELL_FIELD_NUMBER: _ClassVar[int]
    unit_tags: _containers.RepeatedScalarFieldContainer[int]
    nodes: _containers.RepeatedCompositeFieldContainer[ActionRawPlanNode]
    commit: bool
    connect_cell: CellPoint
    delete_cell: CellPoint
    def __init__(self, unit_tags: _Optional[_Iterable[int]] = ..., nodes: _Optional[_Iterable[_Union[ActionRawPlanNode, _Mapping]]] = ..., commit: _Optional[bool] = ..., connect_cell: _Optional[_Union[CellPoint, _Mapping]] = ..., delete_cell: _Optional[_Union[CellPoint, _Mapping]] = ...) -> None: ...

class ActionRawOrder(_message.Message):
    __slots__ = ("command", "cell", "unit_tag", "type", "factory_kind", "unit_tags")
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    UNIT_TAG_FIELD_NUMBER: _ClassVar[int]
    TYPE_FIELD_NUMBER: _ClassVar[int]
    FACTORY_KIND_FIELD_NUMBER: _ClassVar[int]
    UNIT_TAGS_FIELD_NUMBER: _ClassVar[int]
    command: int
    cell: CellPoint
    unit_tag: int
    type: str
    factory_kind: int
    unit_tags: _containers.RepeatedScalarFieldContainer[int]
    def __init__(self, command: _Optional[int] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ..., unit_tag: _Optional[int] = ..., type: _Optional[str] = ..., factory_kind: _Optional[int] = ..., unit_tags: _Optional[_Iterable[int]] = ...) -> None: ...

class ActionSmart(_message.Message):
    __slots__ = ("unit_tags", "cell", "unit_tag", "modifiers", "fallback_cell")
    UNIT_TAGS_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    UNIT_TAG_FIELD_NUMBER: _ClassVar[int]
    MODIFIERS_FIELD_NUMBER: _ClassVar[int]
    FALLBACK_CELL_FIELD_NUMBER: _ClassVar[int]
    unit_tags: _containers.RepeatedScalarFieldContainer[int]
    cell: CellPoint
    unit_tag: int
    modifiers: CursorModifiers
    fallback_cell: CellPoint
    def __init__(self, unit_tags: _Optional[_Iterable[int]] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ..., unit_tag: _Optional[int] = ..., modifiers: _Optional[_Union[CursorModifiers, _Mapping]] = ..., fallback_cell: _Optional[_Union[CellPoint, _Mapping]] = ...) -> None: ...

class CursorModifiers(_message.Message):
    __slots__ = ("ctrl", "shift", "alt")
    CTRL_FIELD_NUMBER: _ClassVar[int]
    SHIFT_FIELD_NUMBER: _ClassVar[int]
    ALT_FIELD_NUMBER: _ClassVar[int]
    ctrl: bool
    shift: bool
    alt: bool
    def __init__(self, ctrl: _Optional[bool] = ..., shift: _Optional[bool] = ..., alt: _Optional[bool] = ...) -> None: ...

class ActionCheer(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ActionResign(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ResponseAction(_message.Message):
    __slots__ = ("result",)
    RESULT_FIELD_NUMBER: _ClassVar[int]
    result: _containers.RepeatedCompositeFieldContainer[ActionResult]
    def __init__(self, result: _Optional[_Iterable[_Union[ActionResult, _Mapping]]] = ...) -> None: ...

class ActionResult(_message.Message):
    __slots__ = ("action_id", "code", "details")
    ACTION_ID_FIELD_NUMBER: _ClassVar[int]
    CODE_FIELD_NUMBER: _ClassVar[int]
    DETAILS_FIELD_NUMBER: _ClassVar[int]
    action_id: int
    code: ActionResultCode
    details: str
    def __init__(self, action_id: _Optional[int] = ..., code: _Optional[_Union[ActionResultCode, str]] = ..., details: _Optional[str] = ...) -> None: ...

class ExecutedAction(_message.Message):
    __slots__ = ("action_id", "game_loop", "action", "unit_tags", "sequence", "unrepresentable", "player_id", "decided_game_loop")
    ACTION_ID_FIELD_NUMBER: _ClassVar[int]
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    UNIT_TAGS_FIELD_NUMBER: _ClassVar[int]
    SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    UNREPRESENTABLE_FIELD_NUMBER: _ClassVar[int]
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    DECIDED_GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    action_id: int
    game_loop: int
    action: Action
    unit_tags: _containers.RepeatedScalarFieldContainer[int]
    sequence: int
    unrepresentable: str
    player_id: int
    decided_game_loop: int
    def __init__(self, action_id: _Optional[int] = ..., game_loop: _Optional[int] = ..., action: _Optional[_Union[Action, _Mapping]] = ..., unit_tags: _Optional[_Iterable[int]] = ..., sequence: _Optional[int] = ..., unrepresentable: _Optional[str] = ..., player_id: _Optional[int] = ..., decided_game_loop: _Optional[int] = ...) -> None: ...

class ActionError(_message.Message):
    __slots__ = ("action_id", "game_loop", "result", "unit_tag", "command", "sequence")
    ACTION_ID_FIELD_NUMBER: _ClassVar[int]
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    RESULT_FIELD_NUMBER: _ClassVar[int]
    UNIT_TAG_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    action_id: int
    game_loop: int
    result: ActionResultCode
    unit_tag: int
    command: int
    sequence: int
    def __init__(self, action_id: _Optional[int] = ..., game_loop: _Optional[int] = ..., result: _Optional[_Union[ActionResultCode, str]] = ..., unit_tag: _Optional[int] = ..., command: _Optional[int] = ..., sequence: _Optional[int] = ...) -> None: ...

class ActionDiplomacy(_message.Message):
    __slots__ = ("player_id",)
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    def __init__(self, player_id: _Optional[int] = ...) -> None: ...

class ActionChat(_message.Message):
    __slots__ = ("message", "scope", "player_id")
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    SCOPE_FIELD_NUMBER: _ClassVar[int]
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    message: str
    scope: ChatScope
    player_id: int
    def __init__(self, message: _Optional[str] = ..., scope: _Optional[_Union[ChatScope, str]] = ..., player_id: _Optional[int] = ...) -> None: ...

class ChatMessage(_message.Message):
    __slots__ = ("from_player_id", "message", "game_loop", "scope", "to_player_id")
    FROM_PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    SCOPE_FIELD_NUMBER: _ClassVar[int]
    TO_PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    from_player_id: int
    message: str
    game_loop: int
    scope: ChatScope
    to_player_id: int
    def __init__(self, from_player_id: _Optional[int] = ..., message: _Optional[str] = ..., game_loop: _Optional[int] = ..., scope: _Optional[_Union[ChatScope, str]] = ..., to_player_id: _Optional[int] = ...) -> None: ...

class RequestData(_message.Message):
    __slots__ = ("unit_types", "weapons", "warheads", "superweapons", "names", "abilities")
    UNIT_TYPES_FIELD_NUMBER: _ClassVar[int]
    WEAPONS_FIELD_NUMBER: _ClassVar[int]
    WARHEADS_FIELD_NUMBER: _ClassVar[int]
    SUPERWEAPONS_FIELD_NUMBER: _ClassVar[int]
    NAMES_FIELD_NUMBER: _ClassVar[int]
    ABILITIES_FIELD_NUMBER: _ClassVar[int]
    unit_types: bool
    weapons: bool
    warheads: bool
    superweapons: bool
    names: bool
    abilities: bool
    def __init__(self, unit_types: _Optional[bool] = ..., weapons: _Optional[bool] = ..., warheads: _Optional[bool] = ..., superweapons: _Optional[bool] = ..., names: _Optional[bool] = ..., abilities: _Optional[bool] = ...) -> None: ...

class ResponseData(_message.Message):
    __slots__ = ("rules_hash", "unit_types", "weapons", "warheads", "superweapons", "names", "abilities")
    RULES_HASH_FIELD_NUMBER: _ClassVar[int]
    UNIT_TYPES_FIELD_NUMBER: _ClassVar[int]
    WEAPONS_FIELD_NUMBER: _ClassVar[int]
    WARHEADS_FIELD_NUMBER: _ClassVar[int]
    SUPERWEAPONS_FIELD_NUMBER: _ClassVar[int]
    NAMES_FIELD_NUMBER: _ClassVar[int]
    ABILITIES_FIELD_NUMBER: _ClassVar[int]
    rules_hash: int
    unit_types: _containers.RepeatedCompositeFieldContainer[UnitTypeData]
    weapons: _containers.RepeatedCompositeFieldContainer[WeaponData]
    warheads: _containers.RepeatedCompositeFieldContainer[WarheadData]
    superweapons: _containers.RepeatedCompositeFieldContainer[SuperWeaponData]
    names: _containers.RepeatedCompositeFieldContainer[NameTable]
    abilities: _containers.RepeatedCompositeFieldContainer[Ability]
    def __init__(self, rules_hash: _Optional[int] = ..., unit_types: _Optional[_Iterable[_Union[UnitTypeData, _Mapping]]] = ..., weapons: _Optional[_Iterable[_Union[WeaponData, _Mapping]]] = ..., warheads: _Optional[_Iterable[_Union[WarheadData, _Mapping]]] = ..., superweapons: _Optional[_Iterable[_Union[SuperWeaponData, _Mapping]]] = ..., names: _Optional[_Iterable[_Union[NameTable, _Mapping]]] = ..., abilities: _Optional[_Iterable[_Union[Ability, _Mapping]]] = ...) -> None: ...

class Ability(_message.Message):
    __slots__ = ("ability_id", "name", "command", "type", "factory_kind", "target", "takes_units")
    ABILITY_ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    TYPE_FIELD_NUMBER: _ClassVar[int]
    FACTORY_KIND_FIELD_NUMBER: _ClassVar[int]
    TARGET_FIELD_NUMBER: _ClassVar[int]
    TAKES_UNITS_FIELD_NUMBER: _ClassVar[int]
    ability_id: int
    name: str
    command: int
    type: str
    factory_kind: int
    target: AbilityTarget
    takes_units: bool
    def __init__(self, ability_id: _Optional[int] = ..., name: _Optional[str] = ..., command: _Optional[int] = ..., type: _Optional[str] = ..., factory_kind: _Optional[int] = ..., target: _Optional[_Union[AbilityTarget, str]] = ..., takes_units: _Optional[bool] = ...) -> None: ...

class UnitTypeData(_message.Message):
    __slots__ = ("type_id", "name", "ui_name", "category", "cost", "strength", "armor", "speed", "speed_type", "movement_zone", "sight", "tech_level", "owners", "required_houses", "forbidden_houses", "prerequisites", "build_limit", "factory_kind", "power", "foundation", "ammo", "passengers", "size", "primary_weapon", "secondary_weapon", "cloakable", "sensors", "deploys_into", "harvester", "engineer", "naval", "construction_yard", "refinery", "elite_primary_weapon", "elite_secondary_weapon", "occupy_weapon", "elite_occupy_weapon", "my_effectiveness_coefficient", "target_effectiveness_coefficient", "target_special_threat_coefficient", "target_strength_coefficient", "target_distance_coefficient", "special_threat_value", "threat_posed", "guard_range", "naval_targeting", "land_targeting", "insignificant", "legal_target", "detect_disguise", "can_passive_acquire")
    TYPE_ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    UI_NAME_FIELD_NUMBER: _ClassVar[int]
    CATEGORY_FIELD_NUMBER: _ClassVar[int]
    COST_FIELD_NUMBER: _ClassVar[int]
    STRENGTH_FIELD_NUMBER: _ClassVar[int]
    ARMOR_FIELD_NUMBER: _ClassVar[int]
    SPEED_FIELD_NUMBER: _ClassVar[int]
    SPEED_TYPE_FIELD_NUMBER: _ClassVar[int]
    MOVEMENT_ZONE_FIELD_NUMBER: _ClassVar[int]
    SIGHT_FIELD_NUMBER: _ClassVar[int]
    TECH_LEVEL_FIELD_NUMBER: _ClassVar[int]
    OWNERS_FIELD_NUMBER: _ClassVar[int]
    REQUIRED_HOUSES_FIELD_NUMBER: _ClassVar[int]
    FORBIDDEN_HOUSES_FIELD_NUMBER: _ClassVar[int]
    PREREQUISITES_FIELD_NUMBER: _ClassVar[int]
    BUILD_LIMIT_FIELD_NUMBER: _ClassVar[int]
    FACTORY_KIND_FIELD_NUMBER: _ClassVar[int]
    POWER_FIELD_NUMBER: _ClassVar[int]
    FOUNDATION_FIELD_NUMBER: _ClassVar[int]
    AMMO_FIELD_NUMBER: _ClassVar[int]
    PASSENGERS_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    PRIMARY_WEAPON_FIELD_NUMBER: _ClassVar[int]
    SECONDARY_WEAPON_FIELD_NUMBER: _ClassVar[int]
    CLOAKABLE_FIELD_NUMBER: _ClassVar[int]
    SENSORS_FIELD_NUMBER: _ClassVar[int]
    DEPLOYS_INTO_FIELD_NUMBER: _ClassVar[int]
    HARVESTER_FIELD_NUMBER: _ClassVar[int]
    ENGINEER_FIELD_NUMBER: _ClassVar[int]
    NAVAL_FIELD_NUMBER: _ClassVar[int]
    CONSTRUCTION_YARD_FIELD_NUMBER: _ClassVar[int]
    REFINERY_FIELD_NUMBER: _ClassVar[int]
    ELITE_PRIMARY_WEAPON_FIELD_NUMBER: _ClassVar[int]
    ELITE_SECONDARY_WEAPON_FIELD_NUMBER: _ClassVar[int]
    OCCUPY_WEAPON_FIELD_NUMBER: _ClassVar[int]
    ELITE_OCCUPY_WEAPON_FIELD_NUMBER: _ClassVar[int]
    MY_EFFECTIVENESS_COEFFICIENT_FIELD_NUMBER: _ClassVar[int]
    TARGET_EFFECTIVENESS_COEFFICIENT_FIELD_NUMBER: _ClassVar[int]
    TARGET_SPECIAL_THREAT_COEFFICIENT_FIELD_NUMBER: _ClassVar[int]
    TARGET_STRENGTH_COEFFICIENT_FIELD_NUMBER: _ClassVar[int]
    TARGET_DISTANCE_COEFFICIENT_FIELD_NUMBER: _ClassVar[int]
    SPECIAL_THREAT_VALUE_FIELD_NUMBER: _ClassVar[int]
    THREAT_POSED_FIELD_NUMBER: _ClassVar[int]
    GUARD_RANGE_FIELD_NUMBER: _ClassVar[int]
    NAVAL_TARGETING_FIELD_NUMBER: _ClassVar[int]
    LAND_TARGETING_FIELD_NUMBER: _ClassVar[int]
    INSIGNIFICANT_FIELD_NUMBER: _ClassVar[int]
    LEGAL_TARGET_FIELD_NUMBER: _ClassVar[int]
    DETECT_DISGUISE_FIELD_NUMBER: _ClassVar[int]
    CAN_PASSIVE_ACQUIRE_FIELD_NUMBER: _ClassVar[int]
    type_id: int
    name: str
    ui_name: str
    category: UnitCategory
    cost: int
    strength: int
    armor: str
    speed: int
    speed_type: str
    movement_zone: str
    sight: int
    tech_level: int
    owners: _containers.RepeatedScalarFieldContainer[str]
    required_houses: _containers.RepeatedScalarFieldContainer[str]
    forbidden_houses: _containers.RepeatedScalarFieldContainer[str]
    prerequisites: _containers.RepeatedCompositeFieldContainer[PrerequisiteGroup]
    build_limit: int
    factory_kind: str
    power: int
    foundation: _containers.RepeatedCompositeFieldContainer[CellPoint]
    ammo: int
    passengers: int
    size: int
    primary_weapon: str
    secondary_weapon: str
    cloakable: bool
    sensors: bool
    deploys_into: str
    harvester: bool
    engineer: bool
    naval: bool
    construction_yard: bool
    refinery: bool
    elite_primary_weapon: str
    elite_secondary_weapon: str
    occupy_weapon: str
    elite_occupy_weapon: str
    my_effectiveness_coefficient: float
    target_effectiveness_coefficient: float
    target_special_threat_coefficient: float
    target_strength_coefficient: float
    target_distance_coefficient: float
    special_threat_value: float
    threat_posed: int
    guard_range: int
    naval_targeting: int
    land_targeting: int
    insignificant: bool
    legal_target: bool
    detect_disguise: bool
    can_passive_acquire: bool
    def __init__(self, type_id: _Optional[int] = ..., name: _Optional[str] = ..., ui_name: _Optional[str] = ..., category: _Optional[_Union[UnitCategory, str]] = ..., cost: _Optional[int] = ..., strength: _Optional[int] = ..., armor: _Optional[str] = ..., speed: _Optional[int] = ..., speed_type: _Optional[str] = ..., movement_zone: _Optional[str] = ..., sight: _Optional[int] = ..., tech_level: _Optional[int] = ..., owners: _Optional[_Iterable[str]] = ..., required_houses: _Optional[_Iterable[str]] = ..., forbidden_houses: _Optional[_Iterable[str]] = ..., prerequisites: _Optional[_Iterable[_Union[PrerequisiteGroup, _Mapping]]] = ..., build_limit: _Optional[int] = ..., factory_kind: _Optional[str] = ..., power: _Optional[int] = ..., foundation: _Optional[_Iterable[_Union[CellPoint, _Mapping]]] = ..., ammo: _Optional[int] = ..., passengers: _Optional[int] = ..., size: _Optional[int] = ..., primary_weapon: _Optional[str] = ..., secondary_weapon: _Optional[str] = ..., cloakable: _Optional[bool] = ..., sensors: _Optional[bool] = ..., deploys_into: _Optional[str] = ..., harvester: _Optional[bool] = ..., engineer: _Optional[bool] = ..., naval: _Optional[bool] = ..., construction_yard: _Optional[bool] = ..., refinery: _Optional[bool] = ..., elite_primary_weapon: _Optional[str] = ..., elite_secondary_weapon: _Optional[str] = ..., occupy_weapon: _Optional[str] = ..., elite_occupy_weapon: _Optional[str] = ..., my_effectiveness_coefficient: _Optional[float] = ..., target_effectiveness_coefficient: _Optional[float] = ..., target_special_threat_coefficient: _Optional[float] = ..., target_strength_coefficient: _Optional[float] = ..., target_distance_coefficient: _Optional[float] = ..., special_threat_value: _Optional[float] = ..., threat_posed: _Optional[int] = ..., guard_range: _Optional[int] = ..., naval_targeting: _Optional[int] = ..., land_targeting: _Optional[int] = ..., insignificant: _Optional[bool] = ..., legal_target: _Optional[bool] = ..., detect_disguise: _Optional[bool] = ..., can_passive_acquire: _Optional[bool] = ...) -> None: ...

class PrerequisiteGroup(_message.Message):
    __slots__ = ("types",)
    TYPES_FIELD_NUMBER: _ClassVar[int]
    types: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, types: _Optional[_Iterable[str]] = ...) -> None: ...

class WeaponData(_message.Message):
    __slots__ = ("weapon_id", "name", "damage", "rate_of_fire", "range", "minimum_range", "burst", "projectile", "warhead", "targets_ground", "targets_air", "never_use")
    WEAPON_ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    DAMAGE_FIELD_NUMBER: _ClassVar[int]
    RATE_OF_FIRE_FIELD_NUMBER: _ClassVar[int]
    RANGE_FIELD_NUMBER: _ClassVar[int]
    MINIMUM_RANGE_FIELD_NUMBER: _ClassVar[int]
    BURST_FIELD_NUMBER: _ClassVar[int]
    PROJECTILE_FIELD_NUMBER: _ClassVar[int]
    WARHEAD_FIELD_NUMBER: _ClassVar[int]
    TARGETS_GROUND_FIELD_NUMBER: _ClassVar[int]
    TARGETS_AIR_FIELD_NUMBER: _ClassVar[int]
    NEVER_USE_FIELD_NUMBER: _ClassVar[int]
    weapon_id: int
    name: str
    damage: int
    rate_of_fire: int
    range: int
    minimum_range: int
    burst: int
    projectile: str
    warhead: str
    targets_ground: bool
    targets_air: bool
    never_use: bool
    def __init__(self, weapon_id: _Optional[int] = ..., name: _Optional[str] = ..., damage: _Optional[int] = ..., rate_of_fire: _Optional[int] = ..., range: _Optional[int] = ..., minimum_range: _Optional[int] = ..., burst: _Optional[int] = ..., projectile: _Optional[str] = ..., warhead: _Optional[str] = ..., targets_ground: _Optional[bool] = ..., targets_air: _Optional[bool] = ..., never_use: _Optional[bool] = ...) -> None: ...

class WarheadData(_message.Message):
    __slots__ = ("warhead_id", "name", "verses_percent", "cell_spread", "percent_at_max", "can_fire", "can_retaliate", "can_passively_acquire")
    WARHEAD_ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    VERSES_PERCENT_FIELD_NUMBER: _ClassVar[int]
    CELL_SPREAD_FIELD_NUMBER: _ClassVar[int]
    PERCENT_AT_MAX_FIELD_NUMBER: _ClassVar[int]
    CAN_FIRE_FIELD_NUMBER: _ClassVar[int]
    CAN_RETALIATE_FIELD_NUMBER: _ClassVar[int]
    CAN_PASSIVELY_ACQUIRE_FIELD_NUMBER: _ClassVar[int]
    warhead_id: int
    name: str
    verses_percent: _containers.RepeatedScalarFieldContainer[int]
    cell_spread: int
    percent_at_max: int
    can_fire: _containers.RepeatedScalarFieldContainer[bool]
    can_retaliate: _containers.RepeatedScalarFieldContainer[bool]
    can_passively_acquire: _containers.RepeatedScalarFieldContainer[bool]
    def __init__(self, warhead_id: _Optional[int] = ..., name: _Optional[str] = ..., verses_percent: _Optional[_Iterable[int]] = ..., cell_spread: _Optional[int] = ..., percent_at_max: _Optional[int] = ..., can_fire: _Optional[_Iterable[bool]] = ..., can_retaliate: _Optional[_Iterable[bool]] = ..., can_passively_acquire: _Optional[_Iterable[bool]] = ...) -> None: ...

class SuperWeaponData(_message.Message):
    __slots__ = ("superweapon_id", "name", "kind", "recharge_time", "is_powered", "shows_timer", "fires_on_press", "radar_launch")
    SUPERWEAPON_ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    RECHARGE_TIME_FIELD_NUMBER: _ClassVar[int]
    IS_POWERED_FIELD_NUMBER: _ClassVar[int]
    SHOWS_TIMER_FIELD_NUMBER: _ClassVar[int]
    FIRES_ON_PRESS_FIELD_NUMBER: _ClassVar[int]
    RADAR_LAUNCH_FIELD_NUMBER: _ClassVar[int]
    superweapon_id: int
    name: str
    kind: str
    recharge_time: int
    is_powered: bool
    shows_timer: bool
    fires_on_press: bool
    radar_launch: bool
    def __init__(self, superweapon_id: _Optional[int] = ..., name: _Optional[str] = ..., kind: _Optional[str] = ..., recharge_time: _Optional[int] = ..., is_powered: _Optional[bool] = ..., shows_timer: _Optional[bool] = ..., fires_on_press: _Optional[bool] = ..., radar_launch: _Optional[bool] = ...) -> None: ...

class NameTable(_message.Message):
    __slots__ = ("table", "names")
    TABLE_FIELD_NUMBER: _ClassVar[int]
    NAMES_FIELD_NUMBER: _ClassVar[int]
    table: str
    names: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, table: _Optional[str] = ..., names: _Optional[_Iterable[str]] = ...) -> None: ...

class RequestQuery(_message.Message):
    __slots__ = ("queries",)
    QUERIES_FIELD_NUMBER: _ClassVar[int]
    queries: _containers.RepeatedCompositeFieldContainer[Query]
    def __init__(self, queries: _Optional[_Iterable[_Union[Query, _Mapping]]] = ...) -> None: ...

class Query(_message.Message):
    __slots__ = ("pathing", "placement", "buildable", "engage", "superweapon_target", "cursor_action", "threat", "radar", "abilities")
    PATHING_FIELD_NUMBER: _ClassVar[int]
    PLACEMENT_FIELD_NUMBER: _ClassVar[int]
    BUILDABLE_FIELD_NUMBER: _ClassVar[int]
    ENGAGE_FIELD_NUMBER: _ClassVar[int]
    SUPERWEAPON_TARGET_FIELD_NUMBER: _ClassVar[int]
    CURSOR_ACTION_FIELD_NUMBER: _ClassVar[int]
    THREAT_FIELD_NUMBER: _ClassVar[int]
    RADAR_FIELD_NUMBER: _ClassVar[int]
    ABILITIES_FIELD_NUMBER: _ClassVar[int]
    pathing: QueryPathing
    placement: QueryPlacement
    buildable: QueryBuildable
    engage: QueryEngage
    superweapon_target: QuerySuperWeaponTarget
    cursor_action: QueryCursorAction
    threat: QueryThreat
    radar: QueryRadar
    abilities: QueryAbilities
    def __init__(self, pathing: _Optional[_Union[QueryPathing, _Mapping]] = ..., placement: _Optional[_Union[QueryPlacement, _Mapping]] = ..., buildable: _Optional[_Union[QueryBuildable, _Mapping]] = ..., engage: _Optional[_Union[QueryEngage, _Mapping]] = ..., superweapon_target: _Optional[_Union[QuerySuperWeaponTarget, _Mapping]] = ..., cursor_action: _Optional[_Union[QueryCursorAction, _Mapping]] = ..., threat: _Optional[_Union[QueryThreat, _Mapping]] = ..., radar: _Optional[_Union[QueryRadar, _Mapping]] = ..., abilities: _Optional[_Union[QueryAbilities, _Mapping]] = ...) -> None: ...

class QueryAbilities(_message.Message):
    __slots__ = ("unit_tag",)
    UNIT_TAG_FIELD_NUMBER: _ClassVar[int]
    unit_tag: int
    def __init__(self, unit_tag: _Optional[int] = ...) -> None: ...

class UnitAbility(_message.Message):
    __slots__ = ("command", "name", "needs_point")
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    NEEDS_POINT_FIELD_NUMBER: _ClassVar[int]
    command: int
    name: str
    needs_point: bool
    def __init__(self, command: _Optional[int] = ..., name: _Optional[str] = ..., needs_point: _Optional[bool] = ...) -> None: ...

class AbilitiesResult(_message.Message):
    __slots__ = ("unit_tag", "unit_type", "abilities")
    UNIT_TAG_FIELD_NUMBER: _ClassVar[int]
    UNIT_TYPE_FIELD_NUMBER: _ClassVar[int]
    ABILITIES_FIELD_NUMBER: _ClassVar[int]
    unit_tag: int
    unit_type: str
    abilities: _containers.RepeatedCompositeFieldContainer[UnitAbility]
    def __init__(self, unit_tag: _Optional[int] = ..., unit_type: _Optional[str] = ..., abilities: _Optional[_Iterable[_Union[UnitAbility, _Mapping]]] = ...) -> None: ...

class QueryCursorAction(_message.Message):
    __slots__ = ("unit_tags", "cell", "unit_tag", "modifiers", "fallback_cell")
    UNIT_TAGS_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    UNIT_TAG_FIELD_NUMBER: _ClassVar[int]
    MODIFIERS_FIELD_NUMBER: _ClassVar[int]
    FALLBACK_CELL_FIELD_NUMBER: _ClassVar[int]
    unit_tags: _containers.RepeatedScalarFieldContainer[int]
    cell: CellPoint
    unit_tag: int
    modifiers: CursorModifiers
    fallback_cell: CellPoint
    def __init__(self, unit_tags: _Optional[_Iterable[int]] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ..., unit_tag: _Optional[int] = ..., modifiers: _Optional[_Union[CursorModifiers, _Mapping]] = ..., fallback_cell: _Optional[_Union[CellPoint, _Mapping]] = ...) -> None: ...

class QueryPathing(_message.Message):
    __slots__ = ("unit_tag", "cell", "to", "movement_zone", "path_length")
    UNIT_TAG_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    TO_FIELD_NUMBER: _ClassVar[int]
    MOVEMENT_ZONE_FIELD_NUMBER: _ClassVar[int]
    PATH_LENGTH_FIELD_NUMBER: _ClassVar[int]
    unit_tag: int
    cell: CellPoint
    to: CellPoint
    movement_zone: str
    path_length: bool
    def __init__(self, unit_tag: _Optional[int] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ..., to: _Optional[_Union[CellPoint, _Mapping]] = ..., movement_zone: _Optional[str] = ..., path_length: _Optional[bool] = ...) -> None: ...

class QueryPlacement(_message.Message):
    __slots__ = ("type", "cells")
    TYPE_FIELD_NUMBER: _ClassVar[int]
    CELLS_FIELD_NUMBER: _ClassVar[int]
    type: str
    cells: _containers.RepeatedCompositeFieldContainer[CellPoint]
    def __init__(self, type: _Optional[str] = ..., cells: _Optional[_Iterable[_Union[CellPoint, _Mapping]]] = ...) -> None: ...

class QueryBuildable(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class QueryEngage(_message.Message):
    __slots__ = ("shooter_tag", "target_tag")
    SHOOTER_TAG_FIELD_NUMBER: _ClassVar[int]
    TARGET_TAG_FIELD_NUMBER: _ClassVar[int]
    shooter_tag: int
    target_tag: int
    def __init__(self, shooter_tag: _Optional[int] = ..., target_tag: _Optional[int] = ...) -> None: ...

class QueryThreat(_message.Message):
    __slots__ = ("shooter_tag", "candidate_tags")
    SHOOTER_TAG_FIELD_NUMBER: _ClassVar[int]
    CANDIDATE_TAGS_FIELD_NUMBER: _ClassVar[int]
    shooter_tag: int
    candidate_tags: _containers.RepeatedScalarFieldContainer[int]
    def __init__(self, shooter_tag: _Optional[int] = ..., candidate_tags: _Optional[_Iterable[int]] = ...) -> None: ...

class QuerySuperWeaponTarget(_message.Message):
    __slots__ = ("type", "cell")
    TYPE_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    type: str
    cell: CellPoint
    def __init__(self, type: _Optional[str] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ...) -> None: ...

class RadarPoint(_message.Message):
    __slots__ = ("x", "y")
    X_FIELD_NUMBER: _ClassVar[int]
    Y_FIELD_NUMBER: _ClassVar[int]
    x: int
    y: int
    def __init__(self, x: _Optional[int] = ..., y: _Optional[int] = ...) -> None: ...

class QueryRadar(_message.Message):
    __slots__ = ("cell", "pixel")
    CELL_FIELD_NUMBER: _ClassVar[int]
    PIXEL_FIELD_NUMBER: _ClassVar[int]
    cell: CellPoint
    pixel: RadarPoint
    def __init__(self, cell: _Optional[_Union[CellPoint, _Mapping]] = ..., pixel: _Optional[_Union[RadarPoint, _Mapping]] = ...) -> None: ...

class ResponseQuery(_message.Message):
    __slots__ = ("results",)
    RESULTS_FIELD_NUMBER: _ClassVar[int]
    results: _containers.RepeatedCompositeFieldContainer[QueryResult]
    def __init__(self, results: _Optional[_Iterable[_Union[QueryResult, _Mapping]]] = ...) -> None: ...

class QueryResult(_message.Message):
    __slots__ = ("pathing", "placement", "buildable", "engage", "superweapon_target", "threat", "cursor_action", "radar", "abilities", "unknown")
    PATHING_FIELD_NUMBER: _ClassVar[int]
    PLACEMENT_FIELD_NUMBER: _ClassVar[int]
    BUILDABLE_FIELD_NUMBER: _ClassVar[int]
    ENGAGE_FIELD_NUMBER: _ClassVar[int]
    SUPERWEAPON_TARGET_FIELD_NUMBER: _ClassVar[int]
    THREAT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_ACTION_FIELD_NUMBER: _ClassVar[int]
    RADAR_FIELD_NUMBER: _ClassVar[int]
    ABILITIES_FIELD_NUMBER: _ClassVar[int]
    UNKNOWN_FIELD_NUMBER: _ClassVar[int]
    pathing: PathingResult
    placement: PlacementResult
    buildable: BuildableResult
    engage: EngageResult
    superweapon_target: SuperWeaponTargetResult
    threat: ThreatResult
    cursor_action: CursorActionResult
    radar: RadarResult
    abilities: AbilitiesResult
    unknown: str
    def __init__(self, pathing: _Optional[_Union[PathingResult, _Mapping]] = ..., placement: _Optional[_Union[PlacementResult, _Mapping]] = ..., buildable: _Optional[_Union[BuildableResult, _Mapping]] = ..., engage: _Optional[_Union[EngageResult, _Mapping]] = ..., superweapon_target: _Optional[_Union[SuperWeaponTargetResult, _Mapping]] = ..., threat: _Optional[_Union[ThreatResult, _Mapping]] = ..., cursor_action: _Optional[_Union[CursorActionResult, _Mapping]] = ..., radar: _Optional[_Union[RadarResult, _Mapping]] = ..., abilities: _Optional[_Union[AbilitiesResult, _Mapping]] = ..., unknown: _Optional[str] = ...) -> None: ...

class RadarResult(_message.Message):
    __slots__ = ("generated_size", "zoom", "aperture_offset", "pixel", "signed_cell")
    GENERATED_SIZE_FIELD_NUMBER: _ClassVar[int]
    ZOOM_FIELD_NUMBER: _ClassVar[int]
    APERTURE_OFFSET_FIELD_NUMBER: _ClassVar[int]
    PIXEL_FIELD_NUMBER: _ClassVar[int]
    SIGNED_CELL_FIELD_NUMBER: _ClassVar[int]
    generated_size: Size2D
    zoom: float
    aperture_offset: RadarPoint
    pixel: RadarPoint
    signed_cell: RadarPoint
    def __init__(self, generated_size: _Optional[_Union[Size2D, _Mapping]] = ..., zoom: _Optional[float] = ..., aperture_offset: _Optional[_Union[RadarPoint, _Mapping]] = ..., pixel: _Optional[_Union[RadarPoint, _Mapping]] = ..., signed_cell: _Optional[_Union[RadarPoint, _Mapping]] = ...) -> None: ...

class CursorActionResult(_message.Message):
    __slots__ = ("action", "ares_action")
    ACTION_FIELD_NUMBER: _ClassVar[int]
    ARES_ACTION_FIELD_NUMBER: _ClassVar[int]
    action: CursorAction
    ares_action: int
    def __init__(self, action: _Optional[_Union[CursorAction, str]] = ..., ares_action: _Optional[int] = ...) -> None: ...

class PathingResult(_message.Message):
    __slots__ = ("reachable", "path_length_cells")
    REACHABLE_FIELD_NUMBER: _ClassVar[int]
    PATH_LENGTH_CELLS_FIELD_NUMBER: _ClassVar[int]
    reachable: bool
    path_length_cells: int
    def __init__(self, reachable: _Optional[bool] = ..., path_length_cells: _Optional[int] = ...) -> None: ...

class PlacementResult(_message.Message):
    __slots__ = ("cells",)
    CELLS_FIELD_NUMBER: _ClassVar[int]
    cells: _containers.RepeatedCompositeFieldContainer[PlacementCell]
    def __init__(self, cells: _Optional[_Iterable[_Union[PlacementCell, _Mapping]]] = ...) -> None: ...

class PlacementCell(_message.Message):
    __slots__ = ("anchor", "valid", "in_build_area", "reason", "foundation")
    ANCHOR_FIELD_NUMBER: _ClassVar[int]
    VALID_FIELD_NUMBER: _ClassVar[int]
    IN_BUILD_AREA_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    FOUNDATION_FIELD_NUMBER: _ClassVar[int]
    anchor: CellPoint
    valid: bool
    in_build_area: bool
    reason: str
    foundation: _containers.RepeatedCompositeFieldContainer[FoundationCell]
    def __init__(self, anchor: _Optional[_Union[CellPoint, _Mapping]] = ..., valid: _Optional[bool] = ..., in_build_area: _Optional[bool] = ..., reason: _Optional[str] = ..., foundation: _Optional[_Iterable[_Union[FoundationCell, _Mapping]]] = ...) -> None: ...

class FoundationCell(_message.Message):
    __slots__ = ("cell", "valid")
    CELL_FIELD_NUMBER: _ClassVar[int]
    VALID_FIELD_NUMBER: _ClassVar[int]
    cell: CellPoint
    valid: bool
    def __init__(self, cell: _Optional[_Union[CellPoint, _Mapping]] = ..., valid: _Optional[bool] = ...) -> None: ...

class BuildableResult(_message.Message):
    __slots__ = ("options",)
    OPTIONS_FIELD_NUMBER: _ClassVar[int]
    options: _containers.RepeatedCompositeFieldContainer[BuildOption]
    def __init__(self, options: _Optional[_Iterable[_Union[BuildOption, _Mapping]]] = ...) -> None: ...

class EngageResult(_message.Message):
    __slots__ = ("code",)
    CODE_FIELD_NUMBER: _ClassVar[int]
    code: EngageCode
    def __init__(self, code: _Optional[_Union[EngageCode, str]] = ...) -> None: ...

class ThreatResult(_message.Message):
    __slots__ = ("candidates",)
    CANDIDATES_FIELD_NUMBER: _ClassVar[int]
    candidates: _containers.RepeatedCompositeFieldContainer[ThreatCandidate]
    def __init__(self, candidates: _Optional[_Iterable[_Union[ThreatCandidate, _Mapping]]] = ...) -> None: ...

class ThreatCandidate(_message.Message):
    __slots__ = ("tag", "verdict", "score", "weapon_slot")
    TAG_FIELD_NUMBER: _ClassVar[int]
    VERDICT_FIELD_NUMBER: _ClassVar[int]
    SCORE_FIELD_NUMBER: _ClassVar[int]
    WEAPON_SLOT_FIELD_NUMBER: _ClassVar[int]
    tag: int
    verdict: ThreatVerdict
    score: int
    weapon_slot: int
    def __init__(self, tag: _Optional[int] = ..., verdict: _Optional[_Union[ThreatVerdict, str]] = ..., score: _Optional[int] = ..., weapon_slot: _Optional[int] = ...) -> None: ...

class SuperWeaponTargetResult(_message.Message):
    __slots__ = ("legal", "reason")
    LEGAL_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    legal: bool
    reason: str
    def __init__(self, legal: _Optional[bool] = ..., reason: _Optional[str] = ...) -> None: ...
