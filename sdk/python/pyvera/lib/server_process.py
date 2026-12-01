"""Start a headless game server and connect to it."""
from __future__ import annotations

import os
from pathlib import Path
import secrets
import subprocess
import threading
from typing import Any, Sequence

from pyvera.lib import remote_controller

HOST = '127.0.0.1'


class ServerStartError(Exception):
    """The server did not start or did not report its address."""


class ServerProcess:
    """A running `vera20k-server` and the administrator's connection to it.

    Use it as a context manager: leaving the block asks the server to quit
    and makes sure the process is gone.

        with run_configs.get().start() as server:
            server.controller.ping()
    """

    def __init__(self, binary: Path, data_dir: Path, *, maps_dir: Path | None = None,
                 extra_args: Sequence[str] = (), env: dict[str, str] | None = None,
                 timeout_seconds: float = 60.0, connect: bool = True) -> None:
        self._process: subprocess.Popen | None = None
        self._controller: remote_controller.RemoteController | None = None
        # The token goes through the environment, where a process list does
        # not show it.
        self.admin_token = secrets.token_hex(16)
        child_env = dict(os.environ if env is None else env)
        child_env['VERA20K_API_TOKEN'] = self.admin_token
        args = [str(binary), '--data-dir', str(data_dir), '--port', '0']
        if maps_dir is not None:
            args += ['--maps-dir', str(maps_dir)]
        args += list(extra_args)
        try:
            self._process = subprocess.Popen(
                args, env=child_env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                text=True)
        except OSError as error:
            raise ServerStartError(f'cannot start {binary}: {error}') from error
        try:
            self.port = self._read_port(timeout_seconds)
            if connect:
                self._controller = remote_controller.RemoteController(
                    HOST, self.port, admin_token=self.admin_token,
                    timeout_seconds=timeout_seconds)
        except BaseException:
            self.close()
            raise

    def _read_port(self, timeout_seconds: float) -> int:
        """Read the `listening ws://127.0.0.1:<port>/veraapi` line."""
        assert self._process is not None and self._process.stdout is not None
        stdout = self._process.stdout
        result: list[str] = []
        reader = threading.Thread(target=lambda: result.append(stdout.readline()), daemon=True)
        reader.start()
        reader.join(timeout_seconds)
        line = result[0] if result else ''
        if not line.startswith('listening ws://'):
            status = self._process.poll()
            ended = f'it exited with status {status}' if status is not None else 'it is silent'
            raise ServerStartError(f'the server reported no address: {ended}')
        return int(line.strip().rsplit(':', 1)[1].split('/', 1)[0])

    @property
    def controller(self) -> remote_controller.RemoteController:
        if self._controller is None:
            raise ServerStartError('the server process has no administrator connection')
        return self._controller

    @property
    def running(self) -> bool:
        return self._process is not None and self._process.poll() is None

    def wait(self, timeout: float | None = None) -> int:
        """Wait for the server process to exit and return its exit status:
        0 after an answered `quit`. Raises subprocess.TimeoutExpired."""
        if self._process is None:
            raise ServerStartError('the server process is already closed')
        return self._process.wait(timeout=timeout)

    def connect(self, *, admin: bool = False,
                timeout_seconds: float = 30.0) -> remote_controller.RemoteController:
        """Open another connection: a seat's, or with `admin` a second
        administrator's."""
        return remote_controller.RemoteController(
            HOST, self.port, admin_token=self.admin_token if admin else None,
            timeout_seconds=timeout_seconds)

    @property
    def pid(self) -> int | None:
        """The server's process id while it runs."""
        return self._process.pid if self._process is not None else None

    def close(self) -> None:
        """Ask the server to quit; stop the process if it does not."""
        if self._controller is not None:
            try:
                # Bounded: a server that does not answer is stopped below.
                self._controller.quit(timeout_seconds=5)
            except Exception:  # noqa: BLE001 - closing must not fail
                pass
            self._controller = None
        process, self._process = self._process, None
        if process is None:
            return
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
        finally:
            if process.stdout is not None:
                process.stdout.close()

    def __enter__(self) -> 'ServerProcess':
        return self

    def __exit__(self, *unused: Any) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()
