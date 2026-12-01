"""`VeraEnv`: one agent's raw interface against the game's computers
(`pysc2.env.sc2_env.SC2Env`, RFC 0002 sections 13 and 22).

The environment owns one headless server (`run_configs.get().start()`) and
plays one match per episode on it. Each step stages the agent's actions,
runs `step_mul` frames and observes. The match's own result ends an episode
(terminated); `game_steps_per_episode` truncates it.

Rewards follow `pysc2`: `score_index` -1 gives the outcome at the last step
(+1 victory, -1 defeat, 0 otherwise); an index into
`features.ScoreCumulative` gives that column's change each step. Either is
multiplied by `score_multiplier`. The first step has reward 0 and discount
0; a terminated last step has discount 0, and a truncated one keeps
`discount` unless `discount_zero_after_timeout`.

Matches are created without the debug surface; `allow_debug` opts in (an
administrator's tools: state hashes, debug commands).
"""
from __future__ import annotations

import dataclasses
import random
from typing import Any, Sequence

import numpy as np

from pyvera import run_configs
from pyvera.env import environment
from pyvera.env.enums import Difficulty
from pyvera.lib import actions as actions_lib
from pyvera.lib import features, remote_controller
from vera20k_api import api_pb2 as pb, raw_pb2


@dataclasses.dataclass(frozen=True)
class Agent:
    """The seat the environment's agent plays."""
    country: int | None = None
    name: str = 'Agent'


@dataclasses.dataclass(frozen=True)
class Bot:
    """A computer player."""
    country: int | None = None
    difficulty: Difficulty = Difficulty.EASY


