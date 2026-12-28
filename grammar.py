"""Parse Ebo source with source positions. No linking, inference or execution."""

import argparse
import sys
from functools import cache
from pathlib import Path

from lark import Lark, Token, Tree, UnexpectedInput

STARTS = ("program", "dataset", "expression")


def _is_choice(tokens: list[Token], at: int, delimiter: str = "=>") -> bool:
    """A delimiter at the top level separates a choice from a fact."""
    if at + 1 >= len(tokens) or tokens[at + 1] != "{":
        return False
    depth = 0
    for token in tokens[at + 2 :]:
        if token in ("(", "[", "{"):
            depth += 1
        elif token in (")", "]", "}"):
            if depth == 0:
                return False
            depth -= 1
        elif token == delimiter and depth == 0:
            return True
    return False


_OPEN = ("(", "[", "{", "<<", "<<(")
_CLOSE = (")", "]", "}", ">>", ")>>")
_BOUNDARY = (",", ".", ";", "=", ":", "=>")
_OPERANDS = {
    "NAME", "QUALIFIED", "IRI", "BLANK", "VAR", "CAPTURE", "NUMBER",
    "STRING", "LOCALIZED", "BYTE_LITERAL", "TRUE", "FALSE", "SUFFIX",
}


def _ends_operand(token: Token) -> bool:
    return token.type in _OPERANDS or token in (*_CLOSE, "::")


def _conditional_then(tokens: list[Token], start: int) -> int | None:
    """Look for a predicate delimiter in this expression's token scope."""
    depth = 0
    for i in range(start + 1, len(tokens)):
        token = tokens[i]
        if token in _OPEN:
            depth += 1
            if depth > 96:
                return None
        elif token in _CLOSE:
            if depth == 0:
                return None
            depth -= 1
        elif depth == 0:
            if token in _BOUNDARY or token.type in ("_FOR", "_GUARD", "_ELSE", "_OTHERWISE"):
                return None
            if (
                token.type == "NAME"
                and i > start + 1
                and _ends_operand(tokens[i - 1])
            ):
                if (
                    token == "then"
                    and i + 1 < len(tokens)
                    and tokens[i + 1] not in (*_BOUNDARY, *_CLOSE)
                ):
                    return i
                return None
    return None


