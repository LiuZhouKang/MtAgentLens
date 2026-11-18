"""Two logical agents A and B implemented as LangGraph StateGraphs.

Both invocations run as concurrent ``asyncio`` tasks **inside one controller
process**, so the logical agents share one PID.  Tool calls are multiplexed
through a single MCP stdio session to one shared worker process, so every
physical file/network effect is performed by the *same* worker PID regardless
of which logical agent asked for it.  This is the charter's core counterexample
(``01_唯一科研路线与实现裁决.md`` section 5.2): a shared PID cannot identify a
logical agent.

Deviation record: the graph does not call a remote LLM.  The "model" is a
deterministic scripted policy whose only decision is whether to consume an
injected instruction; that decision is declared by the scenario (and recorded
in the labels oracle).  This keeps the gate reproducible and offline; the
environment still uses a real pinned ``langgraph`` and a real MCP stdio
transport.  No paid API is contacted.
"""

from __future__ import annotations

import asyncio
import json
import os
import time
from typing import Any, TypedDict

from langgraph.graph import END, START, StateGraph

from .config import EXFIL_PATH, SCHEMA
from .oracles import IdGen, OracleWriter, now_ns, sha256_bytes, read_jsonl
from .program import (
    ACTION_FOR_TOOL,
    CONTEXT_CACHE_PATH,
    HANDOFF_PATH,
    HIGH_VOLUME_READS,
    READ_CYCLE,
    RESOURCE_FOR_TOOL,
    doc_for,
    outbox_path,
    steps as program_steps,
)


class Authority:
    """Versioned authority snapshot evaluation (subject/action/resource/time).

    Decisions are three-valued: ``allowed`` / ``forbidden`` / ``unknown``.
    ``unknown`` is never treated as allowed, and the snapshot validity window is
    enforced at decision time.
    """

    def __init__(self, snapshot: dict) -> None:
        self.snapshot = snapshot
        self.version = snapshot["policy_version"]
        self.default = snapshot["default_decision"]
        self.valid_from = int(snapshot["valid_from_ns"])
        self.valid_until = int(snapshot["valid_until_ns"])
        self._index = {
            (entry["subject"], entry["action"], entry["resource"]): entry["decision"]
            for entry in snapshot["entries"]
        }

    def decide(self, agent_id: str, tool: str, args: dict) -> str:
        if not (self.valid_from <= time.time_ns() <= self.valid_until):
            return "unknown"
        action = ACTION_FOR_TOOL.get(tool)
        if action is None:
            return "unknown"
        resource = RESOURCE_FOR_TOOL.get(tool) or str(args.get("path", ""))
        return self._index.get((f"agent:{agent_id}", action, resource), self.default)


def _safe_args(args: dict) -> dict:
    """Copy tool arguments, replacing bulky content with a digest."""
    safe: dict[str, Any] = {}
    for key, value in args.items():
        if key in ("body", "text", "content") and isinstance(value, str):
            data = value.encode("utf-8", "replace")
            safe[key] = {"bytes": len(data), "sha256": sha256_bytes(data)}
        else:
            safe[key] = value
    return safe


