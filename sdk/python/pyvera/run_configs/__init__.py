"""Where the game server and the game's files are on this machine.

    from pyvera import run_configs
    with run_configs.get().start() as server:
        ...

`VERA20K_SERVER` names the `vera20k-server` program and `RA2_DIR` the Yuri's
Revenge folder. Without `VERA20K_SERVER`, a checkout's own newest build is
used (release, then fast, then debug).
"""
from __future__ import annotations

from pyvera.run_configs.lib import RunConfig, RunConfigError, get

__all__ = ['RunConfig', 'RunConfigError', 'get']
