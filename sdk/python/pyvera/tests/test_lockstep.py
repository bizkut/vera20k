"""Two seats of one lockstep match (RFC 0002 E2 and the decision barrier)."""
from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor

from pyvera.lib import remote_controller
from vera20k_api import api_pb2 as pb


def _mcv(controller: remote_controller.RemoteController, player_id: int) -> int:
    units = controller.observe().observation.raw_data.units
    return next(unit.tag for unit in units
                if unit.owner == player_id and unit.unit_type.endswith('MCV'))


def test_two_seats_cross_the_barrier_in_their_own_connections(retail_server):
    admin = retail_server.controller
    created = admin.create_game(remote_controller.create_request(
        'XMP29U2.MAP',
        [remote_controller.player_setup(pb.PLAYER_TYPE_PARTICIPANT, name='Host'),
         remote_controller.player_setup(pb.PLAYER_TYPE_PARTICIPANT, name='Guest')],
        random_seed=31, topology=pb.TOPOLOGY_LOCKSTEP,
        action_delay_frames=3, seat_timeout_ms=5000))
    assert created.topology == pb.TOPOLOGY_LOCKSTEP
    assert len(created.seat_tokens) == 2

    first = retail_server.connect()
    second = retail_server.connect()
    try:
        # A join before the last one waits for it: the two run at once.
        joined = remote_controller.join_seats([first, second], created.seat_tokens)
        ids = [answer.player_id for answer in joined]
        assert ids[0] != ids[1]
        assert admin.game_info().topology == pb.TOPOLOGY_LOCKSTEP

        first.act(remote_controller.raw_order(
            'DeployMcv', unit_tags=[_mcv(first, ids[0])]), first_action_id=1)
        second.act(remote_controller.raw_order(
            'DeployMcv', unit_tags=[_mcv(second, ids[1])]), first_action_id=2)

        # Unequal steps: the seat that asked for the smaller frame is
        # answered at once, the other when the barrier reaches its frame.
        pool = ThreadPoolExecutor(max_workers=2)
        try:
            slow = pool.submit(first.step, 4)
            fast = pool.submit(second.step, 2)
            assert fast.result(timeout=30).game_loop == 2
            assert not slow.done()
            assert second.step(2).game_loop == 4
            assert slow.result(timeout=60).game_loop == 4
        finally:
            pool.shutdown(wait=False)

        # Each seat reads its own action, once, on the frame the send
        # policy stamped: 3 frames of MaxAhead, executed in tick 4.
        observed = [first.observe(), second.observe()]
        assert [[action.action_id for action in seat.actions] for seat in observed] == [[1], [2]]
        assert all(seat.actions[0].game_loop == 4 for seat in observed)
        assert all(not seat.action_errors for seat in observed)

        # A closed seat detaches; the other keeps stepping and is told.
        second.close()
        assert first.step(2).game_loop == 6
        assert [lost.player_id for lost in first.observe().detached] == [ids[1]]
    finally:
        first.close()
        second.close()
