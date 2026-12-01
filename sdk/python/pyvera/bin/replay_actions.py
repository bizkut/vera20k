"""Convert replays to raw training samples (`pysc2.bin.replay_actions`).

    python -m pyvera.bin.replay_actions match.json --out samples/ --step-mul 8

Each replay is played twice for each human player (RFC 0002 section 17). A
sample pairs a seat observation with its player's commands. Labels with a
recorded decision frame use the observation at that exact frame; older labels
use the observation before their execution interval. Writes one JSON-lines
file per replay and player.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Any

from google.protobuf import json_format

from pyvera import run_configs
from pyvera.lib import remote_controller
from pyvera.lib.features import Features
from vera20k_api import api_pb2 as pb


def _label(executed: Any) -> dict[str, Any]:
    label: dict[str, Any] = {'game_loop': executed.game_loop,
                             'unit_tags': list(executed.unit_tags)}
    if executed.HasField('decided_game_loop'):
        label['decided_game_loop'] = executed.decided_game_loop
    if executed.HasField('action'):
        label['action'] = json_format.MessageToDict(executed.action)
    if executed.unrepresentable:
        label['unrepresentable'] = executed.unrepresentable
    return label


def convert(controller: remote_controller.RemoteController, replay: bytes,
            player_id: int, step_mul: int, out: Path) -> int:
    """Write `player_id`'s samples of `replay` to `out`; returns their count."""
    controller.start_replay(replay, observed_player_id=player_id)
    features = Features(controller.data(unit_types=True), controller.game_info().start_raw,
                        player_id)
    observation = controller.observe()
    execution_samples: dict[int, list[dict[str, Any]]] = {}
    decision_samples: dict[int, list[dict[str, Any]]] = {}
    first_frame = observation.observation.game_loop
    while observation.end_reason == pb.END_REASON_UNSPECIFIED:
        frame = observation.observation.game_loop
        # Only labels and frame numbers survive this pass, not observations.
        if (frame - first_frame) % step_mul == 0:
            execution_samples[frame] = []
        controller.step(1)
        following = controller.observe()
        for executed in following.actions:
            label = _label(executed)
            if executed.HasField('decided_game_loop'):
                decision_samples.setdefault(executed.decided_game_loop, []).append(label)
            else:
                interval = first_frame + ((frame - first_frame) // step_mul) * step_mul
                execution_samples[interval].append(label)
        observation = following
    controller.leave()

    # A decision sample replaces an empty periodic sample at the same frame.
    # If legacy labels share that frame, keep the two alignments distinct.
    for frame in decision_samples:
        if frame in execution_samples and not execution_samples[frame]:
            del execution_samples[frame]
    entries = [(frame, 'execution_frame', labels)
               for frame, labels in execution_samples.items()]
    entries.extend((frame, 'decision_frame', labels)
                   for frame, labels in decision_samples.items())
    entries.sort(key=lambda entry: entry[0])
    # The protocol reveals the decision frame only on execution. Replay again
    # to capture those frames without retaining a full observation per frame.
    controller.start_replay(replay, observed_player_id=player_id)
    observation = controller.observe()
    pending_actions = []
    pending_alerts = []
    index = 0
    with out.open('w') as samples:
        while index < len(entries):
            frame = observation.observation.game_loop
            pending_actions.extend(observation.actions)
            pending_alerts.extend(observation.observation.raw_data.alerts)
            if entries[index][0] == frame:
                del observation.actions[:]
                observation.actions.extend(pending_actions)
                del observation.observation.raw_data.alerts[:]
                observation.observation.raw_data.alerts.extend(pending_alerts)
                transformed = {name: value.tolist() for name, value
                               in features.transform_obs(observation).items()
                               if not name.startswith('_')}
                while index < len(entries) and entries[index][0] == frame:
                    _, alignment, labels = entries[index]
                    samples.write(json.dumps({
                        'game_loop': frame,
                        'player_id': player_id,
                        'observation': transformed,
                        'labels': labels,
                        'alignment': alignment,
                    }) + '\n')
                    index += 1
            if (frame - first_frame) % step_mul == 0:
                pending_actions.clear()
                pending_alerts.clear()
            if index == len(entries):
                break
            if observation.end_reason != pb.END_REASON_UNSPECIFIED:
                raise ValueError(f'replay ended before sample frame {entries[index][0]}')
            controller.step(1)
            observation = controller.observe()
    controller.leave()
    count = len(entries)
    return count


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('replays', type=Path, nargs='+')
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--step-mul', type=int, default=8)
    args = parser.parse_args(argv)
    args.out.mkdir(parents=True, exist_ok=True)
    with run_configs.get().start() as server:
        controller = server.controller
        for path in args.replays:
            replay = path.read_bytes()
            players = list(controller.start_replay(replay).participant_player_ids)
            controller.leave()
            for player_id in players:
                out = args.out / f'{path.stem}.player{player_id}.jsonl'
                count = convert(controller, replay, player_id, args.step_mul, out)
                print(f'{path.name} player {player_id}: {count} samples -> {out}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
