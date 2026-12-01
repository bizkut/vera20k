"""A small PPO learner for `VeraGymEnv` (RFC 0002 section 23's learner
check). Needs the `learn` extra (torch).

The policy is pysc2's FullyConv shape: convolutions over the feature grids
give a logit per window cell for the point, and a dense head gives the
function and the value. A function that takes no point leaves the point out
of the action's log probability.

    python -m pyvera.bin.train_ppo --map MoveToBeacon --envs 4 --steps 200000
"""
from __future__ import annotations

import dataclasses
import time
from typing import Any, Callable, Sequence

import numpy as np
import torch
from torch import nn
from torch.distributions import Categorical


def pick_device(name: str = 'auto') -> torch.device:
    """`auto` takes CUDA, then Apple's MPS, then the CPU."""
    if name != 'auto':
        return torch.device(name)
    if torch.cuda.is_available():
        return torch.device('cuda')
    if torch.backends.mps.is_available():
        return torch.device('mps')
    return torch.device('cpu')


class FullyConv(nn.Module):

    def __init__(self, channels: int, height: int, width: int, functions: int,
                 points: tuple[int, int] | None = None) -> None:
        super().__init__()
        # The point logits on the action's grid (`VeraGymEnv`'s
        # `point_resolution`), pooled from the window's cells.
        self.points = points or (height, width)
        self.body = nn.Sequential(
            nn.Conv2d(channels, 16, 5, padding=2), nn.ReLU(),
            nn.Conv2d(16, 32, 3, padding=1), nn.ReLU())
        self.point = nn.Conv2d(32, 1, 1)
        # The dense head sees at most 16x16 cells, so a whole Skirmish map
        # costs no more than a mini-game's window.
        pooled = (min(height, 16), min(width, 16))
        self.dense = nn.Sequential(
            nn.AdaptiveAvgPool2d(pooled), nn.Flatten(),
            nn.Linear(32 * pooled[0] * pooled[1], 256), nn.ReLU())
        self.function = nn.Linear(256, functions)
        self.value = nn.Linear(256, 1)

    def forward(self, grids: torch.Tensor) -> tuple[torch.Tensor, torch.Tensor, torch.Tensor]:
        body = self.body(grids)
        dense = self.dense(body)
        point = self.point(body)
        if point.shape[-2:] != self.points:
            point = nn.functional.adaptive_avg_pool2d(point, self.points)
        return (self.function(dense), point.flatten(1), self.value(dense).squeeze(-1))


def gae(rewards: torch.Tensor, values: torch.Tensor, dones: torch.Tensor,
        valid: torch.Tensor, next_value: torch.Tensor, next_done: torch.Tensor,
        gamma: float, lam: float) -> torch.Tensor:
    """Generalized advantage estimates for a rollout of [step, env]
    tensors. `dones[step]` says the observation at `step` began a new
    episode; `next_value` and `next_done` are those of the observation after
    the last step. A step `valid` marks 0 (its worker was replaced) has no
    outcome: its advantage is 0, and the step before it bootstraps from the
    value of the state it reached, so no invented ending leaks backwards."""
    steps = rewards.shape[0]
    advantages = torch.zeros_like(rewards)
    last = torch.zeros_like(next_value)
    for step in reversed(range(steps)):
        following = next_value if step == steps - 1 else values[step + 1]
        not_done = 1.0 - (next_done if step == steps - 1 else dones[step + 1])
        delta = rewards[step] + gamma * following * not_done - values[step]
        last = (delta + gamma * lam * not_done * last) * valid[step]
        advantages[step] = last
    return advantages


@dataclasses.dataclass
class Config:
    steps: int = 200_000
    rollout: int = 128  # steps per environment per update
    epochs: int = 4
    minibatches: int = 4
    learning_rate: float = 2.5e-4
    gamma: float = 0.99
    gae_lambda: float = 0.95
    clip: float = 0.2
    entropy: float = 0.01
    value: float = 0.5
    max_grad_norm: float = 0.5
    seed: int = 1


