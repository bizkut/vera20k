"""Replays through the API (RFC 0002 section 17): save, read and play back."""
from __future__ import annotations

import json
from types import SimpleNamespace

import numpy as np
import pytest

from pyvera.bin import replay_actions
from pyvera.lib import remote_controller
from vera20k_api import api_pb2 as pb
from vera20k_api import raw_pb2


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
    assert [label['action']['order']['command'] for label in labels] == [6]
    assert labels[0]['unit_tags'] == [mcv]
    labelled = next(sample for sample in samples if sample['labels'])
    assert labelled['alignment'] == 'decision_frame'
    assert labelled['game_loop'] == labels[0]['decided_game_loop'] == 8
    assert labels[0]['game_loop'] > labelled['game_loop']

    # The feature-layer label: the deploy is its `_quick` function.
    features_out = tmp_path / 'features.jsonl'
    replay_actions.convert(controller, replay, seat, 8, features_out, feature_labels=True)
    [feature] = [label for line in features_out.read_text().splitlines()
                 for label in json.loads(line)['labels']]
    assert feature['function']['name'] == 'DeployMcv_quick'
    assert feature['function']['arguments'] == []


def test_decision_labels_use_exact_observation_and_legacy_labels_keep_interval(
        monkeypatch, tmp_path):
    class Features:
        def __init__(self, *args):
            pass

        def transform_obs(self, response):
            return {
                'frame': np.array([response.observation.game_loop]),
                'action_frames': np.array([action.game_loop for action in response.actions]),
                'alert_frames': np.array([alert.game_loop
                                          for alert in response.observation.raw_data.alerts]),
            }

    def label(execution, decision, command):
        label = raw_pb2.ExecutedAction(
            action_id=command, game_loop=execution, unit_tags=[42],
            action=raw_pb2.Action(order=raw_pb2.ActionRawOrder(command=command)))
        if decision is not None:
            label.decided_game_loop = decision
        return label

    class Controller:
        frame = 0

        def start_replay(self, replay, observed_player_id):
            self.frame = 0

        def data(self, **kwargs):
            return None

        def game_info(self):
            return SimpleNamespace(start_raw=None)

        def observe(self):
            actions = {
                2: [label(2, 0, 1)],
                5: [label(5, 3, 2), label(5, None, 3)],
                6: [label(6, 4, 4)],
            }.get(self.frame, [])
            alerts = ([raw_pb2.Alert(game_loop=self.frame)]
                      if self.frame in (1, 3, 5) else [])
            return pb.ResponseObservation(
                observation=pb.Observation(
                    game_loop=self.frame, raw_data=raw_pb2.ObservationRaw(alerts=alerts)),
                end_reason=1 if self.frame == 8 else pb.END_REASON_UNSPECIFIED,
                actions=actions)

        def step(self, count):
            self.frame += count

        def leave(self):
            pass

    monkeypatch.setattr(replay_actions, 'Features', Features)
    out = tmp_path / 'samples.jsonl'
    count = replay_actions.convert(Controller(), b'replay', 1, 4, out)
    samples = [json.loads(line) for line in out.read_text().splitlines()]
    assert count == len(samples) == 4
    assert [(s['game_loop'], s['alignment'], s['observation']['frame']) for s in samples] == [
        (0, 'decision_frame', [0]), (3, 'decision_frame', [3]),
        (4, 'execution_frame', [4]), (4, 'decision_frame', [4])]
    assert [s['labels'][0]['action']['order']['command'] for s in samples] == [1, 2, 3, 4]
    assert [s['labels'][0].get('decided_game_loop') for s in samples] == [0, 3, None, 4]
    assert [s['labels'][0]['game_loop'] for s in samples] == [2, 5, 5, 6]
    # Decision frames inside an interval and its periodic boundary both see
    # all reports since the previous periodic boundary, not just one frame.
    assert samples[1]['observation']['action_frames'] == [2]
    assert samples[1]['observation']['alert_frames'] == [1, 3]
    assert samples[2]['observation']['action_frames'] == [2]
    assert samples[2]['observation']['alert_frames'] == [1, 3]


def test_modded_match_replay_requires_the_recorded_mod(retail_server, tmp_path):
    mod = tmp_path / 'mod'
    mod.mkdir()
    manifest = mod / 'mod.ini'
    manifest.write_text('[Mod]\nName=API test\n')
    rules = mod / 'MPBattleMD.ini'
    rules.write_text('[AMCV]\nStrength=1777\n')

    controller = retail_server.controller
    request = remote_controller.create_request(
        'XMP29U2.MAP',
        [remote_controller.player_setup(pb.PLAYER_TYPE_PARTICIPANT),
         remote_controller.player_setup(pb.PLAYER_TYPE_COMPUTER, difficulty=pb.DIFFICULTY_EASY)],
        random_seed=4)
    request.data.CopyFrom(pb.GameData(mod_folder=str(mod)))
    created = controller.create_game(request)
    seat = controller.join_game(created.seat_tokens[0]).player_id
    digest = controller.game_info().rules_digest
    assert digest
    assert next(unit.strength for unit in controller.data().unit_types
                if unit.name == 'AMCV') == 1777
    controller.step(8)
    replay = controller.save_replay()
    assert controller.replay_info(replay).rules_digest == digest
    controller.leave()

    controller.start_replay(replay, observed_player_id=seat)
    assert controller.game_info().rules_digest == digest
    assert next(unit.strength for unit in controller.data().unit_types
                if unit.name == 'AMCV') == 1777
    controller.step(8)
    controller.leave()

    rules.write_text('[AMCV]\nStrength=1778\n')
    assert controller.replay_info(replay).game_loops == 8
    with pytest.raises(remote_controller.RequestError) as changed:
        controller.start_replay(replay, observed_player_id=seat)
    assert changed.value.response.error == pb.ResponseStartReplay.LOAD_FAILED

    rules.unlink()
    manifest.unlink()
    mod.rmdir()
    assert controller.replay_info(replay).game_loops == 8
    with pytest.raises(remote_controller.RequestError) as missing:
        controller.start_replay(replay, observed_player_id=seat)
    assert missing.value.response.error == pb.ResponseStartReplay.LOAD_FAILED
