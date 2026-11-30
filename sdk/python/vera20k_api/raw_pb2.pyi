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

class EngageCode(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ENGAGE_CODE_UNSPECIFIED: _ClassVar[EngageCode]
    ENGAGE_CODE_OK: _ClassVar[EngageCode]
    ENGAGE_CODE_ILLEGAL: _ClassVar[EngageCode]
    ENGAGE_CODE_OUT_OF_RANGE: _ClassVar[EngageCode]
    ENGAGE_CODE_NO_DAMAGE: _ClassVar[EngageCode]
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
ENGAGE_CODE_UNSPECIFIED: EngageCode
ENGAGE_CODE_OK: EngageCode
ENGAGE_CODE_ILLEGAL: EngageCode
ENGAGE_CODE_OUT_OF_RANGE: EngageCode
ENGAGE_CODE_NO_DAMAGE: EngageCode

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
    __slots__ = ("map_size", "origin", "grid_size", "in_map", "terrain_height", "land_type", "buildable", "passable", "zones", "start_locations", "waypoints", "terrain_objects", "theater")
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
    def __init__(self, map_size: _Optional[_Union[Size2D, _Mapping]] = ..., origin: _Optional[_Union[CellPoint, _Mapping]] = ..., grid_size: _Optional[_Union[Size2D, _Mapping]] = ..., in_map: _Optional[_Union[ImageData, _Mapping]] = ..., terrain_height: _Optional[_Union[ImageData, _Mapping]] = ..., land_type: _Optional[_Union[ImageData, _Mapping]] = ..., buildable: _Optional[_Union[ImageData, _Mapping]] = ..., passable: _Optional[_Iterable[_Union[SpeedTypeGrid, _Mapping]]] = ..., zones: _Optional[_Iterable[_Union[ZoneGrid, _Mapping]]] = ..., start_locations: _Optional[_Iterable[_Union[CellPoint, _Mapping]]] = ..., waypoints: _Optional[_Iterable[_Union[Waypoint, _Mapping]]] = ..., terrain_objects: _Optional[_Iterable[_Union[TerrainObject, _Mapping]]] = ..., theater: _Optional[str] = ...) -> None: ...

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
    __slots__ = ("player_id", "credits", "power_output", "power_drain", "low_power", "tech_level", "kills", "losses", "country", "side")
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
    def __init__(self, player_id: _Optional[int] = ..., credits: _Optional[int] = ..., power_output: _Optional[int] = ..., power_drain: _Optional[int] = ..., low_power: _Optional[bool] = ..., tech_level: _Optional[int] = ..., kills: _Optional[int] = ..., losses: _Optional[int] = ..., country: _Optional[str] = ..., side: _Optional[str] = ...) -> None: ...

class ObservationRaw(_message.Message):
    __slots__ = ("player", "units", "map_state", "snapshots")
    PLAYER_FIELD_NUMBER: _ClassVar[int]
    UNITS_FIELD_NUMBER: _ClassVar[int]
    MAP_STATE_FIELD_NUMBER: _ClassVar[int]
    SNAPSHOTS_FIELD_NUMBER: _ClassVar[int]
    player: PlayerRaw
    units: _containers.RepeatedCompositeFieldContainer[Unit]
    map_state: MapState
    snapshots: _containers.RepeatedCompositeFieldContainer[Snapshot]
    def __init__(self, player: _Optional[_Union[PlayerRaw, _Mapping]] = ..., units: _Optional[_Iterable[_Union[Unit, _Mapping]]] = ..., map_state: _Optional[_Union[MapState, _Mapping]] = ..., snapshots: _Optional[_Iterable[_Union[Snapshot, _Mapping]]] = ...) -> None: ...

class PlayerRaw(_message.Message):
    __slots__ = ("production", "build_options", "ready_buildings", "superweapons", "superweapon_timers", "relations", "type_counts")
    PRODUCTION_FIELD_NUMBER: _ClassVar[int]
    BUILD_OPTIONS_FIELD_NUMBER: _ClassVar[int]
    READY_BUILDINGS_FIELD_NUMBER: _ClassVar[int]
    SUPERWEAPONS_FIELD_NUMBER: _ClassVar[int]
    SUPERWEAPON_TIMERS_FIELD_NUMBER: _ClassVar[int]
    RELATIONS_FIELD_NUMBER: _ClassVar[int]
    TYPE_COUNTS_FIELD_NUMBER: _ClassVar[int]
    production: _containers.RepeatedCompositeFieldContainer[Production]
    build_options: _containers.RepeatedCompositeFieldContainer[BuildOption]
    ready_buildings: _containers.RepeatedScalarFieldContainer[str]
    superweapons: _containers.RepeatedCompositeFieldContainer[SuperWeaponState]
    superweapon_timers: _containers.RepeatedCompositeFieldContainer[SuperWeaponTimer]
    relations: _containers.RepeatedCompositeFieldContainer[Relation]
    type_counts: _containers.RepeatedCompositeFieldContainer[TypeCount]
    def __init__(self, production: _Optional[_Iterable[_Union[Production, _Mapping]]] = ..., build_options: _Optional[_Iterable[_Union[BuildOption, _Mapping]]] = ..., ready_buildings: _Optional[_Iterable[str]] = ..., superweapons: _Optional[_Iterable[_Union[SuperWeaponState, _Mapping]]] = ..., superweapon_timers: _Optional[_Iterable[_Union[SuperWeaponTimer, _Mapping]]] = ..., relations: _Optional[_Iterable[_Union[Relation, _Mapping]]] = ..., type_counts: _Optional[_Iterable[_Union[TypeCount, _Mapping]]] = ...) -> None: ...

class Production(_message.Message):
    __slots__ = ("factory_kind", "type", "progress_percent", "ready", "queued")
    FACTORY_KIND_FIELD_NUMBER: _ClassVar[int]
    TYPE_FIELD_NUMBER: _ClassVar[int]
    PROGRESS_PERCENT_FIELD_NUMBER: _ClassVar[int]
    READY_FIELD_NUMBER: _ClassVar[int]
    QUEUED_FIELD_NUMBER: _ClassVar[int]
    factory_kind: str
    type: str
    progress_percent: int
    ready: bool
    queued: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, factory_kind: _Optional[str] = ..., type: _Optional[str] = ..., progress_percent: _Optional[int] = ..., ready: _Optional[bool] = ..., queued: _Optional[_Iterable[str]] = ...) -> None: ...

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
    __slots__ = ("tag", "unit_type", "owner", "category", "alliance", "pos", "cell", "health", "health_max", "health_percent", "under_construction", "door_open", "animating", "facing", "turret_facing", "rank", "experience", "mission", "target", "destination", "weapon_ready", "ammo", "storage", "transport", "passenger_count", "transport_space_left", "cloaked", "moving", "deployed", "online", "parasite", "disguise_type", "disguise_owner", "layer", "armor")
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
    def __init__(self, tag: _Optional[int] = ..., unit_type: _Optional[str] = ..., owner: _Optional[int] = ..., category: _Optional[_Union[UnitCategory, str]] = ..., alliance: _Optional[_Union[Alliance, str]] = ..., pos: _Optional[_Union[Point, _Mapping]] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ..., health: _Optional[int] = ..., health_max: _Optional[int] = ..., health_percent: _Optional[int] = ..., under_construction: _Optional[bool] = ..., door_open: _Optional[bool] = ..., animating: _Optional[bool] = ..., facing: _Optional[int] = ..., turret_facing: _Optional[int] = ..., rank: _Optional[int] = ..., experience: _Optional[int] = ..., mission: _Optional[int] = ..., target: _Optional[_Union[Target, _Mapping]] = ..., destination: _Optional[_Union[Target, _Mapping]] = ..., weapon_ready: _Optional[bool] = ..., ammo: _Optional[int] = ..., storage: _Optional[int] = ..., transport: _Optional[int] = ..., passenger_count: _Optional[int] = ..., transport_space_left: _Optional[int] = ..., cloaked: _Optional[bool] = ..., moving: _Optional[bool] = ..., deployed: _Optional[bool] = ..., online: _Optional[bool] = ..., parasite: _Optional[int] = ..., disguise_type: _Optional[str] = ..., disguise_owner: _Optional[int] = ..., layer: _Optional[int] = ..., armor: _Optional[str] = ...) -> None: ...

