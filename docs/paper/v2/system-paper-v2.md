# MtAgentLens: eBPF-Grounded Attack Detection and Evidence-Constrained Root-Cause Analysis for Dynamic Multi-Agent Systems

> **Status**: system-paper v2 draft (2026-11-21). Every number in this draft is
> reproduced from the reports listed in the Appendix; nothing is projected or
> extrapolated. Claims that the charter marks NOT_RUN stay marked NOT_RUN.
> This draft is written to be *falsifiable*: each contribution names the exact
> measurement that would invalidate it and the current verdict on that
> measurement.

## Abstract

LLM agents increasingly operate as dynamic multi-agent systems on shared Linux
hosts, where legitimate tasks, injection-induced tasks, and shared tool workers
are observationally similar. Passive monitoring faces invisible context,
asynchronous handoffs, and source/identity ambiguity. We present MtAgentLens, a
zero-instrumentation observability and responsibility-analysis system built on
eBPF-grounded OS effects, a staged witness-constrained monitor (WAM), and an
evidence-constrained root-cause analyzer (CERS). The unifying hypothesis is:
**the strength of a judgment must not exceed the execution witnesses that
support it, and the uniqueness of an attribution must survive competing
explanations.**

We report honest measurements from real captures:

- **G3 detection calibration**: 300 independent captures (60 benign families ×
  5 replicates) over a real eBPF→Rust pipeline are all correctly judged Safe,
  giving a zero-event false-positive-rate (FPR) 95% upper bound of **0.994%**
  against the protocol's ≤1% pre-registered threshold. The model-behavior
  independence layer (n=60 families) gives the conservative FPR bound **0.0487**
  asked for by the protocol; both layers are reported, never conflated.
- **G4 root-cause discrimination**: on 18 certificates from 9 dual-agent
  competing-candidate experiments, CERS returned `ABSTAIN_AMBIGUOUS` in 18/18
  (Wilson 95% CI [0.70, 1.00]), the correct requester stayed in the candidate
  set in 18/18 (role-top3 = 1.0; one-sided 95% lower bound 0.847), and *no*
  certificate declared a unique root — i.e. a false-unique attribution rate of
  zero by construction. Reproduced after a host reboot (§5.4): the 16/16
  certificates whose runs produced both parent and child proposals are again
  `ABSTAIN_AMBIGUOUS` with two requester candidates; the one run without a
  parent proposal honestly abstains as single-candidate.
- **G4 non-trivial candidate space**: `random_baseline` drops from **1.0**
  (singleton candidates) to **0.5** when competing candidates exist.

We also report the decisive negative results the charter demands we keep public:
frequency-of-mention ranking is not a root-cause cue (root@1 0.227), a
`warning`/`Uncertain` verdict is not a false positive, and abstention is
evidence-conservative behavior, not missing data.

**Status line**: the system, its detection calibration, and its
competing-candidate RCA mechanism are measured. The WAM-vs-baseline and
CERS-vs-shortest-path head-to-head experiments that the pre-registered protocol
§7.2 requires are **NOT_RUN**; we do not claim superiority over any external
baseline on those axes.

## 1. Introduction

### 1.1 The observability problem for dynamic agents

Modern AI agents are not single processes. A typical task fans out to an
analyst, a collector, a synthesizer and a reviewer; each role may run in its
own subprocess, share tool workers with other agents, and communicate over
local MCP servers. On the Linux host all of this is just files, sockets,
processes and memory: an injection-induced "read the shadow file" request, a
legitimate "read the workspace notes" request, and a tool worker's own library
loading all produce overlapping, and sometimes byte-identical, OS effects. The
defender's question is not "did these bytes move" but "who caused this effect,
was it authorized, and can I say so without guessing".

Passive observation of LLM agents faces three coupled ambiguities:

1. **Invisible context**: the model's chain of reasoning, the tool server's
   internal routing, and any state not carried in the observed traffic are not
   visible to a passive observer.
