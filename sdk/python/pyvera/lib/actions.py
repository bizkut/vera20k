"""Raw actions as functions with typed arguments (`pysc2.lib.actions`'s
`RAW_FUNCTIONS`, RFC 0002 section 22).

The game's command table is the server's: `RequestData.abilities` lists every
(row, value) the match's rules admit, with fixed ids for its rules hash.
`raw_functions` turns that list into functions: `no_op`, then for each
ability one function per target form it takes, named as `pysc2` names them
(`Move_pt`, `Attack_unit`, `Stop_quick`, `Produce_GAPOWR_quick`,
`Place_GAPOWR_pt`, ...). A function's arguments are its ability's: the
seat's `unit_tags` when the row takes units, then a `world` cell or a
`target_unit_tag`. `FunctionCall`s turn into `ActionRawOrder`s with
`to_order`.
"""
from __future__ import annotations

from typing import Any, Iterable, Iterator, NamedTuple, Sequence

from vera20k_api import raw_pb2

# The argument kinds a raw function takes.
UNIT_TAGS = 'unit_tags'  # a list of the seat's unit tags
WORLD = 'world'  # a cell, (x, y)
TARGET_UNIT_TAG = 'target_unit_tag'  # one unit tag


class Function(NamedTuple):
    """One raw function: an ability with one target form."""
    id: int
    name: str
    ability_id: int  # -1 for no_op
    command: int
    type: str  # the row's rules-ID value, or ''
    factory_kind: int
    args: tuple[str, ...]

    def __call__(self, *arguments: Any) -> 'FunctionCall':
        return FunctionCall(self.id, list(arguments))


class FunctionCall(NamedTuple):
    """A function by id and its arguments, in the function's order."""
    function: int
    arguments: list[Any]


class Functions(Sequence[Function]):
    """Functions by id (`functions[3]`) and by name (`functions.Move_pt`)."""

    def __init__(self, functions: Iterable[Function]) -> None:
        self._list = list(functions)
        self._by_name = {function.name: function for function in self._list}
        if len(self._by_name) != len(self._list):
            raise ValueError('two raw functions share a name')

    def __getattr__(self, name: str) -> Function:
        try:
            return self.__dict__['_by_name'][name]
        except KeyError:
            raise AttributeError(name) from None

    def __getitem__(self, key: int | str) -> Function:  # type: ignore[override]
        if isinstance(key, str):
            return self._by_name[key]
        return self._list[key]

    def __len__(self) -> int:
        return len(self._list)

    def __iter__(self) -> Iterator[Function]:
        return iter(self._list)

    def __contains__(self, key: object) -> bool:
        if isinstance(key, str):
            return key in self._by_name
        return isinstance(key, int) and 0 <= key < len(self._list)


NO_OP = Function(0, 'no_op', -1, 0, '', 0, ())

_FORMS = {
    raw_pb2.ABILITY_TARGET_NONE: (('quick', ()),),
    raw_pb2.ABILITY_TARGET_CELL: (('pt', (WORLD,)),),
    raw_pb2.ABILITY_TARGET_UNIT: (('unit', (TARGET_UNIT_TAG,)),),
    raw_pb2.ABILITY_TARGET_CELL_OR_UNIT: (('pt', (WORLD,)), ('unit', (TARGET_UNIT_TAG,))),
    raw_pb2.ABILITY_TARGET_CELL_OR_NONE: (('quick', ()), ('pt', (WORLD,))),
    raw_pb2.ABILITY_TARGET_ANY: (
        ('quick', ()), ('pt', (WORLD,)), ('unit', (TARGET_UNIT_TAG,))),
}


def raw_functions(abilities: Iterable[raw_pb2.Ability]) -> Functions:
    """`no_op` and one function per ability and target form, ids in ability
    order: fixed for the rules hash the abilities came from."""
    functions = [NO_OP]
    for ability in abilities:
        # Rows whose value is a number name one ability per number.
        stem = ability.name
        if not ability.type and ability.factory_kind and stem in ('TakeProduct', 'CycleProducer'):
            stem = f'{stem}_{ability.factory_kind}'
        for suffix, target_args in _FORMS.get(ability.target, ()):
            args = ((UNIT_TAGS,) if ability.takes_units else ()) + target_args
            functions.append(Function(
                id=len(functions), name=f'{stem}_{suffix}', ability_id=ability.ability_id,
                command=ability.command, type=ability.type,
                factory_kind=ability.factory_kind, args=args))
    return Functions(functions)


def to_order(functions: Functions, call: FunctionCall) -> raw_pb2.ActionRawOrder | None:
    """The `ActionRawOrder` for `call`, or None for `no_op`.

    Raises ValueError when the call does not fit its function: an unknown
    id, or the wrong number or kind of arguments.
    """
    try:
        function = functions[call.function]
    except (IndexError, KeyError):
        raise ValueError(f'no raw function {call.function!r}') from None
    if function.ability_id < 0:
        return None
    if len(call.arguments) != len(function.args):
        raise ValueError(
            f'{function.name} takes {function.args}, got {len(call.arguments)} arguments')
    order = raw_pb2.ActionRawOrder(command=function.command)
    if function.type:
        order.type = function.type
    elif function.factory_kind or function.command in (27, 28, 31):
        order.factory_kind = function.factory_kind
    for kind, value in zip(function.args, call.arguments):
        if kind == UNIT_TAGS:
            order.unit_tags.extend(int(tag) for tag in value)
        elif kind == WORLD:
            x, y = value
            order.cell.x, order.cell.y = int(x), int(y)
        else:
            order.unit_tag = int(value)
    return order
