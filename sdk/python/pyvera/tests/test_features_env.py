"""`VeraEnv`'s feature-layer interface end to end (RFC 0002 sections 11, 12
and 22): screen and minimap layers in, `FUNCTIONS` at screen and minimap
points out."""
from __future__ import annotations

import json

import numpy as np
import pytest

from pyvera import run_configs
from pyvera.agents import random_agent
from pyvera.bin import replay_actions
from pyvera.env import run_loop
from pyvera.env.gym import VeraFeatureGymEnv
from pyvera.env.vera_env import VeraEnv
from pyvera.lib import actions, features
from pyvera.run_configs import lib as run_config_lib
from vera20k_api import api_pb2 as pb, raw_pb2

_PLANES = {feature.name: feature.index for feature in features.SCREEN_FEATURES}
_MINIMAP = {feature.name: feature.index for feature in features.MINIMAP_FEATURES}


@pytest.fixture()
def retail_config(server_binary):
    try:
        data_dir = run_config_lib.find_data_dir()
    except run_configs.RunConfigError as error:
        pytest.skip(str(error))
    return run_configs.get(server_binary, data_dir)


def _bin(screen: np.ndarray, mask: np.ndarray) -> tuple[int, int] | None:
    """The (x, y) of the first bin of `mask`, or None."""
    ys, xs = np.nonzero(mask)
    return (int(xs[0]), int(ys[0])) if len(xs) else None


def _available(timestep, function) -> bool:
    return function.id in set(timestep.observation['available_actions'].tolist())


def test_move_to_beacon_through_the_screen(retail_config):
    # The stock 64 x 64 grid over the stock 856 x 736 viewport: bins of about
    # 13 x 11 pixels, a cell 60 x 30. The camera opens on the GI.
    interface = features.AgentInterfaceFormat(action_space=features.FEATURES)
    with VeraEnv(map_name='MoveToBeacon', random_seed=3, agent_interface_format=interface,
                 run_config=retail_config) as env:
        functions = env.action_spec()[0]
        assert functions.rules_hash and functions[: len(actions.GENERAL_FUNCTIONS)] == list(
            actions.GENERAL_FUNCTIONS)
        spec = env.observation_spec()[0]
        planes = {feature.name: feature for feature in env.screen_features}
        assert planes['ground_unit_type'].scale == len(env.services.static_data.unit_types) + 1
        timestep = env.reset()[0]
        screen = timestep.observation['feature_screen']
        assert screen.shape == spec['feature_screen'] and screen.dtype == np.int32
        relative = screen[_PLANES['ground_player_relative']]
        gi = _bin(screen, relative == raw_pb2.ALLIANCE_SELF)
        assert gi is not None, 'the GI shows on the screen'
        beacon = _bin(screen, relative == raw_pb2.ALLIANCE_NEUTRAL)
        assert beacon is not None, 'the beacon shows beside the GI'

        def cells(step) -> dict[int, tuple[int, int]]:
            units = step.observation['raw_units']
            return {int(row[features.FeatureUnit.alliance]): (
                int(row[features.FeatureUnit.cell_x]), int(row[features.FeatureUnit.cell_y]))
                for row in units}

        beacon_cell = cells(timestep)[raw_pb2.ALLIANCE_NEUTRAL]
        # Nothing selected: no order to give yet; but a selection and the
        # order the server gives to it share a step.
        assert not _available(timestep, functions.Move_screen)
        timestep = env.step([[functions.select_point(0, gi), functions.Move_screen(beacon)]])[0]
        # Issued ids start at 1 (0 is a label's unset id): each executed
        # action names the call it came from.
        executed = timestep.observation['_response_observation']().actions
        assert executed and all(action.action_id > 0 for action in executed)
        assert set(timestep.observation['last_actions'].tolist()) <= {
            functions.select_point.id, functions.Move_screen.id}
        assert timestep.observation['single_select'].shape == (1, len(features.SelectUnit))
        assert _available(timestep, functions.Move_screen)
        # The beacon's bin sends the GI to the beacon's own cell.
        [gi_unit] = [unit for unit in
                     timestep.observation['_response_observation']().observation
                     .raw_data.units if unit.alliance == raw_pb2.ALLIANCE_SELF]
        assert (gi_unit.destination.cell.x, gi_unit.destination.cell.y) == beacon_cell
        score, target = timestep.reward, beacon
        for _ in range(150):
            if score > 0:
                break
            screen = timestep.observation['feature_screen']
            beacon = _bin(screen, screen[_PLANES['ground_player_relative']]
                          == raw_pb2.ALLIANCE_NEUTRAL)
            # As the scripted agent: one order per place the beacon shows; a
            # beacon off the screen brings the camera to the GI.
            call = functions.no_op()
            if beacon is None:
                call, target = functions.camera_center_view(), None
            elif beacon != target:
                call, target = functions.Move_screen(beacon), beacon
            timestep = env.step([[call]])[0]
            score += timestep.reward
        # The beacon is a parked car the GI cannot stand on: it stops in a
        # free cell beside it and scores within the mini-game's reach, at
        # once or once the car makes way (as the raw scripted agent does).
        assert score > 0, 'the GI reaches the beacon'
        # An unavailable function is refused before it is sent, and so is an
        # order whose tags a selection earlier in its step changes.
        with pytest.raises(ValueError):
            env.step([[functions.Place_GAPOWR_screen((1, 1))]])
        with pytest.raises(ValueError, match='selection'):
            env.step([[functions.select_point(0, gi), functions.Stop_quick()]])