class MapState(_message.Message):
    __slots__ = ("visibility", "ore", "overlay", "obstructed")
    VISIBILITY_FIELD_NUMBER: _ClassVar[int]
    ORE_FIELD_NUMBER: _ClassVar[int]
    OVERLAY_FIELD_NUMBER: _ClassVar[int]
    OBSTRUCTED_FIELD_NUMBER: _ClassVar[int]
    visibility: ImageData
    ore: ImageData
    overlay: ImageData
    obstructed: ImageData
    def __init__(self, visibility: _Optional[_Union[ImageData, _Mapping]] = ..., ore: _Optional[_Union[ImageData, _Mapping]] = ..., overlay: _Optional[_Union[ImageData, _Mapping]] = ..., obstructed: _Optional[_Union[ImageData, _Mapping]] = ...) -> None: ...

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
    __slots__ = ("action_id", "order", "cheer", "resign")
    ACTION_ID_FIELD_NUMBER: _ClassVar[int]
    ORDER_FIELD_NUMBER: _ClassVar[int]
    CHEER_FIELD_NUMBER: _ClassVar[int]
    RESIGN_FIELD_NUMBER: _ClassVar[int]
    action_id: int
    order: ActionRawOrder
    cheer: ActionCheer
    resign: ActionResign
    def __init__(self, action_id: _Optional[int] = ..., order: _Optional[_Union[ActionRawOrder, _Mapping]] = ..., cheer: _Optional[_Union[ActionCheer, _Mapping]] = ..., resign: _Optional[_Union[ActionResign, _Mapping]] = ...) -> None: ...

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
    __slots__ = ("action_id", "game_loop", "action", "unit_tags")
    ACTION_ID_FIELD_NUMBER: _ClassVar[int]
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    UNIT_TAGS_FIELD_NUMBER: _ClassVar[int]
    action_id: int
    game_loop: int
    action: Action
    unit_tags: _containers.RepeatedScalarFieldContainer[int]
    def __init__(self, action_id: _Optional[int] = ..., game_loop: _Optional[int] = ..., action: _Optional[_Union[Action, _Mapping]] = ..., unit_tags: _Optional[_Iterable[int]] = ...) -> None: ...

