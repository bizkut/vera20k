"""VeraEnv and its raw functions (RFC 0002 phase 3)."""
from __future__ import annotations

import pytest

from pyvera import run_configs
from pyvera.agents import random_agent
from pyvera.env import environment, run_loop
from pyvera.env.vera_env import Agent, Bot, VeraEnv
from pyvera.lib import actions, features
from pyvera.run_configs import lib as run_config_lib
from vera20k_api import raw_pb2


def test_raw_functions_take_each_target_form_and_encode_their_order():
    abilities = [
        raw_pb2.Ability(ability_id=0, name='Move', command=0,
                        target=raw_pb2.ABILITY_TARGET_CELL, takes_units=True),
        raw_pb2.Ability(ability_id=1, name='Guard', command=5,
                        target=raw_pb2.ABILITY_TARGET_ANY, takes_units=True),
        raw_pb2.Ability(ability_id=2, name='Produce_E1', command=9, type='E1',
                        target=raw_pb2.ABILITY_TARGET_NONE),
        raw_pb2.Ability(ability_id=3, name='SetOffline', command=28, factory_kind=0,
                        target=raw_pb2.ABILITY_TARGET_NONE, takes_units=True),
    ]
    functions = actions.raw_functions(abilities)
    assert [f.name for f in functions] == [
        'no_op', 'Move_pt', 'Guard_quick', 'Guard_pt', 'Guard_unit',
        'Produce_E1_quick', 'SetOffline_quick']
    assert functions.Guard_unit.args == (actions.UNIT_TAGS, actions.TARGET_UNIT_TAG)

    move = actions.to_order(functions, functions.Move_pt([7, 9], (40, 41)))
    assert (move.command, list(move.unit_tags), move.cell.x, move.cell.y) == (0, [7, 9], 40, 41)
    produce = actions.to_order(functions, functions.Produce_E1_quick())
    assert (produce.command, produce.type) == (9, 'E1')
    # The off switch is the number 0, which must still be sent.
    offline = actions.to_order(functions, functions.SetOffline_quick([3]))
    assert offline.WhichOneof('value') == 'factory_kind' and offline.factory_kind == 0
    assert actions.to_order(functions, actions.NO_OP()) is None
    with pytest.raises(ValueError):
        actions.to_order(functions, functions.Move_pt([7]))


@pytest.fixture()
def retail_config(server_binary):
    try:
        data_dir = run_config_lib.find_data_dir()
    except run_configs.RunConfigError as error:
        pytest.skip(str(error))
    return run_configs.get(server_binary, data_dir)


def test_a_random_agent_plays_a_truncated_episode_with_pinned_observations(retail_config):
    env = VeraEnv(map_name='XMP29U2.MAP', players=[Agent(), Bot()], step_mul=16,
                  game_steps_per_episode=320, random_seed=5,
                  discount=0.99, run_config=retail_config)
    with env:
        spec = env.observation_spec()[0]
        agent = random_agent.RandomAgent(seed=5)
        steps = list(run_loop.run_loop([agent], env, max_episodes=1))
    first, last = steps[0][0][0], steps[-1][0][0]
    assert first.step_type is environment.StepType.FIRST
    assert (first.reward, first.discount) == (0.0, 0.0)
    assert last.step_type is environment.StepType.LAST
    # Truncated by the episode's frame limit: the discount is kept.
    assert last.discount == 0.99
    assert int(last.observation['game_loop'][0]) == 320
    for (timesteps, _) in steps:
        observation = timesteps[0].observation
        for key, shape in spec.items():
            assert observation[key].ndim == len(shape), key
            assert all(want is None or have == want
                       for have, want in zip(observation[key].shape, shape)), key
    units = last.observation['raw_units']
    own = units[units[:, features.FeatureUnit.alliance] == raw_pb2.ALLIANCE_SELF]
    assert len(own) > 0 and (own[:, features.FeatureUnit.unit_type] > 0).all()