def test_the_radar_moves_the_gi_from_the_minimap(retail_config, tmp_path):
    interface = features.AgentInterfaceFormat(action_space=features.FEATURES)
    with VeraEnv(map_name='MoveToBeacon', random_seed=3, step_mul=8, allow_debug=True,
                 agent_interface_format=interface, run_config=retail_config) as env:
        functions = env.action_spec()[0]
        spec = env.observation_spec()[0]
        planes = {feature.name: feature for feature in env.minimap_features}
        # The superweapons whose index the radar keeps launch from the
        # minimap; Iron Curtain, the Chronosphere and the rest do not.
        radar = {weapon.name for weapon in env.services.static_data.superweapons
                 if weapon.radar_launch}
        assert radar == {'NukeSpecial', 'LightningStormSpecial', 'ParaDropSpecial',
                         'AmericanParaDropSpecial', 'PsychicDominatorSpecial', 'SpyPlaneSpecial',
                         'PsychicRevealSpecial'}
        assert {f.name for f in functions if f.kind == 'launch_minimap'} == {
            f'Launch_{name}_minimap' for name in radar}
        timestep = env.reset()[0]
        seat = int(timestep.observation['player'][features.Player.player_id])
        assert planes['player_id'].scale > seat + 1
        minimap = timestep.observation['feature_minimap']
        assert minimap.shape == spec['feature_minimap'] and minimap.dtype == np.int32
        assert not minimap.any(), 'no radar, no picture'
        screen = timestep.observation['feature_screen']
        gi = _bin(screen, screen[_PLANES['ground_player_relative']] == raw_pb2.ALLIANCE_SELF)
        timestep = env.step([[functions.select_point(0, gi)]])[0]
        # Selected, but the radar is offline: no minimap order.
        assert _available(timestep, functions.Move_screen)
        assert not _available(timestep, functions.Move_minimap)
        assert not _available(timestep, functions.Smart_minimap)

        def gi_unit(step):
            [unit] = [unit for unit in step.observation['_response_observation']()
                      .observation.raw_data.units if unit.alliance == raw_pb2.ALLIANCE_SELF
                      and unit.unit_type == 'E1']
            return unit

        cell = gi_unit(timestep).cell
        # A power plant and a radar beside the GI bring the radar up.
        env.controller.debug([
            pb.DebugCommand(create_unit=pb.DebugCreateUnit(
                type=kind, player_id=seat, count=1,
                cell={'x': cell.x + dx + ox, 'y': cell.y + dy}))
            for dx, dy in ((4, 3), (-9, 3), (4, -7), (-9, -7))
            for kind, ox in (('GAPOWR', 0), ('GAAIRC', 3))])
        for _ in range(20):
            timestep = env.step([[functions.no_op()]])[0]
            if timestep.observation['player'][features.Player.radar_online]:
                break
        assert timestep.observation['player'][features.Player.radar_online], 'the radar is up'
        assert _available(timestep, functions.Move_minimap)
        minimap = timestep.observation['feature_minimap']
        assert minimap[_MINIMAP['camera']].any(), 'the camera window'
        own = _bin(minimap, minimap[_MINIMAP['player_id']] == seat + 1)
        assert own is not None, "the seat's own dots"
        width = minimap.shape[2]
        target = (own[0] + 6 if own[0] + 6 < width else own[0] - 6, own[1])
        before = gi_unit(timestep).cell
        timestep = env.step([[functions.Move_minimap(target)]])[0]
        assert functions.Move_minimap.id in timestep.observation['last_actions'].tolist()
        destination = gi_unit(timestep).destination.cell
        assert (destination.x, destination.y) != (before.x, before.y), \
            "the radar's Move sends the GI off"
        controller = env.controller
        replay = controller.save_replay()
        controller.leave()
        [player] = list(controller.start_replay(replay).participant_player_ids)
        controller.leave()
        out = tmp_path / 'minimap.jsonl'
        replay_actions.convert(controller, replay, player, 8, out, feature_labels=True)
    labels = [label['function'] for line in out.read_text().splitlines()
              for label in json.loads(line)['labels'] if 'function' in label]
    # The radar's order reads back as the call that sent it.
    assert {'name': 'Move_minimap', 'arguments': [list(target)]} in [
        {'name': label['name'], 'arguments': label['arguments']} for label in labels], labels