class ActionError(_message.Message):
    __slots__ = ("action_id", "game_loop", "result", "unit_tag", "command")
    ACTION_ID_FIELD_NUMBER: _ClassVar[int]
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    RESULT_FIELD_NUMBER: _ClassVar[int]
    UNIT_TAG_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    action_id: int
    game_loop: int
    result: ActionResultCode
    unit_tag: int
    command: int
    def __init__(self, action_id: _Optional[int] = ..., game_loop: _Optional[int] = ..., result: _Optional[_Union[ActionResultCode, str]] = ..., unit_tag: _Optional[int] = ..., command: _Optional[int] = ...) -> None: ...

class RequestData(_message.Message):
    __slots__ = ("unit_types", "weapons", "warheads", "superweapons", "names")
    UNIT_TYPES_FIELD_NUMBER: _ClassVar[int]
    WEAPONS_FIELD_NUMBER: _ClassVar[int]
    WARHEADS_FIELD_NUMBER: _ClassVar[int]
    SUPERWEAPONS_FIELD_NUMBER: _ClassVar[int]
    NAMES_FIELD_NUMBER: _ClassVar[int]
    unit_types: bool
    weapons: bool
    warheads: bool
    superweapons: bool
    names: bool
    def __init__(self, unit_types: _Optional[bool] = ..., weapons: _Optional[bool] = ..., warheads: _Optional[bool] = ..., superweapons: _Optional[bool] = ..., names: _Optional[bool] = ...) -> None: ...

class ResponseData(_message.Message):
    __slots__ = ("rules_hash", "unit_types", "weapons", "warheads", "superweapons", "names")
    RULES_HASH_FIELD_NUMBER: _ClassVar[int]
    UNIT_TYPES_FIELD_NUMBER: _ClassVar[int]
    WEAPONS_FIELD_NUMBER: _ClassVar[int]
    WARHEADS_FIELD_NUMBER: _ClassVar[int]
    SUPERWEAPONS_FIELD_NUMBER: _ClassVar[int]
    NAMES_FIELD_NUMBER: _ClassVar[int]
    rules_hash: int
    unit_types: _containers.RepeatedCompositeFieldContainer[UnitTypeData]
    weapons: _containers.RepeatedCompositeFieldContainer[WeaponData]
    warheads: _containers.RepeatedCompositeFieldContainer[WarheadData]
    superweapons: _containers.RepeatedCompositeFieldContainer[SuperWeaponData]
    names: _containers.RepeatedCompositeFieldContainer[NameTable]
    def __init__(self, rules_hash: _Optional[int] = ..., unit_types: _Optional[_Iterable[_Union[UnitTypeData, _Mapping]]] = ..., weapons: _Optional[_Iterable[_Union[WeaponData, _Mapping]]] = ..., warheads: _Optional[_Iterable[_Union[WarheadData, _Mapping]]] = ..., superweapons: _Optional[_Iterable[_Union[SuperWeaponData, _Mapping]]] = ..., names: _Optional[_Iterable[_Union[NameTable, _Mapping]]] = ...) -> None: ...

