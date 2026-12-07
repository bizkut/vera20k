"""The requests of the machine API as methods.

A RemoteController holds one connection. Each method sends one request and
returns its response; a request the game refuses raises ProtocolError, and
one it could not carry out raises RequestError with the error it named.
"""
from __future__ import annotations

import functools
import time
from concurrent.futures import ThreadPoolExecutor
from typing import Any, Callable, Iterable, Sequence

import websocket

from pyvera.lib import protocol
from vera20k_api import api_pb2 as pb
from vera20k_api import raw_pb2

Status = pb.Status
PATH = '/veraapi'

# The game's command table (RFC 0001 appendix 8.3), by the row names
# `raw.proto` gives. An order carries the number in
# `ActionRawOrder.command`.
RAW_COMMANDS: dict[str, int] = {
    'Move': 0,
    'MoveToObject': 1,
    'Stop': 2,
    'Attack': 3,
    'AttackMove': 4,
    'Guard': 5,
    'DeployMcv': 6,
    'UndeployBuilding': 7,
    'SetRally': 8,
    'QueueProduction': 9,
    'SuspendProduction': 10,
    'CancelProductionByType': 11,
    'PlaceReadyBuilding': 12,
    'SellBuilding': 13,
    'ToggleRepair': 14,
    'EjectBunker': 15,
    'UnloadPassengers': 16,
    'CaptureBuilding': 17,
    'PlantC4': 18,
    'LaunchSuperWeapon': 19,
    'ToggleInfantryDeploy': 20,
    'ForceAttackCell': 21,
    'SellWallAtCell': 22,
    'Scatter': 23,
    'TogglePrimaryFactory': 24,
    'Enter': 25,
    'Harvest': 26,
    'TakeProduct': 27,
    'SetOnline': 28,
    'ArchiveObject': 29,
    'CancelAllProduction': 30,
    'CycleProducer': 31,
}


def raw_order(command: str | int, *,
              cell: tuple[int, int] | raw_pb2.CellPoint | None = None,
              unit_tag: int | None = None, type: str | None = None,
              factory_kind: int | None = None,
              unit_tags: Iterable[int] = ()) -> raw_pb2.ActionRawOrder:
    """One `ActionRawOrder` for a command row, by name or number.

    `cell` and `unit_tag` are the row's target; `type` and `factory_kind`
    its value. A row takes at most one of each, and only the ones the
    table lists; the server checks the rest.
    """
    if isinstance(command, str):
        try:
            number = RAW_COMMANDS[command]
        except KeyError:
            raise ValueError(f'unknown command row {command!r}') from None
    else:
        number = command
        if number not in RAW_COMMANDS.values():
            raise ValueError(f'unknown command row {command!r}')
    if cell is not None and unit_tag is not None:
        raise ValueError('an order targets a cell or a unit, not both')
    if type is not None and factory_kind is not None:
        raise ValueError('an order takes a type or a factory kind, not both')
    order = raw_pb2.ActionRawOrder(command=number, unit_tags=list(unit_tags))
    if cell is not None:
        if isinstance(cell, raw_pb2.CellPoint):
            order.cell.CopyFrom(cell)
        else:
            order.cell.x, order.cell.y = cell
    elif unit_tag is not None:
        order.unit_tag = unit_tag
    if type is not None:
        order.type = type
    elif factory_kind is not None:
        order.factory_kind = factory_kind
    return order


def _click(message: Any, unit_tags: Iterable[int], *,
           cell: tuple[int, int] | raw_pb2.CellPoint | None,
           unit_tag: int | None,
           fallback_cell: tuple[int, int] | raw_pb2.CellPoint | None,
           ctrl: bool, shift: bool, alt: bool) -> Any:
    if (cell is None) == (unit_tag is None):
        raise ValueError('a click requires exactly one cell or unit tag')
    if fallback_cell is not None and unit_tag is None:
        raise ValueError('a fallback cell requires a unit target')
    message.unit_tags.extend(unit_tags)
    if cell is not None:
        if isinstance(cell, raw_pb2.CellPoint):
            message.cell.CopyFrom(cell)
        else:
            message.cell.x, message.cell.y = cell
    else:
        message.unit_tag = unit_tag
    if fallback_cell is not None:
        if isinstance(fallback_cell, raw_pb2.CellPoint):
            message.fallback_cell.CopyFrom(fallback_cell)
        else:
            message.fallback_cell.x, message.fallback_cell.y = fallback_cell
    message.modifiers.CopyFrom(raw_pb2.CursorModifiers(ctrl=ctrl, shift=shift, alt=alt))
    return message


