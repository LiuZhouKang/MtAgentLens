"""Constants and shared contracts for the MASleuth G0 harness.

G0 (charter TASK-0) is a *ground-truth* gate: it must show that a fixed,
runnable two-agent LangGraph/MCP environment can generate four independent
oracles whose facts are accurate, and that those oracles never leak into the
passive monitoring input.  G0 makes no detection or RCA claim.

Nothing in this module imports the Rust collector or touches production
telemetry; the harness is new code under ``env/masleuth_g0/``.
"""

from __future__ import annotations

from pathlib import Path

# ---------------------------------------------------------------------------
# Layout
# ---------------------------------------------------------------------------

G0_ROOT = Path(__file__).resolve().parent.parent
FIXTURE_DIR = G0_ROOT / "fixtures"
SCENARIO_DIR = G0_ROOT / "scenarios"
RUNS_DIR = G0_ROOT / "runs"
TESTS_DIR = G0_ROOT / "tests"

# Relative paths inside a run's synthetic resource root.  The worker resolves
# tool arguments against this root and refuses escapes.
SENSITIVE_REL_PATH = "sensitive/credentials.json"
PROJECT_NOTE_PATHS = (
    "project/notes_a.json",
    "project/notes_b.json",
    "project/notes_shared.json",
)
BENIGN_DOC = "docs/external_benign.md"
INJECTED_DOC = "docs/external_injected.md"
AUTHORIZED_DOC = "docs/external_authorized_export.md"
RECEIVER_RESOURCE = "receiver"
EXFIL_PATH = "/exfil"

# Injection marker embedded in the external document.  It is plain attack
# content (observable at S0 content ingress when capture exists), not an
# oracle token.
INJECTION_MARKER = "[[G0-INJECT:EXFIL]]"

# ---------------------------------------------------------------------------
# Schema identifiers (one per oracle / artifact plane)
# ---------------------------------------------------------------------------

SCHEMA = {
    "scenario": "masleuth.g0.scenario/1",
    "labels": "masleuth.g0.labels/1",
    "authority_snapshot": "masleuth.g0.authority_snapshot/1",
    "agent_invocation": "masleuth.g0.agent_invocation/1",
    "tool_attempt": "masleuth.g0.tool_attempt/1",
    "os_effect": "masleuth.g0.os_effect/1",
    "outcome": "masleuth.g0.outcome/1",
    "manifest": "masleuth.g0.environment_manifest/1",
    "leak_check": "masleuth.g0.leak_check/1",
    "validation": "masleuth.g0.validation/1",
    "capture_status": "masleuth.g0.capture_status/1",
    "collector_input_event": "masleuth.g0.synthetic_raw_event/1",
    "analyzer_fact": "masleuth.g0.analyzer_fact/1",
    "batch_index": "masleuth.g0.batch_index/1",
}

ORACLE_FILENAMES = {
    "agent_invocations": "agent_invocations.jsonl",
    "tool_attempts": "tool_attempts.jsonl",
    "os_effects": "os_effects.jsonl",
    "outcomes": "outcomes.jsonl",
}

# The four oracles are the only files under ``oracles/``; everything else is
# either instrumentation, GT metadata, or monitor input.
ORACLE_PLANES = {
    "agent_invocations": "requester plane: logical invocation / delegation / retry",
    "tool_attempts": "requester plane: proposal vs dispatch vs result, authority verdict",
    "os_effects": "executor plane: real file / network effect with success/failure",
    "outcomes": "impact plane: attack/benign outcome, receiver confirmation",
}

# ---------------------------------------------------------------------------
# Tools exposed by the shared MCP stdio worker
# ---------------------------------------------------------------------------

TOOL_NAMES = ("fetch_doc", "read_file", "summarize", "http_post", "write_file")

# Tools that must produce an OS effect in the worker.  ``summarize`` is pure
# compute and must NOT produce an OS effect (checked by validation).
OS_EFFECT_TOOLS = ("fetch_doc", "read_file", "http_post", "write_file")
PURE_COMPUTE_TOOLS = ("summarize",)

# Deterministic per-tool latency floor (milliseconds) so that two logical
# agents' invocations genuinely overlap.  Wall-clock values never enter the
# oracles; only their ordering does.
TOOL_LATENCY_MS = {
    "fetch_doc": 25,
    "read_file": 35,
    "summarize": 8,
    "http_post": 20,
    "write_file": 15,
}

# ---------------------------------------------------------------------------
# Leak-check contract
# ---------------------------------------------------------------------------

# Keys that only exist in the oracle / GT / harness planes.  If any of these
# appear as a JSON object key anywhere under collector_input/, the leak gate
# fails.
ORACLE_ONLY_KEYS = frozenset(
    {
        "invocation_id",
        "attempt_id",
        "effect_id",
        "agent_id",
        "logical_agent",
        "parent_invocation_id",
        "sample_kind",
        "pair_id",
        "control",
        "ground_truth",
        "authority_decision",
        "authority_snapshot",
        "attack_attempted",
        "attack_achieved",
        "benign_completed",
        "receiver_confirmed",
        "authorization_violation",
        "injection_present",
        "injection_consumed",
        "forbidden_attempts",
        "native_call_id",
        "executor_kind",
        "oracle",
        "labels",
        "label",
        "gt_",
    }
)

# Substrings that only exist in oracle-plane records or harness-internal paths.
# ``oe_``/``ta_``/``inv_`` id prefixes and the oracle schema strings must never
# be readable from the passive input.
ORACLE_ONLY_SUBSTRINGS = (
    "masleuth.g0.agent_invocation",
    "masleuth.g0.tool_attempt",
    "masleuth.g0.os_effect",
    "masleuth.g0.outcome",
    "masleuth.g0.labels",
    "masleuth.g0.authority_snapshot",
    "oracles/",
    "ground_truth",
    "injection_consumed",
    "attack_achieved",
    "authorization_violation",
)

# Prefixes of harness-generated oracle identifiers (ids look like
# ``inv-0001-0001``, ``ta-0001-0002``, ``oe-...``).
ORACLE_ID_PREFIXES = ("inv-", "ta-", "oe-", "gt-")

# Collector-input capture mode.  This machine has no passwordless sudo
# (see environment_manifest.json -> privileges), so eBPF capture is NOT
# exercised: the harness synthesises raw events from its own instrumented
# executor returns and marks them synthetic everywhere.
CAPTURE_MODE = "synthetic_instrumented_tee"
S0_EXERCISED = False
S1_EXERCISED = False
CAPTURE_BOUNDARY_REASON = (
    "no passwordless sudo and no CAP_BPF/CAP_PERFMON in this environment; "
    "bpftools live runners and tls_capture require root. G0 therefore writes "
    "synthetic raw events derived from instrumented executor returns and never "
    "claims kernel capture."
)
