"""The PPO learner's advantage estimates (`pyvera.agents.ppo.gae`)."""
from __future__ import annotations

import pytest

torch = pytest.importorskip('torch')

from pyvera.agents import ppo  # noqa: E402


def test_a_replaced_workers_step_does_not_reach_the_steps_before_it():
    # One environment, three steps; the worker was replaced at step 2, which
    # the vector reports as reward 0 and a truncated end.
    rewards = torch.tensor([[1.0], [0.0], [0.0]])
    values = torch.tensor([[2.0], [3.0], [5.0]])
    dones = torch.zeros(3, 1)
    valid = torch.tensor([[1.0], [1.0], [0.0]])
    advantages = ppo.gae(rewards, values, dones, valid, next_value=torch.tensor([7.0]),
                         next_done=torch.tensor([1.0]), gamma=0.5, lam=1.0)
    # Step 1 bootstraps from the value of the state it reached (5), not from
    # the failed step's invented zero-return ending.
    assert advantages[2].item() == 0.0
    assert advantages[1].item() == pytest.approx(0.0 + 0.5 * 5.0 - 3.0)
    assert advantages[0].item() == pytest.approx((1.0 + 0.5 * 3.0 - 2.0) + 0.5 * (-0.5))
