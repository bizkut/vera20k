"""Play agents in an environment (`pysc2.env.run_loop`)."""
from __future__ import annotations

import time
from typing import Iterator, Sequence

from pyvera.env import environment


def run_loop(agents: Sequence, env: environment.Base, max_frames: int = 0,
             max_episodes: int = 0) -> Iterator[tuple]:
    """Play until `max_frames` agent steps or `max_episodes` episodes (0 is
    no limit), yielding each (time steps, actions) transition. Every agent
    is set up with its spec (and the environment's `services`, when it has
    them) and reset at each episode's start."""
    total_frames = 0
    total_episodes = 0
    start = time.monotonic()
    services = getattr(env, 'services', None)
    for agent, observation_spec, action_spec in zip(
            agents, env.observation_spec(), env.action_spec()):
        if services is None:
            agent.setup(observation_spec, action_spec)
        else:
            agent.setup(observation_spec, action_spec, services)
    try:
        while not max_episodes or total_episodes < max_episodes:
            total_episodes += 1
            timesteps = env.reset()
            for agent in agents:
                agent.reset()
            while True:
                total_frames += 1
                actions = [agent.step(timestep) for agent, timestep in zip(agents, timesteps)]
                if max_frames and total_frames >= max_frames:
                    return
                if timesteps[0].last():
                    break
                yield timesteps, actions
                timesteps = env.step(actions)
            yield timesteps, actions
    finally:
        elapsed = time.monotonic() - start
        print(f'Took {elapsed:.3f} seconds for {total_frames} steps: '
              f'{total_frames / max(elapsed, 1e-9):.3f} fps')
