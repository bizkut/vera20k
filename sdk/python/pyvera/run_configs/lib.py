"""Find the server program and the game folder, and start servers."""
from __future__ import annotations

import dataclasses
import os
from pathlib import Path
import subprocess
import sys
from typing import Any

from pyvera.lib import server_process

SERVER_ENV = 'VERA20K_SERVER'
DATA_ENV = 'RA2_DIR'
PROGRAM = 'vera20k-server.exe' if sys.platform == 'win32' else 'vera20k-server'
# The build profiles a checkout may hold a server build in.
PROFILES = ('release', 'fast', 'debug')


class RunConfigError(Exception):
    """The server program or the game folder was not found."""


def _checkout_root() -> Path | None:
    """The VERA20k checkout this package sits in (sdk/python/pyvera), if any."""
    for parent in Path(__file__).resolve().parents:
        if (parent / 'api' / 'proto' / 'vera20k_api').is_dir() and (parent / 'Cargo.toml').is_file():
            return parent
    return None


def _checkout_build(root: Path) -> Path | None:
    """The checkout's most recent build of the server, whatever its profile,
    asked of the checkout's build runner: it alone knows where its builds
    are (tools/README.md, "Cargo ownership and labeled builds")."""
    builds = []
    for profile in PROFILES:
        try:
            resolved = subprocess.run(
                [sys.executable, '-m', 'tools.cargo_run', '--resolve', 'vera20k-server',
                 '--profile', profile],
                cwd=root, capture_output=True, text=True, timeout=60, check=False)
        except (OSError, subprocess.TimeoutExpired):
            continue
        candidate = Path(resolved.stdout.strip()) if resolved.returncode == 0 else None
        if candidate is not None and candidate.is_file():
            builds.append(candidate)
    return max(builds, key=lambda path: path.stat().st_mtime, default=None)


def find_server() -> Path:
    named = os.environ.get(SERVER_ENV)
    if named:
        path = Path(named).expanduser()
        if not path.is_file():
            raise RunConfigError(f'{SERVER_ENV}={named} is not a file')
        return path
    root = _checkout_root()
    built = _checkout_build(root) if root is not None else None
    if built is not None:
        return built
    raise RunConfigError(
        f'no {PROGRAM} found: set {SERVER_ENV} to it, or build it in the checkout '
        '(python -m tools.cargo_run -- build --release -p vera20k-api)')


def find_data_dir() -> Path:
    named = os.environ.get(DATA_ENV)
    if not named:
        raise RunConfigError(f'set {DATA_ENV} to the Yuri\'s Revenge folder')
    path = Path(named).expanduser()
    if not path.is_dir():
        raise RunConfigError(f'{DATA_ENV}={named} is not a folder')
    return path


@dataclasses.dataclass(frozen=True)
class RunConfig:
    """A server program and the game folder it reads."""
    server: Path
    data_dir: Path

    def start(self, **kwargs: Any) -> server_process.ServerProcess:
        """Start a server. Keyword arguments go to ServerProcess."""
        return server_process.ServerProcess(self.server, self.data_dir, **kwargs)


def get(server: str | os.PathLike | None = None,
        data_dir: str | os.PathLike | None = None) -> RunConfig:
    """The run configuration for this machine; arguments override the search."""
    return RunConfig(
        server=Path(server) if server is not None else find_server(),
        data_dir=Path(data_dir) if data_dir is not None else find_data_dir())
