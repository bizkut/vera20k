"""The fixed evaluation ladder (RFC 0002 section 25, first stage): one agent
over every mini-game and against each built-in AI level, the same seeds
every run.

    python -m pyvera.bin.evaluate --agent pyvera.agents.scripted_agent.MoveToBeacon \
        --rungs MoveToBeacon --episodes 10
    python -m pyvera.bin.evaluate --ppo beacon.pt --functions no_op,Move_pt \
        --rungs MoveToBeacon

A mini-game rung reports the mean, max and min score; a Skirmish rung
(`easy`, `normal`, `hard` on `--skirmish-map`, cut at `--skirmish-frames`)
reports wins, losses and draws. `--json` writes the table with each match's
identity (`VeraEnv.match_info`).
"""
from __future__ import annotations

import argparse
import importlib
import json
import statistics
from typing import Any

from pyvera import maps
from pyvera.env import run_loop
from pyvera.env.enums import Difficulty
from pyvera.env.vera_env import Agent, Bot, VeraEnv
from pyvera.lib.features import ScoreCumulative
from vera20k_api import api_pb2 as pb

SKIRMISH_RUNGS = {'easy': Difficulty.EASY, 'normal': Difficulty.NORMAL, 'hard': Difficulty.HARD}
RUNGS = (*maps.MINI_GAMES, *SKIRMISH_RUNGS)
# The ladder's seeds: rung episode i plays seed SEED + i.
SEED = 1000


def _agent_episodes(agent_path: str, rung: str, episodes: int, args: argparse.Namespace
                    ) -> list[dict[str, Any]]:
    module, _, name = agent_path.rpartition('.')
    agent = getattr(importlib.import_module(module), name)()
    results = []
    for episode in range(episodes):
        with _env(rung, SEED + episode, args) as env:
            last = None
            for timesteps, _ in run_loop.run_loop([agent], env, max_episodes=1):
                last = timesteps[0]
            results.append(_result(last.observation, env.match_info))
    return results


def _ppo_episodes(rung: str, episodes: int, args: argparse.Namespace) -> list[dict[str, Any]]:
    import torch

    from pyvera.agents import ppo
    from pyvera.env.gym import VeraGymEnv

    results = []
    model = None
    for episode in range(episodes):
        env = VeraGymEnv(maps.get(rung), functions=tuple(args.functions.split(',')),
                         step_mul=args.step_mul, point_resolution=args.point_resolution,
                         random_seed=SEED + episode)
        try:
            if model is None:
                channels, height, width = env.observation_space.shape
                functions, rows, columns = (int(n) for n in env.action_space.nvec)
                model = ppo.FullyConv(channels, height, width, functions, (rows, columns))
                model.load_state_dict(torch.load(args.ppo, map_location='cpu'))
                model.eval()
            observation, _ = env.reset()
            done = False
            while not done:
                with torch.no_grad():
                    function_logits, point_logits, _ = model(
                        torch.as_tensor(observation).unsqueeze(0))
                function = torch.distributions.Categorical(logits=function_logits).sample()
                point = int(torch.distributions.Categorical(logits=point_logits).sample())
                columns = int(env.action_space.nvec[2])
                observation, _, terminated, truncated, info = env.step(
                    [int(function), point // columns, point % columns])
                done = terminated or truncated
            results.append({'score': info['score'], 'result': None,
                            'match': info['episode']['match']})
        finally:
            env.close()
    return results


def _env(rung: str, seed: int, args: argparse.Namespace) -> VeraEnv:
    if rung in SKIRMISH_RUNGS:
        return VeraEnv(map_name=args.skirmish_map,
                       players=[Agent(), Bot(difficulty=SKIRMISH_RUNGS[rung])],
                       game_steps_per_episode=args.skirmish_frames, random_seed=seed)
    return VeraEnv(map_name=rung, random_seed=seed)


def _result(observation: dict[str, Any], match: dict[str, Any]) -> dict[str, Any]:
    response = observation['_response_observation']()
    result = 'draw'
    for player in response.player_result:
        if player.player_id == observation['player'][0]:
            result = {pb.RESULT_VICTORY: 'win', pb.RESULT_DEFEAT: 'loss'}.get(
                player.result, 'draw')
    return {'score': int(observation['score_cumulative'][ScoreCumulative.score]),
            'result': result, 'match': match}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    who = parser.add_mutually_exclusive_group(required=True)
    who.add_argument('--agent', help='a VeraEnv agent class, as module.Class')
    who.add_argument('--ppo', help='a model saved by pyvera.bin.train_ppo')
    parser.add_argument('--functions', default='no_op,Move_pt',
                        help='with --ppo: the functions it was trained with')
    parser.add_argument('--step-mul', type=int, default=None,
                        help='with --ppo: the frames per decision it was trained with')
    parser.add_argument('--point-resolution', type=int, default=None,
                        help='with --ppo: the point grid it was trained with')
    parser.add_argument('--rungs', default=','.join(RUNGS),
                        help=f'comma-separated, of {", ".join(RUNGS)}')
    parser.add_argument('--episodes', type=int, default=10)
    parser.add_argument('--skirmish-map', default='XMP29U2.MAP')
    parser.add_argument('--skirmish-frames', type=int, default=27000,
                        help='a Skirmish rung is a draw past this (default 30 game minutes)')
    parser.add_argument('--json', default=None)
    args = parser.parse_args(argv)

    table = {}
    for rung in args.rungs.split(','):
        if rung not in RUNGS:
            parser.error(f'unknown rung {rung}')
        if args.ppo and rung in SKIRMISH_RUNGS:
            parser.error('a --ppo policy plays the mini-games only')
        results = (_ppo_episodes(rung, args.episodes, args) if args.ppo
                   else _agent_episodes(args.agent, rung, args.episodes, args))
        scores = [result['score'] for result in results]
        row: dict[str, Any] = {'episodes': len(results), 'mean': statistics.fmean(scores),
                               'max': max(scores), 'min': min(scores)}
        if rung in SKIRMISH_RUNGS:
            for outcome in ('win', 'loss', 'draw'):
                row[outcome] = sum(result['result'] == outcome for result in results)
            print(f'{rung}: {row["win"]} won, {row["loss"]} lost, {row["draw"]} drawn')
        else:
            print(f'{rung}: score mean {row["mean"]:.2f}, max {row["max"]}, min {row["min"]}')
        table[rung] = {**row, 'matches': [result['match'] for result in results]}
    if args.json:
        with open(args.json, 'w', encoding='utf-8') as out:
            json.dump(table, out, indent=1)
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