class PPO:
    """Trains `FullyConv` on a vector of `VeraGymEnv`s (`SubprocVecEnv`)."""

    def __init__(self, envs: Any, uses_point: Sequence[bool], config: Config,
                 device: torch.device) -> None:
        self.envs = envs
        self.config = config
        self.device = device
        channels, height, width = envs.observation_space.shape
        functions, rows, columns = (int(n) for n in envs.action_space.nvec)
        self.width = columns
        torch.manual_seed(config.seed)
        self.model = FullyConv(channels, height, width, functions, (rows, columns)).to(device)
        self.optimizer = torch.optim.Adam(self.model.parameters(), lr=config.learning_rate,
                                          eps=1e-5)
        self.uses_point = torch.tensor(uses_point, dtype=torch.float32, device=device)

    def _evaluate(self, grids: torch.Tensor, function: torch.Tensor | None = None,
                  point: torch.Tensor | None = None):
        function_logits, point_logits, value = self.model(grids)
        function_dist = Categorical(logits=function_logits)
        point_dist = Categorical(logits=point_logits)
        if function is None:
            function = function_dist.sample()
            point = point_dist.sample()
        mask = self.uses_point[function]
        log_prob = function_dist.log_prob(function) + mask * point_dist.log_prob(point)
        entropy = function_dist.entropy() + mask * point_dist.entropy()
        return function, point, log_prob, entropy, value

    def act(self, grids: np.ndarray) -> np.ndarray:
        """Sampled `(function, y, x)` actions for a batch of observations."""
        with torch.no_grad():
            function, point, _, _, _ = self._evaluate(
                torch.as_tensor(grids, device=self.device))
        point = point.cpu().numpy()
        return np.stack([function.cpu().numpy(), point // self.width, point % self.width], 1)

    def train(self, on_episode: Callable[[dict[str, Any]], None] | None = None) -> None:
        config, envs, device = self.config, self.envs, self.device
        count = envs.count
        shape = (config.rollout, count)
        grids_buffer = torch.zeros(shape + envs.observation_space.shape, device=device)
        functions = torch.zeros(shape, dtype=torch.long, device=device)
        points = torch.zeros(shape, dtype=torch.long, device=device)
        log_probs = torch.zeros(shape, device=device)
        rewards = torch.zeros(shape, device=device)
        dones = torch.zeros(shape, device=device)
        values = torch.zeros(shape, device=device)
        # 0 for a step whose worker was replaced: it has no outcome to learn.
        valid = torch.ones(shape, device=device)
        observation, _ = envs.reset(seed=config.seed)
        grids = torch.as_tensor(observation, device=device)
        done = torch.zeros(count, device=device)
        updates = max(1, config.steps // (config.rollout * count))
        started = time.monotonic()
        for update in range(updates):
            valid.fill_(1.0)
            for step in range(config.rollout):
                grids_buffer[step], dones[step] = grids, done
                with torch.no_grad():
                    function, point, log_prob, _, value = self._evaluate(grids)
                functions[step], points[step] = function, point
                log_probs[step], values[step] = log_prob, value
                point_np = point.cpu().numpy()
                action = np.stack([function.cpu().numpy(), point_np // self.width,
                                   point_np % self.width], 1)
                observation, reward, terminated, truncated, infos = envs.step(action)
                reward = torch.as_tensor(reward, device=device)
                for index, info in enumerate(infos):
                    if info.get('discarded'):
                        valid[step, index] = 0.0
                    elif truncated[index] and not terminated[index] \
                            and 'final_observation' in info:
                        # Cut by the time limit, not ended: the value of the
                        # state it was cut in stands for the rest.
                        with torch.no_grad():
                            final = torch.as_tensor(info['final_observation'],
                                                    device=device).unsqueeze(0)
                            reward[index] += config.gamma * self.model(final)[2][0]
                rewards[step] = reward
                grids = torch.as_tensor(observation, device=device)
                done = torch.as_tensor(terminated | truncated, dtype=torch.float32,
                                       device=device)
                for info in infos:
                    if 'episode' in info and on_episode is not None:
                        on_episode(info['episode'])
            with torch.no_grad():
                next_value = self.model(grids)[2]
            advantages = gae(rewards, values, dones, valid, next_value, done,
                             config.gamma, config.gae_lambda)
            returns = advantages + values
            flat = lambda tensor: tensor.reshape((-1,) + tensor.shape[2:])  # noqa: E731
            batch = [flat(t) for t in (grids_buffer, functions, points, log_probs,
                                       advantages, returns, valid)]
            size = config.rollout * count
            minibatch = max(1, size // config.minibatches)
            for _ in range(config.epochs):
                order = torch.randperm(size, device=device)
                for start in range(0, size, minibatch):
                    index = order[start:start + minibatch]
                    b_grids, b_function, b_point, b_log_prob, b_advantage, b_return, b_valid = (
                        tensor[index] for tensor in batch)
                    if b_valid.sum() == 0:
                        continue
                    _, _, log_prob, entropy, value = self._evaluate(b_grids, b_function, b_point)
                    kept = b_valid.sum()
                    mean = (b_advantage * b_valid).sum() / kept
                    std = (((b_advantage - mean) ** 2 * b_valid).sum() / kept).sqrt()
                    b_advantage = (b_advantage - mean) / (std + 1e-8)
                    ratio = (log_prob - b_log_prob).exp()
                    policy_loss = torch.max(
                        -b_advantage * ratio,
                        -b_advantage * ratio.clamp(1 - config.clip, 1 + config.clip))
                    loss = ((policy_loss + config.value * (value - b_return).pow(2)
                             - config.entropy * entropy) * b_valid).sum() / kept
                    self.optimizer.zero_grad()
                    loss.backward()
                    nn.utils.clip_grad_norm_(self.model.parameters(), config.max_grad_norm)
                    self.optimizer.step()
            steps = (update + 1) * size
            print(f'update {update + 1}/{updates}: {steps} steps, '
                  f'{steps / (time.monotonic() - started):.0f} steps/s', flush=True)
