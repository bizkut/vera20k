"""Print a match's raw function table (`pysc2.bin.gen_actions`).

    python -m pyvera.bin.gen_actions --map MoveToBeacon --format csv

The table is the one `VeraEnv.action_spec` gives: fixed for the rules hash
it prints, so a table from one map holds for every match on the same rules.
`--format python` prints it as a `pyvera.lib.actions.Functions` literal.
"""
from __future__ import annotations

import argparse
import csv
import sys

from pyvera.env.vera_env import VeraEnv


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--map', default='MoveToBeacon')
    parser.add_argument('--format', choices=('csv', 'python'), default='csv')
    args = parser.parse_args(argv)
    with VeraEnv(map_name=args.map) as env:
        functions = env.action_spec()[0]
        rules_hash = env.match_info['rules_hash']
    if args.format == 'csv':
        writer = csv.writer(sys.stdout, lineterminator='\n')
        writer.writerow(('id', 'name', 'ability_id', 'command', 'type', 'factory_kind', 'args'))
        for function in functions:
            writer.writerow((function.id, function.name, function.ability_id, function.command,
                             function.type, function.factory_kind, ' '.join(function.args)))
        return 0
    print(f'# Raw functions for rules hash {rules_hash}.')
    print('from pyvera.lib.actions import Function, Functions')
    print()
    print('FUNCTIONS = Functions([')
    for function in functions:
        print(f'    {function!r},')
    print('])')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
