"""Time what an episode costs through the machine API on this machine.

    python -m pyvera.bin.timing --map <file name> --opponents 1 --frames 6000

Reports, for one stepped Skirmish in which the seat does nothing: starting
the server, creating the first match (the archives are opened), restarting
it (they are already open), frames per second for whole steps of several
sizes, and the cost of one request. Use a release build of the server
(`VERA20K_SERVER`, or the checkout's newest build).
"""
from __future__ import annotations

import argparse
import statistics
import time

from pyvera import run_configs
from pyvera.lib import remote_controller
from vera20k_api import api_pb2 as pb


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--map', required=True)
    parser.add_argument('--opponents', type=int, default=1)
    parser.add_argument('--difficulty', choices=('easy', 'normal', 'hard'), default='easy')
    parser.add_argument('--frames', type=int, default=6000, help='frames per timed run')
    parser.add_argument('--seed', type=int, default=1)
    parser.add_argument('--restarts', type=int, default=5)
    args = parser.parse_args(argv)

    difficulty = {'easy': pb.DIFFICULTY_EASY, 'normal': pb.DIFFICULTY_NORMAL,
                  'hard': pb.DIFFICULTY_HARD}[args.difficulty]
    players = [remote_controller.player_setup(pb.PLAYER_TYPE_PARTICIPANT)]
    players += [remote_controller.player_setup(pb.PLAYER_TYPE_COMPUTER, difficulty=difficulty)
                for _ in range(args.opponents)]
    request = remote_controller.create_request(
        args.map, players, random_seed=args.seed, allow_debug=True)

    config = run_configs.get()
    print(f'server: {config.server}')
    started = time.perf_counter()
    with config.start() as server:
        controller = server.controller
        print(f'server start to first answer: {time.perf_counter() - started:.3f} s')

        started = time.perf_counter()
        created = controller.create_game(request)
        controller.join_game(created.seat_tokens[0])
        print(f'first create_game + join_game: {time.perf_counter() - started:.3f} s')

        restarts = []
        for _ in range(args.restarts):
            started = time.perf_counter()
            controller.restart()
            restarts.append(time.perf_counter() - started)
        print(f'restart_game: median {statistics.median(restarts):.3f} s, '
              f'min {min(restarts):.3f} s, max {max(restarts):.3f} s over {len(restarts)}')

        for step in (1, 8, 64):
            controller.restart()
            started = time.perf_counter()
            while (controller.status == pb.STATUS_IN_GAME
                   and controller.step(step).game_loop < args.frames):
                pass
            seconds = time.perf_counter() - started
            frames = controller.observe().observation.game_loop
            print(f'step({step}): {frames} frames in {seconds:.2f} s = {frames / seconds:.0f} frames/s')

        # One request with no simulation work: the price of the round trip.
        count = 2000
        started = time.perf_counter()
        for _ in range(count):
            controller.observe()
        print(f'observation round trip: {(time.perf_counter() - started) / count * 1e6:.0f} us')
        started = time.perf_counter()
        state = controller.state_hash()
        print(f'state hash at frame {state.game_loop}: {(time.perf_counter() - started) * 1e3:.1f} ms')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
