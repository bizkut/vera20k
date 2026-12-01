"""Play a Skirmish in which the seat does nothing, and report how it ends.

    python -m pyvera.bin.noop_match --map <file name> --seed 1 --repeat 2

The seat only steps the match: the computer houses play, and sooner or later
decide it. With --repeat the same match is played again and its final state
hash compared with the first: equal hashes show the two runs were the same
match, frame for frame.
"""
from __future__ import annotations

import argparse
import sys
import time

from pyvera import run_configs
from pyvera.lib import remote_controller
from vera20k_api import api_pb2 as pb

DIFFICULTIES = {'easy': pb.DIFFICULTY_EASY, 'normal': pb.DIFFICULTY_NORMAL,
                'hard': pb.DIFFICULTY_HARD}


def play(controller: remote_controller.RemoteController, step: int) -> tuple[pb.ResponseObservation, int]:
    """Step the current match to its end. Returns the last observation and
    the final state hash."""
    while controller.status == pb.STATUS_IN_GAME:
        controller.step(step)
    return controller.observe(), controller.state_hash().hash


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--map', required=True, help='map file name, as available_maps lists it')
    parser.add_argument('--difficulty', choices=sorted(DIFFICULTIES), default='easy')
    parser.add_argument('--opponents', type=int, default=1)
    parser.add_argument('--seed', type=int, default=1)
    parser.add_argument('--repeat', type=int, default=1, help='times to play the match')
    parser.add_argument('--step', type=int, default=64, help='frames per step request')
    parser.add_argument('--max-game-loops', type=int, default=0,
                        help='stop a match that is still undecided after this many frames')
    parser.add_argument('--unit-count', type=int, default=None)
    parser.add_argument('--new-server-each-time', action='store_true',
                        help='play each repeat on a server of its own instead of restart_game')
    args = parser.parse_args(argv)

    players = [remote_controller.player_setup(pb.PLAYER_TYPE_PARTICIPANT, name='NoOp')]
    players += [remote_controller.player_setup(
        pb.PLAYER_TYPE_COMPUTER, difficulty=DIFFICULTIES[args.difficulty])
        for _ in range(args.opponents)]
    options = pb.GameOptions()
    if args.unit_count is not None:
        options.unit_count = args.unit_count
    request = remote_controller.create_request(
        args.map, players, random_seed=args.seed, allow_debug=True,
        max_game_loops=args.max_game_loops, options=options)

    config = run_configs.get()
    hashes = []
    server = None
    try:
        for run in range(args.repeat):
            started = time.monotonic()
            if server is None or args.new_server_each_time:
                if server is not None:
                    server.close()
                server = config.start()
                created = server.controller.create_game(request)
                server.controller.join_game(created.seat_tokens[0])
            else:
                server.controller.restart()
            loaded = time.monotonic()
            observation, state_hash = play(server.controller, args.step)
            ended = time.monotonic()
            hashes.append(state_hash)
            results = ', '.join(
                f'player {result.player_id}: {pb.Result.Name(result.result)}'
                for result in observation.player_result)
            frames = observation.observation.game_loop
            seconds = ended - loaded
            print(f'run {run + 1}: {pb.EndReason.Name(observation.end_reason)} at frame {frames} '
                  f'({results}); state hash {state_hash:#018x}; '
                  f'load {loaded - started:.2f} s, play {seconds:.2f} s '
                  f'({frames / seconds:.0f} frames/s)', flush=True)
    finally:
        if server is not None:
            server.close()
    if len(set(hashes)) > 1:
        print('the runs ended in different states', file=sys.stderr)
        return 1
    if len(hashes) > 1:
        print(f'{len(hashes)} runs ended in the same state')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
