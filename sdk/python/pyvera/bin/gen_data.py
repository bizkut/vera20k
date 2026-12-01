"""Write a match's static-data tables as CSV (`pysc2.bin.gen_data`).

    python -m pyvera.bin.gen_data --map MoveToBeacon --out data/

One file per table of `RequestData` (unit types, weapons, warheads,
superweapons, abilities), one row per entry, one column per field; a list
or message field is written as JSON. The tables hold for the rules hash in
`rules_hash.txt`.
"""
from __future__ import annotations

import argparse
import csv
import json
from pathlib import Path

from google.protobuf import json_format
from google.protobuf.descriptor import FieldDescriptor

from pyvera.env.vera_env import VeraEnv

TABLES = ('unit_types', 'weapons', 'warheads', 'superweapons', 'abilities')


def _cell(message, field) -> object:
    value = getattr(message, field.name)
    if field.is_repeated or field.type == FieldDescriptor.TYPE_MESSAGE:
        if field.type == FieldDescriptor.TYPE_MESSAGE:
            value = ([json_format.MessageToDict(item) for item in value]
                     if field.is_repeated else json_format.MessageToDict(value))
        else:
            value = list(value)
        return json.dumps(value, sort_keys=True)
    return value


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--map', default='MoveToBeacon')
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args(argv)
    with VeraEnv(map_name=args.map) as env:
        data = env.controller.data(unit_types=True, weapons=True, warheads=True,
                                   superweapons=True, abilities=True)
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / 'rules_hash.txt').write_text(f'{data.rules_hash:016x}\n', encoding='ascii')
    for table in TABLES:
        rows = getattr(data, table)
        fields = rows[0].DESCRIPTOR.fields if rows else []
        with (args.out / f'{table}.csv').open('w', encoding='utf-8', newline='') as out:
            writer = csv.writer(out, lineterminator='\n')
            writer.writerow([field.name for field in fields])
            for row in rows:
                writer.writerow([_cell(row, field) for field in fields])
        print(f'{table}: {len(rows)} rows')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
