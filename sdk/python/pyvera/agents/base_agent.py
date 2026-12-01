"""The agent interface (`pysc2.agents.base_agent`)."""
from __future__ import annotations

from typing import Any

from pyvera.lib import actions


class BaseAgent:
    """Counts steps, episodes and reward; acts with `no_op`."""

    def __init__(self) -> None:
        self.reward = 0.0
        self.episodes = 0
        self.steps = 0
        self.obs_spec: dict[str, tuple] | None = None
        self.action_spec: actions.Functions | None = None
        # What the environment offers its agents beyond the specs, when it
        # offers it (`VeraEnv.services`): the match's static tables and the
        # read-only queries. None in an environment without them.
        self.services: Any = None

    def setup(self, obs_spec: dict[str, tuple], action_spec: actions.Functions,
              services: Any = None) -> None:
        self.obs_spec = obs_spec
        self.action_spec = action_spec
        self.services = services

    def reset(self) -> None:
        self.episodes += 1

    def step(self, obs: Any) -> list[actions.FunctionCall]:
        self.steps += 1
        self.reward += obs.reward
        return [actions.NO_OP()]