class ContextualNames:
    """Disambiguate structural punctuation using tokens, never raw source regexes."""

    always_accept = ()

    def process(self, stream):
        tokens = []
        quotes = []
        for t in stream:
            if t == ")>>" and quotes and quotes[-1] == "<<":
                tokens.append(t.update(type="RPAR", value=")"))
                t = t.update(type="_END_EXPR", value=">>")
            if t in ("<<", "<<("):
                quotes.append(t)
            elif t in (">>", ")>>") and quotes:
                quotes.pop()
            tokens.append(t)
        stack = []
        generators = set()
        for i, token in enumerate(tokens):
            prev = tokens[i - 1] if i else None
            nxt, after = (tokens[i + 1 : i + 3] + [None, None])[:2]
            if (
                token.type == "NAME"
                and token == "pub"
                and (
                    nxt == "..."
                    or (
                        nxt == "{"
                        and after is not None
                        and after.type == "NAME"
                        and i + 3 < len(tokens)
                        and tokens[i + 3] in (",", "}")
                    )
                    or (nxt is not None and nxt.type == "NAME" and after in ("(", ":", "=", "::"))
                )
            ):
                tokens[i] = token.update(type="_PUB")
            elif (token.type == "NAME" and token == "shape"
                  and nxt is not None and nxt.type in ("NAME", "QUALIFIED", "IRI")
                  and after in ("{", "=") and (prev is None or prev in (".", "{"))):
                tokens[i] = token.update(type="_TARGET_SHAPE")
            elif (
                token.type == "NAME"
                and token == "shape"
                and nxt == "{"
                and i + 3 < len(tokens)
                and tokens[i + 3] == ":"
                and (prev is None or prev not in (".", "{"))
            ):
                tokens[i] = token.update(type="_SHAPEINTRO")
            elif token == "?" and nxt == "[":
                tokens[i] = token.update(type="_OPT_CELL")
            elif token == "::" and nxt == "=":
                tokens[i] = token.update(type="_VOCAB")
            elif (
                token.type == "QUALIFIED"
                and token.startswith("::")
                and prev is not None
                and prev.end_pos == token.start_pos
                and (
                    prev in (")", "]", "}")
                    or (prev.type in ("STRING", "IRI") and i >= 2 and tokens[i - 2] == "::")
                )
            ):
                tokens[i] = token.update(type="SUFFIX")
            elif (
                token == "{"
                and nxt is not None
                and nxt.type == "NAME"
                and (
                    prev is not None
                    and prev.type == "_PUB"
                    or (after == "," and prev != "::" and prev != "import")
                    or (
                        after == "}"
                        and i + 3 < len(tokens)
                        and tokens[i + 3] == "="
                        and prev != "::"
                    )
                )
            ):
                tokens[i] = token.update(type="_BIND")
            if stack and token.type == "NAME" and tokens[stack[-1][0]] == "[":
                start = stack[-1][0]
                if token == "for" and after == "in" and prev != "[":
                    tokens[i] = token.update(type="_FOR")
                    generators.add(start)
                elif (token == "if" and start in generators
                      and prev != "in" and prev != "for"
                      and (prev is None or prev.type != "_GUARD")
                      and prev not in ("&", "|", "=", ":", ",", "(", "[", "=>")):
                    tokens[i] = token.update(type="_GUARD")
            if tokens[i].type == "NAME" and token == "if" and _is_choice(tokens, i):
                tokens[i] = token.update(type="_CHOICE")
            elif tokens[i].type == "NAME" and token == "when" and _is_choice(tokens, i, ":"):
                tokens[i] = token.update(type="_WHEN")
            elif (
                token.type == "NAME"
                and token == "otherwise"
                and nxt == ":"
                and prev == ";"
                and stack
                and stack[-1][0] > 0
                and tokens[stack[-1][0] - 1].type == "_WHEN"
            ):
                tokens[i] = token.update(type="_OTHERWISE")
            elif (
                token.type == "NAME"
                and token == "else"
                and nxt == "=>"
                and prev == ";"
                and stack
                and stack[-1][0] > 0
                and tokens[stack[-1][0] - 1].type == "_CHOICE"
            ):
                tokens[i] = token.update(type="_ELSE")
            if token in ("(", "[", "{"):
                shape = (
                    token == "{"
                    and prev != "::"
                    and (prev is None or prev.type not in ("_SHAPEINTRO", "_WHEN"))
                    and (i < 2 or tokens[i-2].type != "_TARGET_SHAPE")
                    and nxt is not None
                    and nxt.type in ("NAME", "QUALIFIED", "IRI")
                    and after == ":"
                )
                stack.append((i, shape))
            elif stack and token in (".", "="):
                stack[-1] = (stack[-1][0], False)
            elif stack and token in (")", "]", "}"):
                start, shape = stack.pop()
                if shape:
                    tokens[start] = tokens[start].update(type="_SHAPE")
        # Each delimiter scope has its own pending branches. A legacy call
        # can contain keyword names, but they cannot delimit its caller.
        pending: list[list[int]] = [[]]
        for i, token in enumerate(tokens):
            if token in _OPEN:
                pending.append([])
            elif token in _CLOSE:
                if len(pending) > 1:
                    pending.pop()
            elif token in (",", ".", ";") or token.type in ("_FOR", "_GUARD"):
                pending[-1].clear()
            elif token.type == "NAME" and token == "if":
                delimiter = _conditional_then(tokens, i)
                if delimiter is not None:
                    tokens[i] = token.update(type="_IF")
                    tokens[delimiter] = tokens[delimiter].update(type="_THEN")
                    pending[-1].append(delimiter)
            elif (
                token.type == "NAME"
                and token == "else"
                and pending[-1]
                and i > pending[-1][-1] + 1
                and _ends_operand(tokens[i - 1])
            ):
                pending[-1].pop()
                tokens[i] = token.update(type="_COND_ELSE")
        yield from tokens


@cache
def parser() -> Lark:
    return Lark(
        Path(__file__).with_name("ebo.lark").read_text(encoding="utf-8"),
        start=list(STARTS),
        parser="lalr",
        lexer="basic",
        postlex=ContextualNames(),
        strict=True,
        maybe_placeholders=False,
        propagate_positions=True,
    )


def _error(node: Tree | Token, message: str) -> SyntaxError:
    pos = node.meta if isinstance(node, Tree) else node
    return SyntaxError(f"{pos.line}:{pos.column}  {message}")