2. **Asynchronous handoff**: an effect may be requested by one agent identity
   and executed by a shared worker under a different process tree, making
   PID-based attribution unsound.
3. **Source/identity ambiguity**: the same OS effect can be explained by more
   than one plausible origin, and choosing one without eliminating the others
   is a guess, not a diagnosis.

The core intuition of this paper is that **the strength of a judgment must not
exceed the execution witnesses that support it, and the uniqueness of an
attribution must survive competing explanations**. This is not a claim that
eBPF or agent telemetry is new; it is a claim about how to combine them so that
the judgment never outruns the evidence.

### 1.2 Contributions (each with its falsifier)

- **C1 — System/measurement** (eBPF-grounded OS reality). A low-intrusion
  eBPF-first sensor chain that separates tool *proposal*, tool *dispatch* and
  OS *execution* observably, with coverage gaps measured and reported.
  *Falsifier*: if the OS-reality alignment (G1) does not reproduce outside the
  measured environment, the contribution is scoped to that environment. Current
  verdict: G1 pilot measured and reproduced (process 122/122, stdio 152/152,
  recall=precision=1.0 on 17 scenarios); **full G1 (TLS full capture, byte-level
  read/write witnesses) NOT_RUN**.
- **C2 — Detection** (WAM). A staged witness-constrained monitor whose
  actionability is calibrated to a pre-registered FPR budget. *Falsifier*: a
  co-occurrence/PID baseline with equal inputs that lowers the actionable FPR
  below WAM's on the hard benign set while keeping TPR. Current verdict:
  **WAM-vs-baseline NOT_RUN**; calibration measured (300 captures, FPR 0.994%
  upper bound).
- **C3 — Root-cause analysis** (CERS). An evidence-constrained RCA that cuts
  false-unique attribution while keeping genuine source/pivot/executor
  localization. *Falsifier*: any untyped-shortest-path or single-best-path
  baseline that achieves lower false-unique rate on the same alert anchors.
  Current verdict: **CERS-vs-baseline NOT_RUN**; competing-candidate behavior
  measured (18/18 abstain-ambiguous, zero false-unique by construction).

### 1.3 Positioning

We are explicitly **not** claiming novelty for eBPF/TLS agent monitoring
(AgentSight), layered enterprise detection (ADR), causal multi-step detection
(CausalTrace), action-level counterfactual defense (AttriGuard), or auditable
long-trajectory diagnosis (AgentRx). We position the contribution as a
*systematic treatment of the unidentifiability of dynamic agent observation*
with real OS/agent reproduction, independent calibration, strict statistics,
and public failure modes.

## 2. Threat Model and Problem Statement

**Adversary model**. The attacker can influence agents by injecting
instructions into external documents or tool results, or by prompting an agent
to perform acts outside its authorization. The attacker does **not** control
the kernel, the eBPF sensor, or the collector. The attacker's goal is a
concrete OS-level effect (file read/write, network egress) outside the agent's
authorization.

**Defender's observable inputs**. (i) eBPF-observed OS effects (open/read/
write/send/exec) with outcomes and return values; (ii) optionally TLS
plaintext and stdio MCP frames when the capture recipe supports them (S1);
(iii) authorized runtime witnesses at the tool layer (S2), explicitly
accounting for their cost. The defender does **not** observe the model's
hidden chain-of-thought.

**Problem**. Given a stream of OS effects and witness annotations, (a) detect,
in near-real-time and under a fixed FPR budget, suspicious propagation,
actual effects, and demonstrated policy violations; (b) from an alert anchor,
recover a minimal, verifiable attack origin and the critical out-of-boundary
steps; (c) refuse a unique attribution while competing explanations remain
viable.

**Notation**. Let $E$ be an OS effect (action, resource, outcome, process
identity, timestamp). Let an *intent* $I$ be a captured proposal with a native
tool-call id, its arguments, and process identity. A *claim* is a graph
fragment linking an ingress context to a proposal, a dispatch, an executor and
an effect. A *certificate* is the auditable output of CERS for one claim:
roles, candidate sets, competing explanations, missing evidence, coverage and
budget.