def smart_action(unit_tags: Iterable[int], *,
                 cell: tuple[int, int] | raw_pb2.CellPoint | None = None,
                 unit_tag: int | None = None,
                 fallback_cell: tuple[int, int] | raw_pb2.CellPoint | None = None,
                 ctrl: bool = False, shift: bool = False,
                 alt: bool = False) -> raw_pb2.ActionSmart:
    """Build a context click for `RemoteController.actions`."""
    return _click(raw_pb2.ActionSmart(), unit_tags, cell=cell, unit_tag=unit_tag,
                  fallback_cell=fallback_cell, ctrl=ctrl, shift=shift, alt=alt)


def selection_action(kind: int, *, unit_tags: Iterable[int] = (),
                     additive: bool = False,
                     group: int = 0) -> raw_pb2.ActionSelection:
    """Build a seat-interface selection action for `RemoteController.actions`.

    `kind` is `raw_pb2.ActionSelection.KIND_*`; only `KIND_TAGS` reads
    `unit_tags`, `additive` is Shift, and the `KIND_GROUP_*` kinds read the
    control-group slot `group` (0..9)."""
    return raw_pb2.ActionSelection(
        kind=kind, unit_tags=list(unit_tags), additive=additive, group=group)


def control_group_action(kind: int, group: int) -> raw_pb2.ActionSelection:
    """Build a control-group action for `RemoteController.actions`.

    `kind` is one of `KIND_GROUP_ASSIGN` (Ctrl+digit), `KIND_GROUP_ADD`,
    `KIND_GROUP_RECALL` (bare digit) or `KIND_GROUP_RECALL_ADDITIVE`
    (Shift+digit); `group` is the slot 0..9."""
    return raw_pb2.ActionSelection(kind=kind, group=group)


def cursor_query(unit_tags: Iterable[int], *,
                 cell: tuple[int, int] | raw_pb2.CellPoint | None = None,
                 unit_tag: int | None = None,
                 fallback_cell: tuple[int, int] | raw_pb2.CellPoint | None = None,
                 ctrl: bool = False, shift: bool = False,
                 alt: bool = False) -> raw_pb2.Query:
    """Build the read-only query for the same click as `smart_action`."""
    click = _click(raw_pb2.QueryCursorAction(), unit_tags, cell=cell,
                   unit_tag=unit_tag, fallback_cell=fallback_cell,
                   ctrl=ctrl, shift=shift, alt=alt)
    return raw_pb2.Query(cursor_action=click)


class ConnectError(Exception):
    """No connection to the game could be made."""


class RequestError(Exception):
    """The game read a request and could not carry it out."""

    def __init__(self, description: str, response: Any) -> None:
        super().__init__(description)
        self.response = response


def _check_error(response: Any, kind: str) -> Any:
    """Raise RequestError when `response.error` names an error."""
    if response.error:
        name = type(response).Error.Name(response.error)
        details = getattr(response, 'error_details', '')
        raise RequestError(f'{kind} failed: {name}: {details}', response)
    return response


def valid_status(*allowed: int) -> Callable:
    """Refuse a call the game's last reported status rules out."""
    def decorator(method: Callable) -> Callable:
        @functools.wraps(method)
        def checked(self: 'RemoteController', *args: Any, **kwargs: Any) -> Any:
            if self.status not in allowed:
                # Another connection may have moved the match on since this
                # one last heard: ask before refusing.
                self.ping()
            if self.status not in allowed:
                wanted = ', '.join(pb.Status.Name(status) for status in allowed)
                raise protocol.ProtocolError(
                    f'{method.__name__} needs status {wanted}; '
                    f'the game is in {pb.Status.Name(self.status)}')
            return method(self, *args, **kwargs)
        return checked
    return decorator


