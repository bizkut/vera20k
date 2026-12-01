"""The environment interface, as `pysc2.env.environment` has it (RFC 0002
section 22): `TimeStep`, `StepType` and the `Base` every environment and
wrapper implements."""
from __future__ import annotations

import abc
import enum
from typing import Any, NamedTuple, Sequence


class StepType(enum.IntEnum):
    """Where a time step stands in its episode."""
    FIRST = 0  # the observation `reset` returns
    MID = 1
    LAST = 2  # the episode's final observation


class TimeStep(NamedTuple):
    """One agent's view of one step: what `reset` and `step` return per agent.

    `reward` and `discount` are those of the transition into this step: the
    first step has reward 0 and discount 0, as in `pysc2`.
    """
    step_type: StepType
    reward: float
    discount: float
    observation: Any

    def first(self) -> bool:
        return self.step_type is StepType.FIRST

    def mid(self) -> bool:
        return self.step_type is StepType.MID

    def last(self) -> bool:
        return self.step_type is StepType.LAST


class Base(metaclass=abc.ABCMeta):
    """An environment one or more agents play: `reset` starts an episode,
    `step` advances it. A `step` before the first `reset`, or after a last
    step, starts a new episode and ignores its actions."""

    @abc.abstractmethod
    def reset(self) -> Sequence[TimeStep]:
        """Start a new episode; one FIRST time step per agent."""

    @abc.abstractmethod
    def step(self, actions: Sequence[Any]) -> Sequence[TimeStep]:
        """Apply one action list per agent and advance; one time step each."""

    @abc.abstractmethod
    def observation_spec(self) -> Sequence[dict[str, tuple]]:
        """Per agent: each observation key and its shape (None for a
        variable length)."""

    @abc.abstractmethod
    def action_spec(self) -> Sequence[Any]:
        """Per agent: the functions it may call."""

    def close(self) -> None:
        """Release the environment's processes and connections."""

    def __enter__(self) -> 'Base':
        return self

    def __exit__(self, *unused: Any) -> None:
        self.close()

    def __del__(self) -> None:
        try:
            self.close()
        except Exception:  # noqa: BLE001 - interpreter shutdown
            pass