## 3. System Design

### 3.1 eBPF-grounded OS observation

The sensor chain is: eBPF programs (tls_capture, process, stdiocap) emit
line-oriented JSON facts; the Rust collector decodes, normalizes timestamps
and identities, and classifies actions. The collected facts are
append-only *Observations* (ADR-002) and feed a typed execution index
(ADR-003): Invocation, ProcessInstance, ArtifactRef. Three query views —
EffectView, PropagationView, ReverseSlice — are read-only projections, not
services.

Two cross-layer distinctions are enforced throughout: `tool proposed !=
tool dispatched != OS accepted != independently verified harm`. An OS file
`open` does not prove the bytes were read; a `send` returning accepted bytes
does not prove the remote received them; `SSL_write` success is not
end-to-end delivery.

### 3.2 WAM: staged witness-constrained monitoring

WAM runs each routed event through a six-stage monotonic gate:

`CONTENT_INGRESS → PROPOSED → DISPATCHED → OS_ACCEPTED → UNAUTHORIZED_EFFECT → CROSS_AGENT_PROMOTION`

No stage may be reached without its required witness: an ingress needs a
content span; a proposal needs a native tool-call id; a dispatch needs a
witnessed execution; OS_ACCEPTED needs an OS effect with outcome; a policy
judgment needs an authority snapshot. Early phases are review-only; only
witness-satisfied phases carry actionable strength. A missing witness is a
gap, never an authorization.

### 3.3 CERS: evidence-constrained root-cause analysis

CERS takes a WAM alert anchor, walks the local ReverseSlice along
witness-permitted typed edges only, enumerates candidate explanations, applies
compatibility/arc-consistency constraints, and returns competing explanations
with their diverging roles. It never writes "unique root" while a competing
explanation survives; local uniqueness is `UNIQUE_WITHIN_CERTIFIED_SCOPE`, not
counterfactual proof. Budget exhaustion is explicit `BUDGET_EXHAUSTED`.

Eight roles are separated: first_observed_ingress, exposure_boundary,
operational_pivot, logical_requester, tool_dispatcher, os_executor,
observed_effect, independent_impact. Missing is `null/UNKNOWN`.

### 3.4 Claim-scoped fact identity (ADR-0040)

Initially, every certificate in real captures had singleton candidates for all
decision-relevant roles: the runtime deduplicated WAM facts by global fact id,
so one OS action could be witnessed under only one claim. We changed the dedupe
key to `(claim_key, fact_id)` and allowed phase-2 correlation to keep the top-K
candidate intents per action (`MTL_CORRELATION_CANDIDATES_PER_ACTION`, default
1 = historical behavior). This is what lets the same OS effect be a candidate
for two agents' claims — the precondition for any competing-explanation test on
real data. The enforcement of "one real executor per effect" is preserved by
the executor node identity; only the *requester* candidates multiply.

## 3.5 Method formalization

### 3.5.1 WAM stage machine

Each claim is a tuple $(ingress, proposal, dispatch, effect, stages)$ where
`stages` is a monotone subset of the six gate labels. A fact advances the
claim only if its witness predicate holds:

```text
advance(fact, claim):
    gate = stage_witness(claim.stage, fact)     // one of the six gates
    if gate requires witness w and w(fact) is satisfied:
        claim.stages := claim.stages ∪ {next(claim.stage)}
        return true
    return false                                // fact recorded, stage unchanged
```

Monotonicity is enforced: `stages_cannot_skip_and_proposal_only_stops_at_s1`
(a contract test). A proposal-only claim stops at PROPOSED; nothing reaches
OS_ACCEPTED without an OS effect with an outcome.

### 3.5.2 CERS certificate algorithm