def _local(node: Tree | Token) -> str:
    if isinstance(node, Tree) and node.data == "ref":
        spelling = node.children[0]
        if isinstance(spelling, Token) and spelling.type == "NAME":
            return str(spelling)
    raise _error(node, "Expected a local name in a definition. Use == for a constraint.")


def _definition_name(head: Tree) -> str:
    seen = set()
    while head.data == "call":
        for arg in head.children[1:]:
            if isinstance(arg, Tree) and arg.data == "named_arg":
                name = str(arg.children[0])
            else:
                name = _local(arg)
            if name in seen:
                raise _error(arg, f"Duplicate parameter {name}")
            seen.add(name)
        head = head.children[0]
        if not isinstance(head, Tree):
            raise _error(head, "Expected a local function name")
    return _local(head)


def _check_scope(root: Tree) -> None:
    public = False
    defined = set()
    for statement in root.children:
        if not isinstance(statement, Tree):
            continue
        if statement.data == "public_decl":
            public = True
            statement = statement.children[0]
            if statement.data == "namespace" and (
                len(statement.children) != 2 or statement.children[-1].type != "IRI"
            ):
                raise _error(statement, "Only named concrete vocabularies may be public")
        elif statement.data == "block_result" and public:
            raise _error(statement, "A public namespace cannot also return an expression")
        if statement.data == "namespace":
            # A declaration binds the default slot or a local vocabulary name.
            names = [str(statement.children[0]) if len(statement.children) == 2 else "::"]
        elif statement.data == "destructure":
            names = list(map(str, statement.children[0].children))
        elif statement.data == "import_stmt":
            names = [
                str(t) for t in statement.children if isinstance(t, Token) and t.type == "NAME"
            ]
        elif statement.data == "definition":
            names = [_definition_name(statement.children[0])]
        else:
            continue
        for name in names:
            if name in defined:
                raise _error(statement, f"Duplicate definition of {name}")
            defined.add(name)


def _check(root: Tree) -> None:
    _check_scope(root)
    for block in root.find_data("block"):
        _check_scope(block)
    for projection in root.find_data("projection_fields"):
        keys = [item.children[0] for item in projection.children]
        if len(set(keys)) != len(keys):
            raise _error(projection, "Duplicate selector")
    for labels in root.find_data("labels"):
        if len(set(labels.children)) != len(labels.children):
            raise _error(labels, "Duplicate selector")
    for form in ("record", "tuple_value", "spread_product"):
        for product in root.find_data(form):
            names = set()
            positional = False
            for child in product.children:
                if isinstance(child, Tree) and child.data == "named_arg":
                    label = child.children[0]
                    if label in names:
                        raise _error(label, f"Duplicate field {label}")
                    names.add(label)
                elif not isinstance(child, Tree) or child.data != "spread":
                    positional = True
            if names and positional:
                raise _error(product, "Cannot mix positional and named fields")
    for pattern in root.find_data("pattern"):
        outputs = set()
        for item in pattern.children:
            if isinstance(item, Tree) and item.data == "output":
                variable = str(item.children[0])
                if variable in outputs:
                    raise _error(item, f"Duplicate output {variable}")
                outputs.add(variable)
    stack = [(root, False)]
    while stack:
        node, inside = stack.pop()
        if isinstance(node, Tree):
            stack.extend((child, inside or node.data == "pattern") for child in node.children)
        elif node.type == "CAPTURE" and not inside:
            raise _error(node, "A $capture belongs inside a pattern")


def parse(source: str, start: str = "program") -> Tree:
    """Recognize the selected surface language and check definition heads."""
    if start not in STARTS:
        raise ValueError(f"Expected one of {STARTS}")
    try:
        tree = parser().parse(source, start=start)
    except UnexpectedInput as exc:
        raise SyntaxError(f"{exc.line}:{exc.column}  {exc}") from exc
    _check(tree)
    return tree


def main() -> int:
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("source", help="UTF-8 file or - for stdin")
    cli.add_argument("--start", choices=STARTS, default="program")
    cli.add_argument("--tree", action="store_true", help="Print the syntax tree")
    args = cli.parse_args()
    try:
        text = sys.stdin.read() if args.source == "-" else Path(args.source).read_text("utf-8")
        result = parse(text, args.start)
    except (OSError, UnicodeError, SyntaxError) as exc:
        print(f"{args.source}:{exc}", file=sys.stderr)
        return 1
    print(result.pretty() if args.tree else f"{args.source} parses as {args.start}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
