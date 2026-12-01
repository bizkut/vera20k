"""Run an agent in `VeraEnv` (`pysc2.bin.agent`).

    python -m pyvera.bin.agent --map XMP29U2.MAP \
        --agent pyvera.agents.random_agent.RandomAgent --max-episodes 1

Prints each episode's steps, reward and result.
"""
from __future__ import annotations

import argparse
import importlib

from pyvera.env import run_loop
from pyvera.env.enums import Difficulty
from pyvera.env.vera_env import Agent, Bot, VeraEnv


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
    parser.add_argument('--step-mul', type=int, default=8)
    parser.add_argument('--game-steps-per-episode', type=int, default=0)
    parser.add_argument('--max-episodes', type=int, default=1)
    parser.add_argument('--max-agent-steps', type=int, default=0)
    parser.add_argument('--seed', type=int, default=None)
    args = parser.parse_args(argv)

    agent = load(args.agent)()
    players = [Agent(country=args.country),
               Bot(country=args.bot_country, difficulty=Difficulty[args.difficulty.upper()])]
    with VeraEnv(map_name=args.map, players=players, step_mul=args.step_mul,
                 game_steps_per_episode=args.game_steps_per_episode,
                 random_seed=args.seed) as env:
        episode_reward = 0.0
        for timesteps, _ in run_loop.run_loop(
                [agent], env, max_frames=args.max_agent_steps,
                max_episodes=args.max_episodes):
            episode_reward += timesteps[0].reward
            if timesteps[0].last():
                loop = int(timesteps[0].observation['game_loop'][0])
                print(f'episode ended at frame {loop}: reward {episode_reward:g}')
                episode_reward = 0.0
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
