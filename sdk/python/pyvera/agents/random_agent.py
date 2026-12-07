"""An agent that calls random raw functions with valid arguments
(`pysc2.agents.random_agent`).

Each step it picks one function at random and fills its arguments from the
observation: a random non-empty subset of the seat's units, a random cell of
the cell frame, a random unit it can see. A function it cannot fill (no
units, nothing seen) is not picked.
"""
from __future__ import annotations

import random
from typing import Any

from pyvera.agents import base_agent
from pyvera.lib import actions
from pyvera.lib.features import FeatureUnit
from vera20k_api import raw_pb2


class RandomAgent(base_agent.BaseAgent):

    def __init__(self, seed: int | None = None) -> None:
        super().__init__()
        self._random = random.Random(seed)

    def step(self, obs: Any) -> list[actions.FunctionCall]:
        super().step(obs)
        observation = obs.observation
        units = observation['raw_units']
        own = units[units[:, FeatureUnit.alliance] == raw_pb2.ALLIANCE_SELF][:, FeatureUnit.tag]
        seen = units[:, FeatureUnit.tag]
        origin_x, origin_y, width, height = (int(value) for value in observation['cell_frame'])
        assert self.action_spec is not None

        def fill(kind: str) -> Any:
            if kind == actions.UNIT_TAGS:
                if not len(own):
                    return None
                count = self._random.randint(1, len(own))
                return [int(tag) for tag in self._random.sample(list(own), count)]
            if kind == actions.WORLD:
                return (origin_x + self._random.randrange(max(width, 1)),
                        origin_y + self._random.randrange(max(height, 1)))
            if not len(seen):
                return None
            return int(self._random.choice(list(seen)))

        for _ in range(16):
            function = self._random.choice(list(self.action_spec))
            arguments = [fill(kind) for kind in function.args]
            if all(argument is not None for argument in arguments):
                return [function(*arguments)]
        return [actions.NO_OP()]


class RandomFeatureAgent(base_agent.BaseAgent):
    """The feature-layer interface's random agent (`pysc2`'s): each step one
    function the observation offers (`available_actions`), its arguments
    drawn uniformly from their sizes (`Functions.sizes`)."""

    def __init__(self, seed: int | None = None) -> None:
        super().__init__()
        self._random = random.Random(seed)

    def step(self, obs: Any) -> list[actions.FunctionCall]:
        super().step(obs)
        assert self.action_spec is not None
        sizes = self.action_spec.sizes()
        function = self.action_spec[
            int(self._random.choice(list(obs.observation['available_actions'])))]
        arguments = [tuple(self._random.randrange(size) for size in sizes[kind])
                     if kind in actions.POINT_ARGUMENTS
                     else self._random.randrange(sizes[kind][0]) for kind in function.args]
        return [function(*arguments)]
