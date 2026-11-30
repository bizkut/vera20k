"""Fixtures for the tests that talk to a real game server.

A test that needs the server program skips when no build of it is found, and
one that needs the game's files skips without `RA2_DIR`. With
`VERA20K_REQUIRE_RETAIL_ASSETS=1` (the repository's switch for retail-backed
tests) a missing input fails the test instead.
"""
from __future__ import annotations

import os
from pathlib import Path

import pytest

from pyvera import run_configs
from pyvera.run_configs import lib as run_config_lib


def _required() -> bool:
    return os.environ.get('VERA20K_REQUIRE_RETAIL_ASSETS', '0') not in ('', '0')


def _missing(reason: str) -> None:
    if _required():
        pytest.fail(reason)
    pytest.skip(reason)


@pytest.fixture(scope='session')
def server_binary() -> Path:
    try:
        return run_config_lib.find_server()
    except run_configs.RunConfigError as error:
        _missing(str(error))
        raise


@pytest.fixture()
def empty_server(server_binary: Path, tmp_path: Path):
    """A server whose game folder is empty: enough for everything that never
    loads a match."""
    data_dir = tmp_path / 'game'
    data_dir.mkdir()
    with run_configs.get(server_binary, data_dir).start(maps_dir=tmp_path / 'maps') as server:
        yield server


@pytest.fixture()
def retail_server(server_binary: Path, tmp_path: Path):
    """A server on the real game folder."""
    try:
        data_dir = run_config_lib.find_data_dir()
    except run_configs.RunConfigError as error:
        _missing(str(error))
        raise
    with run_configs.get(server_binary, data_dir).start(maps_dir=tmp_path / 'maps') as server:
        yield server
