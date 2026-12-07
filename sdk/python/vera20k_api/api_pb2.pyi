from vera20k_api import raw_pb2 as _raw_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Status(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    STATUS_UNKNOWN: _ClassVar[Status]
    STATUS_LAUNCHED: _ClassVar[Status]
    STATUS_INIT_GAME: _ClassVar[Status]
    STATUS_IN_GAME: _ClassVar[Status]
    STATUS_IN_REPLAY: _ClassVar[Status]
    STATUS_ENDED: _ClassVar[Status]
    STATUS_QUIT: _ClassVar[Status]

class Topology(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    TOPOLOGY_UNSPECIFIED: _ClassVar[Topology]
    TOPOLOGY_OFFLINE: _ClassVar[Topology]
    TOPOLOGY_LOCKSTEP: _ClassVar[Topology]

class PlayerType(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PLAYER_TYPE_UNSPECIFIED: _ClassVar[PlayerType]
    PLAYER_TYPE_PARTICIPANT: _ClassVar[PlayerType]
    PLAYER_TYPE_COMPUTER: _ClassVar[PlayerType]
    PLAYER_TYPE_OBSERVER: _ClassVar[PlayerType]
    PLAYER_TYPE_MAP_HOUSE: _ClassVar[PlayerType]

class Difficulty(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    DIFFICULTY_UNSPECIFIED: _ClassVar[Difficulty]
    DIFFICULTY_EASY: _ClassVar[Difficulty]
    DIFFICULTY_NORMAL: _ClassVar[Difficulty]
    DIFFICULTY_HARD: _ClassVar[Difficulty]

class Result(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    RESULT_UNSPECIFIED: _ClassVar[Result]
    RESULT_VICTORY: _ClassVar[Result]
    RESULT_DEFEAT: _ClassVar[Result]
    RESULT_UNDECIDED: _ClassVar[Result]

class EndReason(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    END_REASON_UNSPECIFIED: _ClassVar[EndReason]
    END_REASON_GAME: _ClassVar[EndReason]
    END_REASON_LOOP_LIMIT: _ClassVar[EndReason]
    END_REASON_REPLAY_END: _ClassVar[EndReason]
    END_REASON_DIVERGED: _ClassVar[EndReason]

class ScoreType(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    SCORE_TYPE_UNSPECIFIED: _ClassVar[ScoreType]
    SCORE_TYPE_ECONOMY: _ClassVar[ScoreType]
    SCORE_TYPE_CURRICULUM: _ClassVar[ScoreType]
STATUS_UNKNOWN: Status
STATUS_LAUNCHED: Status
STATUS_INIT_GAME: Status
STATUS_IN_GAME: Status
STATUS_IN_REPLAY: Status
STATUS_ENDED: Status
STATUS_QUIT: Status
TOPOLOGY_UNSPECIFIED: Topology
TOPOLOGY_OFFLINE: Topology
TOPOLOGY_LOCKSTEP: Topology
PLAYER_TYPE_UNSPECIFIED: PlayerType
PLAYER_TYPE_PARTICIPANT: PlayerType
PLAYER_TYPE_COMPUTER: PlayerType
PLAYER_TYPE_OBSERVER: PlayerType
PLAYER_TYPE_MAP_HOUSE: PlayerType
DIFFICULTY_UNSPECIFIED: Difficulty
DIFFICULTY_EASY: Difficulty
DIFFICULTY_NORMAL: Difficulty
DIFFICULTY_HARD: Difficulty
RESULT_UNSPECIFIED: Result
RESULT_VICTORY: Result
RESULT_DEFEAT: Result
RESULT_UNDECIDED: Result
END_REASON_UNSPECIFIED: EndReason
END_REASON_GAME: EndReason
END_REASON_LOOP_LIMIT: EndReason
END_REASON_REPLAY_END: EndReason
END_REASON_DIVERGED: EndReason
SCORE_TYPE_UNSPECIFIED: ScoreType
SCORE_TYPE_ECONOMY: ScoreType
SCORE_TYPE_CURRICULUM: ScoreType

class Request(_message.Message):
    __slots__ = ("create_game", "join_game", "restart_game", "start_replay", "leave_game", "quick_save", "quick_load", "quit", "game_info", "observation", "action", "step", "data", "query", "save_replay", "replay_info", "available_maps", "save_map", "ping", "debug", "obs_action", "id")
    CREATE_GAME_FIELD_NUMBER: _ClassVar[int]
    JOIN_GAME_FIELD_NUMBER: _ClassVar[int]
    RESTART_GAME_FIELD_NUMBER: _ClassVar[int]
    START_REPLAY_FIELD_NUMBER: _ClassVar[int]
    LEAVE_GAME_FIELD_NUMBER: _ClassVar[int]
    QUICK_SAVE_FIELD_NUMBER: _ClassVar[int]
    QUICK_LOAD_FIELD_NUMBER: _ClassVar[int]
    QUIT_FIELD_NUMBER: _ClassVar[int]
    GAME_INFO_FIELD_NUMBER: _ClassVar[int]
    OBSERVATION_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    STEP_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    SAVE_REPLAY_FIELD_NUMBER: _ClassVar[int]
    REPLAY_INFO_FIELD_NUMBER: _ClassVar[int]
    AVAILABLE_MAPS_FIELD_NUMBER: _ClassVar[int]
    SAVE_MAP_FIELD_NUMBER: _ClassVar[int]
    PING_FIELD_NUMBER: _ClassVar[int]
    DEBUG_FIELD_NUMBER: _ClassVar[int]
    OBS_ACTION_FIELD_NUMBER: _ClassVar[int]
    ID_FIELD_NUMBER: _ClassVar[int]
    create_game: RequestCreateGame
    join_game: RequestJoinGame
    restart_game: RequestRestartGame
    start_replay: RequestStartReplay
    leave_game: RequestLeaveGame
    quick_save: RequestQuickSave
    quick_load: RequestQuickLoad
    quit: RequestQuit
    game_info: RequestGameInfo
    observation: RequestObservation
    action: _raw_pb2.RequestAction
    step: RequestStep
    data: _raw_pb2.RequestData
    query: _raw_pb2.RequestQuery
    save_replay: RequestSaveReplay
    replay_info: RequestReplayInfo
    available_maps: RequestAvailableMaps
    save_map: RequestSaveMap
    ping: RequestPing
    debug: RequestDebug
    obs_action: RequestObsAction
    id: int
    def __init__(self, create_game: _Optional[_Union[RequestCreateGame, _Mapping]] = ..., join_game: _Optional[_Union[RequestJoinGame, _Mapping]] = ..., restart_game: _Optional[_Union[RequestRestartGame, _Mapping]] = ..., start_replay: _Optional[_Union[RequestStartReplay, _Mapping]] = ..., leave_game: _Optional[_Union[RequestLeaveGame, _Mapping]] = ..., quick_save: _Optional[_Union[RequestQuickSave, _Mapping]] = ..., quick_load: _Optional[_Union[RequestQuickLoad, _Mapping]] = ..., quit: _Optional[_Union[RequestQuit, _Mapping]] = ..., game_info: _Optional[_Union[RequestGameInfo, _Mapping]] = ..., observation: _Optional[_Union[RequestObservation, _Mapping]] = ..., action: _Optional[_Union[_raw_pb2.RequestAction, _Mapping]] = ..., step: _Optional[_Union[RequestStep, _Mapping]] = ..., data: _Optional[_Union[_raw_pb2.RequestData, _Mapping]] = ..., query: _Optional[_Union[_raw_pb2.RequestQuery, _Mapping]] = ..., save_replay: _Optional[_Union[RequestSaveReplay, _Mapping]] = ..., replay_info: _Optional[_Union[RequestReplayInfo, _Mapping]] = ..., available_maps: _Optional[_Union[RequestAvailableMaps, _Mapping]] = ..., save_map: _Optional[_Union[RequestSaveMap, _Mapping]] = ..., ping: _Optional[_Union[RequestPing, _Mapping]] = ..., debug: _Optional[_Union[RequestDebug, _Mapping]] = ..., obs_action: _Optional[_Union[RequestObsAction, _Mapping]] = ..., id: _Optional[int] = ...) -> None: ...

class Response(_message.Message):
    __slots__ = ("create_game", "join_game", "restart_game", "start_replay", "leave_game", "quick_save", "quick_load", "quit", "game_info", "observation", "action", "step", "data", "query", "save_replay", "replay_info", "available_maps", "save_map", "ping", "debug", "obs_action", "id", "error", "status")
    CREATE_GAME_FIELD_NUMBER: _ClassVar[int]
    JOIN_GAME_FIELD_NUMBER: _ClassVar[int]
    RESTART_GAME_FIELD_NUMBER: _ClassVar[int]
    START_REPLAY_FIELD_NUMBER: _ClassVar[int]
    LEAVE_GAME_FIELD_NUMBER: _ClassVar[int]
    QUICK_SAVE_FIELD_NUMBER: _ClassVar[int]
    QUICK_LOAD_FIELD_NUMBER: _ClassVar[int]
    QUIT_FIELD_NUMBER: _ClassVar[int]
    GAME_INFO_FIELD_NUMBER: _ClassVar[int]
    OBSERVATION_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    STEP_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    SAVE_REPLAY_FIELD_NUMBER: _ClassVar[int]
    REPLAY_INFO_FIELD_NUMBER: _ClassVar[int]
    AVAILABLE_MAPS_FIELD_NUMBER: _ClassVar[int]
    SAVE_MAP_FIELD_NUMBER: _ClassVar[int]
    PING_FIELD_NUMBER: _ClassVar[int]
    DEBUG_FIELD_NUMBER: _ClassVar[int]
    OBS_ACTION_FIELD_NUMBER: _ClassVar[int]
    ID_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    create_game: ResponseCreateGame
    join_game: ResponseJoinGame
    restart_game: ResponseRestartGame
    start_replay: ResponseStartReplay
    leave_game: ResponseLeaveGame
    quick_save: ResponseQuickSave
    quick_load: ResponseQuickLoad
    quit: ResponseQuit
    game_info: ResponseGameInfo
    observation: ResponseObservation
    action: _raw_pb2.ResponseAction
    step: ResponseStep
    data: _raw_pb2.ResponseData
    query: _raw_pb2.ResponseQuery
    save_replay: ResponseSaveReplay
    replay_info: ResponseReplayInfo
    available_maps: ResponseAvailableMaps
    save_map: ResponseSaveMap
    ping: ResponsePing
    debug: ResponseDebug
    obs_action: ResponseObsAction
    id: int
    error: _containers.RepeatedScalarFieldContainer[str]
    status: Status
    def __init__(self, create_game: _Optional[_Union[ResponseCreateGame, _Mapping]] = ..., join_game: _Optional[_Union[ResponseJoinGame, _Mapping]] = ..., restart_game: _Optional[_Union[ResponseRestartGame, _Mapping]] = ..., start_replay: _Optional[_Union[ResponseStartReplay, _Mapping]] = ..., leave_game: _Optional[_Union[ResponseLeaveGame, _Mapping]] = ..., quick_save: _Optional[_Union[ResponseQuickSave, _Mapping]] = ..., quick_load: _Optional[_Union[ResponseQuickLoad, _Mapping]] = ..., quit: _Optional[_Union[ResponseQuit, _Mapping]] = ..., game_info: _Optional[_Union[ResponseGameInfo, _Mapping]] = ..., observation: _Optional[_Union[ResponseObservation, _Mapping]] = ..., action: _Optional[_Union[_raw_pb2.ResponseAction, _Mapping]] = ..., step: _Optional[_Union[ResponseStep, _Mapping]] = ..., data: _Optional[_Union[_raw_pb2.ResponseData, _Mapping]] = ..., query: _Optional[_Union[_raw_pb2.ResponseQuery, _Mapping]] = ..., save_replay: _Optional[_Union[ResponseSaveReplay, _Mapping]] = ..., replay_info: _Optional[_Union[ResponseReplayInfo, _Mapping]] = ..., available_maps: _Optional[_Union[ResponseAvailableMaps, _Mapping]] = ..., save_map: _Optional[_Union[ResponseSaveMap, _Mapping]] = ..., ping: _Optional[_Union[ResponsePing, _Mapping]] = ..., debug: _Optional[_Union[ResponseDebug, _Mapping]] = ..., obs_action: _Optional[_Union[ResponseObsAction, _Mapping]] = ..., id: _Optional[int] = ..., error: _Optional[_Iterable[str]] = ..., status: _Optional[_Union[Status, str]] = ...) -> None: ...

class PlayerSetup(_message.Message):
    __slots__ = ("type", "name", "country", "color", "start_position", "team", "difficulty")
    TYPE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    COUNTRY_FIELD_NUMBER: _ClassVar[int]
    COLOR_FIELD_NUMBER: _ClassVar[int]
    START_POSITION_FIELD_NUMBER: _ClassVar[int]
    TEAM_FIELD_NUMBER: _ClassVar[int]
    DIFFICULTY_FIELD_NUMBER: _ClassVar[int]
    type: PlayerType
    name: str
    country: int
    color: int
    start_position: int
    team: int
    difficulty: Difficulty
    def __init__(self, type: _Optional[_Union[PlayerType, str]] = ..., name: _Optional[str] = ..., country: _Optional[int] = ..., color: _Optional[int] = ..., start_position: _Optional[int] = ..., team: _Optional[int] = ..., difficulty: _Optional[_Union[Difficulty, str]] = ...) -> None: ...

class GameOptions(_message.Message):
    __slots__ = ("starting_credits", "unit_count", "tech_level", "game_speed", "short_game", "bases", "bridges_destroyable", "super_weapons", "build_off_ally", "crates", "mcv_redeploy", "fog_of_war", "shroud", "tiberium_grows", "multi_engineer", "harvester_truce", "ally_change_allowed")
    STARTING_CREDITS_FIELD_NUMBER: _ClassVar[int]
    UNIT_COUNT_FIELD_NUMBER: _ClassVar[int]
    TECH_LEVEL_FIELD_NUMBER: _ClassVar[int]
    GAME_SPEED_FIELD_NUMBER: _ClassVar[int]
    SHORT_GAME_FIELD_NUMBER: _ClassVar[int]
    BASES_FIELD_NUMBER: _ClassVar[int]
    BRIDGES_DESTROYABLE_FIELD_NUMBER: _ClassVar[int]
    SUPER_WEAPONS_FIELD_NUMBER: _ClassVar[int]
    BUILD_OFF_ALLY_FIELD_NUMBER: _ClassVar[int]
    CRATES_FIELD_NUMBER: _ClassVar[int]
    MCV_REDEPLOY_FIELD_NUMBER: _ClassVar[int]
    FOG_OF_WAR_FIELD_NUMBER: _ClassVar[int]
    SHROUD_FIELD_NUMBER: _ClassVar[int]
    TIBERIUM_GROWS_FIELD_NUMBER: _ClassVar[int]
    MULTI_ENGINEER_FIELD_NUMBER: _ClassVar[int]
    HARVESTER_TRUCE_FIELD_NUMBER: _ClassVar[int]
    ALLY_CHANGE_ALLOWED_FIELD_NUMBER: _ClassVar[int]
    starting_credits: int
    unit_count: int
    tech_level: int
    game_speed: int
    short_game: bool
    bases: bool
    bridges_destroyable: bool
    super_weapons: bool
    build_off_ally: bool
    crates: bool
    mcv_redeploy: bool
    fog_of_war: bool
    shroud: bool
    tiberium_grows: bool
    multi_engineer: bool
    harvester_truce: bool
    ally_change_allowed: bool
    def __init__(self, starting_credits: _Optional[int] = ..., unit_count: _Optional[int] = ..., tech_level: _Optional[int] = ..., game_speed: _Optional[int] = ..., short_game: _Optional[bool] = ..., bases: _Optional[bool] = ..., bridges_destroyable: _Optional[bool] = ..., super_weapons: _Optional[bool] = ..., build_off_ally: _Optional[bool] = ..., crates: _Optional[bool] = ..., mcv_redeploy: _Optional[bool] = ..., fog_of_war: _Optional[bool] = ..., shroud: _Optional[bool] = ..., tiberium_grows: _Optional[bool] = ..., multi_engineer: _Optional[bool] = ..., harvester_truce: _Optional[bool] = ..., ally_change_allowed: _Optional[bool] = ...) -> None: ...

class MapData(_message.Message):
    __slots__ = ("name", "data")
    NAME_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    name: str
    data: bytes
    def __init__(self, name: _Optional[str] = ..., data: _Optional[bytes] = ...) -> None: ...

class RequestCreateGame(_message.Message):
    __slots__ = ("installed_map", "local_map_path", "map_data", "game_mode", "player_setup", "options", "random_seed", "realtime", "max_game_loops", "allow_debug", "allow_whole_map_view", "action_delay_frames", "record_replay", "topology", "seat_timeout_ms", "lockstep_timing", "data")
    INSTALLED_MAP_FIELD_NUMBER: _ClassVar[int]
    LOCAL_MAP_PATH_FIELD_NUMBER: _ClassVar[int]
    MAP_DATA_FIELD_NUMBER: _ClassVar[int]
    GAME_MODE_FIELD_NUMBER: _ClassVar[int]
    PLAYER_SETUP_FIELD_NUMBER: _ClassVar[int]
    OPTIONS_FIELD_NUMBER: _ClassVar[int]
    RANDOM_SEED_FIELD_NUMBER: _ClassVar[int]
    REALTIME_FIELD_NUMBER: _ClassVar[int]
    MAX_GAME_LOOPS_FIELD_NUMBER: _ClassVar[int]
    ALLOW_DEBUG_FIELD_NUMBER: _ClassVar[int]
    ALLOW_WHOLE_MAP_VIEW_FIELD_NUMBER: _ClassVar[int]
    ACTION_DELAY_FRAMES_FIELD_NUMBER: _ClassVar[int]
    RECORD_REPLAY_FIELD_NUMBER: _ClassVar[int]
    TOPOLOGY_FIELD_NUMBER: _ClassVar[int]
    SEAT_TIMEOUT_MS_FIELD_NUMBER: _ClassVar[int]
    LOCKSTEP_TIMING_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    installed_map: str
    local_map_path: str
    map_data: MapData
    game_mode: int
    player_setup: _containers.RepeatedCompositeFieldContainer[PlayerSetup]
    options: GameOptions
    random_seed: int
    realtime: bool
    max_game_loops: int
    allow_debug: bool
    allow_whole_map_view: bool
    action_delay_frames: int
    record_replay: bool
    topology: Topology
    seat_timeout_ms: int
    lockstep_timing: LockstepTiming
    data: GameData
    def __init__(self, installed_map: _Optional[str] = ..., local_map_path: _Optional[str] = ..., map_data: _Optional[_Union[MapData, _Mapping]] = ..., game_mode: _Optional[int] = ..., player_setup: _Optional[_Iterable[_Union[PlayerSetup, _Mapping]]] = ..., options: _Optional[_Union[GameOptions, _Mapping]] = ..., random_seed: _Optional[int] = ..., realtime: _Optional[bool] = ..., max_game_loops: _Optional[int] = ..., allow_debug: _Optional[bool] = ..., allow_whole_map_view: _Optional[bool] = ..., action_delay_frames: _Optional[int] = ..., record_replay: _Optional[bool] = ..., topology: _Optional[_Union[Topology, str]] = ..., seat_timeout_ms: _Optional[int] = ..., lockstep_timing: _Optional[_Union[LockstepTiming, _Mapping]] = ..., data: _Optional[_Union[GameData, _Mapping]] = ...) -> None: ...

class GameData(_message.Message):
    __slots__ = ("mod_folder", "ares", "kratos", "npatch", "ra2_mode")
    MOD_FOLDER_FIELD_NUMBER: _ClassVar[int]
    ARES_FIELD_NUMBER: _ClassVar[int]
    KRATOS_FIELD_NUMBER: _ClassVar[int]
    NPATCH_FIELD_NUMBER: _ClassVar[int]
    RA2_MODE_FIELD_NUMBER: _ClassVar[int]
    mod_folder: str
    ares: bool
    kratos: bool
    npatch: bool
    ra2_mode: bool
    def __init__(self, mod_folder: _Optional[str] = ..., ares: _Optional[bool] = ..., kratos: _Optional[bool] = ..., npatch: _Optional[bool] = ..., ra2_mode: _Optional[bool] = ...) -> None: ...

class LockstepTiming(_message.Message):
    __slots__ = ("max_ahead_frames", "send_rate")
    MAX_AHEAD_FRAMES_FIELD_NUMBER: _ClassVar[int]
    SEND_RATE_FIELD_NUMBER: _ClassVar[int]
    max_ahead_frames: int
    send_rate: int
    def __init__(self, max_ahead_frames: _Optional[int] = ..., send_rate: _Optional[int] = ...) -> None: ...

class ResponseCreateGame(_message.Message):
    __slots__ = ("error", "error_details", "seat_tokens", "topology", "random_seed", "observer_token")
    class Error(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ERROR_UNSPECIFIED: _ClassVar[ResponseCreateGame.Error]
        MISSING_MAP: _ClassVar[ResponseCreateGame.Error]
        INVALID_MAP_PATH: _ClassVar[ResponseCreateGame.Error]
        INVALID_MAP_DATA: _ClassVar[ResponseCreateGame.Error]
        INVALID_MAP_NAME: _ClassVar[ResponseCreateGame.Error]
        INVALID_GAME_MODE: _ClassVar[ResponseCreateGame.Error]
        MISSING_PLAYER_SETUP: _ClassVar[ResponseCreateGame.Error]
        INVALID_PLAYER_SETUP: _ClassVar[ResponseCreateGame.Error]
        UNSUPPORTED_PLAYER_SETUP: _ClassVar[ResponseCreateGame.Error]
        INVALID_OPTIONS: _ClassVar[ResponseCreateGame.Error]
        LOAD_FAILED: _ClassVar[ResponseCreateGame.Error]
        MOD_NOT_FOUND: _ClassVar[ResponseCreateGame.Error]
        RULES_LOAD_FAILED: _ClassVar[ResponseCreateGame.Error]
    ERROR_UNSPECIFIED: ResponseCreateGame.Error
    MISSING_MAP: ResponseCreateGame.Error
    INVALID_MAP_PATH: ResponseCreateGame.Error
    INVALID_MAP_DATA: ResponseCreateGame.Error
    INVALID_MAP_NAME: ResponseCreateGame.Error
    INVALID_GAME_MODE: ResponseCreateGame.Error
    MISSING_PLAYER_SETUP: ResponseCreateGame.Error
    INVALID_PLAYER_SETUP: ResponseCreateGame.Error
    UNSUPPORTED_PLAYER_SETUP: ResponseCreateGame.Error
    INVALID_OPTIONS: ResponseCreateGame.Error
    LOAD_FAILED: ResponseCreateGame.Error
    MOD_NOT_FOUND: ResponseCreateGame.Error
    RULES_LOAD_FAILED: ResponseCreateGame.Error
    ERROR_FIELD_NUMBER: _ClassVar[int]
    ERROR_DETAILS_FIELD_NUMBER: _ClassVar[int]
    SEAT_TOKENS_FIELD_NUMBER: _ClassVar[int]
    TOPOLOGY_FIELD_NUMBER: _ClassVar[int]
    RANDOM_SEED_FIELD_NUMBER: _ClassVar[int]
    OBSERVER_TOKEN_FIELD_NUMBER: _ClassVar[int]
    error: ResponseCreateGame.Error
    error_details: str
    seat_tokens: _containers.RepeatedScalarFieldContainer[str]
    topology: Topology
    random_seed: int
    observer_token: str
    def __init__(self, error: _Optional[_Union[ResponseCreateGame.Error, str]] = ..., error_details: _Optional[str] = ..., seat_tokens: _Optional[_Iterable[str]] = ..., topology: _Optional[_Union[Topology, str]] = ..., random_seed: _Optional[int] = ..., observer_token: _Optional[str] = ...) -> None: ...

class RequestJoinGame(_message.Message):
    __slots__ = ("seat_token", "interface")
    SEAT_TOKEN_FIELD_NUMBER: _ClassVar[int]
    INTERFACE_FIELD_NUMBER: _ClassVar[int]
    seat_token: str
    interface: InterfaceOptions
    def __init__(self, seat_token: _Optional[str] = ..., interface: _Optional[_Union[InterfaceOptions, _Mapping]] = ...) -> None: ...

class InterfaceOptions(_message.Message):
    __slots__ = ("raw_affects_selection", "spatial", "minimap_beacons")
    RAW_AFFECTS_SELECTION_FIELD_NUMBER: _ClassVar[int]
    SPATIAL_FIELD_NUMBER: _ClassVar[int]
    MINIMAP_BEACONS_FIELD_NUMBER: _ClassVar[int]
    raw_affects_selection: bool
    spatial: SpatialCameraSetup
    minimap_beacons: bool
    def __init__(self, raw_affects_selection: _Optional[bool] = ..., spatial: _Optional[_Union[SpatialCameraSetup, _Mapping]] = ..., minimap_beacons: _Optional[bool] = ...) -> None: ...

class SpatialCameraSetup(_message.Message):
    __slots__ = ("screen_width", "screen_height", "minimap_width", "minimap_height", "viewport_width", "viewport_height", "speed_type")
    SCREEN_WIDTH_FIELD_NUMBER: _ClassVar[int]
    SCREEN_HEIGHT_FIELD_NUMBER: _ClassVar[int]
    MINIMAP_WIDTH_FIELD_NUMBER: _ClassVar[int]
    MINIMAP_HEIGHT_FIELD_NUMBER: _ClassVar[int]
    VIEWPORT_WIDTH_FIELD_NUMBER: _ClassVar[int]
    VIEWPORT_HEIGHT_FIELD_NUMBER: _ClassVar[int]
    SPEED_TYPE_FIELD_NUMBER: _ClassVar[int]
    screen_width: int
    screen_height: int
    minimap_width: int
    minimap_height: int
    viewport_width: int
    viewport_height: int
    speed_type: str
    def __init__(self, screen_width: _Optional[int] = ..., screen_height: _Optional[int] = ..., minimap_width: _Optional[int] = ..., minimap_height: _Optional[int] = ..., viewport_width: _Optional[int] = ..., viewport_height: _Optional[int] = ..., speed_type: _Optional[str] = ...) -> None: ...

class ResponseJoinGame(_message.Message):
    __slots__ = ("error", "error_details", "player_id", "observer")
    class Error(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ERROR_UNSPECIFIED: _ClassVar[ResponseJoinGame.Error]
        INVALID_SEAT_TOKEN: _ClassVar[ResponseJoinGame.Error]
        SEAT_TAKEN: _ClassVar[ResponseJoinGame.Error]
        ALREADY_JOINED: _ClassVar[ResponseJoinGame.Error]
        TOO_MANY_OBSERVERS: _ClassVar[ResponseJoinGame.Error]
        INVALID_INTERFACE: _ClassVar[ResponseJoinGame.Error]
    ERROR_UNSPECIFIED: ResponseJoinGame.Error
    INVALID_SEAT_TOKEN: ResponseJoinGame.Error
    SEAT_TAKEN: ResponseJoinGame.Error
    ALREADY_JOINED: ResponseJoinGame.Error
    TOO_MANY_OBSERVERS: ResponseJoinGame.Error
    INVALID_INTERFACE: ResponseJoinGame.Error
    ERROR_FIELD_NUMBER: _ClassVar[int]
    ERROR_DETAILS_FIELD_NUMBER: _ClassVar[int]
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    OBSERVER_FIELD_NUMBER: _ClassVar[int]
    error: ResponseJoinGame.Error
    error_details: str
    player_id: int
    observer: bool
    def __init__(self, error: _Optional[_Union[ResponseJoinGame.Error, str]] = ..., error_details: _Optional[str] = ..., player_id: _Optional[int] = ..., observer: _Optional[bool] = ...) -> None: ...

class RequestRestartGame(_message.Message):
    __slots__ = ("random_seed",)
    RANDOM_SEED_FIELD_NUMBER: _ClassVar[int]
    random_seed: int
    def __init__(self, random_seed: _Optional[int] = ...) -> None: ...

class ResponseRestartGame(_message.Message):
    __slots__ = ("error", "error_details", "random_seed")
    class Error(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ERROR_UNSPECIFIED: _ClassVar[ResponseRestartGame.Error]
        LOAD_FAILED: _ClassVar[ResponseRestartGame.Error]
    ERROR_UNSPECIFIED: ResponseRestartGame.Error
    LOAD_FAILED: ResponseRestartGame.Error
    ERROR_FIELD_NUMBER: _ClassVar[int]
    ERROR_DETAILS_FIELD_NUMBER: _ClassVar[int]
    RANDOM_SEED_FIELD_NUMBER: _ClassVar[int]
    error: ResponseRestartGame.Error
    error_details: str
    random_seed: int
    def __init__(self, error: _Optional[_Union[ResponseRestartGame.Error, str]] = ..., error_details: _Optional[str] = ..., random_seed: _Optional[int] = ...) -> None: ...

class RequestLeaveGame(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ResponseLeaveGame(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class RequestQuit(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ResponseQuit(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class RequestGameInfo(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class PlayerInfo(_message.Message):
    __slots__ = ("player_id", "type", "name", "country", "difficulty", "passive", "detached")
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    TYPE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    COUNTRY_FIELD_NUMBER: _ClassVar[int]
    DIFFICULTY_FIELD_NUMBER: _ClassVar[int]
    PASSIVE_FIELD_NUMBER: _ClassVar[int]
    DETACHED_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    type: PlayerType
    name: str
    country: str
    difficulty: Difficulty
    passive: bool
    detached: bool
    def __init__(self, player_id: _Optional[int] = ..., type: _Optional[_Union[PlayerType, str]] = ..., name: _Optional[str] = ..., country: _Optional[str] = ..., difficulty: _Optional[_Union[Difficulty, str]] = ..., passive: _Optional[bool] = ..., detached: _Optional[bool] = ...) -> None: ...

class MapInfo(_message.Message):
    __slots__ = ("name", "sha256", "byte_length", "theater", "width", "height", "local_left", "local_top", "local_width", "local_height")
    NAME_FIELD_NUMBER: _ClassVar[int]
    SHA256_FIELD_NUMBER: _ClassVar[int]
    BYTE_LENGTH_FIELD_NUMBER: _ClassVar[int]
    THEATER_FIELD_NUMBER: _ClassVar[int]
    WIDTH_FIELD_NUMBER: _ClassVar[int]
    HEIGHT_FIELD_NUMBER: _ClassVar[int]
    LOCAL_LEFT_FIELD_NUMBER: _ClassVar[int]
    LOCAL_TOP_FIELD_NUMBER: _ClassVar[int]
    LOCAL_WIDTH_FIELD_NUMBER: _ClassVar[int]
    LOCAL_HEIGHT_FIELD_NUMBER: _ClassVar[int]
    name: str
    sha256: str
    byte_length: int
    theater: str
    width: int
    height: int
    local_left: int
    local_top: int
    local_width: int
    local_height: int
    def __init__(self, name: _Optional[str] = ..., sha256: _Optional[str] = ..., byte_length: _Optional[int] = ..., theater: _Optional[str] = ..., width: _Optional[int] = ..., height: _Optional[int] = ..., local_left: _Optional[int] = ..., local_top: _Optional[int] = ..., local_width: _Optional[int] = ..., local_height: _Optional[int] = ...) -> None: ...

class BuildInfo(_message.Message):
    __slots__ = ("game_version", "api_version")
    GAME_VERSION_FIELD_NUMBER: _ClassVar[int]
    API_VERSION_FIELD_NUMBER: _ClassVar[int]
    game_version: str
    api_version: str
    def __init__(self, game_version: _Optional[str] = ..., api_version: _Optional[str] = ...) -> None: ...

class ResponseGameInfo(_message.Message):
    __slots__ = ("map", "game_mode", "topology", "realtime", "random_seed", "player_info", "options", "rules_hash", "build", "debug_allowed", "max_game_loops", "start_raw", "whole_map_view_allowed", "action_delay_frames", "data", "rules_digest")
    MAP_FIELD_NUMBER: _ClassVar[int]
    GAME_MODE_FIELD_NUMBER: _ClassVar[int]
    TOPOLOGY_FIELD_NUMBER: _ClassVar[int]
    REALTIME_FIELD_NUMBER: _ClassVar[int]
    RANDOM_SEED_FIELD_NUMBER: _ClassVar[int]
    PLAYER_INFO_FIELD_NUMBER: _ClassVar[int]
    OPTIONS_FIELD_NUMBER: _ClassVar[int]
    RULES_HASH_FIELD_NUMBER: _ClassVar[int]
    BUILD_FIELD_NUMBER: _ClassVar[int]
    DEBUG_ALLOWED_FIELD_NUMBER: _ClassVar[int]
    MAX_GAME_LOOPS_FIELD_NUMBER: _ClassVar[int]
    START_RAW_FIELD_NUMBER: _ClassVar[int]
    WHOLE_MAP_VIEW_ALLOWED_FIELD_NUMBER: _ClassVar[int]
    ACTION_DELAY_FRAMES_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    RULES_DIGEST_FIELD_NUMBER: _ClassVar[int]
    map: MapInfo
    game_mode: int
    topology: Topology
    realtime: bool
    random_seed: int
    player_info: _containers.RepeatedCompositeFieldContainer[PlayerInfo]
    options: GameOptions
    rules_hash: int
    build: BuildInfo
    debug_allowed: bool
    max_game_loops: int
    start_raw: _raw_pb2.StartRaw
    whole_map_view_allowed: bool
    action_delay_frames: int
    data: GameData
    rules_digest: str
    def __init__(self, map: _Optional[_Union[MapInfo, _Mapping]] = ..., game_mode: _Optional[int] = ..., topology: _Optional[_Union[Topology, str]] = ..., realtime: _Optional[bool] = ..., random_seed: _Optional[int] = ..., player_info: _Optional[_Iterable[_Union[PlayerInfo, _Mapping]]] = ..., options: _Optional[_Union[GameOptions, _Mapping]] = ..., rules_hash: _Optional[int] = ..., build: _Optional[_Union[BuildInfo, _Mapping]] = ..., debug_allowed: _Optional[bool] = ..., max_game_loops: _Optional[int] = ..., start_raw: _Optional[_Union[_raw_pb2.StartRaw, _Mapping]] = ..., whole_map_view_allowed: _Optional[bool] = ..., action_delay_frames: _Optional[int] = ..., data: _Optional[_Union[GameData, _Mapping]] = ..., rules_digest: _Optional[str] = ...) -> None: ...

class RequestStep(_message.Message):
    __slots__ = ("count",)
    COUNT_FIELD_NUMBER: _ClassVar[int]
    count: int
    def __init__(self, count: _Optional[int] = ...) -> None: ...

class ResponseStep(_message.Message):
    __slots__ = ("game_loop",)
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    game_loop: int
    def __init__(self, game_loop: _Optional[int] = ...) -> None: ...

class RequestObservation(_message.Message):
    __slots__ = ("game_loop", "disable_fog", "projectiles", "spatial_layers")
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    DISABLE_FOG_FIELD_NUMBER: _ClassVar[int]
    PROJECTILES_FIELD_NUMBER: _ClassVar[int]
    SPATIAL_LAYERS_FIELD_NUMBER: _ClassVar[int]
    game_loop: int
    disable_fog: bool
    projectiles: bool
    spatial_layers: bool
    def __init__(self, game_loop: _Optional[int] = ..., disable_fog: _Optional[bool] = ..., projectiles: _Optional[bool] = ..., spatial_layers: _Optional[bool] = ...) -> None: ...

class PlayerResult(_message.Message):
    __slots__ = ("player_id", "result")
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    RESULT_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    result: Result
    def __init__(self, player_id: _Optional[int] = ..., result: _Optional[_Union[Result, str]] = ...) -> None: ...

class Observation(_message.Message):
    __slots__ = ("game_loop", "player_common", "raw_data", "score", "ui", "abilities", "spatial")
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    PLAYER_COMMON_FIELD_NUMBER: _ClassVar[int]
    RAW_DATA_FIELD_NUMBER: _ClassVar[int]
    SCORE_FIELD_NUMBER: _ClassVar[int]
    UI_FIELD_NUMBER: _ClassVar[int]
    ABILITIES_FIELD_NUMBER: _ClassVar[int]
    SPATIAL_FIELD_NUMBER: _ClassVar[int]
    game_loop: int
    player_common: _raw_pb2.PlayerCommon
    raw_data: _raw_pb2.ObservationRaw
    score: Score
    ui: ObservationUI
    abilities: _containers.RepeatedCompositeFieldContainer[_raw_pb2.UnitAbility]
    spatial: _raw_pb2.SpatialObservation
    def __init__(self, game_loop: _Optional[int] = ..., player_common: _Optional[_Union[_raw_pb2.PlayerCommon, _Mapping]] = ..., raw_data: _Optional[_Union[_raw_pb2.ObservationRaw, _Mapping]] = ..., score: _Optional[_Union[Score, _Mapping]] = ..., ui: _Optional[_Union[ObservationUI, _Mapping]] = ..., abilities: _Optional[_Iterable[_Union[_raw_pb2.UnitAbility, _Mapping]]] = ..., spatial: _Optional[_Union[_raw_pb2.SpatialObservation, _Mapping]] = ...) -> None: ...

class ObservationUI(_message.Message):
    __slots__ = ("sidebar", "targeting", "selection")
    SIDEBAR_FIELD_NUMBER: _ClassVar[int]
    TARGETING_FIELD_NUMBER: _ClassVar[int]
    SELECTION_FIELD_NUMBER: _ClassVar[int]
    sidebar: SidebarPanel
    targeting: TargetingPanel
    selection: SelectionPanel
    def __init__(self, sidebar: _Optional[_Union[SidebarPanel, _Mapping]] = ..., targeting: _Optional[_Union[TargetingPanel, _Mapping]] = ..., selection: _Optional[_Union[SelectionPanel, _Mapping]] = ...) -> None: ...

class SelectionPanel(_message.Message):
    __slots__ = ("unit_tags",)
    UNIT_TAGS_FIELD_NUMBER: _ClassVar[int]
    unit_tags: _containers.RepeatedScalarFieldContainer[int]
    def __init__(self, unit_tags: _Optional[_Iterable[int]] = ...) -> None: ...

class TargetingPanel(_message.Message):
    __slots__ = ("placement_type", "super_weapon_type")
    PLACEMENT_TYPE_FIELD_NUMBER: _ClassVar[int]
    SUPER_WEAPON_TYPE_FIELD_NUMBER: _ClassVar[int]
    placement_type: str
    super_weapon_type: str
    def __init__(self, placement_type: _Optional[str] = ..., super_weapon_type: _Optional[str] = ...) -> None: ...

class SidebarPanel(_message.Message):
    __slots__ = ("active_tab", "scroll_row", "max_scroll_rows", "strips")
    ACTIVE_TAB_FIELD_NUMBER: _ClassVar[int]
    SCROLL_ROW_FIELD_NUMBER: _ClassVar[int]
    MAX_SCROLL_ROWS_FIELD_NUMBER: _ClassVar[int]
    STRIPS_FIELD_NUMBER: _ClassVar[int]
    active_tab: _raw_pb2.SidebarTab
    scroll_row: int
    max_scroll_rows: int
    strips: _containers.RepeatedCompositeFieldContainer[SidebarStrip]
    def __init__(self, active_tab: _Optional[_Union[_raw_pb2.SidebarTab, str]] = ..., scroll_row: _Optional[int] = ..., max_scroll_rows: _Optional[int] = ..., strips: _Optional[_Iterable[_Union[SidebarStrip, _Mapping]]] = ...) -> None: ...

class SidebarStrip(_message.Message):
    __slots__ = ("tab", "cameos")
    TAB_FIELD_NUMBER: _ClassVar[int]
    CAMEOS_FIELD_NUMBER: _ClassVar[int]
    tab: _raw_pb2.SidebarTab
    cameos: _containers.RepeatedCompositeFieldContainer[SidebarCameo]
    def __init__(self, tab: _Optional[_Union[_raw_pb2.SidebarTab, str]] = ..., cameos: _Optional[_Iterable[_Union[SidebarCameo, _Mapping]]] = ...) -> None: ...

class SidebarCameo(_message.Message):
    __slots__ = ("type", "superweapon", "enabled", "at_build_limit", "progress", "queued_count", "building", "held", "ready", "armed")
    TYPE_FIELD_NUMBER: _ClassVar[int]
    SUPERWEAPON_FIELD_NUMBER: _ClassVar[int]
    ENABLED_FIELD_NUMBER: _ClassVar[int]
    AT_BUILD_LIMIT_FIELD_NUMBER: _ClassVar[int]
    PROGRESS_FIELD_NUMBER: _ClassVar[int]
    QUEUED_COUNT_FIELD_NUMBER: _ClassVar[int]
    BUILDING_FIELD_NUMBER: _ClassVar[int]
    HELD_FIELD_NUMBER: _ClassVar[int]
    READY_FIELD_NUMBER: _ClassVar[int]
    ARMED_FIELD_NUMBER: _ClassVar[int]
    type: str
    superweapon: bool
    enabled: bool
    at_build_limit: bool
    progress: float
    queued_count: int
    building: bool
    held: bool
    ready: bool
    armed: bool
    def __init__(self, type: _Optional[str] = ..., superweapon: _Optional[bool] = ..., enabled: _Optional[bool] = ..., at_build_limit: _Optional[bool] = ..., progress: _Optional[float] = ..., queued_count: _Optional[int] = ..., building: _Optional[bool] = ..., held: _Optional[bool] = ..., ready: _Optional[bool] = ..., armed: _Optional[bool] = ...) -> None: ...

class Score(_message.Message):
    __slots__ = ("score_type", "score", "kills", "units_lost", "buildings_lost", "built", "credits", "spent_credits", "army_value", "structure_value", "killed_value_units", "killed_value_structures", "lost_value_units", "lost_value_structures", "damage_dealt", "damage_taken", "power_output", "power_drain", "low_power_frames", "idle_factory_frames", "idle_harvester_frames", "apm", "epm", "current_apm", "current_epm")
    SCORE_TYPE_FIELD_NUMBER: _ClassVar[int]
    SCORE_FIELD_NUMBER: _ClassVar[int]
    KILLS_FIELD_NUMBER: _ClassVar[int]
    UNITS_LOST_FIELD_NUMBER: _ClassVar[int]
    BUILDINGS_LOST_FIELD_NUMBER: _ClassVar[int]
    BUILT_FIELD_NUMBER: _ClassVar[int]
    CREDITS_FIELD_NUMBER: _ClassVar[int]
    SPENT_CREDITS_FIELD_NUMBER: _ClassVar[int]
    ARMY_VALUE_FIELD_NUMBER: _ClassVar[int]
    STRUCTURE_VALUE_FIELD_NUMBER: _ClassVar[int]
    KILLED_VALUE_UNITS_FIELD_NUMBER: _ClassVar[int]
    KILLED_VALUE_STRUCTURES_FIELD_NUMBER: _ClassVar[int]
    LOST_VALUE_UNITS_FIELD_NUMBER: _ClassVar[int]
    LOST_VALUE_STRUCTURES_FIELD_NUMBER: _ClassVar[int]
    DAMAGE_DEALT_FIELD_NUMBER: _ClassVar[int]
    DAMAGE_TAKEN_FIELD_NUMBER: _ClassVar[int]
    POWER_OUTPUT_FIELD_NUMBER: _ClassVar[int]
    POWER_DRAIN_FIELD_NUMBER: _ClassVar[int]
    LOW_POWER_FRAMES_FIELD_NUMBER: _ClassVar[int]
    IDLE_FACTORY_FRAMES_FIELD_NUMBER: _ClassVar[int]
    IDLE_HARVESTER_FRAMES_FIELD_NUMBER: _ClassVar[int]
    APM_FIELD_NUMBER: _ClassVar[int]
    EPM_FIELD_NUMBER: _ClassVar[int]
    CURRENT_APM_FIELD_NUMBER: _ClassVar[int]
    CURRENT_EPM_FIELD_NUMBER: _ClassVar[int]
    score_type: ScoreType
    score: int
    kills: int
    units_lost: int
    buildings_lost: int
    built: int
    credits: int
    spent_credits: int
    army_value: int
    structure_value: int
    killed_value_units: int
    killed_value_structures: int
    lost_value_units: int
    lost_value_structures: int
    damage_dealt: int
    damage_taken: int
    power_output: int
    power_drain: int
    low_power_frames: int
    idle_factory_frames: int
    idle_harvester_frames: int
    apm: float
    epm: float
    current_apm: float
    current_epm: float
    def __init__(self, score_type: _Optional[_Union[ScoreType, str]] = ..., score: _Optional[int] = ..., kills: _Optional[int] = ..., units_lost: _Optional[int] = ..., buildings_lost: _Optional[int] = ..., built: _Optional[int] = ..., credits: _Optional[int] = ..., spent_credits: _Optional[int] = ..., army_value: _Optional[int] = ..., structure_value: _Optional[int] = ..., killed_value_units: _Optional[int] = ..., killed_value_structures: _Optional[int] = ..., lost_value_units: _Optional[int] = ..., lost_value_structures: _Optional[int] = ..., damage_dealt: _Optional[int] = ..., damage_taken: _Optional[int] = ..., power_output: _Optional[int] = ..., power_drain: _Optional[int] = ..., low_power_frames: _Optional[int] = ..., idle_factory_frames: _Optional[int] = ..., idle_harvester_frames: _Optional[int] = ..., apm: _Optional[float] = ..., epm: _Optional[float] = ..., current_apm: _Optional[float] = ..., current_epm: _Optional[float] = ...) -> None: ...

class ResponseObservation(_message.Message):
    __slots__ = ("observation", "player_result", "end_reason", "actions", "action_errors", "report", "detached", "chat", "taunt")
    OBSERVATION_FIELD_NUMBER: _ClassVar[int]
    PLAYER_RESULT_FIELD_NUMBER: _ClassVar[int]
    END_REASON_FIELD_NUMBER: _ClassVar[int]
    ACTIONS_FIELD_NUMBER: _ClassVar[int]
    ACTION_ERRORS_FIELD_NUMBER: _ClassVar[int]
    REPORT_FIELD_NUMBER: _ClassVar[int]
    DETACHED_FIELD_NUMBER: _ClassVar[int]
    CHAT_FIELD_NUMBER: _ClassVar[int]
    TAUNT_FIELD_NUMBER: _ClassVar[int]
    observation: Observation
    player_result: _containers.RepeatedCompositeFieldContainer[PlayerResult]
    end_reason: EndReason
    actions: _containers.RepeatedCompositeFieldContainer[_raw_pb2.ExecutedAction]
    action_errors: _containers.RepeatedCompositeFieldContainer[_raw_pb2.ActionError]
    report: ReportRange
    detached: _containers.RepeatedCompositeFieldContainer[SeatDetached]
    chat: _containers.RepeatedCompositeFieldContainer[_raw_pb2.ChatMessage]
    taunt: _containers.RepeatedCompositeFieldContainer[TauntMessage]
    def __init__(self, observation: _Optional[_Union[Observation, _Mapping]] = ..., player_result: _Optional[_Iterable[_Union[PlayerResult, _Mapping]]] = ..., end_reason: _Optional[_Union[EndReason, str]] = ..., actions: _Optional[_Iterable[_Union[_raw_pb2.ExecutedAction, _Mapping]]] = ..., action_errors: _Optional[_Iterable[_Union[_raw_pb2.ActionError, _Mapping]]] = ..., report: _Optional[_Union[ReportRange, _Mapping]] = ..., detached: _Optional[_Iterable[_Union[SeatDetached, _Mapping]]] = ..., chat: _Optional[_Iterable[_Union[_raw_pb2.ChatMessage, _Mapping]]] = ..., taunt: _Optional[_Iterable[_Union[TauntMessage, _Mapping]]] = ...) -> None: ...

class TauntMessage(_message.Message):
    __slots__ = ("player_id", "number")
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    number: int
    def __init__(self, player_id: _Optional[int] = ..., number: _Optional[int] = ...) -> None: ...

class SeatDetached(_message.Message):
    __slots__ = ("player_id", "game_loop", "reason")
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    game_loop: int
    reason: str
    def __init__(self, player_id: _Optional[int] = ..., game_loop: _Optional[int] = ..., reason: _Optional[str] = ...) -> None: ...

class ReportRange(_message.Message):
    __slots__ = ("begin", "end", "history_lost")
    BEGIN_FIELD_NUMBER: _ClassVar[int]
    END_FIELD_NUMBER: _ClassVar[int]
    HISTORY_LOST_FIELD_NUMBER: _ClassVar[int]
    begin: int
    end: int
    history_lost: bool
    def __init__(self, begin: _Optional[int] = ..., end: _Optional[int] = ..., history_lost: _Optional[bool] = ...) -> None: ...

class RequestObsAction(_message.Message):
    __slots__ = ("actions",)
    ACTIONS_FIELD_NUMBER: _ClassVar[int]
    actions: _containers.RepeatedCompositeFieldContainer[ObsAction]
    def __init__(self, actions: _Optional[_Iterable[_Union[ObsAction, _Mapping]]] = ...) -> None: ...

class ObsAction(_message.Message):
    __slots__ = ("player_perspective", "camera_move", "camera_follow_player", "camera_follow_units")
    PLAYER_PERSPECTIVE_FIELD_NUMBER: _ClassVar[int]
    CAMERA_MOVE_FIELD_NUMBER: _ClassVar[int]
    CAMERA_FOLLOW_PLAYER_FIELD_NUMBER: _ClassVar[int]
    CAMERA_FOLLOW_UNITS_FIELD_NUMBER: _ClassVar[int]
    player_perspective: ActionObserverPlayerPerspective
    camera_move: ActionObserverCameraMove
    camera_follow_player: ActionObserverCameraFollowPlayer
    camera_follow_units: ActionObserverCameraFollowUnits
    def __init__(self, player_perspective: _Optional[_Union[ActionObserverPlayerPerspective, _Mapping]] = ..., camera_move: _Optional[_Union[ActionObserverCameraMove, _Mapping]] = ..., camera_follow_player: _Optional[_Union[ActionObserverCameraFollowPlayer, _Mapping]] = ..., camera_follow_units: _Optional[_Union[ActionObserverCameraFollowUnits, _Mapping]] = ...) -> None: ...

class ActionObserverPlayerPerspective(_message.Message):
    __slots__ = ("player_id", "everyone")
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    EVERYONE_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    everyone: bool
    def __init__(self, player_id: _Optional[int] = ..., everyone: _Optional[bool] = ...) -> None: ...

class ActionObserverCameraMove(_message.Message):
    __slots__ = ("pos",)
    POS_FIELD_NUMBER: _ClassVar[int]
    pos: _raw_pb2.Point
    def __init__(self, pos: _Optional[_Union[_raw_pb2.Point, _Mapping]] = ...) -> None: ...

class ActionObserverCameraFollowPlayer(_message.Message):
    __slots__ = ("player_id",)
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    def __init__(self, player_id: _Optional[int] = ...) -> None: ...

class ActionObserverCameraFollowUnits(_message.Message):
    __slots__ = ("unit_tags",)
    UNIT_TAGS_FIELD_NUMBER: _ClassVar[int]
    unit_tags: _containers.RepeatedScalarFieldContainer[int]
    def __init__(self, unit_tags: _Optional[_Iterable[int]] = ...) -> None: ...

class ResponseObsAction(_message.Message):
    __slots__ = ("result",)
    RESULT_FIELD_NUMBER: _ClassVar[int]
    result: _containers.RepeatedCompositeFieldContainer[ObsActionResult]
    def __init__(self, result: _Optional[_Iterable[_Union[ObsActionResult, _Mapping]]] = ...) -> None: ...

class ObsActionResult(_message.Message):
    __slots__ = ("code", "details")
    CODE_FIELD_NUMBER: _ClassVar[int]
    DETAILS_FIELD_NUMBER: _ClassVar[int]
    code: _raw_pb2.ActionResultCode
    details: str
    def __init__(self, code: _Optional[_Union[_raw_pb2.ActionResultCode, str]] = ..., details: _Optional[str] = ...) -> None: ...

class RequestAvailableMaps(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class MapEntry(_message.Message):
    __slots__ = ("file_name", "display_name", "start_positions", "min_players", "max_players", "game_modes", "official")
    FILE_NAME_FIELD_NUMBER: _ClassVar[int]
    DISPLAY_NAME_FIELD_NUMBER: _ClassVar[int]
    START_POSITIONS_FIELD_NUMBER: _ClassVar[int]
    MIN_PLAYERS_FIELD_NUMBER: _ClassVar[int]
    MAX_PLAYERS_FIELD_NUMBER: _ClassVar[int]
    GAME_MODES_FIELD_NUMBER: _ClassVar[int]
    OFFICIAL_FIELD_NUMBER: _ClassVar[int]
    file_name: str
    display_name: str
    start_positions: int
    min_players: int
    max_players: int
    game_modes: _containers.RepeatedScalarFieldContainer[str]
    official: bool
    def __init__(self, file_name: _Optional[str] = ..., display_name: _Optional[str] = ..., start_positions: _Optional[int] = ..., min_players: _Optional[int] = ..., max_players: _Optional[int] = ..., game_modes: _Optional[_Iterable[str]] = ..., official: _Optional[bool] = ...) -> None: ...

class ResponseAvailableMaps(_message.Message):
    __slots__ = ("maps",)
    MAPS_FIELD_NUMBER: _ClassVar[int]
    maps: _containers.RepeatedCompositeFieldContainer[MapEntry]
    def __init__(self, maps: _Optional[_Iterable[_Union[MapEntry, _Mapping]]] = ...) -> None: ...

class RequestSaveMap(_message.Message):
    __slots__ = ("map",)
    MAP_FIELD_NUMBER: _ClassVar[int]
    map: MapData
    def __init__(self, map: _Optional[_Union[MapData, _Mapping]] = ...) -> None: ...

class ResponseSaveMap(_message.Message):
    __slots__ = ("error", "error_details", "name")
    class Error(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ERROR_UNSPECIFIED: _ClassVar[ResponseSaveMap.Error]
        INVALID_MAP_NAME: _ClassVar[ResponseSaveMap.Error]
        INVALID_MAP_DATA: _ClassVar[ResponseSaveMap.Error]
        WRITE_FAILED: _ClassVar[ResponseSaveMap.Error]
    ERROR_UNSPECIFIED: ResponseSaveMap.Error
    INVALID_MAP_NAME: ResponseSaveMap.Error
    INVALID_MAP_DATA: ResponseSaveMap.Error
    WRITE_FAILED: ResponseSaveMap.Error
    ERROR_FIELD_NUMBER: _ClassVar[int]
    ERROR_DETAILS_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    error: ResponseSaveMap.Error
    error_details: str
    name: str
    def __init__(self, error: _Optional[_Union[ResponseSaveMap.Error, str]] = ..., error_details: _Optional[str] = ..., name: _Optional[str] = ...) -> None: ...

class RequestPing(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ResponsePing(_message.Message):
    __slots__ = ("build", "admin")
    BUILD_FIELD_NUMBER: _ClassVar[int]
    ADMIN_FIELD_NUMBER: _ClassVar[int]
    build: BuildInfo
    admin: bool
    def __init__(self, build: _Optional[_Union[BuildInfo, _Mapping]] = ..., admin: _Optional[bool] = ...) -> None: ...

class RequestQuickSave(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ResponseQuickSave(_message.Message):
    __slots__ = ("game_loop", "state_hash")
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    STATE_HASH_FIELD_NUMBER: _ClassVar[int]
    game_loop: int
    state_hash: int
    def __init__(self, game_loop: _Optional[int] = ..., state_hash: _Optional[int] = ...) -> None: ...

class RequestQuickLoad(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ResponseQuickLoad(_message.Message):
    __slots__ = ("game_loop", "state_hash")
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    STATE_HASH_FIELD_NUMBER: _ClassVar[int]
    game_loop: int
    state_hash: int
    def __init__(self, game_loop: _Optional[int] = ..., state_hash: _Optional[int] = ...) -> None: ...

class RequestDebug(_message.Message):
    __slots__ = ("debug",)
    DEBUG_FIELD_NUMBER: _ClassVar[int]
    debug: _containers.RepeatedCompositeFieldContainer[DebugCommand]
    def __init__(self, debug: _Optional[_Iterable[_Union[DebugCommand, _Mapping]]] = ...) -> None: ...

class DebugCommand(_message.Message):
    __slots__ = ("state_hash", "create_unit", "kill_unit", "set_unit_value", "add_credits", "tech_all", "instant_build", "end_game", "set_score", "test_process", "reveal_map", "trigger_action")
    STATE_HASH_FIELD_NUMBER: _ClassVar[int]
    CREATE_UNIT_FIELD_NUMBER: _ClassVar[int]
    KILL_UNIT_FIELD_NUMBER: _ClassVar[int]
    SET_UNIT_VALUE_FIELD_NUMBER: _ClassVar[int]
    ADD_CREDITS_FIELD_NUMBER: _ClassVar[int]
    TECH_ALL_FIELD_NUMBER: _ClassVar[int]
    INSTANT_BUILD_FIELD_NUMBER: _ClassVar[int]
    END_GAME_FIELD_NUMBER: _ClassVar[int]
    SET_SCORE_FIELD_NUMBER: _ClassVar[int]
    TEST_PROCESS_FIELD_NUMBER: _ClassVar[int]
    REVEAL_MAP_FIELD_NUMBER: _ClassVar[int]
    TRIGGER_ACTION_FIELD_NUMBER: _ClassVar[int]
    state_hash: DebugStateHash
    create_unit: DebugCreateUnit
    kill_unit: DebugKillUnit
    set_unit_value: DebugSetUnitValue
    add_credits: DebugAddCredits
    tech_all: DebugHouseSwitch
    instant_build: DebugHouseSwitch
    end_game: DebugEndGame
    set_score: DebugSetScore
    test_process: DebugTestProcess
    reveal_map: DebugRevealMap
    trigger_action: DebugTriggerAction
    def __init__(self, state_hash: _Optional[_Union[DebugStateHash, _Mapping]] = ..., create_unit: _Optional[_Union[DebugCreateUnit, _Mapping]] = ..., kill_unit: _Optional[_Union[DebugKillUnit, _Mapping]] = ..., set_unit_value: _Optional[_Union[DebugSetUnitValue, _Mapping]] = ..., add_credits: _Optional[_Union[DebugAddCredits, _Mapping]] = ..., tech_all: _Optional[_Union[DebugHouseSwitch, _Mapping]] = ..., instant_build: _Optional[_Union[DebugHouseSwitch, _Mapping]] = ..., end_game: _Optional[_Union[DebugEndGame, _Mapping]] = ..., set_score: _Optional[_Union[DebugSetScore, _Mapping]] = ..., test_process: _Optional[_Union[DebugTestProcess, _Mapping]] = ..., reveal_map: _Optional[_Union[DebugRevealMap, _Mapping]] = ..., trigger_action: _Optional[_Union[DebugTriggerAction, _Mapping]] = ...) -> None: ...

class DebugStateHash(_message.Message):
    __slots__ = ("owners",)
    OWNERS_FIELD_NUMBER: _ClassVar[int]
    owners: bool
    def __init__(self, owners: _Optional[bool] = ...) -> None: ...

class DebugCreateUnit(_message.Message):
    __slots__ = ("type", "player_id", "cell", "count")
    TYPE_FIELD_NUMBER: _ClassVar[int]
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    COUNT_FIELD_NUMBER: _ClassVar[int]
    type: str
    player_id: int
    cell: _raw_pb2.CellPoint
    count: int
    def __init__(self, type: _Optional[str] = ..., player_id: _Optional[int] = ..., cell: _Optional[_Union[_raw_pb2.CellPoint, _Mapping]] = ..., count: _Optional[int] = ...) -> None: ...

class DebugKillUnit(_message.Message):
    __slots__ = ("tags",)
    TAGS_FIELD_NUMBER: _ClassVar[int]
    tags: _containers.RepeatedScalarFieldContainer[int]
    def __init__(self, tags: _Optional[_Iterable[int]] = ...) -> None: ...

class DebugSetUnitValue(_message.Message):
    __slots__ = ("tag", "property", "value")
    class Property(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        PROPERTY_UNSPECIFIED: _ClassVar[DebugSetUnitValue.Property]
        PROPERTY_HEALTH: _ClassVar[DebugSetUnitValue.Property]
        PROPERTY_AMMO: _ClassVar[DebugSetUnitValue.Property]
        PROPERTY_RANK: _ClassVar[DebugSetUnitValue.Property]
        PROPERTY_OWNER: _ClassVar[DebugSetUnitValue.Property]
        PROPERTY_MISSION: _ClassVar[DebugSetUnitValue.Property]
    PROPERTY_UNSPECIFIED: DebugSetUnitValue.Property
    PROPERTY_HEALTH: DebugSetUnitValue.Property
    PROPERTY_AMMO: DebugSetUnitValue.Property
    PROPERTY_RANK: DebugSetUnitValue.Property
    PROPERTY_OWNER: DebugSetUnitValue.Property
    PROPERTY_MISSION: DebugSetUnitValue.Property
    TAG_FIELD_NUMBER: _ClassVar[int]
    PROPERTY_FIELD_NUMBER: _ClassVar[int]
    VALUE_FIELD_NUMBER: _ClassVar[int]
    tag: int
    property: DebugSetUnitValue.Property
    value: int
    def __init__(self, tag: _Optional[int] = ..., property: _Optional[_Union[DebugSetUnitValue.Property, str]] = ..., value: _Optional[int] = ...) -> None: ...

class DebugAddCredits(_message.Message):
    __slots__ = ("player_id", "amount")
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    AMOUNT_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    amount: int
    def __init__(self, player_id: _Optional[int] = ..., amount: _Optional[int] = ...) -> None: ...

class DebugHouseSwitch(_message.Message):
    __slots__ = ("player_id", "on")
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    ON_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    on: bool
    def __init__(self, player_id: _Optional[int] = ..., on: _Optional[bool] = ...) -> None: ...

class DebugEndGame(_message.Message):
    __slots__ = ("player_id", "result")
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    RESULT_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    result: Result
    def __init__(self, player_id: _Optional[int] = ..., result: _Optional[_Union[Result, str]] = ...) -> None: ...

class DebugSetScore(_message.Message):
    __slots__ = ("player_id", "value")
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    VALUE_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    value: int
    def __init__(self, player_id: _Optional[int] = ..., value: _Optional[int] = ...) -> None: ...

class DebugRevealMap(_message.Message):
    __slots__ = ("player_id",)
    PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    player_id: int
    def __init__(self, player_id: _Optional[int] = ...) -> None: ...

class DebugTriggerAction(_message.Message):
    __slots__ = ("kind", "target", "id", "arg", "arg2", "value", "value2", "cell", "house", "other")
    KIND_FIELD_NUMBER: _ClassVar[int]
    TARGET_FIELD_NUMBER: _ClassVar[int]
    ID_FIELD_NUMBER: _ClassVar[int]
    ARG_FIELD_NUMBER: _ClassVar[int]
    ARG2_FIELD_NUMBER: _ClassVar[int]
    VALUE_FIELD_NUMBER: _ClassVar[int]
    VALUE2_FIELD_NUMBER: _ClassVar[int]
    CELL_FIELD_NUMBER: _ClassVar[int]
    HOUSE_FIELD_NUMBER: _ClassVar[int]
    OTHER_FIELD_NUMBER: _ClassVar[int]
    kind: int
    target: int
    id: int
    arg: int
    arg2: int
    value: int
    value2: int
    cell: int
    house: int
    other: int
    def __init__(self, kind: _Optional[int] = ..., target: _Optional[int] = ..., id: _Optional[int] = ..., arg: _Optional[int] = ..., arg2: _Optional[int] = ..., value: _Optional[int] = ..., value2: _Optional[int] = ..., cell: _Optional[int] = ..., house: _Optional[int] = ..., other: _Optional[int] = ...) -> None: ...

class DebugTestProcess(_message.Message):
    __slots__ = ("test", "delay_ms")
    class Test(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        TEST_UNSPECIFIED: _ClassVar[DebugTestProcess.Test]
        TEST_HANG: _ClassVar[DebugTestProcess.Test]
        TEST_CRASH: _ClassVar[DebugTestProcess.Test]
        TEST_EXIT: _ClassVar[DebugTestProcess.Test]
    TEST_UNSPECIFIED: DebugTestProcess.Test
    TEST_HANG: DebugTestProcess.Test
    TEST_CRASH: DebugTestProcess.Test
    TEST_EXIT: DebugTestProcess.Test
    TEST_FIELD_NUMBER: _ClassVar[int]
    DELAY_MS_FIELD_NUMBER: _ClassVar[int]
    test: DebugTestProcess.Test
    delay_ms: int
    def __init__(self, test: _Optional[_Union[DebugTestProcess.Test, str]] = ..., delay_ms: _Optional[int] = ...) -> None: ...

class ResponseDebug(_message.Message):
    __slots__ = ("result",)
    RESULT_FIELD_NUMBER: _ClassVar[int]
    result: _containers.RepeatedCompositeFieldContainer[DebugResult]
    def __init__(self, result: _Optional[_Iterable[_Union[DebugResult, _Mapping]]] = ...) -> None: ...

class DebugResult(_message.Message):
    __slots__ = ("state_hash", "applied")
    STATE_HASH_FIELD_NUMBER: _ClassVar[int]
    APPLIED_FIELD_NUMBER: _ClassVar[int]
    state_hash: StateHash
    applied: DebugApplied
    def __init__(self, state_hash: _Optional[_Union[StateHash, _Mapping]] = ..., applied: _Optional[_Union[DebugApplied, _Mapping]] = ...) -> None: ...

class DebugApplied(_message.Message):
    __slots__ = ("created", "refused")
    CREATED_FIELD_NUMBER: _ClassVar[int]
    REFUSED_FIELD_NUMBER: _ClassVar[int]
    created: _containers.RepeatedScalarFieldContainer[int]
    refused: int
    def __init__(self, created: _Optional[_Iterable[int]] = ..., refused: _Optional[int] = ...) -> None: ...

class StateHash(_message.Message):
    __slots__ = ("game_loop", "hash", "owners")
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    HASH_FIELD_NUMBER: _ClassVar[int]
    OWNERS_FIELD_NUMBER: _ClassVar[int]
    game_loop: int
    hash: int
    owners: _containers.RepeatedCompositeFieldContainer[OwnerHash]
    def __init__(self, game_loop: _Optional[int] = ..., hash: _Optional[int] = ..., owners: _Optional[_Iterable[_Union[OwnerHash, _Mapping]]] = ...) -> None: ...

class OwnerHash(_message.Message):
    __slots__ = ("name", "hash")
    NAME_FIELD_NUMBER: _ClassVar[int]
    HASH_FIELD_NUMBER: _ClassVar[int]
    name: str
    hash: int
    def __init__(self, name: _Optional[str] = ..., hash: _Optional[int] = ...) -> None: ...

class RequestSaveReplay(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ResponseSaveReplay(_message.Message):
    __slots__ = ("error", "error_details", "data", "game_loop")
    class Error(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ERROR_UNSPECIFIED: _ClassVar[ResponseSaveReplay.Error]
        NOT_RECORDING: _ClassVar[ResponseSaveReplay.Error]
        NOT_PERMITTED: _ClassVar[ResponseSaveReplay.Error]
    ERROR_UNSPECIFIED: ResponseSaveReplay.Error
    NOT_RECORDING: ResponseSaveReplay.Error
    NOT_PERMITTED: ResponseSaveReplay.Error
    ERROR_FIELD_NUMBER: _ClassVar[int]
    ERROR_DETAILS_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    GAME_LOOP_FIELD_NUMBER: _ClassVar[int]
    error: ResponseSaveReplay.Error
    error_details: str
    data: bytes
    game_loop: int
    def __init__(self, error: _Optional[_Union[ResponseSaveReplay.Error, str]] = ..., error_details: _Optional[str] = ..., data: _Optional[bytes] = ..., game_loop: _Optional[int] = ...) -> None: ...

class ReplaySource(_message.Message):
    __slots__ = ("replay_path", "replay_data")
    REPLAY_PATH_FIELD_NUMBER: _ClassVar[int]
    REPLAY_DATA_FIELD_NUMBER: _ClassVar[int]
    replay_path: str
    replay_data: bytes
    def __init__(self, replay_path: _Optional[str] = ..., replay_data: _Optional[bytes] = ...) -> None: ...

class RequestReplayInfo(_message.Message):
    __slots__ = ("replay",)
    REPLAY_FIELD_NUMBER: _ClassVar[int]
    replay: ReplaySource
    def __init__(self, replay: _Optional[_Union[ReplaySource, _Mapping]] = ...) -> None: ...

class ResponseReplayInfo(_message.Message):
    __slots__ = ("error", "error_details", "map_name", "map_sha256", "topology", "game_mode", "random_seed", "players", "player_result", "game_loops", "game_seconds", "build", "build_matches", "rules_hash", "has_interface_track", "rules_digest")
    class Error(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ERROR_UNSPECIFIED: _ClassVar[ResponseReplayInfo.Error]
        MISSING_REPLAY: _ClassVar[ResponseReplayInfo.Error]
        INVALID_REPLAY_PATH: _ClassVar[ResponseReplayInfo.Error]
        INVALID_REPLAY_DATA: _ClassVar[ResponseReplayInfo.Error]
        NO_STARTUP: _ClassVar[ResponseReplayInfo.Error]
    ERROR_UNSPECIFIED: ResponseReplayInfo.Error
    MISSING_REPLAY: ResponseReplayInfo.Error
    INVALID_REPLAY_PATH: ResponseReplayInfo.Error
    INVALID_REPLAY_DATA: ResponseReplayInfo.Error
    NO_STARTUP: ResponseReplayInfo.Error
    ERROR_FIELD_NUMBER: _ClassVar[int]
    ERROR_DETAILS_FIELD_NUMBER: _ClassVar[int]
    MAP_NAME_FIELD_NUMBER: _ClassVar[int]
    MAP_SHA256_FIELD_NUMBER: _ClassVar[int]
    TOPOLOGY_FIELD_NUMBER: _ClassVar[int]
    GAME_MODE_FIELD_NUMBER: _ClassVar[int]
    RANDOM_SEED_FIELD_NUMBER: _ClassVar[int]
    PLAYERS_FIELD_NUMBER: _ClassVar[int]
    PLAYER_RESULT_FIELD_NUMBER: _ClassVar[int]
    GAME_LOOPS_FIELD_NUMBER: _ClassVar[int]
    GAME_SECONDS_FIELD_NUMBER: _ClassVar[int]
    BUILD_FIELD_NUMBER: _ClassVar[int]
    BUILD_MATCHES_FIELD_NUMBER: _ClassVar[int]
    RULES_HASH_FIELD_NUMBER: _ClassVar[int]
    HAS_INTERFACE_TRACK_FIELD_NUMBER: _ClassVar[int]
    RULES_DIGEST_FIELD_NUMBER: _ClassVar[int]
    error: ResponseReplayInfo.Error
    error_details: str
    map_name: str
    map_sha256: str
    topology: Topology
    game_mode: int
    random_seed: int
    players: _containers.RepeatedCompositeFieldContainer[ReplayPlayer]
    player_result: _containers.RepeatedCompositeFieldContainer[PlayerResult]
    game_loops: int
    game_seconds: float
    build: str
    build_matches: bool
    rules_hash: int
    has_interface_track: bool
    rules_digest: str
    def __init__(self, error: _Optional[_Union[ResponseReplayInfo.Error, str]] = ..., error_details: _Optional[str] = ..., map_name: _Optional[str] = ..., map_sha256: _Optional[str] = ..., topology: _Optional[_Union[Topology, str]] = ..., game_mode: _Optional[int] = ..., random_seed: _Optional[int] = ..., players: _Optional[_Iterable[_Union[ReplayPlayer, _Mapping]]] = ..., player_result: _Optional[_Iterable[_Union[PlayerResult, _Mapping]]] = ..., game_loops: _Optional[int] = ..., game_seconds: _Optional[float] = ..., build: _Optional[str] = ..., build_matches: _Optional[bool] = ..., rules_hash: _Optional[int] = ..., has_interface_track: _Optional[bool] = ..., rules_digest: _Optional[str] = ...) -> None: ...

class ReplayPlayer(_message.Message):
    __slots__ = ("type", "name", "country", "difficulty")
    TYPE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    COUNTRY_FIELD_NUMBER: _ClassVar[int]
    DIFFICULTY_FIELD_NUMBER: _ClassVar[int]
    type: PlayerType
    name: str
    country: int
    difficulty: Difficulty
    def __init__(self, type: _Optional[_Union[PlayerType, str]] = ..., name: _Optional[str] = ..., country: _Optional[int] = ..., difficulty: _Optional[_Union[Difficulty, str]] = ...) -> None: ...

class RequestStartReplay(_message.Message):
    __slots__ = ("replay", "map_data", "observed_player_id", "record_replay", "whole_map_view")
    REPLAY_FIELD_NUMBER: _ClassVar[int]
    MAP_DATA_FIELD_NUMBER: _ClassVar[int]
    OBSERVED_PLAYER_ID_FIELD_NUMBER: _ClassVar[int]
    RECORD_REPLAY_FIELD_NUMBER: _ClassVar[int]
    WHOLE_MAP_VIEW_FIELD_NUMBER: _ClassVar[int]
    replay: ReplaySource
    map_data: MapData
    observed_player_id: int
    record_replay: bool
    whole_map_view: bool
    def __init__(self, replay: _Optional[_Union[ReplaySource, _Mapping]] = ..., map_data: _Optional[_Union[MapData, _Mapping]] = ..., observed_player_id: _Optional[int] = ..., record_replay: _Optional[bool] = ..., whole_map_view: _Optional[bool] = ...) -> None: ...

class ResponseStartReplay(_message.Message):
    __slots__ = ("error", "error_details", "participant_player_ids", "game_loops")
    class Error(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ERROR_UNSPECIFIED: _ClassVar[ResponseStartReplay.Error]
        MISSING_REPLAY: _ClassVar[ResponseStartReplay.Error]
        INVALID_REPLAY_PATH: _ClassVar[ResponseStartReplay.Error]
        INVALID_REPLAY_DATA: _ClassVar[ResponseStartReplay.Error]
        NO_STARTUP: _ClassVar[ResponseStartReplay.Error]
        WRONG_BUILD: _ClassVar[ResponseStartReplay.Error]
        MAP_MISMATCH: _ClassVar[ResponseStartReplay.Error]
        INVALID_OBSERVED_PLAYER: _ClassVar[ResponseStartReplay.Error]
        LOAD_FAILED: _ClassVar[ResponseStartReplay.Error]
    ERROR_UNSPECIFIED: ResponseStartReplay.Error
    MISSING_REPLAY: ResponseStartReplay.Error
    INVALID_REPLAY_PATH: ResponseStartReplay.Error
    INVALID_REPLAY_DATA: ResponseStartReplay.Error
    NO_STARTUP: ResponseStartReplay.Error
    WRONG_BUILD: ResponseStartReplay.Error
    MAP_MISMATCH: ResponseStartReplay.Error
    INVALID_OBSERVED_PLAYER: ResponseStartReplay.Error
    LOAD_FAILED: ResponseStartReplay.Error
    ERROR_FIELD_NUMBER: _ClassVar[int]
    ERROR_DETAILS_FIELD_NUMBER: _ClassVar[int]
    PARTICIPANT_PLAYER_IDS_FIELD_NUMBER: _ClassVar[int]
    GAME_LOOPS_FIELD_NUMBER: _ClassVar[int]
    error: ResponseStartReplay.Error
    error_details: str
    participant_player_ids: _containers.RepeatedScalarFieldContainer[int]
    game_loops: int
    def __init__(self, error: _Optional[_Union[ResponseStartReplay.Error, str]] = ..., error_details: _Optional[str] = ..., participant_player_ids: _Optional[_Iterable[int]] = ..., game_loops: _Optional[int] = ...) -> None: ...