def test_build_and_place_a_power_plant_through_the_sidebar(retail_config):
    interface = features.AgentInterfaceFormat(
        action_space=features.FEATURES, ensure_available_actions=False)
    with VeraEnv(map_name='CollectOre', random_seed=3, step_mul=16,
                 agent_interface_format=interface, run_config=retail_config) as env:
        functions = env.action_spec()[0]
        timestep = env.reset()[0]
        # Stop with nothing selected names no unit: refused at issue, and
        # reported with the row it named.
        assert not _available(timestep, functions.Stop_quick)
        timestep = env.step([[functions.Stop_quick()]])[0]
        [refusal] = timestep.observation['action_result'].tolist()
        assert refusal[features.ActionResult.command] == functions.Stop_quick.command
        assert refusal[features.ActionResult.result] != raw_pb2.ACTION_RESULT_SUCCESS
        assert _available(timestep, functions.Build_GAPOWR_quick)
        timestep = env.step([[functions.Build_GAPOWR_quick()]])[0]
        for _ in range(120):
            if _available(timestep, functions.Place_GAPOWR_screen):
                break
            timestep = env.step([[functions.no_op()]])[0]
        assert _available(timestep, functions.Place_GAPOWR_screen), 'the power plant is ready'
        # Where may it stand? Arm it to read the placement layer, then let go.
        strips = timestep.observation['_response_observation']().observation.ui.sidebar.strips
        [cameos] = [strip.cameos for strip in strips if strip.tab == raw_pb2.SIDEBAR_TAB_BUILDING]
        index = [cameo.type for cameo in cameos].index('GAPOWR')
        # `sidebar_tab` 0 is the building strip.
        timestep = env.step([[functions.cameo_click(0, index)]])[0]
        placement = timestep.observation['feature_screen'][_PLANES['placement']]
        # The bin deepest inside the allowed area: the release names the
        # foundation's centre, the layer its top left.
        allowed = placement == 1
        assert allowed.any(), 'the placement layer shows where it may stand'
        while True:
            inner = allowed.copy()
            inner[1:, :] &= allowed[:-1, :]
            inner[:-1, :] &= allowed[1:, :]
            inner[:, 1:] &= allowed[:, :-1]
            inner[:, :-1] &= allowed[:, 1:]
            if not inner.any():
                break
            allowed = inner
        spot = _bin(placement, allowed)
        timestep = env.step([[functions.right_click()]])[0]

        def plants(step) -> int:
            units = step.observation['raw_units']
            power = env.services.static_data
            type_id = next(unit.type_id + 1 for unit in power.unit_types
                           if unit.name == 'GAPOWR')
            own = units[:, features.FeatureUnit.alliance] == raw_pb2.ALLIANCE_SELF
            # The finished plant waits off the map (cell 0, 0) until placed.
            placed = units[:, features.FeatureUnit.cell_x] > 0
            return int(np.count_nonzero(own & placed & (units[:, features.FeatureUnit.unit_type]
                                                        == type_id)))

        before = plants(timestep)
        # The cameo's press and the release, in one batch.
        timestep = env.step([[functions.Place_GAPOWR_screen(spot)]])[0]
        timestep = env.step([[functions.no_op()]])[0]
        assert plants(timestep) == before + 1, 'the power plant stands'


