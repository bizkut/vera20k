"""Train the small PPO learner on a mini-game (`pyvera.agents.ppo`).

    python -m pyvera.bin.train_ppo --map MoveToBeacon --envs 4 --steps 200000

Prints each episode's score as it ends, the scores' mean over the first and
the last `--window` episodes at the end, and saves the model with `--save`.
`--device auto` takes CUDA, then MPS, then the CPU; a policy this small is
often as fast on the CPU, so measure.
"""
from __future__ import annotations

import argparse
import functools
import statistics

import torch

from pyvera.agents import ppo
from pyvera.env.gym import VeraGymEnv
from pyvera.env.vec_env import SubprocVecEnv
from pyvera.lib import actions


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--map', default='MoveToBeacon')
    parser.add_argument('--functions', default='no_op,Move_pt',
                        help='the raw functions the policy chooses from, comma-separated')
    parser.add_argument('--envs', type=int, default=4)
    parser.add_argument('--steps', type=int, default=200_000)
    parser.add_argument('--device', default='auto')
    parser.add_argument('--seed', type=int, default=1)
    parser.add_argument('--step-mul', type=int, default=None,
                        help="frames per decision (default: the map's)")
    parser.add_argument('--entropy', type=float, default=ppo.Config.entropy)
    parser.add_argument('--point-resolution', type=int, default=None,
                        help="the action's point grid per side (default: the window's cells)")
    parser.add_argument('--learning-rate', type=float, default=ppo.Config.learning_rate)
    parser.add_argument('--window', type=int, default=20)
    parser.add_argument('--log', default=None, help='episode log (JSON lines)')
    parser.add_argument('--save', default=None, help='where to save the model')
    args = parser.parse_args(argv)

    names = tuple(args.functions.split(','))
    make_env = functools.partial(VeraGymEnv, args.map, functions=names,
                                 step_mul=args.step_mul,
                                 point_resolution=args.point_resolution)
    scores: list[int] = []

    def on_episode(episode: dict) -> None:
        scores.append(int(episode['score']))
        recent = scores[-args.window:]
        print(f'episode {len(scores)}: score {scores[-1]}, '
              f'last {len(recent)} mean {statistics.fmean(recent):.2f}', flush=True)

    with SubprocVecEnv(make_env, args.envs, log_path=args.log) as envs:
        uses_point = [actions.WORLD in kinds or actions.TARGET_UNIT_TAG in kinds
                      for kinds in envs.get('function_args')]
        device = ppo.pick_device(args.device)
        print(f'device {device}, functions {list(names)}', flush=True)
        config = ppo.Config(steps=args.steps, seed=args.seed, entropy=args.entropy,
                            learning_rate=args.learning_rate)
        learner = ppo.PPO(envs, uses_point, config, device)
        learner.train(on_episode)
        if envs.restarts:
            print(f'{envs.restarts} workers replaced; their episodes discarded')
    if args.save:
        torch.save(learner.model.state_dict(), args.save)
    if scores:
        first, last = scores[:args.window], scores[-args.window:]
        print(f'{len(scores)} episodes: first {len(first)} mean {statistics.fmean(first):.2f}, '
              f'last {len(last)} mean {statistics.fmean(last):.2f}')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
