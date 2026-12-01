"""An observer of a lockstep match, and chat between its connections
(RFC 0002 section 19)."""
from __future__ import annotations

import pytest

from pyvera.lib import protocol, remote_controller
from vera20k_api import api_pb2 as pb
from vera20k_api import raw_pb2


def _owned(observation, player_id: int) -> set[int]:
    """The tags of `player_id`'s units an observation lists."""
    units = observation.observation.raw_data.units
    return {unit.tag for unit in units if unit.owner == player_id}


def test_an_observer_watches_and_chat_reaches_its_scope(retail_server):
    admin = retail_server.controller
    created = admin.create_game(remote_controller.create_request(
        'XMP29U2.MAP',
        [remote_controller.player_setup(pb.PLAYER_TYPE_PARTICIPANT, name='Host'),
         remote_controller.player_setup(pb.PLAYER_TYPE_PARTICIPANT, name='Guest')],
        random_seed=41, topology=pb.TOPOLOGY_LOCKSTEP))
    assert created.observer_token
    first = retail_server.connect()
    second = retail_server.connect()
    observer = retail_server.connect()
    try:
        joined = remote_controller.join_seats([first, second], created.seat_tokens)
        host_id, guest_id = [answer.player_id for answer in joined]
        answer = observer.join_observer(created.observer_token)
        assert answer.observer and answer.player_id == 0

        # Chat to everyone reaches the other seat and the observer.
        first.chat('hello everyone', action_id=1)
        assert second.observe().chat[0].message == 'hello everyone'
        chat = observer.observe().chat
        assert chat and chat[0].from_player_id == host_id
        assert chat[0].scope == raw_pb2.CHAT_SCOPE_EVERYONE

        # The observer may read one player's view, and switching changes it.
        moved = observer.obs_action([remote_controller.observer_perspective(host_id)])
        assert moved.result[0].code == raw_pb2.ACTION_RESULT_SUCCESS
        seen = observer.observe()
        own = first.observe()
        assert _owned(seen, host_id) == _owned(own, host_id)
        assert not _owned(seen, guest_id)
        moved = observer.obs_action([remote_controller.observer_perspective(guest_id)])
        assert moved.result[0].code == raw_pb2.ACTION_RESULT_SUCCESS
        seen = observer.observe()
        own = second.observe()
        assert _owned(seen, guest_id) == _owned(own, guest_id)
        assert not _owned(seen, host_id)

        # A match that does not allow the whole-map view refuses it rather
        # than showing it.
        moved = observer.obs_action([remote_controller.observer_perspective()])
        assert moved.result[0].code == raw_pb2.ACTION_RESULT_NOT_PERMITTED
        with pytest.raises(protocol.ProtocolError, match='allow_whole_map_view'):
            observer.observe(disable_fog=True)

        # An observer neither acts nor votes.
        with pytest.raises(protocol.ProtocolError, match='seat'):
            observer.chat('not a seat')
        with pytest.raises(protocol.ProtocolError, match='no participant|seat'):
            observer.step(2)

        # A player-scoped message reaches its seat and the observer; allies
        # stays away from an enemy seat.
        first.chat('for the guest', scope=raw_pb2.CHAT_SCOPE_PLAYER,
                   player_id=guest_id, action_id=2)
        assert second.observe().chat[0].to_player_id == guest_id
        first.chat('for allies', scope=raw_pb2.CHAT_SCOPE_ALLIES, action_id=3)
        assert not second.observe().chat
        assert observer.observe().chat
        # A message longer than 256 UTF-8 bytes is refused.
        answer = first.chat('x' * 257, action_id=4)
        assert answer.result[0].code == raw_pb2.ACTION_RESULT_INVALID_ARGUMENT
    finally:
        observer.close()
        second.close()
        first.close()