def test_a_random_feature_agent_calls_only_offered_functions(retail_config):
    interface = features.AgentInterfaceFormat(action_space=features.FEATURES)
    with VeraEnv(map_name='MoveToBeacon', random_seed=3, step_mul=4,
                 agent_interface_format=interface, run_config=retail_config) as env:
        agent = random_agent.RandomFeatureAgent(seed=7)
        called = set()
        for timesteps, calls in run_loop.run_loop([agent], env, max_frames=40):
            offered = set(timesteps[0].observation['available_actions'].tolist())
            [call] = calls[0]
            assert call.function in offered
            called.add(call.function)
        assert len(called) > 5


def test_the_feature_gym_env_moves_the_gi_with_masked_multi_discrete_actions(retail_config):
    env = VeraFeatureGymEnv('MoveToBeacon', random_seed=3, run_config=retail_config)
    try:
        functions = env.functions
        observation, info = env.reset()
        assert env.observation_space.contains(observation)
        assert info['action_mask'].shape == (len(functions),)
        assert env.action_space.nvec[0] == len(functions)
        planes = {plane.name: plane for plane in env.screen_features}
        assert env.observation_space['feature_screen'].high[
            planes['ground_unit_type'].index].max() == planes['ground_unit_type'].scale - 1
        radar = {plane.name: plane for plane in env.minimap_features}
        assert env.observation_space['feature_minimap'].high[
            radar['player_id'].index].max() == radar['player_id'].scale - 1
        slot = {(kind, axis): index + 1 for index, (kind, axis, _) in enumerate(env.slots)}
        screen = observation['feature_screen']
        relative = screen[_PLANES['ground_player_relative']]
        gi = _bin(screen, relative == raw_pb2.ALLIANCE_SELF)
        beacon = _bin(screen, relative == raw_pb2.ALLIANCE_NEUTRAL)

        def action(function, arguments=None) -> np.ndarray:
            vector = np.zeros(len(env.action_space.nvec), dtype=np.int64)
            vector[0] = function.id
            for (kind, axis), value in (arguments or {}).items():
                vector[slot[kind, axis]] = value
            return vector

        # Nothing selected: Move_screen is masked, a no-op.
        assert not info['action_mask'][functions.Move_screen.id]
        _, _, _, _, info = env.step(action(functions.Move_screen, {
            (actions.SCREEN, 0): beacon[0], (actions.SCREEN, 1): beacon[1]}))
        assert info['function'] == 'no_op'
        observation, _, _, _, info = env.step(action(functions.select_point, {
            (actions.SELECT_POINT_ACT, 0): 0, (actions.SCREEN, 0): gi[0],
            (actions.SCREEN, 1): gi[1]}))
        assert info['action_mask'][functions.Move_screen.id]
        assert observation['single_select'].any()
        _, _, _, _, info = env.step(action(functions.Move_screen, {
            (actions.SCREEN, 0): beacon[0], (actions.SCREEN, 1): beacon[1]}))
        assert info['function'] == 'Move_screen'
        [gi_unit] = [unit for unit in env._timestep.observation['_response_observation']()
                     .observation.raw_data.units if unit.alliance == raw_pb2.ALLIANCE_SELF]
        units = env._timestep.observation['raw_units']
        [beacon_row] = units[units[:, features.FeatureUnit.alliance] == raw_pb2.ALLIANCE_NEUTRAL]
        assert (gi_unit.destination.cell.x, gi_unit.destination.cell.y) == (
            beacon_row[features.FeatureUnit.cell_x], beacon_row[features.FeatureUnit.cell_y])
        for _ in range(3):
            observation, *_ = env.step(env.action_space.sample())
            assert env.observation_space.contains(observation)
    finally:
        env.close()


