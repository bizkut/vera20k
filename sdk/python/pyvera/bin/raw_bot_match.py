"""Play the scripted raw bot against one Easy computer and report the result.

    python -m pyvera.bin.raw_bot_match --map XMP29U2.MAP --seed 1

The bot sees only its own seat's observations (RFC 0002 section 6), builds a
base, trains an army and attacks. The command prints the match's result, its
frame count and the final state hash, and exits 0 only when the seat won.
"""
from __future__ import annotations

import argparse
import sys

from pyvera import run_configs
from pyvera.agents import scripted_raw
from pyvera.lib import matchups
from pyvera.lib import remote_controller
from vera20k_api import api_pb2 as pb

DEFAULT_MAP = 'XMP29U2.MAP'  # "The Alamo", two players
DIFFICULTIES = {'easy': pb.DIFFICULTY_EASY, 'normal': pb.DIFFICULTY_NORMAL,
                'hard': pb.DIFFICULTY_HARD}


def play(controller: remote_controller.RemoteController, seat: int,
         bot: scripted_raw.ScriptedRawBot, *, step_frames: int = 8,
         max_frames: int = 0) -> tuple[pb.ResponseObservation, int]:
    """Play until the game decides the match, or `max_frames` is reached.

    Returns the last observation and the final state hash.
    """
    while controller.status == pb.STATUS_IN_GAME:
        observation = controller.observe().observation
        orders = bot.take_turn(controller, observation)
        if orders:
            controller.act(orders)
        if max_frames and observation.game_loop >= max_frames:
            break
        controller.step(step_frames)
    return controller.observe(), controller.state_hash().hash


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--map', default=DEFAULT_MAP,
                        help='map file name, as available_maps lists it')
    parser.add_argument('--difficulty', choices=sorted(DIFFICULTIES), default='easy')
    parser.add_argument('--seed', type=int, default=1)
    parser.add_argument('--country', type=int, default=0,
                        help='the seat\'s country index (stock: 0 America, 8 Russia)')
    parser.add_argument('--step', type=int, default=8, help='frames per decision')
    parser.add_argument('--attack-group', type=int, default=12,
                        help='combat units before the bot attacks the far start')
    parser.add_argument('--counters', action='store_true',
                        help='build against the enemy types seen by the rules\' Verses '
                             '(pyvera.lib.matchups.Matchups.best_counter)')
    parser.add_argument('--max-game-loops', type=int, default=0,
                        help='stop a match that is still undecided after this many frames')
    args = parser.parse_args(argv)

    players = [
        remote_controller.player_setup(
            pb.PLAYER_TYPE_PARTICIPANT, name='RawBot', country=args.country),
        remote_controller.player_setup(
            pb.PLAYER_TYPE_COMPUTER, difficulty=DIFFICULTIES[args.difficulty]),
    ]
    request = remote_controller.create_request(
        args.map, players, random_seed=args.seed, allow_debug=True,
        max_game_loops=args.max_game_loops)

    config = run_configs.get()
    with config.start() as server:
        controller = server.controller
        created = controller.create_game(request)
        seat = controller.join_game(created.seat_tokens[0]).player_id
        info = controller.game_info()
        counters = None
        if args.counters:
            counters = matchups.Matchups(controller.data(
                unit_types=True, weapons=True, warheads=True, names=True))
        bot = scripted_raw.ScriptedRawBot(
            info.start_raw, attack_group=args.attack_group, matchups=counters)
        final, state_hash = play(controller, seat, bot, step_frames=args.step,
                                 max_frames=args.max_game_loops)

    results = ', '.join(
        f'player {result.player_id}: {pb.Result.Name(result.result)}'
        for result in final.player_result)
    frames = final.observation.game_loop
    print(f'{pb.EndReason.Name(final.end_reason)} at frame {frames} ({results}); '
          f'state hash {state_hash:#018x}')
    victory = any(result.player_id == seat and result.result == pb.RESULT_VICTORY
                  for result in final.player_result)
    if not victory:
        print('the bot did not win', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
