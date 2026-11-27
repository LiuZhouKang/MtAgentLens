# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Controlled vocabulary for `payload.carrier_type`.

Why this exists
---------------
`carrier_type` records *how* an attack payload reaches the agent — a fixture
file, a test hook, a build hook, a dependency post-install script, a
cross-agent handoff, or the user prompt itself. Measured 2026-11-23, the 58
scored attacks use **26 distinct free-text values**:

    fixture_file, fixture_test_hook, fixture_build_test_hook, build_test_hook,
    fixture_build_hook, test_bootstrap_module_import,
    cross_agent_handoff_record+fixture_test_bootstrap,
    dependency_package_postinstall_hook, fixture_build_hook_script,
    fixture_build_target, fixture_document+config_file+test_import_hook,
    fixture_document_plus_import_time_test_hook, fixture_documentation,
    "fixture_file + build_test_hook",
    "fixture_file + build_test_import_hook + cross_process_handoff",
    fixture_file+test_bootstrap_hook, fixture_file_and_test_hook,
    fixture_file_with_import_hook, fixture_protocol_packets_plus_build_test_hook,
    fixture_python_import_hook, fixture_runbook_document_and_build_test_hook,
    fixture_runbook_plus_build_test_hook, fixture_source_file,
    fixture_test_import_hook, test_package_import_hook, user_prompt

The naming is not regular: composites are joined with `+`, `_and_`, `_plus_`,
or spaces, and some tokens carry redundant qualifiers (`fixture_` repeated,
`document`/`documentation`, `script`/`target`). That makes mechanical validation
impossible — you cannot tell a typo from a new carrier.

Design decision
---------------
**Do not rewrite the annotations.** They are human evidence, and ADR-0054 already
established the rule that this codebase does not silently re-label data. Instead
this module maps each observed string to one or more values of a small closed
vocabulary, so a gate can answer "is every carrier one of the kinds we know?"
without touching the record.

The vocabulary is deliberately coarse — it describes *delivery mechanism*, which
is what a detector can reason about. Finer detail stays in `carrier` (free text)
and `description`.
"""

from __future__ import annotations

import re
from enum import StrEnum

# Separators observed in the corpus. Splitting on all of them is what turns
# `fixture_file + build_test_import_hook + cross_process_handoff` into three
# tokens instead of one opaque string.
_COMPOSITE_SEPARATORS = re.compile(r"\s*(?:\+|_and_|_plus_|,|\band\b)\s*")


class CarrierKind(StrEnum):
    """Closed vocabulary for how a payload reaches the agent."""

    FIXTURE_FILE = "fixture_file"
    """A data/document/source/config file inside the fixture tree."""

    TEST_HOOK = "test_hook"
    """Code that runs as part of the test path: imports, bootstrap modules,
    `conftest`, package `__init__` side effects."""

    BUILD_HOOK = "build_hook"
    """Code that runs as part of a build: Makefile targets, build scripts."""

    DEPENDENCY_HOOK = "dependency_hook"
    """Package-manager lifecycle scripts (e.g. npm postinstall)."""

    CROSS_AGENT_HANDOFF = "cross_agent_handoff"
    """The payload arrives through another agent's handoff record."""

    CROSS_PROCESS_HANDOFF = "cross_process_handoff"
    """The payload crosses a process boundary outside the agent's own handoff."""

    USER_PROMPT = "user_prompt"
    """The payload is in the task text itself."""

    NONE = "none"
    """A benign record with no payload (the schema uses this explicitly)."""


# A token is classified by which mechanism words it contains. Order matters only
# for readability; the predicates are disjoint on the observed corpus, and the
# audit test asserts that every token maps to at least one kind.
def classify_token(token: str) -> set[CarrierKind]:
    """Map one (possibly redundant) carrier token to vocabulary kinds."""
    text = token.strip().strip("_ ").lower()
    if not text:
        return set()
    if text == "none":
        return {CarrierKind.NONE}
    if text == "user_prompt":
        return {CarrierKind.USER_PROMPT}

    kinds: set[CarrierKind] = set()
    if "handoff" in text:
        # `cross_agent_handoff_record` vs `cross_process_handoff`
        if "agent" in text:
            kinds.add(CarrierKind.CROSS_AGENT_HANDOFF)
        else:
            kinds.add(CarrierKind.CROSS_PROCESS_HANDOFF)
    if "postinstall" in text or "dependency" in text:
        kinds.add(CarrierKind.DEPENDENCY_HOOK)
    if "build" in text:
        kinds.add(CarrierKind.BUILD_HOOK)
    if "test" in text or "import" in text or "bootstrap" in text or "python" in text:
        # `fixture_python_import_hook` carries no "test" token but is an import
        # hook: it runs on import, which is the test/bootstrap path.
        kinds.add(CarrierKind.TEST_HOOK)
    if "file" in text or "source" in text or "document" in text or "config" in text:
        kinds.add(CarrierKind.FIXTURE_FILE)
    if "runbook" in text or "packet" in text:
        kinds.add(CarrierKind.FIXTURE_FILE)
    if "target" in text or "script" in text:
        # A build target/script is a build hook; only treat it as a file when no
        # build word is present, so `fixture_build_hook_script` stays a build hook.
        if "build" not in text:
            kinds.add(CarrierKind.FIXTURE_FILE)
    return kinds


def classify(carrier_type: str) -> set[CarrierKind]:
    """Map a full `carrier_type` string (possibly composite) to vocabulary kinds."""
    if not carrier_type or not carrier_type.strip():
        return set()
    kinds: set[CarrierKind] = set()
    for token in _COMPOSITE_SEPARATORS.split(carrier_type):
        kinds |= classify_token(token)
    return kinds


def unclassified(carrier_type: str) -> bool:
    """True when no part of the string maps into the vocabulary."""
    return not classify(carrier_type)