def test_a_feature_sessions_replay_labels_read_back_as_its_functions(retail_config, tmp_path):
    interface = features.AgentInterfaceFormat(
        action_space=features.FEATURES, ensure_available_actions=False)
    with VeraEnv(map_name='CollectOre', random_seed=3, step_mul=16,
                 agent_interface_format=interface, run_config=retail_config) as env:
        functions = env.action_spec()[0]
        env.reset()
        timestep = env.step([[functions.camera_center_base()]])[0]
        relative = timestep.observation['feature_screen'][_PLANES['ground_player_relative']]
        own = _bin(relative, relative == raw_pb2.ALLIANCE_SELF)
        timestep = env.step([[functions.select_point(0, own), functions.Move_screen((20, 20))]])[0]
        timestep = env.step([[functions.Build_GAPOWR_quick()]])[0]
        for _ in range(120):
            if _available(timestep, functions.Place_GAPOWR_screen):
                break
            timestep = env.step([[functions.no_op()]])[0]
        strips = timestep.observation['_response_observation']().observation.ui.sidebar.strips
        [cameos] = [strip.cameos for strip in strips if strip.tab == raw_pb2.SIDEBAR_TAB_BUILDING]
        index = [cameo.type for cameo in cameos].index('GAPOWR')
        timestep = env.step([[functions.cameo_click(0, index)]])[0]
        spot = _bin(None, timestep.observation['feature_screen'][_PLANES['placement']] == 1)
        env.step([[functions.right_click()]])
        env.step([[functions.Place_GAPOWR_screen(spot)]])
        env.step([[functions.no_op()]])
        controller = env._controller
        replay = controller.save_replay()
        controller.leave()
        [player] = list(controller.start_replay(replay).participant_player_ids)
        controller.leave()
        out = tmp_path / 'features.jsonl'
        replay_actions.convert(controller, replay, player, 16, out, feature_labels=True)
    labels = [label for line in out.read_text().splitlines()
              for label in json.loads(line)['labels']]
    named = [label['function']['name'] if 'function' in label else
             'merged' if 'function_merged' in label else label['function_unrepresentable']
             for label in labels]
    # The arming press is its own function (its right click executes no
    # command, so it has no label); the placement's press is merged into the
    # release, named by its strip.
    assert named == ['select_point', 'Move_screen', 'Build_GAPOWR_quick', 'cameo_click',
                     'merged', 'Place_GAPOWR_screen'], named
    place = labels[-1]['function']
    assert place['arguments'] == [list(spot)]
    assert labels[1]['function']['arguments'] == [[20, 20]]