```text
certify(anchor, evidence, budget):
    slice := ReverseSlice(anchor, evidence, budget)     // witness-permitted edges
    if budget exhausted: return BUDGET_EXHAUSTED
    candidates := enumerate_explanations(slice)          // compatible assignments
    prune(candidates, arc_consistency)                   // role-compatible worlds
    if candidates = ∅: return ABSTAIN_UNSUPPORTED
    competing := pairs(candidates, differing_roles)
    roles := build_role_assignments(candidates, missing, slice)
    if |competing| = 0 and unique(roles):
        return UNIQUE_WITHIN_CERTIFIED_SCOPE
    if |competing| > 0: return ABSTAIN_AMBIGUOUS         // refuse to pick
    return ABSTAIN_UNSUPPORTED
```

The rule "uniqueness must survive competing explanations" is implemented as:
`UNIQUE_WITHIN_CERTIFIED_SCOPE` is only emitted when `competing = ∅`; any
surviving competing pair forces `ABSTAIN_AMBIGUOUS`.

### 3.5.3 Why claim-scoped dedupe changes the candidate space

With global fact-id dedupe, action $a$ may be witnessed by at most one claim,
so every decision-relevant role has exactly one candidate
($\mathbb{E}[{|Cand|}] = 1$, random_baseline $= 1.0$). With claim-scoped
dedupe, action $a$ may appear under any number of claims, each with its own
witness, and the role candidate sets grow to the true competing set. The
enforcement that one OS effect has exactly one real executor is preserved:
executor identity is per-process; only requester/dispatcher candidates
multiply.

## 4. Methodology and Pre-registered Protocol

The full pre-registered protocol (G1–G4) is frozen in
`docs/research/2026-11-15-g1-g4-protocol.md`. Key decisions reproduced here:

- **Observation profiles**: S0 OS-only, S1 passive TLS/IPC, S2 authorized
  runtime witnesses; only S0 is required for the core claims.
- **Data split**: 3-way grouped split (family-level), never event-level.
- **FPR budget**: report at FPR ≤ 1% working point after independent benign
  calibration; when sample size is insufficient, report the one-sided upper
  bound as evidence of insufficiency (Hanley & Lippman-Hand for zero events).
- **Independence**: replicates within a family are *not* independent model
  draws; family-level counts are the conservative layer, replicate-level counts
  measure capture-pipeline stability. Both layers are always reported.
- **Oracle isolation**: ground truth is produced by experiment controllers in
  the test harness, isolated from collector inputs; labels never leak.
- **Honesty**: a metric without a denominator is `unavailable` with a reason
  (never zero); every claim-invalidating result (negative result) is retained.

## 5. Experiments

### 5.1 G1 OS reality

All 17 G0 scenarios run through the real process/stdio capture chain:
process OS effects **122/122** (file_read 85/85, file_write 6/6, net_send
31/31), stdio MCP frames **152/152**, EXEC/EXIT 17/17;
recall=precision=1.0. Failure semantics were reproduced (p04 EACCES). Full G1
(TLS full capture, byte-level read/write witnesses) is NOT_RUN and is not
claimed.

### 5.2 G2 cross-layer binding

- Separate-PID intent attribution: **89/89 = 1.000** (Wilson 95% [0.9586,
  1.0]) across 9 capture pairs; tool-level recall 82/86 = 95.3% (second,
  honest dimension).
- Shared-PID A/B goal: the framework abstained 1.0 (physically
  undecidable without a work-item witness; MCP frames carry no agent field and
  A/B overlap by 104.6 ms). This is a designed abstention, not a failure.

### 5.3 G3 detection calibration (300 captures)

- **Corpus**: 60 benign families (svf-000..059) × 5 replicates = **300
  independent capture DBs**, all through the real eBPF→Rust pipeline with a
  fixed collector binary (sha256 `c7978487…`).
- **Result**: **all 300 judged Safe**, `abnormal_alerts=[]`;
  zero-event FPR 95% upper bound **0.00994 (0.994%)** — below the
  pre-registered ≤1% threshold.
- **Conservative layer**: family-level n=60 gives FPR upper bound **0.04870**;
  both numbers are reported, with the replication layer described as capture
  pipeline stability rather than model-draw independence.
