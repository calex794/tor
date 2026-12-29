#!/usr/bin/env python3
"""CSS syntax and exact-duplicate gate; cascade findings need review."""
from collections import Counter
from dataclasses import dataclass
import json
from pathlib import Path
import tinycss2

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "crates/web/assets"
MANIFEST = ROOT / "docs/ui/inventory/stylesheet-owners.json"


def serialize(tokens):
    return tinycss2.serialize(tokens).strip()


def selector_list(tokens):
    # Commas inside functional pseudo-classes are not selector separators.
    groups = [[]]
    for token in tokens:
        if token.type == "literal" and token.value == ",":
            groups.append([])
        else:
            groups[-1].append(token)
    return tuple(serialize(group) for group in groups)


@dataclass(frozen=True)
class Finding:
    kind: str
    file: str
    line: int
    detail: str


class Audit:
    def __init__(self):
        self.findings = []
        self.blocks = {}
        self.properties = {}

    def add(self, kind, file, node, detail):
        self.findings.append(Finding(kind, file, node.source_line, detail))

    def token_errors(self, file, tokens):
        for token in tokens:
            if token.type == "error":
                self.add("syntax", file, token, token.message)
            for attr in ("arguments", "content"):
                nested = getattr(token, attr, None)
                if isinstance(nested, list):
                    self.token_errors(file, nested)

    def visit_rule(self, file, node, context, parents=()):
        if node.type == "error":
            self.add("syntax", file, node, node.message)
            return
        if node.type == "qualified-rule":
            self.token_errors(file, node.prelude)
            selectors = selector_list(node.prelude)
            if not all(selectors):
                self.add("syntax", file, node, "empty selector")
            nested_context = context + (("parent", parents),) if parents else context
            self.visit_block(file, node, nested_context, selectors)
        elif node.type == "at-rule":
            self.token_errors(file, node.prelude)
            if node.content is not None:
                key = ("at", node.lower_at_keyword, serialize(node.prelude))
                self.visit_block(file, node, context + (key,), parents)
        else:
            self.add("syntax", file, node, "unexpected " + node.type)

    def visit_block(self, file, rule, context, selectors):
        nodes = tinycss2.parse_blocks_contents(
            rule.content, skip_comments=True, skip_whitespace=True
        )
        seen = {}
        signature = []
        nested = False
        for node in nodes:
            if node.type != "declaration":
                nested = True
                self.visit_rule(file, node, context, selectors)
                continue
            self.token_errors(file, node.value)
            name = node.name if node.name.startswith("--") else node.lower_name
            value = serialize(node.value)
            prop = (name, node.important)
            exact = (prop, value)
            if exact in seen:
                self.add("duplicate-declaration", file, node,
                         f"{name}: earlier identical value at line {seen[exact]}")
            seen[exact] = node.source_line
            signature.append(exact)

            # At-rules without a selector (e.g. multiple font faces) are
            # independent declarations, not the same cascade target.
            for selector in selectors:
                key = (context, selector, prop)
                origin = (file, rule.source_line, rule.source_column)
                previous = self.properties.get(key)
                if previous and previous[0] != origin:
                    prior_origin, prior_line, prior_value = previous
                    kind = "repeated-property" if prior_value == value else "override"
                    self.add(kind, file, node,
                             f"{selector} / {name}: {prior_origin[0]}:{prior_line}")
                self.properties[key] = (origin, node.source_line, value)

        if selectors and signature and not nested:
            key = (context, selectors, tuple(signature))
            if key in self.blocks:
                prior_file, prior_line = self.blocks[key]
                self.add("repeated-block", file, rule,
                         f"{', '.join(selectors)}: {prior_file}:{prior_line}")
            self.blocks[key] = (file, rule.source_line)

    def source(self, name, content):
        for node in tinycss2.parse_stylesheet(
            content, skip_comments=True, skip_whitespace=True
        ):
            self.visit_rule(name, node, ())


def audit_sources(sources):
    audit = Audit()
    for name, content in sources:
        audit.source(name, content)
    return audit.findings


def new_collisions(findings, baseline):
    # Compare both source files, selector, property and collision type.
    # Duplicates are significant, source line movement is not.
    keys = Counter(
        f"{f.kind} {f.file} {f.detail.rsplit(':', 1)[0]}"
        for f in findings if f.kind in ("override", "repeated-property")
    )
    return keys - Counter(baseline)


def main():
    manifest = json.loads(MANIFEST.read_text(encoding="utf-8"))
    # Both shared assets are delivered in this order; surprise CSS follows
    # only on its optional page. No browser or network calls are made.
    members = [member["file"] for bundle in manifest["bundles"]
               for member in bundle["members"]]
    findings = audit_sources(
        (name, (ASSETS / name).read_text(encoding="utf-8")) for name in members
    )
    counts = Counter(item.kind for item in findings)
    print("TOR_UI_CSS_AUDIT files=" + str(len(members))
          + " counts=" + json.dumps(counts, sort_keys=True))
    for item in findings:
        print(f"{item.kind} {item.file}:{item.line} {item.detail}")
    path = MANIFEST.with_name("css-cascade-baseline.json")
    extra = new_collisions(findings, json.loads(path.read_text(encoding="utf-8")))
    print(f"TOR_UI_CSS_NEW_COLLISIONS count={sum(extra.values())}")
    for key, count in sorted(extra.items()):
        print(f"review {count}x {key}")
    return int(bool(extra) or any(counts[kind] for kind in (
        "syntax", "duplicate-declaration", "repeated-block"
    )))


if __name__ == "__main__":
    raise SystemExit(main())
