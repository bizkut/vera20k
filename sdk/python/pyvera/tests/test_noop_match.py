"""A whole match through the client, on the real game files."""
from __future__ import annotations

from pyvera.lib import remote_controller
from vera20k_api import api_pb2 as pb

MAP = 'XMP29U2.MAP'  # "The Alamo", two players


def _request(seed: int, max_game_loops: int = 0) -> pb.RequestCreateGame:
    players = [
        remote_controller.player_setup(pb.PLAYER_TYPE_PARTICIPANT, name='NoOp'),
        remote_controller.player_setup(pb.PLAYER_TYPE_COMPUTER, difficulty=pb.DIFFICULTY_EASY),
    ]
    return remote_controller.create_request(
        MAP, players, random_seed=seed, allow_debug=True, max_game_loops=max_game_loops)


def test_a_seat_that_does_nothing_loses_the_same_match_twice(retail_server):
    controller = retail_server.controller
    assert any(entry.file_name == MAP for entry in controller.available_maps().maps)

    # The limit only keeps a regression from stepping forever: the game
    # decides this match long before it (frame 13,481 on this build).
    created = controller.create_game(_request(seed=1, max_game_loops=40_000))
    assert created.topology == pb.TOPOLOGY_OFFLINE
    assert controller.status == pb.STATUS_INIT_GAME
    seat = controller.join_game(created.seat_tokens[0]).player_id
    info = controller.game_info()
    assert info.player_info[seat].type == pb.PLAYER_TYPE_PARTICIPANT
    assert info.player_info[seat].name == 'NoOp'

    ends = []
    for _ in range(2):
        while controller.status == pb.STATUS_IN_GAME:
            controller.step(256)
        observation = controller.observe()
        results = {result.player_id: result.result for result in observation.player_result}
        ends.append((observation.observation.game_loop, controller.state_hash().hash))
        # The computer destroys a player who never builds: the game decides it.
        assert observation.end_reason == pb.END_REASON_GAME
        assert results[seat] == pb.RESULT_DEFEAT
        assert controller.status == pb.STATUS_ENDED
        controller.restart()
        assert controller.status == pb.STATUS_IN_GAME
    assert ends[0] == ends[1]


def test_a_second_connection_takes_the_seat_only_with_its_token(retail_server):
    admin = retail_server.controller
    created = admin.create_game(_request(seed=2, max_game_loops=30))
    with retail_server.connect() as seat:
        try:
            seat.join_game('not-the-token')
        except remote_controller.RequestError as error:
            assert error.response.error == pb.ResponseJoinGame.INVALID_SEAT_TOKEN
        else:
            raise AssertionError('a wrong token joined the seat')
        seat.join_game(created.seat_tokens[0])
        # The seat steps; the administrator, who holds no seat, may not.
        assert seat.step(10).game_loop == 10
        refused = admin._client.send_request(pb.Request(step=pb.RequestStep(count=1)))
        assert refused.error and not refused.HasField('step')
        # The loop limit truncates the match for everyone.
        assert seat.step(100).game_loop == 30
        assert seat.observe().end_reason == pb.END_REASON_LOOP_LIMIT
        assert admin.observe().observation.game_loop == 30
