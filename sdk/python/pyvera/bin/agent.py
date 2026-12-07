"""Run an agent in `VeraEnv` (`pysc2.bin.agent`).

    python -m pyvera.bin.agent --map XMP29U2.MAP \
        --agent pyvera.agents.random_agent.RandomAgent --max-episodes 1
    python -m pyvera.bin.agent --map MoveToBeacon \
        --agent pyvera.agents.scripted_agent.MoveToBeacon --max-episodes 5
    python -m pyvera.bin.agent --map MoveToBeacon --action-space features \
        --agent pyvera.agents.scripted_agent.MoveToBeaconFeatures --max-episodes 5

Prints each episode's reward and final score, then the scores' mean, max
and min.
"""
from __future__ import annotations

import argparse
import importlib
import statistics

from pyvera import maps
from pyvera.env import run_loop
from pyvera.env.enums import Difficulty
from pyvera.env.vera_env import Agent, Bot, VeraEnv
from pyvera.lib import features
from pyvera.lib.features import ScoreCumulative


def load(path: str) -> type:
    module, _, name = path.rpartition('.')
    return getattr(importlib.import_module(module), name)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--map', default='XMP29U2.MAP')
    parser.add_argument('--agent', default='pyvera.agents.random_agent.RandomAgent',
                        help='the agent class, as module.Class')
    parser.add_argument('--country', type=int, default=None)
    parser.add_argument('--bot-country', type=int, default=None)
    parser.add_argument('--difficulty', choices=[d.name.lower() for d in Difficulty],
                        default='easy')
    parser.add_argument('--step-mul', type=int, default=None,
                        help="default: the map's (8)")
    parser.add_argument('--game-steps-per-episode', type=int, default=None,
                        help="default: the map's (a mini-game's time limit; else none)")
    parser.add_argument('--max-episodes', type=int, default=1)
    parser.add_argument('--max-agent-steps', type=int, default=0)
    parser.add_argument('--seed', type=int, default=None)
    parser.add_argument('--action-space', choices=('raw', 'features'), default='raw')
    parser.add_argument('--feature-screen', type=int, default=64,
                        help='the feature layers\' side (features)')
    parser.add_argument('--feature-minimap', type=int, default=64)
    args = parser.parse_args(argv)
    interface = features.AgentInterfaceFormat(
        action_space=features.FEATURES if args.action_space == 'features' else features.RAW,
        screen=(args.feature_screen, args.feature_screen),
        minimap=(args.feature_minimap, args.feature_minimap))

    agent = load(args.agent)()
    spec = maps.get(args.map)
    players = [Agent(country=spec.country if args.country is None else args.country),
               Bot(country=args.bot_country, difficulty=Difficulty[args.difficulty.upper()])]
    with VeraEnv(map_name=spec, players=players, step_mul=args.step_mul,
                 game_steps_per_episode=args.game_steps_per_episode,
                 random_seed=args.seed, agent_interface_format=interface) as env:
        episode_reward = 0.0
        scores = []
        for timesteps, _ in run_loop.run_loop(
                [agent], env, max_frames=args.max_agent_steps,
                max_episodes=args.max_episodes):
            episode_reward += timesteps[0].reward
            if timesteps[0].last():
                observation = timesteps[0].observation
                loop = int(observation['game_loop'][0])
                score = int(observation['score_cumulative'][ScoreCumulative.score])
                scores.append(score)
                print(f'episode ended at frame {loop}: reward {episode_reward:g}, score {score}')
                episode_reward = 0.0
        if scores:
            print(f'{len(scores)} episodes: score mean {statistics.fmean(scores):.2f}, '
                  f'max {max(scores)}, min {min(scores)}')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