class RemoteController:
    """One connection to a game server."""

    def __init__(self, host: str, port: int, *, admin_token: str | None = None,
                 timeout_seconds: float = 30.0) -> None:
        """Connect, retrying until `timeout_seconds` while the server starts.

        `admin_token` makes this the administrator's connection, which may
        create, restart and end matches and shut the server down.
        """
        self._host = host
        self._port = port
        self._admin = admin_token is not None
        sock = self._connect(host, port, admin_token, timeout_seconds)
        self._client = protocol.GameProtocol(sock)
        self.ping()

    @staticmethod
    def _connect(host: str, port: int, admin_token: str | None,
                 timeout_seconds: float) -> websocket.WebSocket:
        url = f'ws://{host}:{port}{PATH}'
        headers = [f'Authorization: Bearer {admin_token}'] if admin_token else []
        deadline = time.monotonic() + timeout_seconds
        last_error: Exception | None = None
        while True:
            try:
                # No Origin: the server refuses a handshake that carries one.
                return websocket.create_connection(
                    url, timeout=None, header=headers, suppress_origin=True,
                    # A match load can take longer than any fixed wait.
                    sockopt=(), enable_multithread=False)
            except websocket.WebSocketBadStatusException as error:
                # The server is up and said no: retrying cannot help.
                raise ConnectError(f'{url} refused the connection: {error}') from error
            except (OSError, websocket.WebSocketException) as error:
                last_error = error
            if time.monotonic() >= deadline:
                raise ConnectError(
                    f'no game server answered at {url} within {timeout_seconds:g} s: '
                    f'{last_error}')
            time.sleep(0.1)

    @property
    def status(self) -> int:
        return self._client.status

    @property
    def admin(self) -> bool:
        return self._admin

    def close(self) -> None:
        self._client.close()

    def __enter__(self) -> 'RemoteController':
        return self

    def __exit__(self, *unused: Any) -> None:
        self.close()

    # --- any time ----------------------------------------------------------

    def ping(self) -> pb.ResponsePing:
        return self._client.send(ping=pb.RequestPing())

    def available_maps(self) -> pb.ResponseAvailableMaps:
        return self._client.send(available_maps=pb.RequestAvailableMaps())

    def save_map(self, name: str, data: bytes) -> pb.ResponseSaveMap:
        """Store a map file in the server's map folder."""
        request = pb.RequestSaveMap(map=pb.MapData(name=name, data=data))
        return _check_error(self._client.send(save_map=request), 'save_map')

    # --- match setup -------------------------------------------------------

    @valid_status(pb.STATUS_LAUNCHED, pb.STATUS_ENDED)
    def create_game(self, request: pb.RequestCreateGame) -> pb.ResponseCreateGame:
        return _check_error(self._client.send(create_game=request), 'create_game')

    @valid_status(pb.STATUS_INIT_GAME, pb.STATUS_IN_GAME, pb.STATUS_ENDED)
    def join_game(self, seat_token: str, *,
                  interface: pb.InterfaceOptions | None = None
                  ) -> pb.ResponseJoinGame:
        """Join a seat, or with `ResponseCreateGame.observer_token` as an
        observer, which owns no house and never votes. `interface` carries the
        seat's interface options (`raw_affects_selection`)."""
        request = pb.RequestJoinGame(seat_token=seat_token)
        if interface is not None:
            request.interface.CopyFrom(interface)
        return _check_error(self._client.send(join_game=request), 'join_game')

    @valid_status(pb.STATUS_INIT_GAME, pb.STATUS_IN_GAME, pb.STATUS_ENDED)
    def join_observer(self, observer_token: str) -> pb.ResponseJoinGame:
        """Join the match as an observer with its observer token."""
        answer = self.join_game(observer_token)
        if not answer.observer:
            raise ValueError('the token did not join this connection as an observer')
        return answer

    @valid_status(pb.STATUS_IN_GAME, pb.STATUS_ENDED)
    def restart(self, random_seed: int | None = None) -> pb.ResponseRestartGame:
        """Play the same setup again; with no seed, the same match again."""
        request = pb.RequestRestartGame()
        if random_seed is not None:
            request.random_seed = random_seed
        return _check_error(self._client.send(restart_game=request), 'restart_game')

    @valid_status(pb.STATUS_INIT_GAME, pb.STATUS_IN_GAME, pb.STATUS_IN_REPLAY,
                  pb.STATUS_ENDED)
    def leave(self) -> pb.ResponseLeaveGame:
        return self._client.send(leave_game=pb.RequestLeaveGame())

    def quit(self, timeout_seconds: float | None = None) -> None:
        """Shut the server down and close this connection. `timeout_seconds`
        bounds the wait for the server's answer."""
        try:
            self._client.send(quit=pb.RequestQuit(), timeout=timeout_seconds)
        except protocol.ConnectionError:
            pass  # The server may close before its answer arrives.
        finally:
            self.close()

    # --- during a match ----------------------------------------------------

    @valid_status(pb.STATUS_INIT_GAME, pb.STATUS_IN_GAME, pb.STATUS_IN_REPLAY,
                  pb.STATUS_ENDED)
    def game_info(self) -> pb.ResponseGameInfo:
        return self._client.send(game_info=pb.RequestGameInfo())

    @valid_status(pb.STATUS_IN_GAME, pb.STATUS_IN_REPLAY, pb.STATUS_ENDED)
    def observe(self, target_game_loop: int | None = None,
                disable_fog: bool = False,
                projectiles: bool = False,
                spatial_layers: bool = False) -> pb.ResponseObservation:
        """Read the match. In a realtime match `target_game_loop` waits for
        that frame. `disable_fog` asks for the spectator's whole map, in a
        match created with `allow_whole_map_view`; `projectiles` also lists
        the projectiles in sight; `spatial_layers` the seat's screen feature
        layers. The seat's own observations carry its reports since the
        previous one (`report` numbers them)."""
        request = pb.RequestObservation()
        if target_game_loop is not None:
            request.game_loop = target_game_loop
        request.disable_fog = disable_fog
        request.projectiles = projectiles
        request.spatial_layers = spatial_layers
        return self._client.send(observation=request)

    @valid_status(pb.STATUS_IN_GAME, pb.STATUS_IN_REPLAY)
    def step(self, count: int = 1) -> pb.ResponseStep:
        """Advance a stepped match, or a replay, by `count` frames, or fewer
        if it ends."""
        return self._client.send(step=pb.RequestStep(count=count))

    @valid_status(pb.STATUS_IN_GAME)
    def actions(self, actions: list[raw_pb2.Action]) -> raw_pb2.ResponseAction:
        """Stage a batch of actions; the seat's next `step` seals it.

        Each action answers at issue time by its `action_id`; what executes
        or is refused appears in a later observation's `actions` and
        `action_errors`."""
        request = raw_pb2.RequestAction(actions=list(actions))
        return self._client.send(action=request)

    def act(self, orders: raw_pb2.ActionRawOrder | Iterable[raw_pb2.ActionRawOrder], *,
            first_action_id: int = 0) -> raw_pb2.ResponseAction:
        """Stage a batch of command rows, numbering them from
        `first_action_id`."""
        if isinstance(orders, raw_pb2.ActionRawOrder):
            orders = [orders]
        actions = [raw_pb2.Action(action_id=first_action_id + index, order=order)
                   for index, order in enumerate(orders)]
        return self.actions(actions)

    def smart(self, click: raw_pb2.ActionSmart, *,
              action_id: int = 0) -> raw_pb2.ResponseAction:
        """Stage a context click with its client-chosen action id."""
        return self.actions([raw_pb2.Action(action_id=action_id, smart=click)])

    def select(self, selection: raw_pb2.ActionSelection, *,
               action_id: int = 0) -> raw_pb2.ResponseAction:
        """Stage a seat-interface selection action."""
        return self.actions([
            raw_pb2.Action(action_id=action_id, selection=selection)])

    def chat(self, message: str, *, scope: int = raw_pb2.CHAT_SCOPE_EVERYONE,
             player_id: int | None = None,
             action_id: int = 0) -> raw_pb2.ResponseAction:
        """Send a chat message as this seat. `scope` is `everyone`, `allies`
        or one player (`player_id`). Chat is delivered by the API, never
        enters the match, and is not recorded in a replay."""
        chat = raw_pb2.ActionChat(message=message, scope=scope)
        if player_id is not None:
            chat.player_id = player_id
        return self.actions([raw_pb2.Action(action_id=action_id, chat=chat)])

    @valid_status(pb.STATUS_IN_GAME, pb.STATUS_IN_REPLAY)
    def obs_action(self, actions: Iterable[pb.ObsAction]) -> pb.ResponseObsAction:
        """An observer's perspective and camera (RFC 0002 section 19). Each
        action answers in order; a refused one names why and changes
        nothing."""
        request = pb.RequestObsAction(actions=list(actions))
        return self._client.send(obs_action=request)

    @valid_status(pb.STATUS_INIT_GAME, pb.STATUS_IN_GAME, pb.STATUS_IN_REPLAY,
                  pb.STATUS_ENDED)
    def data(self, *, unit_types: bool = True, weapons: bool = False,
             warheads: bool = False, superweapons: bool = False,
             names: bool = False, abilities: bool = False) -> raw_pb2.ResponseData:
        """The match's rules as static tables (RFC 0002 section 14)."""
        request = raw_pb2.RequestData(
            unit_types=unit_types, weapons=weapons, warheads=warheads,
            superweapons=superweapons, names=names, abilities=abilities)
        return self._client.send(data=request)

    @valid_status(pb.STATUS_IN_GAME, pb.STATUS_IN_REPLAY, pb.STATUS_ENDED)
    def query(self, queries: raw_pb2.Query | Iterable[raw_pb2.Query]) -> raw_pb2.ResponseQuery:
        """Ask read-only questions; answers come in request order."""
        if isinstance(queries, raw_pb2.Query):
            queries = [queries]
        request = raw_pb2.RequestQuery(queries=list(queries))
        return self._client.send(query=request)

    @valid_status(pb.STATUS_IN_GAME, pb.STATUS_ENDED)
    def quick_save(self) -> pb.ResponseQuickSave:
        """Keep the match as it stands in the server's memory (administrator,
        stepped match, no action staged)."""
        return self._client.send(quick_save=pb.RequestQuickSave())

    @valid_status(pb.STATUS_IN_GAME, pb.STATUS_ENDED)
    def quick_load(self) -> pb.ResponseQuickLoad:
        """Return to the quick save; the seat observes before it acts."""
        return self._client.send(quick_load=pb.RequestQuickLoad())

    # --- replays (RFC 0002 section 17) ---------------------------------------

    @valid_status(pb.STATUS_IN_GAME, pb.STATUS_IN_REPLAY, pb.STATUS_ENDED)
    def save_replay(self) -> bytes:
        """The match's replay so far (the administrator any time, a seat once
        the match has ended), as the game's replay file."""
        return _check_error(self._client.send(save_replay=pb.RequestSaveReplay()),
                            'save_replay').data

    def replay_info(self, replay: bytes | str) -> pb.ResponseReplayInfo:
        """What a replay holds: its bytes, or a path on the server's disk
        (administrator)."""
        return _check_error(
            self._client.send(replay_info=pb.RequestReplayInfo(replay=_replay_source(replay))),
            'replay_info')

    @valid_status(pb.STATUS_LAUNCHED, pb.STATUS_ENDED)
    def start_replay(self, replay: bytes | str, *, observed_player_id: int | None = None,
                     map_data: pb.MapData | None = None, record_replay: bool = False,
                     whole_map_view: bool = False) -> pb.ResponseStartReplay:
        """Play a replay (administrator): `step` runs its recorded frames and
        observations take `observed_player_id`'s view, or the whole map's
        when it is None; their `actions` are the house's labels."""
        request = pb.RequestStartReplay(replay=_replay_source(replay),
                                        record_replay=record_replay,
                                        whole_map_view=whole_map_view)
        if observed_player_id is not None:
            request.observed_player_id = observed_player_id
        if map_data is not None:
            request.map_data.CopyFrom(map_data)
        return _check_error(self._client.send(start_replay=request), 'start_replay')

    def debug(self, commands: Iterable[pb.DebugCommand]) -> pb.ResponseDebug:
        return self._client.send(debug=pb.RequestDebug(debug=list(commands)))

    def state_hash(self, owners: bool = False) -> pb.StateHash:
        """The whole match state's hash (administrator, `allow_debug` matches)."""
        command = pb.DebugCommand(state_hash=pb.DebugStateHash(owners=owners))
        return self.debug([command]).result[0].state_hash


