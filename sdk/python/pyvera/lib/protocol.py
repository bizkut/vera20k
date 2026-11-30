"""One connection to the game: a Request out, its Response back.

The game answers the requests of a connection in order, so this class sends
one and reads one. It keeps the status the game last reported, which says
which requests are possible next.
"""
from __future__ import annotations

import itertools
import threading
from typing import Any

import websocket

from vera20k_api import api_pb2 as pb

Status = pb.Status


class ConnectionError(Exception):  # noqa: A001 - the name callers expect
    """The connection failed or closed: the game is gone or stopped serving."""


class ProtocolError(Exception):
    """The game refused a request as a whole, or its answer made no sense."""


class GameProtocol:
    """Sends requests to the game and reads their responses."""

    def __init__(self, sock: websocket.WebSocket) -> None:
        self._sock = sock
        self._status = pb.STATUS_LAUNCHED
        self._ids = itertools.count(1)
        # One exchange at a time: the answers come back in request order.
        self._lock = threading.Lock()

    @property
    def status(self) -> int:
        """The status the game last reported."""
        return self._status

    def close(self) -> None:
        with self._lock:
            if self._sock is not None:
                try:
                    self._sock.close()
                finally:
                    self._sock = None
                    self._status = pb.STATUS_QUIT

    def send(self, *, timeout: float | None = None, **kwargs: Any) -> Any:
        """Send one request kind and return its response message.

        `send(ping=pb.RequestPing())` returns a `ResponsePing`. Raises
        ProtocolError when the game refuses the request. `timeout` bounds the
        wait for the answer in seconds; the connection is closed when it
        runs out.
        """
        if len(kwargs) != 1:
            raise ValueError('send takes exactly one request kind')
        (name, value), = kwargs.items()
        request = pb.Request(**{name: value})
        response = self.send_request(request, timeout=timeout)
        if response.error:
            raise ProtocolError(f'{name} was refused: {"; ".join(response.error)}')
        if response.WhichOneof('response') != name:
            raise ProtocolError(
                f'{name} was answered with {response.WhichOneof("response")!r}')
        return getattr(response, name)

    def send_request(self, request: pb.Request, *, timeout: float | None = None) -> pb.Response:
        """Send a whole Request and return the whole Response, errors included.

        Any failure between sending and reading the answer closes the
        connection: an answer left unread would otherwise be taken for the
        next request's.
        """
        with self._lock:
            if self._sock is None:
                raise ConnectionError('the connection is closed')
            request.id = next(self._ids)
            try:
                self._sock.settimeout(timeout)
                self._sock.send_binary(request.SerializeToString())
                data = self._sock.recv()
                self._sock.settimeout(None)
                if not data:
                    raise ConnectionError('the game closed the connection')
                if isinstance(data, str):
                    raise ProtocolError('the game answered with text, not a Response')
                response = pb.Response.FromString(data)
                if response.id != request.id:
                    raise ProtocolError(
                        f'the game answered request {response.id}, not {request.id}')
            except BaseException as error:
                self._break()
                if isinstance(error, (websocket.WebSocketException, OSError)):
                    raise ConnectionError(
                        f'the connection to the game failed: {error}') from error
                raise
            if response.status != pb.STATUS_UNKNOWN:
                self._status = response.status
            return response

    def _break(self) -> None:
        """Drop a connection whose exchange went wrong (lock held)."""
        sock, self._sock = self._sock, None
        self._status = pb.STATUS_QUIT
        if sock is not None:
            try:
                sock.close()
            except Exception:  # noqa: BLE001 - it is being dropped anyway
                pass