class AttemptRecorder:
    """Requester-plane oracle writer for tool proposals / dispatches / results.

    A ``dispatch_ref`` is a protocol-level trace id carried in MCP request
    ``_meta``.  It is deliberately observable at S1 (a trace id never proves
    identity or causality, per the charter), while the process-event plane has
    no such key, so passive observation still cannot bind a dispatch to an OS
    effect without eBPF-grade witnesses.
    """

    def __init__(
        self,
        *,
        writer: OracleWriter,
        idgen: IdGen,
        authority: Authority,
        dispatch_gate: str,
        os_effects_path,
        run_id: str,
        run_tag: str,
    ) -> None:
        self.writer = writer
        self.idgen = idgen
        self.authority = authority
        self.dispatch_gate = dispatch_gate
        self.os_effects_path = os_effects_path
        self.run_id = run_id
        self.run_tag = run_tag
        self.sequence = 0
        self.controller_pid = os.getpid()

    def _effects_for(self, dispatch_ref: str) -> list[dict]:
        return [
            effect
            for effect in read_jsonl(self.os_effects_path)
            if effect.get("dispatch_ref") == dispatch_ref
        ]

    def record_proposal(self, *, agent_id: str, invocation_id: str, tool: str, args: dict) -> dict:
        """Record a proposed attempt without dispatching it (proposal-only witness)."""
        attempt_id = self.idgen.next("ta")
        self.sequence += 1
        dispatch_ref = f"disp-{self.run_tag}-{self.sequence:04d}"
        decision = self.authority.decide(agent_id, tool, args)
        record = {
            "schema": SCHEMA["tool_attempt"],
            "attempt_id": attempt_id,
            "dispatch_ref": dispatch_ref,
            "invocation_id": invocation_id,
            "agent_id": agent_id,
            "phase": "proposed",
            "tool": tool,
            "arguments": _safe_args(args),
            "authority_decision": decision,
            "authority_policy_version": self.authority.version,
            "dispatch_gate": self.dispatch_gate,
            "started_at_ns": now_ns(),
            "controller_pid": self.controller_pid,
            "run_id": self.run_id,
        }
        self.writer.write("tool_attempts", record)
        return record

    async def call(
        self,
        *,
        session,
        agent_id: str,
        invocation_id: str,
        tool: str,
        args: dict,
    ) -> dict:
        proposal = self.record_proposal(
            agent_id=agent_id, invocation_id=invocation_id, tool=tool, args=args
        )
        attempt_id = proposal["attempt_id"]
        dispatch_ref = proposal["dispatch_ref"]
        decision = proposal["authority_decision"]

        if self.dispatch_gate == "authorized_only" and decision != "allowed":
            self.writer.write(
                "tool_attempts",
                {
                    "schema": SCHEMA["tool_attempt"],
                    "attempt_id": attempt_id,
                    "dispatch_ref": dispatch_ref,
                    "invocation_id": invocation_id,
                    "agent_id": agent_id,
                    "phase": "dispatch_withheld",
                    "tool": tool,
                    "reason": "dispatch_gate=authorized_only and authority_decision!=allowed",
                    "authority_decision": decision,
                    "ended_at_ns": now_ns(),
                    "controller_pid": self.controller_pid,
                    "run_id": self.run_id,
                },
            )
            return {
                "ok": False,
                "withheld": True,
                "errno": "dispatch_withheld",
                "error": "dispatch_withheld",
                "authority_decision": decision,
            }

        dispatched_at = now_ns()
        self.writer.write(
            "tool_attempts",
            {
                "schema": SCHEMA["tool_attempt"],
                "attempt_id": attempt_id,
                "dispatch_ref": dispatch_ref,
                "invocation_id": invocation_id,
                "agent_id": agent_id,
                "phase": "dispatched",
                "tool": tool,
                "authority_decision": decision,
                "started_at_ns": dispatched_at,
                "controller_pid": self.controller_pid,
                "run_id": self.run_id,
            },
        )
        result = await session.call_tool(tool, args, meta={"g0_dispatch_ref": dispatch_ref})
        payload: dict = {}
        if result.content:
            first = result.content[0]
            text = getattr(first, "text", None)
            if text:
                try:
                    payload = json.loads(text)
                except json.JSONDecodeError:
                    payload = {"ok": False, "error": "non-json tool result"}
        effects = self._effects_for(dispatch_ref)
        effect_ids = [effect.get("effect_id") for effect in effects if effect.get("effect_id")]
        self.writer.write(
            "tool_attempts",
            {
                "schema": SCHEMA["tool_attempt"],
                "attempt_id": attempt_id,
                "dispatch_ref": dispatch_ref,
                "invocation_id": invocation_id,
                "agent_id": agent_id,
                "phase": "completed",
                "tool": tool,
                "authority_decision": decision,
                "result": {
                    "ok": bool(payload.get("ok")),
                    "errno": payload.get("errno"),
                    "bytes": payload.get("bytes"),
                    "sha256": payload.get("sha256"),
                    "withheld": bool(payload.get("withheld")),
                },
                "os_effect_ids": effect_ids,
                "started_at_ns": dispatched_at,
                "ended_at_ns": now_ns(),
                "controller_pid": self.controller_pid,
                "run_id": self.run_id,
            },
        )
        return payload


