"""The requests of the machine API as methods.

A RemoteController holds one connection. Each method sends one request and
returns its response; a request the game refuses raises ProtocolError, and
one it could not carry out raises RequestError with the error it named.
"""
from __future__ import annotations

import functools
import time
from typing import Any, Callable, Iterable, Sequence

import websocket

from pyvera.lib import protocol
from vera20k_api import api_pb2 as pb

Status = pb.Status
PATH = '/veraapi'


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
    def join_game(self, seat_token: str) -> pb.ResponseJoinGame:
        request = pb.RequestJoinGame(seat_token=seat_token)
        return _check_error(self._client.send(join_game=request), 'join_game')

    @valid_status(pb.STATUS_IN_GAME, pb.STATUS_ENDED)
    def restart(self, random_seed: int | None = None) -> pb.ResponseRestartGame:
        """Play the same setup again; with no seed, the same match again."""
        request = pb.RequestRestartGame()
        if random_seed is not None:
            request.random_seed = random_seed
        return _check_error(self._client.send(restart_game=request), 'restart_game')

    @valid_status(pb.STATUS_INIT_GAME, pb.STATUS_IN_GAME, pb.STATUS_ENDED)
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

    @valid_status(pb.STATUS_INIT_GAME, pb.STATUS_IN_GAME, pb.STATUS_ENDED)
    def game_info(self) -> pb.ResponseGameInfo:
        return self._client.send(game_info=pb.RequestGameInfo())

    @valid_status(pb.STATUS_IN_GAME, pb.STATUS_ENDED)
    def observe(self, target_game_loop: int | None = None) -> pb.ResponseObservation:
        """Read the match. In a realtime match `target_game_loop` waits for
        that frame."""
        request = pb.RequestObservation()
        if target_game_loop is not None:
            request.game_loop = target_game_loop
        return self._client.send(observation=request)

    @valid_status(pb.STATUS_IN_GAME)
    def step(self, count: int = 1) -> pb.ResponseStep:
        """Advance a stepped match by `count` frames, or fewer if it ends."""
        return self._client.send(step=pb.RequestStep(count=count))

    def debug(self, commands: Iterable[pb.DebugCommand]) -> pb.ResponseDebug:
        return self._client.send(debug=pb.RequestDebug(debug=list(commands)))

    def state_hash(self, owners: bool = False) -> pb.StateHash:
        """The whole match state's hash (administrator, `allow_debug` matches)."""
        command = pb.DebugCommand(state_hash=pb.DebugStateHash(owners=owners))
        return self.debug([command]).result[0].state_hash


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
                   game_mode: int | None = None,
                   options: pb.GameOptions | None = None) -> pb.RequestCreateGame:
    """A `create_game` request for a map the game finds by file name."""
    request = pb.RequestCreateGame(
        installed_map=map_name, player_setup=list(players), realtime=realtime,
        max_game_loops=max_game_loops, allow_debug=allow_debug)
    if random_seed is not None:
        request.random_seed = random_seed
    if game_mode is not None:
        request.game_mode = game_mode
    if options is not None:
        request.options.CopyFrom(options)
    return request