def observer_perspective(player_id: int | None = None) -> pb.ObsAction:
    """Watch one human player's view, or the whole map when `player_id` is
    None (which needs `allow_whole_map_view`)."""
    if player_id is None:
        return pb.ObsAction(player_perspective=pb.ActionObserverPlayerPerspective(
            everyone=True))
    return pb.ObsAction(player_perspective=pb.ActionObserverPlayerPerspective(
        player_id=player_id))


def observer_camera_move(x: int, y: int, z: int = 0) -> pb.ObsAction:
    """Move the observer's camera; a camera move ends a follow."""
    return pb.ObsAction(camera_move=pb.ActionObserverCameraMove(
        pos=raw_pb2.Point(x=x, y=y, z=z)))


def observer_follow_player(player_id: int) -> pb.ObsAction:
    """Follow one human player's units."""
    return pb.ObsAction(camera_follow_player=pb.ActionObserverCameraFollowPlayer(
        player_id=player_id))


def observer_follow_units(tags: Iterable[int]) -> pb.ObsAction:
    """Follow units in sight now; a followed unit that dies or leaves sight
    ends the follow."""
    return pb.ObsAction(camera_follow_units=pb.ActionObserverCameraFollowUnits(
        unit_tags=list(tags)))


def join_seats(controllers: Sequence['RemoteController'],
               seat_tokens: Sequence[str]) -> list[pb.ResponseJoinGame]:
    """Join one seat on each controller at once.

    A lockstep match starts when every participant has joined, and a join
    before that waits for the last one: each seat needs its own connection,
    so the joins run in parallel. Returns the answers in token order.
    """
    if len(controllers) != len(seat_tokens):
        raise ValueError('one controller for each seat token')
    with ThreadPoolExecutor(max_workers=len(controllers)) as pool:
        futures = [pool.submit(controller.join_game, token)
                   for controller, token in zip(controllers, seat_tokens)]
        return [future.result() for future in futures]