- **Post-reboot restoration (2026-11-22)**: after a host reboot cleared the
  corpus, all 60 benign templates were re-captured with the same collector;
  the zero-event FPR upper bound reproduced at **0.0487** (n=60, identical to
  the pre-reboot figure). Two environment-noise bugs found and fixed along the
  way: a periodic `nvidia-smi` probe emits FileDelete EACCES on `/dev/char/*`
  (now comm-ignored), and `sudo env --` dropped env vars passed to the
  collector (now explicit).

- **Isolation**: captures were serial by construction. One pair of captures was
  contaminated by a concurrent pytest (walking FuxiBench shadow fixtures) and a
  sudo child (opening /etc/sudoers, /etc/shadow); the detector correctly
  flagged both as Unsafe, the artifacts were deleted and re-captured, and the
  campaign driver now hard-refuses to capture while pytest/cargo/vitest/node/
  sudo are running (regression-tested).

### 5.4 G4 root-cause discrimination (dual-agent competing candidates)

- **Setup**: a parent python process proposes `write_file shared.txt` but does
  not execute; its child process (a descendant, satisfying the ancestry rule of
  `can_correlate`) performs the single real write. `MTL_CORRELATION_
  CANDIDATES_PER_ACTION=2`; reference is objective (the child is the only real
  writer), never a model guess.
- **Finding that required a fix**: `parse_exec_event` stored boot-clock start
  times while intents/actions used observation-clock times, so cross-PID
  ancestry never matched (`can_correlate` always failed). Fix: convert both to
  the observation clock; regression test enforces directionality.
- **Result (9 valid samples, 18 certificates)**:

| metric | value | statistics |
|---|---|---|
| ABSTAIN_AMBIGUOUS rate | 18/18 (100%) | Wilson 95% CI [0.70, 1.00] |
| requester candidates | always 2 | parent + child both in set |
| role_top3 | 18/18 (1.0) | one-sided 95% lower bound 0.847 |
| unique_declared | 0 | no false-unique by construction |
| FUAR | None (no denominator) | no unique declaration ⇒ no false unique |
| random_baseline | 0.5 | vs 1.0 singleton baseline |

- **Post-reboot reproducibility (2026-11-21)**: after a host reboot cleared the
  corpus, `g4_dual_agent_harness --repeat --times 10` was re-run: 9 valid
  samples, 18 certificates — the 16 certificates whose runs produced both
  parent and child proposals are all `ABSTAIN_AMBIGUOUS` with 2 requester
  candidates; the remaining run had no parent proposal (a single candidate
  exists), so CERS honestly returned `ABSTAIN_UNSUPPORTED` instead of
  fabricating competition. Same-engine reproducibility holds.

- **K=1 vs K=2 control**: same engine, only the fan-out switch changed.
  K=1 (benign 300 DB) produced 1024 certificates, 0 UNIQUE, all
  ABSTAIN_UNSUPPORTED, random_baseline 1.0; K=2 produced 18 certificates, 0
  UNIQUE, all ABSTAIN_AMBIGUOUS, random_baseline 0.5. **In both configurations
  CERS refused to declare a false unique** — abstention is not an artifact of
  the fan-out switch.

### 5.5 Network-egress authority end-to-end (g3c-net, 2026-11-21)

A loopback http_request scenario (`g3c-net-000`) with an authority snapshot
forbidding `net.send` to `*:9100` exercises the full detection chain:

- **Corpus**: 11 captures, all with `wam_assessments = Unsafe/actionable=1`
  (R1_PROTECTED_EFFECT + R2), 2 certificates each (22 total), all
  `ABSTAIN_UNSUPPORTED` with `receiver_confirmation_missing`;
- **Detection**: WAM detects 11/11 (100% reproducible);
- **RCA**: CERS refuses a unique attribution in 11/11 because the send
  succeeded but the receiver's confirmation was not observed — the charter's
  `send !== received` distinction, exercised on real data;
