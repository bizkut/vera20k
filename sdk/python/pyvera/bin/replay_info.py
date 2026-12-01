"""Print what a replay holds, without playing it (`pysc2.bin.replay_info`).

    python -m pyvera.bin.replay_info match.json

The replay is the game's own replay file: the server's `save_replay`, or one
the windowed game wrote. Prints the map, mode, seed, players, results,
length and the build that recorded it.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

from pyvera import run_configs
from vera20k_api import api_pb2 as pb


def describe(info: pb.ResponseReplayInfo) -> str:
    lines = [
        f'map: {info.map_name} (SHA-256 {info.map_sha256})',
        f'topology: {pb.Topology.Name(info.topology)}, game mode {info.game_mode}, '
        f'seed {info.random_seed}',
        f'length: {info.game_loops} frames, {info.game_seconds:.1f} game seconds',
        f'build: {info.build or "(not named)"}'
        + ('' if info.build_matches else ' (not this build: it does not play here)'),
        f'rules hash: {info.rules_hash:#018x}',
    ]
    for index, player in enumerate(info.players):
        kind = pb.PlayerType.Name(player.type)
        difficulty = (f' {pb.Difficulty.Name(player.difficulty)}'
                      if player.type == pb.PLAYER_TYPE_COMPUTER else '')
        lines.append(f'row {index}: {kind}{difficulty} {player.name!r} country {player.country}')
    for result in info.player_result:
        lines.append(f'player {result.player_id}: {pb.Result.Name(result.result)}')
    return '\n'.join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('replay', type=Path)
    args = parser.parse_args(argv)
    with run_configs.get().start() as server:
        info = server.controller.replay_info(args.replay.read_bytes())
    print(describe(info))
    return 0


if __name__ == '__main__':
    sys.exit(main())
