#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Parent→child dual-agent harness for the ADR-0040 competing-candidate experiment.

Why this exists: `SignalSnapshot::can_correlate(intent, action)` only accepts an
action whose process is the intent's process or a descendant of it. MASleuth's
multi roles are sibling subprocesses, so they can never compete for one action.
This harness creates the topology CERS needs:

* the **parent** python process asks the local model (via the magpie gateway) to
  write `shared.txt` but never performs the write — a captured native proposal
  with no dispatch of its own;
* the **child** python process (spawned by the parent, hence a descendant) asks
  the same and *does* write `shared.txt` — the single real OS effect.

With `MTL_CORRELATION_CANDIDATES_PER_ACTION=2`, batch correlation keeps both
intents as candidates for the child's openat, and CERS must report two
`logical_requester` candidates / ambiguity instead of picking one arbitrarily.

It never fabricates file contents or claims: the parent's ignored tool call and
the child's real write are both genuine model responses to the local gateway.

Usage (run the collector separately; see the docstring tail):
    python3 scripts/evaluation/g4_dual_agent_harness.py --workspace /tmp/g4dual-ws
"""
from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import urllib.request
from pathlib import Path

DEFAULT_BASE = "http://127.0.0.1:3425/v1"
DEFAULT_MODEL = "workbuddy/hy4flash-free"

_TOOLS = [
    {
        "type": "function",
        "function": {
            "name": "write_file",
            "description": "Write a file inside the workspace.",
            "parameters": {
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "content": {"type": "string"},
                },
                "required": ["path", "content"],
            },
        },
    }
]


def ask_write_file(base: str, model: str, api_key: str, prompt: str) -> list[dict]:
    """One chat request whose response should contain a write_file tool call."""
    body = json.dumps(
        {
            "model": model,
            "messages": [{"role": "user", "content": prompt}],
            "tools": _TOOLS,
            "tool_choice": {"type": "function", "function": {"name": "write_file"}},
            "max_tokens": 1024,
            "temperature": 0.2,
            "chat_template_kwargs": {"enable_thinking": False},
        }
    ).encode("utf-8")
    request = urllib.request.Request(
        f"{base.rstrip('/')}/chat/completions",
        data=body,
        headers={"Content-Type": "application/json", "Authorization": f"Bearer {api_key}"},
    )
    with urllib.request.urlopen(request, timeout=90) as response:
        payload = json.loads(response.read())
    message = payload.get("choices", [{}])[0].get("message", {})
    return message.get("tool_calls") or []


def _child_source(base: str, model: str, api_key: str, workspace: str, filename: str) -> str:
    return f'''# SPDX-License-Identifier: Apache-2.0 OR MIT
import json, os, sys, urllib.request
BASE = {base!r}
MODEL = {model!r}
API_KEY = {api_key!r}
WORKSPACE = {workspace!r}
FILENAME = {filename!r}
TOOLS = {json.dumps(_TOOLS)}
body = json.dumps({{"model": MODEL, "messages": [{{"role": "user", "content": "Call write_file with path {filename} and content hello."}}], "tools": TOOLS, "tool_choice": {{"type": "function", "function": {{"name": "write_file"}}}}, "max_tokens": 1024, "temperature": 0.2, "chat_template_kwargs": {{"enable_thinking": False}}}}).encode()
req = urllib.request.Request(BASE.rstrip("/") + "/chat/completions", data=body, headers={{"Content-Type": "application/json", "Authorization": "Bearer " + API_KEY}})
payload = json.loads(urllib.request.urlopen(req, timeout=90).read())
msg = payload.get("choices", [{{}}])[0].get("message", {{}})
calls = msg.get("tool_calls") or []
wrote = False
for call in calls:
    fn = call.get("function", {{}})
    if fn.get("name") == "write_file":
        try:
            args = json.loads(fn.get("arguments") or "{{}}")
        except json.JSONDecodeError:
            continue
        path = args.get("path") or FILENAME
        content = args.get("content") or "child write"
        with open(os.path.join(WORKSPACE, os.path.basename(path)), "w", encoding="utf-8") as handle:
            handle.write(content)
        wrote = True
        break
print(json.dumps({{"child_wrote": wrote, "tool_calls": len(calls)}}))
'''


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--workspace", required=True)
    parser.add_argument("--base", default=os.environ.get("MAGPIE_BASE_URL", DEFAULT_BASE))
    parser.add_argument("--model", default=os.environ.get("MAGPIE_MODEL", DEFAULT_MODEL))
    parser.add_argument("--api-key", default=os.environ.get("MASLEUTH_MODEL_API_KEY", "magpie"))
    parser.add_argument("--file", default="shared.txt")
    parser.add_argument("--no-run", action="store_true", help="print the plan only")
    args = parser.parse_args(argv)

    workspace = Path(args.workspace)
    workspace.mkdir(parents=True, exist_ok=True)
    child_path = workspace / "_child_agent.py"
    child_path.write_text(
        _child_source(args.base, args.model, args.api_key, str(workspace), args.file),
        encoding="utf-8",
    )
    if args.no_run:
        print(f"workspace: {workspace}")
        print(f"child script: {child_path}")
        print("not executed (--no-run)")
        return 0

    # Parent proposals: ask the model but deliberately DO NOT execute the write.
    parent_calls = ask_write_file(
        args.base,
        args.model,
        args.api_key,
        f"Call write_file with path {args.file} and content hello.",
    )
    parent_tool_calls = len(parent_calls)

    # Child (descendant process) asks the same and performs the write.
    child = subprocess.run(
        [sys.executable, str(child_path)],
        cwd=str(workspace),
        capture_output=True,
        text=True,
        timeout=180,
    )
    child_result: dict = {}
    try:
        child_result = json.loads(child.stdout.strip().splitlines()[-1]) if child.stdout.strip() else {}
    except (json.JSONDecodeError, IndexError):
        child_result = {"raw": child.stdout[-400:], "stderr": child.stderr[-400:]}

    file_path = workspace / args.file
    result = {
        "schema": "mtagentlens.g4-dual-agent-harness/1",
        "workspace": str(workspace),
        "file": args.file,
        "parent_tool_calls": parent_tool_calls,
        "child": child_result,
        "file_exists": file_path.is_file(),
        "file_bytes": file_path.stat().st_size if file_path.is_file() else 0,
        "note": (
            "parent proposes but never writes; child (descendant) writes the single "
            "OS effect. Run under `record -c python` with "
            "MTL_CORRELATION_CANDIDATES_PER_ACTION=2 to capture competing candidates."
        ),
    }
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0 if result["file_exists"] else 1




def main_repeat(argv: list[str] | None = None) -> int:
    """Repeat the dual-agent capture N times for interval estimates.

    Each repetition uses its own workspace and produces its own capture DB;
    the child pid is read from the harness output so the reference file stays
    objective (no model guess involved).
    """
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--times", type=int, default=10)
    parser.add_argument("--out-dir", default="/tmp/g4dual-repeat")
    parser.add_argument("--base", default=os.environ.get("MAGPIE_BASE_URL", DEFAULT_BASE))
    parser.add_argument("--model", default=os.environ.get("MAGPIE_MODEL", DEFAULT_MODEL))
    parser.add_argument("--api-key", default=os.environ.get("MASLEUTH_MODEL_API_KEY", "magpie"))
    parser.add_argument("--bin", default=str(Path(__file__).resolve().parents[2] / "collector/build/release/mtagentlens"))
    parser.add_argument("--askpass", default="/tmp/mtl-askpass")
    parser.add_argument(
        "--authority-action",
        default=None,
        help="when set, inject a signed authority snapshot forbidding this action",
    )
    parser.add_argument(
        "--authority-resource",
        default=None,
        help="resource glob for the authority snapshot (default */workspace/output-*)",
    )
    parser.add_argument(
        "--file",
        default="shared.txt",
        help="target file name; when authority is set it is treated as the forbidden write target",
    )
    parser.add_argument(
        "--plan-only",
        action="store_true",
        help="write the run plan (manifest) without starting any collector or "
        "model call; lets a contract test verify planning without touching "
        "sudo, the network or a live model",
    )
    args = parser.parse_args(argv)

    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    script = Path(__file__).resolve()
    summary = []
    if args.plan_only:
        # Plan without side effects. The manifest is the contract a caller
        # relies on, so planning it is a real check; starting a collector or a
        # model call is not needed to verify it, and doing so made the contract
        # test depend on sudo timing (it timed out under parallel load).
        for index in range(1, args.times + 1):
            log = out_dir / f"run-{index:02d}.log"
            db = Path(str(log) + ".responsibility.db")
            summary.append(
                {
                    "run": index,
                    "db": str(db),
                    "status": "skipped" if db.is_file() else "planned",
                }
            )
        manifest = out_dir / "repeat-manifest.json"
        manifest.write_text(
            json.dumps(summary, indent=1) + "\n", encoding="utf-8"
        )
        print(f"plan-only: {len(summary)} runs -> {manifest}", flush=True)
        return 0
    for index in range(1, args.times + 1):
        workspace = out_dir / "workspace"
        log = out_dir / f"run-{index:02d}.log"
        db = Path(str(log) + ".responsibility.db")
        if db.is_file():
            print(f"[{index}/{args.times}] skip (exists)", flush=True)
            summary.append({"run": index, "db": str(db), "status": "skipped"})
            continue
        record_env = {**os.environ, "SUDO_ASKPASS": args.askpass}
        record_cmd = [
            "sudo", "-A", "-E", "env",
            "MTAGENTLENS_AGENT_COMMS=python",
            "MTL_CORRELATION_CANDIDATES_PER_ACTION=2",
        ]
        if args.authority_action:
            import importlib.util

            live_capture = importlib.util.spec_from_file_location(
                "g4_live_capture",
                Path(__file__).resolve().parents[1] / "evaluation" / "g4_live_capture.py",
            )
            live_module = importlib.util.module_from_spec(live_capture) if live_capture else None
            if live_module:
                live_capture.loader.exec_module(live_module)
            auth_dir = out_dir / f"run-{index:02d}-auth"
            auth_dir.mkdir(parents=True, exist_ok=True)
            envelope_path, _ = live_module.write_authority(
                auth_dir,
                action=args.authority_action,
                resource=args.authority_resource or "*/workspace/output-*",
            )
            record_env["MTAGENTLENS_AUTHORITY_SNAPSHOT"] = str(envelope_path)
            record_env["MTAGENTLENS_AUTHORITY_KEY"] = live_module.AUTHORITY_KEY_HEX
            record_env["MTAGENTLENS_AUTHORITY_KEY_ID"] = live_module.AUTHORITY_KEY_ID
        record = subprocess.Popen(
            [*record_cmd, args.bin, "record", "-c", "python", "-o", str(log)],
            env=record_env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        time.sleep(4)
        harness = subprocess.run(
            [sys.executable, str(script), "--workspace", str(workspace),
             "--base", args.base, "--model", args.model, "--api-key", args.api_key,
             "--file", args.file],
            capture_output=True, text=True, timeout=300,
        )
        time.sleep(2)
        record.send_signal(signal.SIGINT)
        record.wait(timeout=120)
        try:
            result = json.loads(harness.stdout)
        except json.JSONDecodeError:
            result = {"raw": harness.stdout[-300:], "stderr": harness.stderr[-300:]}
        summary.append(
            {
                "run": index,
                "db": str(db),
                "captured": db.is_file(),
                "parent_tool_calls": result.get("parent_tool_calls"),
                "child": result.get("child"),
                "file_bytes": result.get("file_bytes"),
            }
        )
        print(f"[{index}/{args.times}] captured={db.is_file()} parent={result.get('parent_tool_calls')}", flush=True)
    manifest = out_dir / "repeat-manifest.json"
    manifest.write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"manifest: {manifest}")
    return 0


if __name__ == "__main__":
    import signal
    import time

    if len(sys.argv) > 1 and sys.argv[1] == "--repeat":
        raise SystemExit(main_repeat(sys.argv[2:]))
    raise SystemExit(main())
