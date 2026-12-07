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

`map_name` is a `pyvera.maps` name or `Map`: a mini-game's own defaults
(players, `step_mul`, episode length, score column, options) fill whatever
the caller leaves as None.

Matches are created without the debug surface; `allow_debug` opts in (an
administrator's tools: state hashes, debug commands).

`agent_interface_format` chooses the interface (`features.AgentInterfaceFormat`):
the raw one by default, or the feature-layer one (`action_space=FEATURES`),
whose actions are `FUNCTIONS` at screen and minimap points and whose
observation adds the screen and minimap layers and `available_actions`. Its
functions' ids hold for the match's rules hash
(`action_spec()[0].rules_hash`); `screen_features` and `minimap_features` are
the match's plane tables with their scales. A step's calls are lowered through
the observation the step starts from and sent as one batch: a call that
reads the selection, armed pointer or camera an earlier call of the step
changes is refused before anything is sent (`actions.check_step`).
"""
from __future__ import annotations

import dataclasses
import random
from typing import Any, Sequence

import numpy as np

from pyvera import maps, run_configs
from pyvera.env import environment
from pyvera.env.enums import Difficulty
from pyvera.lib import actions as actions_lib
from pyvera.lib import features, remote_controller
from pyvera.lib import matchups as matchups_lib
from vera20k_api import api_pb2 as pb, raw_pb2


class Services:
    """What `VeraEnv` offers its agents beyond the specs (`BaseAgent.
    services`): the current match's static tables and its read-only
    queries. Both follow the environment from match to match."""

    def __init__(self, env: 'VeraEnv') -> None:
        self._env = env

    @property
    def static_data(self) -> raw_pb2.ResponseData:
        """The match's `RequestData`: unit types, weapons, warheads,
        superweapons, names and abilities, fixed for its rules hash."""
        return self._env._static_data

    @property
    def matchups(self) -> 'matchups_lib.Matchups':
        """`pyvera.lib.matchups.Matchups` over the static data."""
        return self._env._matchups

    def query(self, queries: Sequence[raw_pb2.Query]) -> raw_pb2.ResponseQuery:
        """`RequestQuery` now, between steps: pathing, placement,
        buildable, engage, threat."""
        return self._env.controller.query(queries)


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

    def __init__(self, *, map_name: str | maps.Map,
                 players: Sequence[Agent | Bot] | None = None,
                 step_mul: int | None = None, game_steps_per_episode: int | None = None,
                 score_index: int | None = None, score_multiplier: float | None = None,
                 discount: float = 1.0, discount_zero_after_timeout: bool = False,
                 random_seed: int | None = None,
                 options: pb.GameOptions | None = None,
                 action_delay_frames: int = 0,
                 allow_debug: bool = False,
                 agent_interface_format: features.AgentInterfaceFormat | None = None,
                 run_config: run_configs.RunConfig | None = None) -> None:
        spec = map_name if isinstance(map_name, maps.Map) else maps.get(map_name)
        if players is None:
            players = [Agent(country=spec.country)] + [Bot() for _ in range(spec.players - 1)]
        step_mul = spec.step_mul if step_mul is None else step_mul
        agents = [player for player in players if isinstance(player, Agent)]
        if len(agents) != 1:
            # Several seats in one match are RFC 0002 phase 4.
            raise ValueError('VeraEnv plays exactly one Agent')
        if step_mul < 1:
            raise ValueError('step_mul must be at least 1')
        self._map = spec
        self._players = list(players)
        self._step_mul = step_mul
        self._game_steps = (spec.game_steps_per_episode if game_steps_per_episode is None
                            else game_steps_per_episode)
        self._score_index = spec.score_index if score_index is None else score_index
        self._score_multiplier = (spec.score_multiplier if score_multiplier is None
                                  else score_multiplier)
        self._discount = discount
        self._discount_zero_after_timeout = discount_zero_after_timeout
        self._random = random.Random(random_seed)
        self._options = spec.options() if options is None else options
        self._action_delay = action_delay_frames
        self._allow_debug = allow_debug
        self._format = agent_interface_format or features.AgentInterfaceFormat()
        if self._format.action_space not in (features.RAW, features.FEATURES):
            raise ValueError(f'unknown action space {self._format.action_space!r}')
        self._layers: features.FeatureLayers | None = None
        self._last_response: pb.ResponseObservation | None = None
        self._issue_errors: list[list[int]] = []
        self._server = (run_config or run_configs.get()).start()
        self._controller = self._server.controller
        self._episode = 0
        self._last: environment.TimeStep | None = None
        self._last_score: np.ndarray | None = None
        # From 1: an action id of 0 is a label's unset one (an untracked
        # row label), never an issued action.
        self._next_action_id = 1
        self._action_functions: dict[int, int] = {}
        self._features: features.Features | None = None
        self._functions: actions_lib.Functions | None = None
        self._fresh: pb.ResponseObservation | None = None
        self._match_info: dict[str, Any] = {}
        self._static_data = raw_pb2.ResponseData()
        self._matchups: matchups_lib.Matchups | None = None
        self.services = Services(self)
        # The first match loads now, so the specs are known before `reset`.
        self._fresh = self._start_match()

    # --- environment.Base --------------------------------------------------

    def observation_spec(self) -> list[dict[str, tuple]]:
        spec = features.observation_spec()
        if self._features_interface:
            spec.update(features.feature_observation_spec(
                self._format.screen, self._format.minimap))
        return [spec]

    @property
    def screen_features(self) -> tuple[features.Feature, ...]:
        """The feature-layer interface's screen planes with the current
        match's scales (`features.match_screen_features`)."""
        if self._layers is None:
            raise ValueError('the raw interface has no screen layers')
        return self._layers.screen_features

    @property
    def minimap_features(self) -> tuple[features.Feature, ...]:
        """The feature-layer interface's minimap planes with the current
        match's scales (`features.minimap_features`)."""
        if self._layers is None:
            raise ValueError('the raw interface has no minimap layers')
        return self._layers.minimap_features

    @property
    def _features_interface(self) -> bool:
        return self._format.action_space == features.FEATURES

    def action_spec(self) -> list[actions_lib.Functions]:
        assert self._functions is not None
        return [self._functions]

    @property
    def match_info(self) -> dict[str, Any]:
        """What identifies the current match, for episode logs: build and
        protocol, rules hash, map and its SHA-256, seed, the resolved
        players, the interface and its step settings."""
        return dict(self._match_info)

    @property
    def server_pid(self) -> int | None:
        """The process id of the game server this environment owns, for a
        supervisor that must stop it (`SubprocVecEnv`)."""
        return self._server.pid if self._server is not None else None

    def reseed(self, seed: int) -> None:
        """Draw the next matches' seeds from `seed`; the match already
        loaded for the next `reset` keeps its own."""
        self._random = random.Random(seed)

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
        response = self._observe()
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
            self._map.name, setups, random_seed=self._random.randrange(1, 2**31),
            allow_debug=self._allow_debug, options=self._options)
        if self._map.path is not None:
            request.ClearField('installed_map')
            request.map_data.name = self._map.path.name
            request.map_data.data = self._map.data()
        if self._game_steps:
            # The server truncates too, so the last observation is its own.
            request.max_game_loops = self._game_steps
        request.action_delay_frames = self._action_delay
        created = controller.create_game(request)
        player_id = controller.join_game(
            created.seat_tokens[0], interface=self._format.interface_options()).player_id
        data = controller.data(unit_types=True, weapons=True, warheads=True,
                               superweapons=True, names=True, abilities=True)
        if data.rules_hash != self._static_data.rules_hash or self._matchups is None:
            self._static_data = data
            self._matchups = matchups_lib.Matchups(data)
        self._action_functions = {}
        info = controller.game_info()
        if self._features_interface:
            self._functions = actions_lib.match_feature_functions(
                data, info, self._format.screen, self._format.minimap)
            houses = actions_lib.match_houses(info)
            self._layers = features.FeatureLayers(
                self._format.screen, self._format.minimap, self._functions,
                {unit.name: unit.type_id + 1 for unit in data.unit_types},
                features.match_screen_features(data, houses),
                features.minimap_features(houses))
        else:
            self._functions = actions_lib.raw_functions(data.abilities)
        start_raw = info.start_raw
        self._match_info = {
            'build': info.build.game_version,
            'api': info.build.api_version,
            'rules_hash': f'{info.rules_hash:016x}',
            'map': info.map.name,
            'map_sha256': info.map.sha256,
            'seed': info.random_seed,
            'players': [
                {'id': player.player_id, 'type': pb.PlayerType.Name(player.type),
                 'country': player.country,
                 'difficulty': pb.Difficulty.Name(player.difficulty)}
                for player in info.player_info if player.type != pb.PLAYER_TYPE_UNSPECIFIED],
            'interface': self._format.action_space,
            'step_mul': self._step_mul,
            'game_steps_per_episode': self._game_steps,
            'action_delay_frames': info.action_delay_frames,
        }
        self._features = features.Features(
            data, start_raw, player_id, self._action_functions)
        if self._map.warmup_frames:
            controller.step(self._map.warmup_frames)
        return self._observe()

    def _observe(self) -> pb.ResponseObservation:
        return self._controller.observe(spatial_layers=self._features_interface)

    def _issue(self, calls: Sequence[actions_lib.FunctionCall]) -> None:
        assert self._functions is not None
        if self._features_interface:
            self._issue_features(calls)
            return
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

    def _issue_features(self, calls: Sequence[actions_lib.FunctionCall]) -> None:
        """Lower the step's calls through the observation the step starts
        from and stage their actions as one batch: the server admits or
        refuses them together. A selection and an order the server gives to
        its current selection share a step; a call whose lowering reads the
        selection, pointer or camera an earlier call changes is refused here
        before anything is sent (`actions.check_step`). After such a change
        the server alone decides a call's availability."""
        assert self._functions is not None and self._last is not None
        assert self._last_response is not None
        after_change = actions_lib.check_step(self._functions, calls)
        context = actions_lib.LoweringContext.from_observation(
            self._last_response.observation)
        available = set(int(i) for i in self._last.observation['available_actions'])
        for call, changed in zip(calls, after_change):
            if self._format.ensure_available_actions and not changed and \
                    call.function not in available:
                raise ValueError(f'function {self._functions[call.function].name} is not available')
        lowered = [(call, actions_lib.to_actions(self._functions, call, context))
                   for call in calls]
        staged = []
        for call, batch in lowered:
            for action in batch:
                action.action_id = self._next_action_id
                self._next_action_id += 1
                self._action_functions[action.action_id] = call.function
                staged.append(action)
        if staged:
            answer = self._controller.actions(staged)
            # Refused at issue: the next observation's `action_result`
            # reports them beside the late errors, with the row an order
            # names and -1 for an interface action.
            rows = {action.action_id: action.order.command if action.HasField('order') else -1
                    for action in staged}
            self._issue_errors.extend(
                [result.action_id, result.code, rows.get(result.action_id, -1)]
                for result in answer.result if result.code != raw_pb2.ACTION_RESULT_SUCCESS)

    def _transform(self, response: pb.ResponseObservation) -> dict[str, Any]:
        assert self._features is not None
        self._last_response = response
        observation = self._features.transform_obs(response)
        if self._layers is not None:
            observation.update(self._layers.transform(response))
            if self._issue_errors:
                observation['action_result'] = np.concatenate([
                    np.array(self._issue_errors, dtype=np.int64),
                    observation['action_result']])
                self._issue_errors = []
        return observation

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
