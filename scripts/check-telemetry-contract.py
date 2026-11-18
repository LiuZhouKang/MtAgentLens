#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
# Copyright (c) 2026 MtAgentLens Project
"""Telemetry contract gate: registry, forbidden fields and OTLP/JSON rules.

Single source of truth: the fenced ``BEGIN REGISTRY JSON`` block in
``docs/contracts/telemetry-attributes.md`` (also embedded by
``collector/src/telemetry/attributes.rs``).

Checks
------
1. registry structure (schema_version, unique keys, valid type/stability,
   registered/forbidden disjoint, pinned provider/operation enums);
2. every emitted attribute key in ``collector/tests/fixtures/otlp/*.json`` is
   registered (gen_ai./mtl./mcp./jsonrpc./rpc./process./service./telemetry.);
3. ``forbidden_emit`` names never appear in fixtures or in exporter source;
4. ``gen_ai.response.finish_reasons`` / ``mtl.finish_reasons`` are OTLP
   ``arrayValue`` of ``stringValue`` (comma strings are a contract failure);
5. token rules: ``gen_ai.usage.*`` is a strictly positive integer and only
   appears on spans with ``mtl.provider.basis`` in {config, import};
6. scope isolation: ``io.mtagentlens.telemetry`` spans never carry ``gen_ai.*``;
7. ``mtl.claim.stage`` is not consumed by product UI paths;
8. exporter source literals (``"gen_ai.*"``) are registered.

Run: ``python3 scripts/check-telemetry-contract.py [--root DIR] [--self-test]``
Exit code 0 = contract holds, 1 = violations, 2 = usage/environment error.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import tempfile
from pathlib import Path

REGISTRY_BEGIN = "<!-- BEGIN REGISTRY JSON -->"
REGISTRY_END = "<!-- END REGISTRY JSON -->"
REGISTRY_DOC = "docs/contracts/telemetry-attributes.md"
FIXTURES_DIR = "collector/tests/fixtures/otlp"
EXPORTER_SOURCE = "collector/src/telemetry/otlp.rs"
PRODUCT_UI_DIRS = [
    "frontend/lib/telemetry",
    "frontend/components/sessions",
    "frontend/app/(main)/sessions",
]
ATTRIBUTE_NAMESPACES = (
    "gen_ai.",
    "mtl.",
    "mcp.",
    "jsonrpc.",
    "rpc.",
    "process.",
    "service.",
    "telemetry.",
)
VALID_TYPES = {"string", "int", "double", "bool", "string[]", "enum"}
VALID_STABILITY = {"stable", "development", "local-v1", "deprecated", "absent"}
PINNED_PROVIDERS = {"anthropic", "openai", "gcp.gemini", "aws.bedrock", "azure.ai.openai"}
PINNED_OPERATIONS = {"chat", "generate_content", "execute_tool"}
TELEMETRY_SCOPE = "io.mtagentlens.telemetry"
FINISH_REASONS_KEYS = {"gen_ai.response.finish_reasons", "mtl.finish_reasons"}
GENAI_LITERAL_RE = re.compile(r'"(gen_ai\.[A-Za-z0-9_.]+)"')


class GateError(Exception):
    """Usage/environment problem (exit code 2)."""


def load_registry(root: Path) -> dict:
    path = root / REGISTRY_DOC
    if not path.is_file():
        raise GateError(f"missing registry document: {path}")
    document = path.read_text(encoding="utf-8")
    try:
        block = document.split(REGISTRY_BEGIN, 1)[1].split(REGISTRY_END, 1)[0]
    except IndexError as error:  # pragma: no cover - defensive
        raise GateError("registry markers are missing") from error
    try:
        registry = json.loads(block)
    except json.JSONDecodeError as error:
        raise GateError(f"registry JSON is invalid: {error}") from error
    return registry


def validate_registry(registry: dict) -> list[str]:
    violations: list[str] = []
    if registry.get("schema_version") != "mtl-telemetry/1":
        violations.append(
            f"registry: schema_version must be mtl-telemetry/1, got {registry.get('schema_version')!r}"
        )
    attributes = registry.get("attributes")
    if not isinstance(attributes, list) or not attributes:
        return violations + ["registry: attributes must be a non-empty array"]
    seen: set[str] = set()
    registered: set[str] = set()
    for entry in attributes:
        key = entry.get("key")
        value_type = entry.get("type")
        stability = entry.get("stability")
        if not isinstance(key, str) or not key or any(char.isspace() for char in key):
            violations.append(f"registry: invalid key {key!r}")
            continue
        if key in seen:
            violations.append(f"registry: duplicate key {key}")
        seen.add(key)
        registered.add(key)
        if value_type not in VALID_TYPES:
            violations.append(f"registry: {key} has invalid type {value_type!r}")
        if stability not in VALID_STABILITY:
            violations.append(f"registry: {key} has invalid stability {stability!r}")
        if stability in {"absent", "deprecated"}:
            violations.append(
                f"registry: {key} is {stability} and must be listed in forbidden_emit, not attributes"
            )
    forbidden = registry.get("forbidden_emit") or []
    forbidden_keys: set[str] = set()
    for entry in forbidden:
        key = entry.get("key")
        reason = entry.get("reason")
        if not isinstance(key, str) or not key:
            violations.append(f"registry: forbidden_emit entry without key: {entry!r}")
            continue
        if key in forbidden_keys:
            violations.append(f"registry: duplicate forbidden key {key}")
        forbidden_keys.add(key)
        if not isinstance(reason, str) or not reason:
            violations.append(f"registry: forbidden key {key} has no reason")
        if key in registered:
            violations.append(f"registry: {key} is both registered and forbidden")
    for pinned in PINNED_PROVIDERS:
        if pinned not in (registry.get("provider_names") or []):
            violations.append(f"registry: provider_names is missing {pinned}")
    for pinned in PINNED_OPERATIONS:
        if pinned not in (registry.get("operation_names") or []):
            violations.append(f"registry: operation_names is missing {pinned}")
    return violations


def iter_attribute_values(node, *, scope_name: str | None = None):
    """Yield (key, value_object, scope_name) for OTLP attribute entries."""
    if isinstance(node, dict):
        current_scope = scope_name
        if node.get("scope", {}).get("name"):
            current_scope = node["scope"]["name"]
        key = node.get("key")
        value = node.get("value")
        if isinstance(key, str) and isinstance(value, dict):
            yield key, value, current_scope
        for child in node.values():
            yield from iter_attribute_values(child, scope_name=current_scope)
    elif isinstance(node, list):
        for child in node:
            yield from iter_attribute_values(child, scope_name=scope_name)


def iter_spans(node):
    if isinstance(node, dict):
        spans = node.get("spans")
        if isinstance(spans, list):
            scope = node.get("scope", {}).get("name")
            for span in spans:
                if isinstance(span, dict):
                    yield span, scope
        for child in node.values():
            yield from iter_spans(child)
    elif isinstance(node, list):
        for child in node:
            yield from iter_spans(child)


def attribute_lookup(span: dict, key: str):
    for attribute in span.get("attributes") or []:
        if isinstance(attribute, dict) and attribute.get("key") == key:
            return attribute.get("value")
    return None


def check_fixture(path: Path, data, registry: dict) -> list[str]:
    violations: list[str] = []
    registered = {entry["key"] for entry in registry["attributes"]}
    forbidden = {entry["key"] for entry in registry.get("forbidden_emit", [])}
    relative = path.name

    for key, value, scope_name in iter_attribute_values(data):
        if key in forbidden:
            violations.append(f"{relative}: forbidden attribute emitted: {key}")
            continue
        if key.startswith(ATTRIBUTE_NAMESPACES) and key not in registered:
            violations.append(f"{relative}: unregistered attribute emitted: {key}")
        if key in FINISH_REASONS_KEYS:
            values = value.get("arrayValue", {}).get("values")
            if not isinstance(values, list) or not values:
                violations.append(
                    f"{relative}: {key} must be a non-empty OTLP arrayValue, got {value!r}"
                )
            elif any(not isinstance(item, dict) or "stringValue" not in item for item in values):
                violations.append(
                    f"{relative}: {key} arrayValue elements must be stringValue objects"
                )
        if key.startswith("gen_ai.usage."):
            int_value = value.get("intValue")
            try:
                number = int(int_value)
            except (TypeError, ValueError):
                violations.append(
                    f"{relative}: {key} must be an integer OTLP intValue, got {value!r}"
                )
            else:
                if number <= 0:
                    violations.append(
                        f"{relative}: {key} must be strictly positive when emitted, got {number}"
                    )
        if scope_name == TELEMETRY_SCOPE and key.startswith("gen_ai."):
            violations.append(
                f"{relative}: telemetry scope span carries GenAI attribute {key}"
            )

    for span, scope_name in iter_spans(data):
        basis = attribute_lookup(span, "mtl.provider.basis")
        basis_value = (basis or {}).get("stringValue")
        for attribute in span.get("attributes") or []:
            if not isinstance(attribute, dict):
                continue
            key = attribute.get("key")
            if isinstance(key, str) and key.startswith("gen_ai.usage."):
                if basis_value not in {"config", "import"}:
                    violations.append(
                        f"{relative}: {key} emitted without config|import provider basis"
                    )
        if scope_name == TELEMETRY_SCOPE:
            for attribute in span.get("attributes") or []:
                key = attribute.get("key") if isinstance(attribute, dict) else None
                if isinstance(key, str) and key.startswith("gen_ai."):
                    violations.append(
                        f"{relative}: telemetry scope span carries GenAI attribute {key}"
                    )

    text = json.dumps(data)
    for key in forbidden:
        if f'"{key}"' in text:
            violations.append(f"{relative}: forbidden key literal present: {key}")
    return violations


def check_exporter_source(root: Path, registry: dict) -> list[str]:
    path = root / EXPORTER_SOURCE
    if not path.is_file():
        return [f"missing exporter source: {path}"]
    text = path.read_text(encoding="utf-8")
    registered = {entry["key"] for entry in registry["attributes"]}
    forbidden = {entry["key"] for entry in registry.get("forbidden_emit", [])}
    violations: list[str] = []
    for key in sorted(set(GENAI_LITERAL_RE.findall(text))):
        if key.endswith("."):
            # Structural prefix checks such as `key.starts_with("gen_ai.usage.")`
            # are not emitted attribute names.
            continue
        if key in forbidden:
            violations.append(f"{EXPORTER_SOURCE}: forbidden gen_ai literal `{key}`")
        elif key not in registered:
            violations.append(f"{EXPORTER_SOURCE}: unregistered gen_ai literal `{key}`")
    return violations


def check_product_ui(root: Path) -> list[str]:
    violations: list[str] = []
    for relative in PRODUCT_UI_DIRS:
        directory = root / relative
        if not directory.is_dir():
            continue
        for path in directory.rglob("*"):
            if not path.is_file() or path.suffix not in {".ts", ".tsx", ".js", ".jsx"}:
                continue
            try:
                text = path.read_text(encoding="utf-8")
            except (OSError, UnicodeDecodeError):
                continue
            if "mtl.claim.stage" in text or "claim.stage" in text:
                violations.append(f"{path.relative_to(root)}: product UI consumes mtl.claim.stage")
    return violations


def check_root(root: Path) -> list[str]:
    registry = load_registry(root)
    violations = validate_registry(registry)
    fixtures_dir = root / FIXTURES_DIR
    fixture_count = 0
    if not fixtures_dir.is_dir():
        violations.append(f"missing OTLP fixture directory: {fixtures_dir}")
    else:
        for path in sorted(fixtures_dir.glob("*.json")):
            fixture_count += 1
            try:
                data = json.loads(path.read_text(encoding="utf-8"))
            except (OSError, json.JSONDecodeError) as error:
                violations.append(f"{path.name}: cannot parse fixture: {error}")
                continue
            violations.extend(check_fixture(path, data, registry))
    if fixture_count == 0:
        violations.append(f"no OTLP fixtures found under {fixtures_dir}")
    violations.extend(check_exporter_source(root, registry))
    violations.extend(check_product_ui(root))
    return violations


def write_fixture(directory: Path, name: str, payload) -> Path:
    path = directory / name
    path.write_text(json.dumps(payload, indent=2), encoding="utf-8")
    return path


def self_test(root: Path) -> int:
    """Plant each violation class in a temp fixture set and require detection."""
    registry = load_registry(root)
    base_registry_violations = validate_registry(registry)
    if base_registry_violations:
        print("SELF-TEST FAILED: shipped registry is invalid", file=sys.stderr)
        for violation in base_registry_violations:
            print(f"  {violation}", file=sys.stderr)
        return 2

    cases = {
        "unregistered gen_ai field": {
            "resourceSpans": [{
                "resource": {"attributes": []},
                "scopeSpans": [{
                    "scope": {"name": "io.mtagentlens.imported", "version": "v1"},
                    "spans": [{
                        "traceId": "0" * 32,
                        "spanId": "0" * 16,
                        "name": "x",
                        "kind": 3,
                        "startTimeUnixNano": "1",
                        "attributes": [
                            {"key": "gen_ai.unknown.field", "value": {"stringValue": "x"}},
                        ],
                    }],
                }],
            }]
        },
        "removed field": {
            "resourceSpans": [{
                "resource": {"attributes": []},
                "scopeSpans": [{
                    "scope": {"name": "io.mtagentlens.imported", "version": "v1"},
                    "spans": [{
                        "traceId": "0" * 32,
                        "spanId": "0" * 16,
                        "name": "x",
                        "kind": 3,
                        "startTimeUnixNano": "1",
                        "attributes": [
                            {"key": "gen_ai.system", "value": {"stringValue": "openai"}},
                        ],
                    }],
                }],
            }]
        },
        "finish_reasons string": {
            "resourceSpans": [{
                "resource": {"attributes": []},
                "scopeSpans": [{
                    "scope": {"name": "io.mtagentlens.imported", "version": "v1"},
                    "spans": [{
                        "traceId": "0" * 32,
                        "spanId": "0" * 16,
                        "name": "x",
                        "kind": 3,
                        "startTimeUnixNano": "1",
                        "attributes": [
                            {
                                "key": "gen_ai.response.finish_reasons",
                                "value": {"stringValue": "end_turn"},
                            },
                        ],
                    }],
                }],
            }]
        },
        "zero token": {
            "resourceSpans": [{
                "resource": {"attributes": []},
                "scopeSpans": [{
                    "scope": {"name": "io.mtagentlens.imported", "version": "v1"},
                    "spans": [{
                        "traceId": "0" * 32,
                        "spanId": "0" * 16,
                        "name": "x",
                        "kind": 3,
                        "startTimeUnixNano": "1",
                        "attributes": [
                            {"key": "gen_ai.usage.input_tokens", "value": {"intValue": "0"}},
                            {"key": "mtl.provider.basis", "value": {"stringValue": "config"}},
                        ],
                    }],
                }],
            }]
        },
        "genai in telemetry scope": {
            "resourceSpans": [{
                "resource": {"attributes": []},
                "scopeSpans": [{
                    "scope": {"name": "io.mtagentlens.telemetry", "version": "v1"},
                    "spans": [{
                        "traceId": "0" * 32,
                        "spanId": "0" * 16,
                        "name": "x",
                        "kind": 1,
                        "startTimeUnixNano": "1",
                        "attributes": [
                            {"key": "gen_ai.provider.name", "value": {"stringValue": "openai"}},
                        ],
                    }],
                }],
            }]
        },
    }
    expected = {
        "unregistered gen_ai field": "unregistered attribute",
        "removed field": "forbidden attribute",
        "finish_reasons string": "arrayValue",
        "zero token": "strictly positive",
        "genai in telemetry scope": "GenAI attribute",
    }
    failures: list[str] = []
    with tempfile.TemporaryDirectory(prefix="mtl-contract-self-test-") as temporary:
        fixture_dir = Path(temporary)
        for name, payload in cases.items():
            write_fixture(fixture_dir, name.replace(" ", "_") + ".json", payload)
            data = json.loads((fixture_dir / (name.replace(" ", "_") + ".json")).read_text())
            violations = check_fixture(
                fixture_dir / (name.replace(" ", "_") + ".json"), data, registry
            )
            joined = "\n".join(violations)
            if expected[name] not in joined:
                failures.append(f"self-test missed {name!r}: {violations or 'no violations'}")
        # A clean fixture must produce zero violations.
        clean = {
            "resourceSpans": [{
                "resource": {"attributes": []},
                "scopeSpans": [{
                    "scope": {"name": "io.mtagentlens.imported", "version": "v1"},
                    "spans": [{
                        "traceId": "a" * 32,
                        "spanId": "b" * 16,
                        "name": "chat",
                        "kind": 3,
                        "startTimeUnixNano": "1",
                        "attributes": [
                            {"key": "gen_ai.usage.input_tokens", "value": {"intValue": "12"}},
                            {"key": "mtl.provider.basis", "value": {"stringValue": "config"}},
                            {"key": "gen_ai.response.finish_reasons", "value": {"arrayValue": {
                                "values": [{"stringValue": "end_turn"}]}}},
                        ],
                    }],
                }],
            }]
        }
        clean_path = write_fixture(fixture_dir, "clean.json", clean)
        clean_violations = check_fixture(
            clean_path, json.loads(clean_path.read_text()), registry
        )
        if clean_violations:
            failures.append(f"self-test false positive on clean fixture: {clean_violations}")

    if failures:
        print("SELF-TEST FAILED", file=sys.stderr)
        for failure in failures:
            print(f"  {failure}", file=sys.stderr)
        return 2
    print("self-test OK: every planted violation is detected and the clean fixture passes")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent)
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="plant each violation class in a temp fixture set and require detection",
    )
    args = parser.parse_args(argv)
    root = args.root.resolve()
    try:
        if args.self_test:
            return self_test(root)
        violations = check_root(root)
    except GateError as error:
        print(f"telemetry contract gate: {error}", file=sys.stderr)
        return 2
    if violations:
        print(f"telemetry contract gate: FAILED ({len(violations)} violation(s))", file=sys.stderr)
        for violation in violations:
            print(f"  - {violation}", file=sys.stderr)
        return 1
    print("telemetry contract gate: OK")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