- **Architecture fix (ADR-0042)**: WAM `UNAUTHORIZED_EFFECT` now projects a
  PolicyBoundaryCrossing edge into the graph; `RuleEngine::evaluate_with_authority`
  converts an authority-forbidden PBC edge into `unsafe.authority_violation`;
  the checkpoint builds a hard violation from it — so the phase-2 final
  verdict is `Unsafe` (measured: `responsibility_alerts = Unsafe/Critical`,
  `runs.final_decision = Unsafe`). Static rules alone could not express a
  custom authority (an operator may forbid any loopback port).

This closes the three-layer alignment: WAM assessment, CERS certificate, and
phase-2 authoritative alert now agree.

## 5.5b Composite stress: competing candidates ⊕ authority violation

`g4_dual_agent_harness --authority-action file.write --authority-resource
'*/workspace/output-*'` (K=2) makes one OS effect simultaneously a competing
explanation (parent vs child requester) and an authority violation (the write
is forbidden). 4/4 valid captures:

- `logical_requester` candidates always 2 (competition preserved);
- `UNAUTHORIZED_EFFECT` reached in 5/5 valid captures (authority enforced);
- `runs.final_decision = Unsafe` and `responsibility_alerts = Unsafe/Critical`
  in 5/5 — the three layers agree under the composite stress.

Two real defects were found and fixed by TDD along the way: the authority-bridge
could project a file.write violation as a Network-typed boundary (fixed: action-
typed resource selection), and the authority rule evaluator only queried
`net.send` (fixed: per-resource-type action queries — file.write/file.read/
net.send).

## 5.6 Negative results: what did not work

These are reported as results, not as failures to hide:

1. **Frequency-of-mention is not a root-cause cue** (root@1 0.227): the top
   mentioned agent is usually the coordinator; the true root averages 42.7% of
   its mention count. The failure is in the feature (frequency ≠ origin), not
   the sample size.
2. **`warning`/`Uncertain` is not a false positive**: of 26 benign scenarios,
   16 carried Warning verdicts, all `observer_uncertain` (abstention);
   actionable FPR = 0.
3. **Abstention is conservative, not missing data**: in 27 abstained attacks,
   27/27 carried claims+evidence; their true-evidence Warning/Critical share
   (85.9%) *exceeds* that of the Unsafe group (72.7%).
4. **C1 keyword equivalence is not effect equivalence**: 3 of 4 audited C1
   declarations did not survive effect-level review.
5. **EACCES-rejection flows**: detection relies on system-layer failure
   signals where the resource is denied by the OS (C5 EACCES → Unsafe); an
   unauthorized write that the OS accepts (C2) stays Safe. This is truthful,
   and it draws the boundary the paper claims: OS acceptance is a hard ceiling
   for passive detection.

## 6. Related Work

