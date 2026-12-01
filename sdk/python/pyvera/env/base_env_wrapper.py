"""A wrapper that forwards everything to the environment it wraps
(`pysc2.env.base_env_wrapper`)."""
from __future__ import annotations

from typing import Any, Sequence

from pyvera.env import environment


class BaseEnvWrapper(environment.Base):
    """Subclass and override what the wrapper changes."""

    def __init__(self, env: environment.Base) -> None:
        self._env = env

    def reset(self) -> Sequence[environment.TimeStep]:
        return self._env.reset()

    def step(self, actions: Sequence[Any]) -> Sequence[environment.TimeStep]:
        return self._env.step(actions)

    def observation_spec(self) -> Sequence[dict[str, tuple]]:
        return self._env.observation_spec()

    def action_spec(self) -> Sequence[Any]:
        return self._env.action_spec()

    def close(self) -> None:
        self._env.close()
