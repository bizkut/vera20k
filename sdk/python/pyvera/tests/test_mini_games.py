"""The mini-games, their scripted agents and the vector environment's
watchdog (RFC 0002 phase 3)."""
from __future__ import annotations

import functools
import os
import subprocess
import time

import gymnasium
import numpy as np
import pytest

from pyvera import run_configs
from pyvera.agents import scripted_agent
from pyvera.env import run_loop
from pyvera.env.vec_env import SubprocVecEnv
from pyvera.env.vera_env import VeraEnv
from pyvera.lib import features
from pyvera.run_configs import lib as run_config_lib
from vera20k_api import api_pb2 as pb


class _Hangs(gymnasium.Env):
    """Hangs after `hang_after` steps, as a stuck game server would; with
    `die`, exits instead, as a crashed one would."""

    observation_space = gymnasium.spaces.Box(0, 1, (1,), np.float32)
    action_space = gymnasium.spaces.Discrete(2)

    def __init__(self, hang_after: int, die: bool = False) -> None:
        self._hang_after = hang_after
        self._die = die
        self._steps = 0
        # Stands in for the game server an environment starts.
        self._server = subprocess.Popen(['sleep', '600'])

    @property
    def server_pid(self) -> int:
        return self._server.pid

    def close(self) -> None:
        self._server.kill()
        self._server.wait()

    def reset(self, *, seed=None, options=None):
        self._steps = 0
        return np.zeros(1, np.float32), {}

    def step(self, action):
        self._steps += 1
        if self._steps > self._hang_after:
            if self._die:
                os._exit(1)
            time.sleep(3600)
        return np.ones(1, np.float32), 1.0, False, False, {}


def test_the_watchdog_replaces_a_hung_worker_and_discards_its_episode(tmp_path):
    log = tmp_path / 'episodes.jsonl'
    with SubprocVecEnv(functools.partial(_Hangs, 1), 2, step_timeout=2.0,
                       log_path=log) as envs:
        envs.reset()
        _, rewards, _, truncated, _ = envs.step([0, 0])
        assert rewards.tolist() == [1.0, 1.0] and not truncated.any()
        servers = [worker.server_pid for worker in envs._workers]
        observations, rewards, terminated, truncated, infos = envs.step([0, 0])
        # The hung environments' servers are stopped with their workers.
        assert all(_gone(pid) for pid in servers)
        # Both hung: each is replaced, its episode cut short and not scored.
        assert envs.restarts == 2
        assert rewards.tolist() == [0.0, 0.0]
        assert truncated.all() and not terminated.any()
        assert all(info['discarded'] for info in infos)
        assert observations.tolist() == [[0.0], [0.0]]
        # The replacements play on.
        _, rewards, _, truncated, _ = envs.step([0, 0])
        assert rewards.tolist() == [1.0, 1.0] and not truncated.any()
    assert log.read_text().count('"discarded": true') == 2


def _gone(pid: int) -> bool:
    """Whether process `pid` has exited, within ten seconds."""
    for _ in range(100):
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return True
        time.sleep(0.1)
    return False


def test_the_watchdog_replaces_a_worker_that_died_between_steps():
    with SubprocVecEnv(functools.partial(_Hangs, 0, True), 1, step_timeout=5.0) as envs:
        envs.reset()
        # The worker exits on this step; the next one finds its pipe closed.
        _, rewards, _, truncated, infos = envs.step([0])
        assert truncated.all() and infos[0]['discarded'] and envs.restarts == 1
        envs._workers[0].kill()
        _, rewards, _, truncated, infos = envs.step([0])
        assert truncated.all() and infos[0]['discarded'] and envs.restarts == 2


@pytest.fixture()
def retail_config(server_binary):
    try:
        data_dir = run_config_lib.find_data_dir()
    except run_configs.RunConfigError as error:
        pytest.skip(str(error))
    return run_configs.get(server_binary, data_dir)


def test_the_scripted_agent_scores_move_to_beacon_and_the_reward_is_the_score(retail_config):
    with VeraEnv(map_name='MoveToBeacon', random_seed=3, run_config=retail_config) as env:
        steps = list(run_loop.run_loop([scripted_agent.MoveToBeacon()], env, max_episodes=1))
    last = steps[-1][0][0]
    response = last.observation['_response_observation']()
    assert response.observation.score.score_type == pb.SCORE_TYPE_CURRICULUM
    score = int(last.observation['score_cumulative'][features.ScoreCumulative.score])
    # 120 game seconds: the GI reaches several beacons.
    assert int(last.observation['game_loop'][0]) == 1800
    assert score >= 2
    assert sum(timesteps[0].reward for timesteps, _ in steps) == score


def test_the_scripted_feature_agent_scores_move_to_beacon_through_the_screen(retail_config):
    interface = features.AgentInterfaceFormat(action_space=features.FEATURES)
    with VeraEnv(map_name='MoveToBeacon', random_seed=3, agent_interface_format=interface,
                 run_config=retail_config) as env:
        steps = list(run_loop.run_loop([scripted_agent.MoveToBeaconFeatures()], env,
                                       max_episodes=1))
    last = steps[-1][0][0]
    score = int(last.observation['score_cumulative'][features.ScoreCumulative.score])
    assert int(last.observation['game_loop'][0]) == 1800
    assert score >= 2
