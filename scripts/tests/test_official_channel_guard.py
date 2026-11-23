# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Contract tests for the 'no official DeepSeek channel for scenario runs' guard.

User hard constraint (2026-11-19): never run scenarios through the official
DeepSeek channel (`https://api.deepseek.com/anthropic`); scenario runs go
through the magpie loopback gateway (`http://127.0.0.1:3425`,
`workbuddy/hy4flash-free`).

The overhead experiment scripts predate the constraint (frozen 2026-10-28/29,
recorded as DeepSeek Flash in the manifest). Their *historical results* stay
frozen, but the *code* must not default to the forbidden channel: anyone
re-running `--recover` or a diagnostics probe would otherwise bill the official
API. These tests pin the guard so a future change cannot silently re-introduce
an official-channel default.
"""

from __future__ import annotations

import json
from pathlib import Path

import pytest

from scripts.evaluation import overhead_workload as workload
from scripts.evaluation import run_overhead_experiment as experiment

ROOT = Path(workload.__file__).resolve().parents[2]
DEEPSEEK_ENV = ROOT / "env" / "config" / "vendors" / "deepseek" / "claude.env"
MAGPIE_ENV = ROOT / "env" / "config" / "vendors" / "magpie" / "claude.env"


def test_deepseek_vendor_env_is_disabled_not_loadable(monkeypatch):
    """The DeepSeek official vendor must be sanitised: no live base URL, no key.

    2026-11-20: the official DeepSeek vendor files were disabled (base_url
    redirected to a dead loopback port, auth token replaced) after the keys were
    backed up to /home/lzk/.mtl-keys-backup/. Loading them must not yield a
    usable official endpoint, and the code guard must tolerate their sanitised
    state. The original keys are gone from the working tree.
    """
    monkeypatch.delenv("MTL_ALLOW_OFFICIAL_CHANNEL", raising=False)
    if not DEEPSEEK_ENV.is_file():
        pytest.skip("vendors/deepseek/claude.env not present")
    text = DEEPSEEK_ENV.read_text(encoding="utf-8")
    assert "api.deepseek.com" not in text, "official base URL must be gone"
    assert "sk-" not in text, "official key must be gone"
    # Whatever loads from it must stay on the dead loopback port.
    assert "127.0.0.1:9" in text, "disabled vendor must point at a dead port"


def test_any_vendor_file_never_contains_official_key():
    """No working-tree vendor file may carry an official sk- key or URL."""
    vendors = ROOT / "env" / "config" / "vendors"
    offenders = []
    for path in vendors.rglob("*"):
        if not path.is_file():
            continue
        text = path.read_text(encoding="utf-8", errors="ignore")
        if "sk-" in text or "api.deepseek.com" in text:
            offenders.append(str(path))
    assert not offenders, f"official credentials still present in: {offenders}"


def test_run_overhead_experiment_defaults_to_magpie_not_deepseek():
    """The CLI default must be the loopback gateway, not the official endpoint."""
    source = Path(experiment.__file__).read_text(encoding="utf-8")
    assert "--vendor-env" in source
    assert "vendors/deepseek/" not in source.split("--vendor-env")[1].split("\n")[0], (
        "the default --vendor-env must not point at the official channel"
    )


def test_overhead_diagnostics_loads_magpie_by_default():
    """The diagnostics probe must not hardcode the official vendor file."""
    source = (ROOT / "scripts" / "evaluation" / "overhead_diagnostics.py").read_text(
        encoding="utf-8"
    )
    assert "vendors/deepseek/claude.env" not in source, (
        "overhead_diagnostics must not load the official-channel vendor by default"
    )


def test_workload_model_defaults_to_magpie_not_official(monkeypatch):
    """The workload's default model must be the magpie free model."""
    monkeypatch.delenv("MTL_AGENT_MODEL", raising=False)
    assert workload.MODEL == "workbuddy/hy4flash-free", (
        f"default model must be the magpie free model, got {workload.MODEL!r}"
    )


def test_workload_model_is_env_overridable(monkeypatch):
    """An explicit override is the sanctioned way to use another model."""
    monkeypatch.setenv("MTL_AGENT_MODEL", "some-other-model")
    import importlib

    reloaded = importlib.reload(workload)
    assert reloaded.MODEL == "some-other-model"

def test_observer_provider_has_no_official_fallback_default():
    """The Rust observer provider must never fall back to the official API.

    `ObserverLLMProvider::from_env` historically defaulted to
    `https://api.deepseek.com/anthropic` when ANTHROPIC_BASE_URL was unset —
    a fail-open that would bill the official channel on any configuration gap.
    The provider must fail closed instead: no official URL may appear as a
    default in the Rust source.
    """
    provider_src = (
        ROOT / "collector" / "src" / "responsibility" / "observer" / "provider.rs"
    ).read_text(encoding="utf-8")
    assert "api.deepseek.com" not in provider_src, (
        "observer provider must not contain any official DeepSeek URL, "
        "even as a fallback default"
    )
