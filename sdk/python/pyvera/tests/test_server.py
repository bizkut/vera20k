"""The client against a real server that holds no game files."""
from __future__ import annotations

import pytest

from pyvera.lib import protocol, remote_controller
from vera20k_api import api_pb2 as pb


def test_only_the_administrator_may_end_the_server(empty_server):
    admin = empty_server.controller
    assert admin.ping().admin
    assert admin.ping().build.api_version == '0.24'
    assert admin.status == pb.STATUS_LAUNCHED

    with empty_server.connect() as seat:
        assert not seat.ping().admin
        with pytest.raises(protocol.ProtocolError, match='administrator'):
            seat._client.send(quit=pb.RequestQuit())  # the raw request, past the wrapper
    assert empty_server.running

    # The administrator's quit alone ends the process, with a clean exit.
    admin.quit()
    assert empty_server.wait(timeout=10) == 0


def test_a_failed_request_names_its_error(empty_server):
    admin = empty_server.controller
    # A setup with no map is read and refused with a typed error; the server
    # stays where it was.
    with pytest.raises(remote_controller.RequestError, match='MISSING_MAP') as raised:
        admin.create_game(pb.RequestCreateGame())
    assert raised.value.response.error == pb.ResponseCreateGame.MISSING_MAP
    assert admin.status == pb.STATUS_LAUNCHED
    # The client refuses what the status rules out before asking.
    with pytest.raises(protocol.ProtocolError, match='STATUS_IN_GAME'):
        admin.step()
    # A name with a folder is not a map file name.
    with pytest.raises(remote_controller.RequestError, match='INVALID_MAP_NAME'):
        admin.save_map('../escape.map', b'[Map]\n')
