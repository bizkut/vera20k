"""Regenerate or check the machine API's generated code (RFC 0002).

api/proto/vera20k_api/*.proto is the protocol. Two generated copies are
committed, so neither a game build nor a Python install needs a protobuf
compiler:

    api/src/proto.rs                    Rust messages (prost), made by api/codegen
    sdk/python/vera20k_api/*_pb2.py(i)  Python messages, made by grpcio-tools

    python -m tools.api_proto --write   regenerate both
    python -m tools.api_proto --check   fail when a committed copy is stale

The Python half needs `grpcio-tools` (`pip install -e "sdk/python[dev]"`) in
the interpreter that runs this tool. The Rust half builds api/codegen, a small
workspace of its own with its own target folder. tools.cargo_run owns the
game workspace's manifest path and cannot build it, so this tool runs Cargo
itself, holding the same build lock the runner takes. Standard library
otherwise; Python >= 3.11.
"""
from __future__ import annotations

import argparse
from pathlib import Path
import subprocess
import sys
import tempfile
from types import ModuleType

from tools import cargo_run

ROOT = Path(__file__).resolve().parents[1]
PROTO_ROOT = ROOT / 'api' / 'proto'
PACKAGE = 'vera20k_api'
RUST_OUTPUT = ROOT / 'api' / 'src' / 'proto.rs'
PYTHON_ROOT = ROOT / 'sdk' / 'python'
# How long to wait for other builds before giving up, as tools.cargo_run does.
BUILD_WAIT_SECONDS = 3600


def proto_files() -> list[Path]:
    return sorted((PROTO_ROOT / PACKAGE).glob('*.proto'))


def python_generator() -> ModuleType:
    """grpcio-tools' protoc, or exit with how to install it. Checked before
    anything is generated, so no run leaves one half regenerated."""
    try:
        from grpc_tools import protoc
    except ImportError as error:
        raise SystemExit(
            'grpcio-tools is not installed in this interpreter: '
            'pip install -e "sdk/python[dev]"') from error
    return protoc


def generate_rust(output: Path) -> None:
    store, _ = cargo_run.build_store(ROOT)
    with cargo_run.build_lock(store / 'cargo.lock', BUILD_WAIT_SECONDS):
        subprocess.run(
            ['cargo', 'run', '--quiet', '--locked',
             '--manifest-path', str(ROOT / 'api' / 'codegen' / 'Cargo.toml'),
             '--', str(PROTO_ROOT), str(output)],
            cwd=ROOT, check=True)


def generate_python(protoc: ModuleType, output_root: Path) -> list[Path]:
    """Write `<output_root>/vera20k_api/<name>_pb2.py` and `.pyi`; return them."""
    names = [f'{PACKAGE}/{path.name}' for path in proto_files()]
    status = protoc.main(['protoc', f'-I{PROTO_ROOT}', f'--python_out={output_root}',
                          f'--pyi_out={output_root}', *names])
    if status != 0:
        raise SystemExit(f'protoc failed with status {status}')
    package = output_root / PACKAGE
    return sorted([*package.glob('*_pb2.py'), *package.glob('*_pb2.pyi')])


def stale(committed: Path, fresh: Path) -> bool:
    return not committed.is_file() or committed.read_bytes() != fresh.read_bytes()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument('--write', action='store_true')
    mode.add_argument('--check', action='store_true')
    args = parser.parse_args(argv)
    protoc = python_generator()

    if args.write:
        generate_rust(RUST_OUTPUT)
        written = generate_python(protoc, PYTHON_ROOT)
        for path in [RUST_OUTPUT, *written]:
            print(f'wrote {path.relative_to(ROOT).as_posix()}')
        return 0

    stale_files = []
    with tempfile.TemporaryDirectory() as scratch:
        scratch_root = Path(scratch)
        fresh_rust = scratch_root / 'proto.rs'
        generate_rust(fresh_rust)
        if stale(RUST_OUTPUT, fresh_rust):
            stale_files.append(RUST_OUTPUT)
        fresh_python = generate_python(protoc, scratch_root)
        for fresh in fresh_python:
            committed = PYTHON_ROOT / PACKAGE / fresh.name
            if stale(committed, fresh):
                stale_files.append(committed)
        fresh_names = {fresh.name for fresh in fresh_python}
        for committed in sorted((PYTHON_ROOT / PACKAGE).glob('*_pb2.py*')):
            if committed.name not in fresh_names:
                stale_files.append(committed)
    for path in stale_files:
        print(f'stale: {path.relative_to(ROOT).as_posix()}', file=sys.stderr)
    if stale_files:
        print('run: python -m tools.api_proto --write', file=sys.stderr)
        return 1
    print('generated API code is current')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
