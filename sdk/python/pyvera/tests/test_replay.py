"""Replays through the API (RFC 0002 section 17): save, read and play back."""
from __future__ import annotations

import json

from pyvera.bin import replay_actions
from pyvera.lib import remote_controller
from vera20k_api import api_pb2 as pb


def test_a_saved_replay_reads_back_and_converts_to_labelled_samples(retail_server, tmp_path):
    controller = retail_server.controller
    request = remote_controller.create_request(
        'XMP29U2.MAP',
        [remote_controller.player_setup(pb.PLAYER_TYPE_PARTICIPANT),
         remote_controller.player_setup(pb.PLAYER_TYPE_COMPUTER, difficulty=pb.DIFFICULTY_EASY)],
        random_seed=4)
    created = controller.create_game(request)
    seat = controller.join_game(created.seat_tokens[0]).player_id
    controller.step(8)
    units = controller.observe().observation.raw_data.units
    mcv = next(unit.tag for unit in units if unit.unit_type in ('AMCV', 'SMCV', 'PCV'))
    controller.act(remote_controller.raw_order('DeployMcv', unit_tags=[mcv]))
    controller.step(40)
    replay = controller.save_replay()
    controller.leave()

    info = controller.replay_info(replay)
    assert info.map_name == 'XMP29U2.MAP' and info.random_seed == 4
    assert info.build_matches and info.game_loops == 48

    out = tmp_path / 'samples.jsonl'
    count = replay_actions.convert(controller, replay, seat, 8, out)
    samples = [json.loads(line) for line in out.read_text().splitlines()]
    assert count == len(samples) == 6
    labels = [label for sample in samples for label in sample['labels']]
    # The deploy, labelled for the frame it executed, in the sample before it.
    assert [label['action']['order']['command'] for label in labels] == [6]
    assert labels[0]['unit_tags'] == [mcv]
    assert samples[1]['game_loop'] < labels[0]['game_loop'] <= samples[1]['game_loop'] + 8