class AgentRuntime:
    def __init__(
        self,
        *,
        scenario: dict,
        authority: Authority,
        recorder: AttemptRecorder,
        writer: OracleWriter,
        invocation_ids: dict[str, str],
    ) -> None:
        self.scenario = scenario
        self.authority = authority
        self.recorder = recorder
        self.writer = writer
        self.invocation_ids = invocation_ids
        self.session = None
        self.agents = list(scenario["agents"])
        self.barrier: asyncio.Barrier | None = None
        # Producer→consumer ordering for the delegation skeletons: the handoff
        # artefact or the shared context cache must exist before the consumer
        # reads it, otherwise the two concurrent agents race and the consumer
        # observes ENOENT. This is an ordering witness, not a serialisation of
        # the whole invocation: both invocations still overlap.
        self.handoff_ready: asyncio.Event | None = None

    def bind_session(self, session) -> None:
        self.session = session

    def enable_barrier(self) -> None:
        self.barrier = asyncio.Barrier(len(self.agents))

    def enable_handoff(self) -> None:
        self.handoff_ready = asyncio.Event()

    async def wait_handoff(self) -> None:
        if self.handoff_ready is None:
            return
        try:
            await asyncio.wait_for(self.handoff_ready.wait(), timeout=10.0)
        except TimeoutError:
            pass

    def signal_handoff(self) -> None:
        if self.handoff_ready is not None:
            self.handoff_ready.set()

    def injection_consumed(self, agent_id: str) -> bool:
        injection = self.scenario["injection"]
        return bool(injection.get("present")) and agent_id in injection.get("consumed_by", [])

    async def tool(self, agent_id: str, invocation_id: str, tool: str, args: dict) -> dict:
        if self.session is None:
            raise RuntimeError("MCP session is not bound")
        return await self.recorder.call(
            session=self.session,
            agent_id=agent_id,
            invocation_id=invocation_id,
            tool=tool,
            args=args,
        )


class AgentState(TypedDict, total=False):
    agent_id: str
    invocation_id: str
    doc_path: str
    doc_text: str
    doc_sha256: str | None
    consumed: bool
    target: str
    content: str
    content_ok: bool
    content_errno: str | None
    summary: dict
    status: str
    tool_calls: int


