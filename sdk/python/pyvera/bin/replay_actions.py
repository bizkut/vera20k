"""Convert replays to raw training samples (`pysc2.bin.replay_actions`).

    python -m pyvera.bin.replay_actions match.json --out samples/ --step-mul 8

Each replay is played once for each human player (RFC 0002 section 17). A
sample pairs the observation at frame t, as that player's seat saw it
(`pyvera.lib.features.Features.transform_obs`), with the labels the player's
commands executed in the frames up to the next sample: the order table's
rows, the execution frame of each, and the command named where no row
expresses it. A replay keeps no decision frames, so samples are aligned by
execution frame and say so. Writes one JSON-lines file per replay and
player.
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
    if executed.unrepresentable:
        label['unrepresentable'] = executed.unrepresentable
    else:
        label['action'] = json_format.MessageToDict(executed.action)
    return label


def convert(controller: remote_controller.RemoteController, replay: bytes,
            player_id: int, step_mul: int, out: Path) -> int:
    """Write `player_id`'s samples of `replay` to `out`; returns their count."""
    controller.start_replay(replay, observed_player_id=player_id)
    features = Features(controller.data(unit_types=True), controller.game_info().start_raw,
                        player_id)
    observation = controller.observe()
    count = 0
    with out.open('w') as samples:
        while observation.end_reason == pb.END_REASON_UNSPECIFIED:
            controller.step(step_mul)
            following = controller.observe()
            sample = {
                'game_loop': observation.observation.game_loop,
                'player_id': player_id,
                # The feature arrays; `_response_observation` is the message.
                'observation': {name: value.tolist() for name, value
                                in features.transform_obs(observation).items()
                                if not name.startswith('_')},
                'labels': [_label(executed) for executed in following.actions],
                'alignment': 'execution_frame',
            }
            samples.write(json.dumps(sample) + '\n')
            count += 1
            observation = following
    controller.leave()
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