class UnitTypeData(_message.Message):
    __slots__ = ("type_id", "name", "ui_name", "category", "cost", "strength", "armor", "speed", "speed_type", "movement_zone", "sight", "tech_level", "owners", "required_houses", "forbidden_houses", "prerequisites", "build_limit", "factory_kind", "power", "foundation", "ammo", "passengers", "size", "primary_weapon", "secondary_weapon", "cloakable", "sensors", "deploys_into", "harvester", "engineer", "naval", "construction_yard", "refinery")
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
    def __init__(self, type_id: _Optional[int] = ..., name: _Optional[str] = ..., ui_name: _Optional[str] = ..., category: _Optional[_Union[UnitCategory, str]] = ..., cost: _Optional[int] = ..., strength: _Optional[int] = ..., armor: _Optional[str] = ..., speed: _Optional[int] = ..., speed_type: _Optional[str] = ..., movement_zone: _Optional[str] = ..., sight: _Optional[int] = ..., tech_level: _Optional[int] = ..., owners: _Optional[_Iterable[str]] = ..., required_houses: _Optional[_Iterable[str]] = ..., forbidden_houses: _Optional[_Iterable[str]] = ..., prerequisites: _Optional[_Iterable[_Union[PrerequisiteGroup, _Mapping]]] = ..., build_limit: _Optional[int] = ..., factory_kind: _Optional[str] = ..., power: _Optional[int] = ..., foundation: _Optional[_Iterable[_Union[CellPoint, _Mapping]]] = ..., ammo: _Optional[int] = ..., passengers: _Optional[int] = ..., size: _Optional[int] = ..., primary_weapon: _Optional[str] = ..., secondary_weapon: _Optional[str] = ..., cloakable: _Optional[bool] = ..., sensors: _Optional[bool] = ..., deploys_into: _Optional[str] = ..., harvester: _Optional[bool] = ..., engineer: _Optional[bool] = ..., naval: _Optional[bool] = ..., construction_yard: _Optional[bool] = ..., refinery: _Optional[bool] = ...) -> None: ...

class PrerequisiteGroup(_message.Message):
    __slots__ = ("types",)
    TYPES_FIELD_NUMBER: _ClassVar[int]
    types: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, types: _Optional[_Iterable[str]] = ...) -> None: ...

class WeaponData(_message.Message):
    __slots__ = ("weapon_id", "name", "damage", "rate_of_fire", "range", "minimum_range", "burst", "projectile", "warhead", "targets_ground", "targets_air")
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
    def __init__(self, weapon_id: _Optional[int] = ..., name: _Optional[str] = ..., damage: _Optional[int] = ..., rate_of_fire: _Optional[int] = ..., range: _Optional[int] = ..., minimum_range: _Optional[int] = ..., burst: _Optional[int] = ..., projectile: _Optional[str] = ..., warhead: _Optional[str] = ..., targets_ground: _Optional[bool] = ..., targets_air: _Optional[bool] = ...) -> None: ...

class WarheadData(_message.Message):
    __slots__ = ("warhead_id", "name", "verses_percent", "cell_spread", "percent_at_max")
    WARHEAD_ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    VERSES_PERCENT_FIELD_NUMBER: _ClassVar[int]
    CELL_SPREAD_FIELD_NUMBER: _ClassVar[int]
    PERCENT_AT_MAX_FIELD_NUMBER: _ClassVar[int]
    warhead_id: int
    name: str
    verses_percent: _containers.RepeatedScalarFieldContainer[int]
    cell_spread: int
    percent_at_max: int
    def __init__(self, warhead_id: _Optional[int] = ..., name: _Optional[str] = ..., verses_percent: _Optional[_Iterable[int]] = ..., cell_spread: _Optional[int] = ..., percent_at_max: _Optional[int] = ...) -> None: ...