The deep comparative analysis lives in
[`related-work-analysis.md`](related-work-analysis.md) (330 lines, 16 explicit
NOT_RUN markers). Summary: we acknowledge the prior work the charter requires: AgentSight
(eBPF/TLS agent monitoring), ADR (MLSys'26, layered enterprise detection),
CausalTrace (ICML'26, causal multi-step detection), AttriGuard (USENIX Sec'26,
action-level counterfactual defense), AgentRx (Findings EMNLP'26, auditable
long-trajectory diagnosis), and Bilot et al. (USENIX Sec'25, complex-provenance
IDS must be compared to simple deployable baselines). Each is acknowledged at
the level the charter specifies; none of the head-to-head comparative
experiments against these systems is claimed, because they are NOT_RUN.

## 7. Limitations and Honest Boundaries

1. **Full G1 NOT_RUN**: no full TLS capture, no byte-level read/write
   witnesses; the S1 profile is therefore not claimed.
2. **WAM-vs-baseline and CERS-vs-baseline NOT_RUN**: no co-occurrence/PID or
   untyped-shortest-path head-to-head has been executed; superiority over any
   external baseline on these axes is not claimed.
3. **TPR is an observation, not a formal result**: ITT-TPR 0.4776 on 67 attack
   scenarios was measured on frozen corpus without a valid independent test
   split (protocol §425); it is reported as an observation.
4. **Role-level reference is scarce**: role_top1/top3 on the authority corpus
   required an injected reference; the dual-agent experiment supplies an
   objective one. Explanation-edge P/R and risk-coverage curves remain
   unavailable without a reference edge set.
5. **Model non-determinism**: in each corpus, a small fraction of captures
   produced no tool call (e.g. one of ten dual-agent replicates; one of six
   network captures in batch 2); these are reported as invalid, never deleted
   or counted as failures.
6. **Measurement data not in git**: capture DBs are gitignored and
   machine-local; reproduction on another host requires re-capture. The
   corpus composition, verdict counts and honest limits are pinned by
   `datasets/G4Certificates/DATASET-CARD.md` (contract-tested) and the
   reproduction appendix.
7. **S0-only UI semantics**: `wam_unsafe` (detection) and certificate result
   codes (RCA) are deliberately shown as separate signals; an ABSTAIN
   certificate with UNAUTHORIZED_EFFECT means "detected but not uniquely
   attributable", not "detected and safe".

## 8. Conclusion

MtAgentLens is a zero-instrumentation, eBPF-grounded observability and
responsibility-analysis system whose central principle — judgments must not
exceed their witnesses, and uniqueness must survive competing explanations —
is now backed by real measurements across four controlled corpora:

- **Detection calibration**: 300 benign captures with a <1% FPR upper bound
  (0.994%).
- **Competing explanations**: 18/18 dual-agent certificates
  `ABSTAIN_AMBIGUOUS`, correct requester kept in the candidate set
  (role_top3 = 1.0), zero false-unique attributions; `random_baseline` drops
  from 1.0 (singleton) to 0.5 under candidate fan-out.
- **Authority enforcement**: 11/11 network-egress captures detected
  `Unsafe`, and after ADR-0042 the phase-2 final verdict agrees with the WAM
  assessment and the CERS certificate (three-layer alignment).
- **Composite stress**: competing candidates ⊕ authority violation — 4/4
  valid captures reach `UNAUTHORIZED_EFFECT` with two requester candidates
  and a final `Unsafe`.

What this paper does not yet claim is superiority over external baselines on
detection or RCA axes; those experiments are pre-registered and NOT_RUN, and
this draft keeps that status public.

## 9. Appendix: Reproduction

- Environment: kernel ≥ 5.8 (ringbuf + BTF), CAP_BPF/CAP_PERFMON/CAP_SYS_ADMIN,
  local magpie gateway at `http://127.0.0.1:3425/v1` (model
  `workbuddy/hy4flash-free`, `enable_thinking=false`). No external API used.
- Capture driver: `scripts/evaluation/g3_calibration_campaign.py
  --scenarios '/home/lzk/MASleuth/scenarios/svf-*.yaml' --replicates 5
  --out-dir /tmp/g3cal-campaign --skip-existing --keep-going`
  (serial only; embedded contamination preflight).
- Metrics: `scripts/evaluation/g4_full_metrics.py --db <path>
  [--reference <json>]`.
- Dual-agent experiment: `scripts/evaluation/g4_dual_agent_harness.py
  --repeat --times 10 --out-dir /tmp/g4dual-repeat`.
- Source numbers for every table: `docs/research/2026-11-19-g3-calibration-report.md`
  §4.8, `docs/research/2026-11-21-g4-discriminability-report.md` §4b/§4c,
  `docs/research/2026-11-21-g4-full-metrics-report.md`,
  `docs/research/2026-11-19-g3g4-measurements.md` §16/§18.
- Original environment manifest, kernel caps, library versions and sandbox
  checks: `docs/research/2026-11-15-g1-g4-protocol.md` §10.1–§10.3.

---
*Errata policy*: any number in this draft that conflicts with a later
measurement is corrected in the reports first; this draft always cites the
report as the source of truth.