def _replay_source(replay: bytes | str) -> pb.ReplaySource:
    if isinstance(replay, bytes):
        return pb.ReplaySource(replay_data=replay)
    return pb.ReplaySource(replay_path=replay)


def player_setup(kind: int, *, name: str = '', country: int | None = None,
                 color: int | None = None, start_position: int | None = None,
                 team: int | None = None,
                 difficulty: int = pb.DIFFICULTY_UNSPECIFIED) -> pb.PlayerSetup:
    """One setup row; what is left out is the setup screen's Random/Auto/none."""
    row = pb.PlayerSetup(type=kind, name=name, difficulty=difficulty)
    for field, value in (('country', country), ('color', color),
                         ('start_position', start_position), ('team', team)):
        if value is not None:
            setattr(row, field, value)
    return row


def create_request(map_name: str, players: Sequence[pb.PlayerSetup], *,
                   random_seed: int | None = None, realtime: bool = False,
                   max_game_loops: int = 0, allow_debug: bool = False,
                   allow_whole_map_view: bool = False,
                   action_delay_frames: int = 0,
                   game_mode: int | None = None,
                   options: pb.GameOptions | None = None,
                   topology: int = pb.TOPOLOGY_UNSPECIFIED,
                   seat_timeout_ms: int | None = None,
                   lockstep_max_ahead: int | None = None,
                   lockstep_send_rate: int | None = None) -> pb.RequestCreateGame:
    """A `create_game` request for a map the game finds by file name.

    `topology` chooses the rules: left out, one participant runs the Skirmish
    rules and several run the lockstep network rules. `seat_timeout_ms` and
    the lockstep timing apply only to a lockstep match; `action_delay_frames`
    is its MaxAhead when it is given.
    """
    request = pb.RequestCreateGame(
        installed_map=map_name, player_setup=list(players), realtime=realtime,
        max_game_loops=max_game_loops, allow_debug=allow_debug,
        allow_whole_map_view=allow_whole_map_view,
        action_delay_frames=action_delay_frames, topology=topology)
    if random_seed is not None:
        request.random_seed = random_seed
    if game_mode is not None:
        request.game_mode = game_mode
    if options is not None:
        request.options.CopyFrom(options)
    if seat_timeout_ms is not None:
        request.seat_timeout_ms = seat_timeout_ms
    if lockstep_max_ahead is not None:
        request.lockstep_timing.max_ahead_frames = lockstep_max_ahead
    if lockstep_send_rate is not None:
        request.lockstep_timing.send_rate = lockstep_send_rate
    return request