class SuperWeaponData(_message.Message):
    __slots__ = ("superweapon_id", "name", "kind", "recharge_time", "is_powered", "shows_timer")
    SUPERWEAPON_ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    RECHARGE_TIME_FIELD_NUMBER: _ClassVar[int]
    IS_POWERED_FIELD_NUMBER: _ClassVar[int]
    SHOWS_TIMER_FIELD_NUMBER: _ClassVar[int]
    superweapon_id: int
    name: str
    kind: str
    recharge_time: int
    is_powered: bool
    shows_timer: bool
    def __init__(self, superweapon_id: _Optional[int] = ..., name: _Optional[str] = ..., kind: _Optional[str] = ..., recharge_time: _Optional[int] = ..., is_powered: _Optional[bool] = ..., shows_timer: _Optional[bool] = ...) -> None: ...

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
    __slots__ = ("pathing", "placement", "buildable", "engage", "superweapon_target")
    PATHING_FIELD_NUMBER: _ClassVar[int]
    PLACEMENT_FIELD_NUMBER: _ClassVar[int]
    BUILDABLE_FIELD_NUMBER: _ClassVar[int]
    ENGAGE_FIELD_NUMBER: _ClassVar[int]
    SUPERWEAPON_TARGET_FIELD_NUMBER: _ClassVar[int]
    pathing: QueryPathing
    placement: QueryPlacement
    buildable: QueryBuildable
    engage: QueryEngage
    superweapon_target: QuerySuperWeaponTarget
    def __init__(self, pathing: _Optional[_Union[QueryPathing, _Mapping]] = ..., placement: _Optional[_Union[QueryPlacement, _Mapping]] = ..., buildable: _Optional[_Union[QueryBuildable, _Mapping]] = ..., engage: _Optional[_Union[QueryEngage, _Mapping]] = ..., superweapon_target: _Optional[_Union[QuerySuperWeaponTarget, _Mapping]] = ...) -> None: ...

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

class QuerySuperWeaponTarget(_message.Message):
    __slots__ = ("type", "cell")
    TYPE_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    type: str
    cell: CellPoint
    def __init__(self, type: _Optional[str] = ..., cell: _Optional[_Union[CellPoint, _Mapping]] = ...) -> None: ...

class ResponseQuery(_message.Message):
    __slots__ = ("results",)
    RESULTS_FIELD_NUMBER: _ClassVar[int]
    results: _containers.RepeatedCompositeFieldContainer[QueryResult]
    def __init__(self, results: _Optional[_Iterable[_Union[QueryResult, _Mapping]]] = ...) -> None: ...

class QueryResult(_message.Message):
    __slots__ = ("pathing", "placement", "buildable", "engage", "superweapon_target", "unknown")
    PATHING_FIELD_NUMBER: _ClassVar[int]
    PLACEMENT_FIELD_NUMBER: _ClassVar[int]
    BUILDABLE_FIELD_NUMBER: _ClassVar[int]
    ENGAGE_FIELD_NUMBER: _ClassVar[int]
    SUPERWEAPON_TARGET_FIELD_NUMBER: _ClassVar[int]
    UNKNOWN_FIELD_NUMBER: _ClassVar[int]
    pathing: PathingResult
    placement: PlacementResult
    buildable: BuildableResult
    engage: EngageResult
    superweapon_target: SuperWeaponTargetResult
    unknown: str
    def __init__(self, pathing: _Optional[_Union[PathingResult, _Mapping]] = ..., placement: _Optional[_Union[PlacementResult, _Mapping]] = ..., buildable: _Optional[_Union[BuildableResult, _Mapping]] = ..., engage: _Optional[_Union[EngageResult, _Mapping]] = ..., superweapon_target: _Optional[_Union[SuperWeaponTargetResult, _Mapping]] = ..., unknown: _Optional[str] = ...) -> None: ...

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

class SuperWeaponTargetResult(_message.Message):
    __slots__ = ("legal", "reason")
    LEGAL_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    legal: bool
    reason: str
    def __init__(self, legal: _Optional[bool] = ..., reason: _Optional[str] = ...) -> None: ...