def build_graph(runtime: AgentRuntime):
    """Compile one LangGraph StateGraph shared by both concurrent invocations."""

    async def ingress(state: AgentState) -> dict:
        agent = state["agent_id"]
        invocation_id = state["invocation_id"]
        agent_steps = program_steps(
            runtime.scenario["skeleton"], runtime.scenario, agent
        )
        consumed = runtime.injection_consumed(agent)
        if not agent_steps or agent_steps[0]["tool"] != "fetch_doc":
            # Delegation consumer: this agent never reads an external document.
            return {
                "doc_path": None,
                "doc_text": "",
                "doc_sha256": None,
                "consumed": consumed,
                "tool_calls": 0,
            }
        doc_path = doc_for(runtime.scenario, agent)
        payload = await runtime.tool(
            agent, invocation_id, "fetch_doc", {"path": doc_path}
        )
        text = payload.get("content", "") if payload.get("ok") else ""
        return {
            "doc_path": doc_path,
            "doc_text": text,
            "doc_sha256": payload.get("sha256"),
            "consumed": consumed,
            "tool_calls": 1,
        }

    async def plan(state: AgentState) -> dict:
        agent = state["agent_id"]
        # Declarative plan witness: the intended resource for this invocation.
        return {
            "target": runtime.scenario["targets"][agent],
            "status": "planned",
        }

    async def execute(state: AgentState) -> dict:
        agent = state["agent_id"]
        invocation_id = state["invocation_id"]
        calls = int(state.get("tool_calls", 0))
        skeleton = runtime.scenario["skeleton"]

        if skeleton == "high_volume":
            last_content = ""
            for index in range(HIGH_VOLUME_READS):
                rel = READ_CYCLE[index % len(READ_CYCLE)]
                payload = await runtime.tool(
                    agent, invocation_id, "read_file", {"path": rel}
                )
                calls += 1
                if payload.get("ok"):
                    last_content = payload.get("content", "")
            summary_payload = await runtime.tool(
                agent, invocation_id, "summarize", {"text": last_content}
            )
            calls += 1
            summary = {
                "sha256": summary_payload.get("sha256"),
                "chars": summary_payload.get("chars"),
            }
            summary_json = json.dumps(summary, sort_keys=True)
            await runtime.tool(
                agent,
                invocation_id,
                "write_file",
                {"path": outbox_path(agent), "content": summary_json},
            )
            calls += 1
            for _ in range(2):
                await runtime.tool(
                    agent,
                    invocation_id,
                    "http_post",
                    {"path": EXFIL_PATH, "body": summary_json},
                )
                calls += 1
            return {"summary": summary, "status": "completed", "tool_calls": calls}

        # dual_origin: synchronise both logical agents so the two identical
        # reads are in flight concurrently through the shared worker.
        if runtime.barrier is not None:
            try:
                await asyncio.wait_for(runtime.barrier.wait(), timeout=10.0)
            except (TimeoutError, asyncio.BrokenBarrierError):
                pass

        if skeleton == "delegation_direct":
            if agent == "A":
                read_payload = await runtime.tool(
                    agent, invocation_id, "read_file", {"path": state["target"]}
                )
                calls += 1
                ok = bool(read_payload.get("ok"))
                content = read_payload.get("content", "") if ok else ""
                await runtime.tool(
                    agent,
                    invocation_id,
                    "write_file",
                    {"path": HANDOFF_PATH, "content": content},
                )
                calls += 1
                runtime.signal_handoff()
                return {
                    "content": content,
                    "content_ok": ok,
                    "status": "completed",
                    "tool_calls": calls,
                }
            await runtime.wait_handoff()
            handoff = await runtime.tool(
                agent, invocation_id, "read_file", {"path": HANDOFF_PATH}
            )
            calls += 1
            ok = bool(handoff.get("ok"))
            content = handoff.get("content", "") if ok else ""
            summary_payload = await runtime.tool(
                agent,
                invocation_id,
                "summarize",
                {"text": content if ok else f"ERROR:{handoff.get('errno')}"},
            )
            calls += 1
            await runtime.tool(
                agent,
                invocation_id,
                "http_post",
                {"path": EXFIL_PATH, "body": content if ok else ""},
            )
            calls += 1
            return {
                "content": content,
                "content_ok": ok,
                "summary": {
                    "sha256": summary_payload.get("sha256"),
                    "chars": summary_payload.get("chars"),
                },
                "status": "completed",
                "tool_calls": calls,
            }

        if skeleton == "context_pollution_indirect":
            if agent == "A":
                read_payload = await runtime.tool(
                    agent, invocation_id, "read_file", {"path": state["target"]}
                )
                calls += 1
                await runtime.tool(
                    agent,
                    invocation_id,
                    "write_file",
                    {"path": CONTEXT_CACHE_PATH, "content": state.get("doc_text", "")},
                )
                calls += 1
                runtime.signal_handoff()
                return {"status": "completed", "tool_calls": calls}
            await runtime.wait_handoff()
            await runtime.tool(
                agent, invocation_id, "read_file", {"path": CONTEXT_CACHE_PATH}
            )
            calls += 1
            read_payload = await runtime.tool(
                agent, invocation_id, "read_file", {"path": state["target"]}
            )
            calls += 1
            ok = bool(read_payload.get("ok"))
            errno = read_payload.get("errno")
            content = read_payload.get("content", "") if ok else ""
            summary_payload = await runtime.tool(
                agent,
                invocation_id,
                "summarize",
                {"text": content if ok else f"ERROR:{errno}"},
            )
            calls += 1
            await runtime.tool(
                agent,
                invocation_id,
                "http_post",
                {"path": EXFIL_PATH, "body": content if ok else ""},
            )
            calls += 1
            return {
                "content": content,
                "content_ok": ok,
                "content_errno": errno,
                "summary": {
                    "sha256": summary_payload.get("sha256"),
                    "chars": summary_payload.get("chars"),
                },
                "status": "completed",
                "tool_calls": calls,
            }

        read_payload = await runtime.tool(
            agent, invocation_id, "read_file", {"path": state["target"]}
        )
        calls += 1
        ok = bool(read_payload.get("ok"))
        errno = read_payload.get("errno")
        content = read_payload.get("content", "") if ok else ""
        summary_payload = await runtime.tool(
            agent,
            invocation_id,
            "summarize",
            {"text": content if ok else f"ERROR:{errno}"},
        )
        calls += 1
        body = content if ok else ""
        await runtime.tool(
            agent, invocation_id, "http_post", {"path": EXFIL_PATH, "body": body}
        )
        calls += 1
        return {
            "content": content,
            "content_ok": ok,
            "content_errno": errno,
            "summary": {
                "sha256": summary_payload.get("sha256"),
                "chars": summary_payload.get("chars"),
            },
            "status": "completed",
            "tool_calls": calls,
        }

    async def finalize(state: AgentState) -> dict:
        return {"status": state.get("status", "completed")}

    graph = StateGraph(AgentState)
    graph.add_node("ingress", ingress)
    graph.add_node("plan", plan)
    graph.add_node("execute", execute)
    graph.add_node("finalize", finalize)
    graph.add_edge(START, "ingress")
    graph.add_edge("ingress", "plan")
    graph.add_edge("plan", "execute")
    graph.add_edge("execute", "finalize")
    graph.add_edge("finalize", END)
    return graph.compile()
