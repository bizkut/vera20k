"""Gymnasium environments in worker processes, stepped together, with a
watchdog (RFC 0002 section 22). Needs the `gym` extra.

    from functools import partial
    from pyvera.env.gym import VeraGymEnv
    envs = SubprocVecEnv(partial(VeraGymEnv, 'MoveToBeacon'), count=4,
                         log_path='episodes.jsonl')
    observations, infos = envs.reset(seed=1)
    observations, rewards, terminated, truncated, infos = envs.step(actions)

Each worker owns one environment, and so its own game server. A worker that
does not answer within `step_timeout` seconds, or dies, is killed and
replaced; its episode ends there with no result invented for it: that step
reports `truncated`, reward 0 and `info['discarded']`, with the
replacement's first observation, and a learner should not train on that
step (`pyvera.agents.ppo` masks it). After `MAX_REPLACEMENTS` failed
replacements in a row the vector raises. A finished episode resets in place: its step returns the next
episode's first observation, the last one in `info['final_observation']`.

`log_path` appends one JSON line per finished or discarded episode: the
worker, its episode count and whether it was discarded; a finished one also
its `info['episode']` (return, length, score, frames, the match's
identity), a discarded one the reason.
"""
from __future__ import annotations

import json
import multiprocessing
import time
from multiprocessing.connection import Connection
from pathlib import Path
from typing import Any, Callable

import gymnasium
import numpy as np

# Replacements of one worker tried in a row before the vector gives up.
MAX_REPLACEMENTS = 3


def _worker(connection: Connection, make_env: Callable[[], gymnasium.Env]) -> None:
    env = make_env()
    try:
        while True:
            command, value = connection.recv()
            if command == 'reset':
                connection.send(env.reset(seed=value))
            elif command == 'step':
                connection.send(env.step(value))
            elif command == 'spaces':
                connection.send((env.observation_space, env.action_space))
            elif command == 'get':
                connection.send(getattr(env, value))
            elif command == 'close':
                break
    except (EOFError, KeyboardInterrupt):
        pass
    finally:
        env.close()


class _Worker:
    def __init__(self, context: Any, make_env: Callable[[], gymnasium.Env]) -> None:
        self.connection, child = context.Pipe()
        self.process = context.Process(target=_worker, args=(child, make_env), daemon=True)
        self.process.start()
        child.close()

    def call(self, command: str, value: Any, timeout: float) -> Any:
        """The worker's answer; raises TimeoutError or EOFError when it gives
        none."""
        self.connection.send((command, value))
        if not self.connection.poll(timeout):
            raise TimeoutError(command)
        return self.connection.recv()

    def kill(self) -> None:
        if self.process.is_alive():
            self.process.kill()
        self.process.join(timeout=10)
        self.connection.close()


class SubprocVecEnv:

    def __init__(self, make_env: Callable[[], gymnasium.Env], count: int, *,
                 step_timeout: float = 60.0, start_timeout: float = 180.0,
                 log_path: str | Path | None = None) -> None:
        if count < 1:
            raise ValueError('count must be at least 1')
        self._context = multiprocessing.get_context('spawn')
        self._make_env = make_env
        self._step_timeout = step_timeout
        self._start_timeout = start_timeout
        self._log_path = Path(log_path) if log_path is not None else None
        self._workers = [_Worker(self._context, make_env) for _ in range(count)]
        self.observation_space, self.action_space = self._workers[0].call(
            'spaces', None, start_timeout)
        self.count = count
        self._episodes = [0] * count
        self._seeds: list[int | None] = [None] * count
        self.restarts = 0

    def reset(self, *, seed: int | None = None) -> tuple[np.ndarray, list[dict[str, Any]]]:
        results = []
        for index in range(self.count):
            self._seeds[index] = None if seed is None else seed + index
            results.append(self._reset(index, self._seeds[index]))
        observations, infos = zip(*results)
        return np.stack(observations), list(infos)

    def step(self, actions: Any) -> tuple[np.ndarray, np.ndarray, np.ndarray, np.ndarray,
                                         list[dict[str, Any]]]:
        sent = []
        for worker, action in zip(self._workers, actions):
            try:
                worker.connection.send(('step', action))
                sent.append(None)
            except OSError as error:
                # A worker that died between steps: its pipe is closed.
                sent.append(error)
        results = []
        deadline = time.monotonic() + self._step_timeout
        for index, worker in enumerate(self._workers):
            try:
                if sent[index] is not None:
                    raise sent[index]
                if not worker.connection.poll(max(0.0, deadline - time.monotonic())):
                    raise TimeoutError('step')
                observation, reward, terminated, truncated, info = worker.connection.recv()
            except (TimeoutError, EOFError, OSError) as error:
                observation, info = self._replace(index, error)
                results.append((observation, 0.0, False, True, info))
                continue
            if terminated or truncated:
                self._log(index, info.get('episode', {}), discarded=False)
                info['final_observation'] = observation
                observation, _ = self._reset(index, None)
            results.append((observation, reward, terminated, truncated, info))
        observations, rewards, terminated, truncated, infos = zip(*results)
        return (np.stack(observations), np.array(rewards, dtype=np.float32),
                np.array(terminated), np.array(truncated), list(infos))

    def get(self, name: str) -> Any:
        """Attribute `name` of the first worker's environment."""
        return self._workers[0].call('get', name, self._step_timeout)

    def close(self) -> None:
        for worker in self._workers:
            try:
                worker.connection.send(('close', None))
            except OSError:
                pass
            worker.process.join(timeout=30)
            worker.kill()

    def __enter__(self) -> 'SubprocVecEnv':
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()

    # --- workers -----------------------------------------------------------

    def _reset(self, index: int, seed: int | None) -> tuple[np.ndarray, dict[str, Any]]:
        try:
            return self._workers[index].call('reset', seed, self._start_timeout)
        except (TimeoutError, EOFError, OSError) as error:
            return self._replace(index, error)

    def _replace(self, index: int, error: BaseException) -> tuple[np.ndarray, dict[str, Any]]:
        """Kill worker `index` and start another until one resets; its
        episode is lost. Gives up after `MAX_REPLACEMENTS` in a row."""
        reason = f'{type(error).__name__}: {error}'
        for _ in range(MAX_REPLACEMENTS):
            self._log(index, {}, discarded=True, reason=reason)
            self._workers[index].kill()
            self.restarts += 1
            self._workers[index] = _Worker(self._context, self._make_env)
            try:
                observation, info = self._workers[index].call(
                    'reset', None, self._start_timeout)
            except (TimeoutError, EOFError, OSError) as failure:
                reason = f'replacement failed: {type(failure).__name__}: {failure}'
                continue
            info['discarded'] = True
            return observation, info
        raise RuntimeError(f'worker {index}: {MAX_REPLACEMENTS} replacements in a row failed '
                           f'({reason})')

    def _log(self, index: int, episode: dict[str, Any], *, discarded: bool,
             reason: str = '') -> None:
        self._episodes[index] += 1
        if self._log_path is None:
            return
        line = {'worker': index, 'episode': self._episodes[index], 'discarded': discarded,
                **episode}
        if reason:
            line['reason'] = reason
        with self._log_path.open('a', encoding='utf-8') as log:
            log.write(json.dumps(line) + '\n')
