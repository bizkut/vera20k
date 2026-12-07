"""`VeraEnv`'s feature-layer interface end to end (RFC 0002 sections 11, 12
and 22): screen layers in, `FUNCTIONS` at screen points out."""
from __future__ import annotations

import numpy as np
import pytest

from pyvera import run_configs
from pyvera.env.vera_env import VeraEnv
from pyvera.lib import actions, features
from pyvera.run_configs import lib as run_config_lib
from vera20k_api import raw_pb2

_PLANES = {feature.name: feature.index for feature in features.SCREEN_FEATURES}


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