class VeraEnv(environment.Base):
    """A match of `map_name` for one `Agent` and any number of `Bot`s."""

    def __init__(self, *, map_name: str, players: Sequence[Agent | Bot],
                 step_mul: int = 8, game_steps_per_episode: int = 0,
                 score_index: int = -1, score_multiplier: float = 1.0,
                 discount: float = 1.0, discount_zero_after_timeout: bool = False,
                 random_seed: int | None = None,
                 options: pb.GameOptions | None = None,
                 action_delay_frames: int = 0,
                 allow_debug: bool = False,
                 run_config: run_configs.RunConfig | None = None) -> None:
        agents = [player for player in players if isinstance(player, Agent)]
        if len(agents) != 1:
            # Several seats in one match are RFC 0002 phase 4.
            raise ValueError('VeraEnv plays exactly one Agent')
        if step_mul < 1:
            raise ValueError('step_mul must be at least 1')
        self._map_name = map_name
        self._players = list(players)
        self._step_mul = step_mul
        self._game_steps = game_steps_per_episode
        self._score_index = score_index
        self._score_multiplier = score_multiplier
        self._discount = discount
        self._discount_zero_after_timeout = discount_zero_after_timeout
        self._random = random.Random(random_seed)
        self._options = options
        self._action_delay = action_delay_frames
        self._allow_debug = allow_debug
        self._server = (run_config or run_configs.get()).start()
        self._controller = self._server.controller
        self._episode = 0
        self._last: environment.TimeStep | None = None
        self._last_score: np.ndarray | None = None
        self._next_action_id = 0
        self._action_functions: dict[int, int] = {}
        self._features: features.Features | None = None
        self._functions: actions_lib.Functions | None = None
        self._fresh: pb.ResponseObservation | None = None
        # The first match loads now, so the specs are known before `reset`.
        self._fresh = self._start_match()

    # --- environment.Base --------------------------------------------------

    def observation_spec(self) -> list[dict[str, tuple]]:
        return [features.observation_spec()]

    def action_spec(self) -> list[actions_lib.Functions]:
        assert self._functions is not None
        return [self._functions]

    @property
    def controller(self) -> remote_controller.RemoteController:
        """The connection the environment plays through."""
        return self._controller

    def reset(self) -> list[environment.TimeStep]:
        response = self._fresh if self._fresh is not None else self._start_match()
        self._fresh = None
        self._episode += 1
        observation = self._transform(response)
        self._last_score = observation['score_cumulative']
        self._last = environment.TimeStep(
            environment.StepType.FIRST, 0.0, 0.0, observation)
        return [self._last]

    def step(self, actions: Sequence[Sequence[actions_lib.FunctionCall]]
             ) -> list[environment.TimeStep]:
        if self._last is None or self._last.last():
            return self.reset()
        if len(actions) != 1:
            raise ValueError('step takes one action list per agent')
        self._issue(actions[0])
        frames = self._step_mul
        if self._game_steps:
            loop = int(self._last.observation['game_loop'][0])
            frames = max(1, min(frames, self._game_steps - loop))
        self._controller.step(frames)
        response = self._controller.observe()
        observation = self._transform(response)
        loop = int(observation['game_loop'][0])
        ended = response.end_reason != pb.END_REASON_UNSPECIFIED
        truncated = (not ended and self._game_steps and loop >= self._game_steps) or \
            response.end_reason == pb.END_REASON_LOOP_LIMIT
        last = ended or bool(truncated)
        reward = self._reward(response, observation, last)
        if not last:
            discount = self._discount
        elif truncated:
            discount = 0.0 if self._discount_zero_after_timeout else self._discount
        else:
            discount = 0.0
        step_type = environment.StepType.LAST if last else environment.StepType.MID
        self._last = environment.TimeStep(step_type, reward, discount, observation)
        return [self._last]

    def close(self) -> None:
        server = getattr(self, '_server', None)
        if server is not None:
            self._server = None
            server.close()

    # --- matches -----------------------------------------------------------

    def _start_match(self) -> pb.ResponseObservation:
        controller = self._controller
        if controller.status in (pb.STATUS_INIT_GAME, pb.STATUS_IN_GAME):
            controller.leave()
        setups = []
        for player in self._players:
            if isinstance(player, Agent):
                setups.append(remote_controller.player_setup(
                    pb.PLAYER_TYPE_PARTICIPANT, name=player.name, country=player.country))
            else:
                setups.append(remote_controller.player_setup(
                    pb.PLAYER_TYPE_COMPUTER, country=player.country,
                    difficulty=int(player.difficulty)))
        request = remote_controller.create_request(
            self._map_name, setups, random_seed=self._random.randrange(1, 2**31),
            allow_debug=self._allow_debug, options=self._options)
        if self._game_steps:
            # The server truncates too, so the last observation is its own.
            request.max_game_loops = self._game_steps
        request.action_delay_frames = self._action_delay
        created = controller.create_game(request)
        player_id = controller.join_game(created.seat_tokens[0]).player_id
        data = controller.data(unit_types=True, abilities=True)
        self._functions = actions_lib.raw_functions(data.abilities)
        self._action_functions = {}
        start_raw = controller.game_info().start_raw
        self._features = features.Features(
            data, start_raw, player_id, self._action_functions)
        return controller.observe()

    def _issue(self, calls: Sequence[actions_lib.FunctionCall]) -> None:
        assert self._functions is not None
        staged = []
        for call in calls:
            order = actions_lib.to_order(self._functions, call)
            if order is None:
                continue
            action_id = self._next_action_id
            self._next_action_id += 1
            self._action_functions[action_id] = call.function
            staged.append(raw_pb2.Action(action_id=action_id, order=order))
        if staged:
            self._controller.actions(staged)

    def _transform(self, response: pb.ResponseObservation) -> dict[str, Any]:
        assert self._features is not None
        return self._features.transform_obs(response)

    def _reward(self, response: pb.ResponseObservation, observation: dict[str, Any],
                last: bool) -> float:
        if self._score_index < 0:
            if not last:
                return 0.0
            outcome = 0.0
            seat = int(observation['player'][features.Player.player_id])
            for result in response.player_result:
                if result.player_id == seat:
                    outcome = {pb.RESULT_VICTORY: 1.0, pb.RESULT_DEFEAT: -1.0}.get(
                        result.result, 0.0)
            return outcome * self._score_multiplier
        score = observation['score_cumulative']
        previous = self._last_score if self._last_score is not None else score
        self._last_score = score
        return float(score[self._score_index] - previous[self._score_index]) * \
            self._score_multiplier
