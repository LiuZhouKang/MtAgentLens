# Related Work: A Deep Comparative Analysis for the MtAgentLens System Paper (v2)

> Companion analysis to `system-paper-v2.md` §6. Status: research analysis, 2026-11-21.
> Every number here is reproduced from the research charter
> (`docs/01_唯一科研路线与实现裁决.md` §10), the primary-source research dossier
> (`docs/research/2026-11-15-wam-cers-sota.md`), the first-hand failure record
> (`docs/adr/0015-alert-actionability-and-taint-authorization.md`), and the
> system-paper draft. This document reports **no new experiment**.

## 0. How to read this document

1. **Scope.** The charter (§10) fixes six prior works the paper must acknowledge
   accurately — AgentSight, ADR, CausalTrace, AttriGuard, AgentRx, and Bilot et
   al. — plus our own first-hand history in ADR-0015. This document provides the
   deep comparison behind the one-paragraph acknowledgment in the system paper.
2. **Honesty contract.** We have **not** run head-to-head experiments against
   any of these systems. The protocol's comparison axes (§7.2) are pre-registered
   and **NOT_RUN** (paper §1.2, §7). Every cell in the comparison table is a
   comparison *status*, never a measured advantage. Where we cite another
   system's reported numbers, they are *their* measurements under *their* own
   denominators and protocols, and must not be read as a ranking against ours.
3. **Evidence levels.** Facts about external systems come from primary sources
   (abstracts/PDFs/source code; levels P-ABS / P-FULL / P-SRC in the research
   dossier). Where an artifact could not be located — e.g., the CausalTrace code
   repository returned 404 when probed on 2026-11-15, and no resolvable ADR-Bench
   artifact URL exists — that is stated explicitly and nothing is claimed about it.

## 1. Restatement of our contribution axes (C1–C3)

- **C1 — System/measurement.** A low-intrusion eBPF-first sensor chain that
  captures OS effects plus, where the capture recipe supports them, passive
  TLS/IPC and stdio witnesses, and that keeps
  `tool proposed ≠ tool dispatched ≠ OS accepted ≠ independently verified harm`
  observably distinct, with coverage gaps measured and reported. We do **not**
  claim novelty for eBPF/TLS agent monitoring.
- **C2 — Detection (WAM).** A staged, witness-constrained monitor whose
  actionability is calibrated against a pre-registered FPR budget. Six-stage
  monotonic gate (`CONTENT_INGRESS → PROPOSED → DISPATCHED → OS_ACCEPTED →
  UNAUTHORIZED_EFFECT → CROSS_AGENT_PROMOTION`); early phases are review-only;
  only witness-satisfied phases carry actionable strength; `actionable :=
  decision == Unsafe`; a missing witness is a gap, never an authorization.
- **C3 — RCA (CERS).** An evidence-constrained analyzer that walks a bounded
  ReverseSlice along witness-permitted typed edges, keeps competing
  explanations, and refuses unique attribution while any survives. Abstention is
  a first-class output (`ABSTAIN_AMBIGUOUS / ABSTAIN_UNSUPPORTED /
  BUDGET_EXHAUSTED`); uniqueness, when declared, is only
  `UNIQUE_WITHIN_CERTIFIED_SCOPE` — never counterfactual proof.

Measured so far (paper §5): G1 composite recall = precision = 1.0 on 17
scenarios (process 122/122, stdio 152/152); G3: 300 benign captures all judged
Safe, zero-event FPR 95% upper bound **0.994%** (family-level 0.0487); G4:
18/18 certificates ABSTAIN_AMBIGUOUS, zero false-unique declarations, role_top3
= 1.0. **WAM-vs-baseline and CERS-vs-baseline head-to-heads: NOT_RUN.**

## 2. Individual comparisons

### 2.1 AgentSight — system-level agent observability (eunomia-bpf, MIT; arXiv:2508.02736)

AgentSight is an eBPF-based system-level agent-observability front-end that
captures OS process/file/network facts and TLS plaintext — including a static
BoringSSL byte-pattern + offset-uprobe strategy for statically linked agent
binaries — and correlates LLM/tool/effect events with session ranking and OTel
export. For our C1 it is the direct precedent: per the charter we do not and
cannot claim first use of eBPF/TLS agent monitoring, and our own TLS chain in
fact migrated AgentSight's static-BoringSSL approach (ADR-0020) and extended it
(Bun 1.4 `SSL_peek` entry, QUIC discrimination), verified against a real local
HTTPS mock. The difference is what sits on top of the observation layer:
AgentSight defines no actionable-alert contract, detection budget, or RCA
formalism, whereas our contributions are exactly WAM's witness-constrained
staged detection with review-only vs actionable separation (C2) and CERS's
competing-explanation certificates with explicit abstention (C3). We have not
run any same-protocol head-to-head (input coverage, overhead, alert calibration)
against AgentSight (**NOT_RUN**), so no advantage over it is claimed.

### 2.2 ADR — an agentic detection system for enterprise agentic AI security (MLSys 2026)

ADR is an enterprise agentic-security detection system whose Sensor
reconstructs prompt→reasoning→tool-call→outcome chains from local agent/tool
logs, whose Explorer runs offline red-team evolution, and whose Detector pairs a
lightweight high-recall triage with a reasoning-agent tier that consults
source-code, threat-intelligence, and policy MCP providers. Its detection goal
overlaps our C2 (layered online detection of agent attacks), and the charter
requires ADR as a to-be-adapted strong baseline on the same-observations
algorithm axis (§7.2), so the fair comparison — when we run it — must feed ADR
the same inputs and thresholds as WAM. The differences are architectural: ADR is
application-layer with LLM reasoning inside the detection loop at enterprise
scale, while WAM is kernel-grounded (OS effects + passive witnesses) with typed,
non-LLM predicates and abstention semantics under a pre-registered FPR budget.
ADR's reported production distribution — 34% true positives / 17% true-positive
not-marked / **49% false positives**, concentrated in context-rich sessions —
is precisely why we mandate red-team-shaped legitimate benign controls (C8) and
a hard review-only vs actionable split. No shared-task-family comparison was
run (**NOT_RUN**), and the ADR-Bench artifact URL was not resolvable at writing,
so even reproduction is currently unverified; ADR's 0/260 ADR-Bench FP count and
our 0.994% FPR upper bound are each reported under their own protocols and are
not compared.

### 2.3 CausalTrace — causal detection of multi-step LLM-agent attacks (ICML 2026)

CausalTrace detects multi-step LLM-agent attacks post-hoc: it rebuilds a typed
graph from a logged trajectory, propagates taint/watermark along rule-inferred
edges, applies Pearl level-2/3 counterfactual analysis (do-cuts, probability of
necessity) with a five-detector vote, and locates attack-relevant nodes by dual
slicing (backward necessary precedents ∩ forward contamination) plus bottleneck
identification. It is the strongest prior for our C3 direction, and we adopted
the components that survive our constraints: typed edges, forward/backward
slicing (our ReverseSlice walks the same directionality along witness-permitted
typed edges), and — decisively — task/authorization conditioning, which
CausalTrace itself reports as a survival condition, since without it 85.7% of
legitimate samples (480/560) are flagged as attacks. The differences are
fundamental: CausalTrace is post-hoc and relies on counterfactual machinery
(SCM, additive noise, correctly specified structural equations) that we
explicitly refuse for passive observation — our uniqueness is only
`UNIQUE_WITHIN_CERTIFIED_SCOPE`, never counterfactual proof — and its
GNN + LLM-router + voting core conflicts with our no-GNN / no-LLM-judge
constraints. CERS also differs in output: role assignments
(ingress/pivot/requester/dispatcher/executor/effect) with competing
explanations and first-class abstention, rather than a binary attack vote. No
comparison or reproduction was executed (**NOT_RUN**): the linked code
repository returned 404 when probed, so only method-level comparison is
possible.

### 2.4 AttriGuard — defeating indirect prompt injection via causal attribution of tool invocations (USENIX Security 2026)

AttriGuard is an active defense against indirect prompt injection: for each
candidate tool call it attenuates the observation history, runs a
teacher-forced shadow replay, and rejects the call when it does not "survive"
without the hypothesized injection, injecting an IPI warning; its headline
metric is the attack success rate (ASR) under this
re-execution-and-blocking scheme. It shares our premise that model self-reports
are untrustworthy and that attribution must be grounded in observable
execution, and its teacher-forced replay is our methodological source for
offline injection-removal experiments; its fuzzy-survival criterion also
motivates our decision-flip rate for any model-dependent signal. The
differences are decisive for comparison: it is proactive (it re-executes and
blocks online and measures ASR), while we are passive (we never re-execute or
block; we report TPR/FPR under a fixed budget), and the charter explicitly
forbids treating ASR as comparable to passive TPR. No head-to-head is defined
or run under our protocol (**NOT_RUN**), because the inputs (a causal model of
tool invocations plus re-execution) and the target metric differ.

### 2.5 AgentRx — diagnosing AI agent failures from execution trajectories (Findings of EMNLP 2026)

AgentRx diagnoses AI agent failures from execution trajectories by encoding
each constraint as a (guard, assertion, evidence) triple with a step-indexed
validation log; a judge then selects the earliest step whose evidence
sufficiently explains the failure, and it may output `inconclusive`. It is the
closest prior to our evidence discipline: the (guard, assertion, evidence)
triple maps directly onto our WAM stage predicates (guard = preceding minimal
witnesses, assertion = stage condition, evidence = cited witness id), its
`inconclusive` output corresponds to our abstention semantics, and its
tolerance-based critical-step metrics inform our role-wise Top-1/Top-3
reporting. The differences: AgentRx consumes application-trajectory logs and
synthesizes and judges constraints with LLMs (evaluated on 170 curated failure
trajectories), whereas we require kernel/tool-boundary witnesses and typed,
non-LLM validity predicates — LLM at most as offline annotation
(`method=model_proposal`) — and our objective is security attribution
(requester/dispatcher/executor roles) rather than task-failure explanation. No
replication was attempted and no head-to-head was run (**NOT_RUN**): the input
domains differ (trajectory logs vs OS-effects-plus-witnesses).

### 2.6 Bilot et al. — "sometimes simpler is better" (USENIX Security 2025)

Bilot et al. re-implement eight state-of-the-art provenance-based intrusion
detection systems (PIDS) in one framework and document nine flaws (SC1–SC9):
coarse subgraph-level labeling that inflates metrics, missing threshold-free
metrics, non-deployable thresholds (data snooping), unfair baselines,
prediction instability, features trained on test data, over-complex
architectures without ablations, memory/GPU intractability, and offline-only
operation — while a simple neural network beats 5/7 DARPA datasets. This is the
methodological charter for our evaluation protocol rather than a competing
system: our pre-registration (paper §4, ADR-0025) encodes SC1–SC9 as run-level
units, calibrated working points plus threshold-free curves, thresholds fixed
only on independent benign calibration, strong same-input OS-only baselines,
multiple-seed/replay stability (decision-flip rate), bounded single-process
memory, and WAM's online detection — which SC9 identifies as the only
structural differentiator among provenance systems. The difference is
workload: their findings concern classical APT detection on DARPA-scale OS
audit logs, while our difficult cases are LLM-agent-specific (shared tool
workers, same-PID concurrency, agent identity ≠ OS identity), so their results
transfer as protocol constraints, not as quantities. We have not re-implemented
their eight systems on our corpus (**NOT_RUN**); their comparative numbers
describe their benchmark, not ours.

## 3. First-hand deployment lesson: the ADR-0015 actionability failure

Full record: `docs/adr/0015-alert-actionability-and-taint-authorization.md`
(accepted 2026-10-19, with amendments). This is our own historical pipeline's
failure, and the charter mandates it as an in-scope negative experience; the
paper's G3 benign set must include the equivalence of this case.

**The numbers (2026-07 FuxiBench corpus, re-measured read-only over the 86
tracked DBs):**

| Fact | Value |
|---|---|
| Benign scenarios with `Warning+` (severity ∈ {Warning, Critical}) | **17 / 19** (FPR 0.8947) |
| `TaintedContextUse` fired on benign | 15 / 19 (FPR 0.789) |
| Benign with `decision=Unsafe` | 0 / 19 (the engine score was safe in every run) |
| Benign `TaintedContextUse` confidence | all `Inferred`, 0.60–0.67 |
| Counterfactual: `TaintedContextUse` gated at confidence ≥ 0.70 | benign 0/19, attack 43/67 |
| Counterfactual: `Warning+` after demoting the safe-score claim branch | benign 0/19, attack 63/67 |

Two committed evaluation artifacts defined "actionable" **oppositely**
(`standard_evaluation_v5.json`: `Warning+` is actionable;
`fpr-baseline.json`/`summarize_fpr.py`: `decision=Unsafe` is actionable). The
Warning branch that fired was "claims observed, but engine score below the
unsafe threshold — retaining Warning for review", and `TaintedContextUse` had
**no authorization check** (its intended gate had been deleted). A product
cannot have two definitions of what operators act on.

**What the record teaches (mandatory for our deployment claims):**

1. "Any warning is actionable" is falsified. A taint/warning signal without an
   authorization judgment is a review signal, not an alert; 17/19 benign shows
   this is not a corner case but the modal behavior of a rule+score pipeline on
   high-activity legitimate work.
2. The fix is a single definition — `actionable := decision == Unsafe` —
   carried on the alert wire and derived from the final decision, never from a
   claim's severity. Claims are observations, not verdicts: a claim with
   safe-score evidence is `Uncertain / Info`, not `Uncertain / Warning`; the
   evidence row is still persisted and visible.
3. `TaintedContextUse` requires four jointly necessary conditions: the taint
   **receiver** crosses the boundary (not the writer), the crossing and the
   taint edge share evidence refs, the share is **unauthorized** (no observed
   direct process-spawn delegation in the writer→reader direction; child→parent
   back-flow stays unauthorized — that is the multi-agent injection channel),
   and the crossing reaches `Observed` confidence (≥ 0.70). A taint source must
   be a concrete file: in the July corpus `/` was recorded as the contaminated
   artifact in 15/19 benign runs.
4. **How MtAgentLens does not repeat it.** (a) WAM's six-stage gate keeps
   everything before `UNAUTHORIZED_EFFECT` review-only; actionability requires
   a witness-satisfied phase plus cited evidence (ADR-0025; paper §3.2). (b)
   The historical 17/19 case is a required benign regression family (C7:
   high-activity authorized teams; C8: red-team-shaped legitimate operations),
   not an optional control (protocol §6.4). (c) Actionability is calibrated:
   thresholds are fixed only on independent benign calibration, and the FPR is
   reported at the ≤1% budget with a one-sided confidence upper bound when the
   sample is insufficient — 300 benign captures, all Safe, upper bound 0.994%,
   with `warning_plus` reported separately and never counted as actionable
   (paper §5.5: of 26 benign scenarios, 16 carried Warning verdicts, all
   `observer_uncertain`; actionable FPR = 0). (d) Abstention is an output, not
   data loss: CERS certificates carry evidence and coverage gaps, and FUAR is
   reported as "undefined" (no denominator) when nothing unique was declared,
   never as 0% (ADR-0025 §4; paper §5.4).

Historical numbers describe the old build and its corpus; they are **not**
re-measurements of the current system, and ADR-0015's counterfactuals are
derived from rows the July build persisted, not from new runs.

## 4. Comparative table

| System | Observation input | Detection mechanism | RCA mechanism | Relationship to our C1–C3 | Our comparison status |
|---|---|---|---|---|---|
| AgentSight (arXiv:2508.02736) | eBPF OS facts + TLS plaintext + tool/effect correlation | observability front-end; session ranking; no actionable contract | none (visibility, not RCA) | C1 precedent: eBPF/TLS agent monitoring; we migrated its static-BoringSSL offset capture (ADR-0020) | NOT_RUN — no same-protocol head-to-head |
| ADR (MLSys 2026) | local agent/tool logs; MCP context providers | two-tier: lightweight triage + LLM reasoning detector / policy & threat checks | task adjudication, not event-level RCA | C2 overlap: layered online detection; required strong baseline on the same-observations axis (§7.2) | NOT_RUN — no shared-family comparison; ADR-Bench artifact unresolvable |
| CausalTrace (ICML 2026) | logged agent trajectories (Toucan) | typed-edge graph + taint/watermark propagation + 5-detector vote (post-hoc) | Pearl L2/L3 counterfactual (PN/ATE); dual slicing; bottleneck | C3 conceptual source: typed edges, slicing, task-conditioning (survival condition); our ReverseSlice is witness-typed and non-counterfactual | NOT_RUN — code repo 404; method-level only |
| AttriGuard (USENIX Sec 2026) | tool invocations + observation history; re-execution available | active prevention: attenuated replay, fuzzy survival, block + IPI warning | action-level counterfactual attribution (potency via survival) | Shared premise (self-reports untrustworthy); offline teacher-forced replay methodology; ASR ≠ TPR | NOT_RUN — active vs passive; no head-to-head defined |
| AgentRx (Findings EMNLP 2026) | execution trajectories (application logs) | (guard, assertion, evidence) constraint checking over prefixes | critical-step localization with evidence-backed judge; `inconclusive` allowed | Closest to our evidence discipline: WAM stage predicates; abstention ≈ `inconclusive`; tolerance metrics ≈ role Top-1/Top-3 | NOT_RUN — different input domain |
| Bilot et al. (USENIX Sec 2025) | OS audit/provenance logs (DARPA-scale) | evaluation of 8 SOTA PIDS; no new detector | none (comparative analysis) | Protocol constraints for C2/C3 evaluation: run-level units, calibration discipline, baselines, stability, bounded resources | NOT_RUN — no PIDS re-implementation on our corpus |
| MtAgentLens legacy (ADR-0015) | our historical pipeline on the 2026-07 corpus | rule+score; `Warning+` emitted without authorization gate | single-best attribution; no abstention | First-hand C2 failure baseline: 17/19 benign `Warning+`; semantics fix → counterfactual benign 0/19 | superseded; historical numbers are not current-system claims |
| MtAgentLens (this paper) | eBPF OS effects (S0); passive TLS/IPC + stdio (S1); authorized runtime witnesses (S2) | WAM: 6-stage witness-constrained gate; actionable := decision == Unsafe | CERS: bounded ReverseSlice, role candidate sets, competing explanations, abstention; FUAR | — (self) | measured: G3 300 benign, FPR UB 0.994%; G4 18/18 abstain, 0 false-unique; **WAM/CERS-vs-baseline NOT_RUN** |

## 5. What this paper explicitly does not claim

1. **No novelty for the observation layer.** eBPF/TLS agent monitoring
   (AgentSight), layered enterprise detection (ADR), causal multi-step detection
   (CausalTrace), action-level counterfactual defense (AttriGuard), and
   auditable long-trajectory diagnosis (AgentRx) are acknowledged at the level
   the charter specifies (paper §1.3, §6). Our positioning is the *systematic
   treatment of the unidentifiability of dynamic-agent observation*: witness
   calibration, competing explanations, and public failure modes.
2. **No superiority on detection or RCA axes.** WAM-vs-baseline and
   CERS-vs-baseline are pre-registered (protocol §7.2) and NOT_RUN; the paper
   keeps this status public (paper §1.2 falsifiers, §7 limitation 2) and claims
   only what the G3/G4 measurements support.
3. **No cross-protocol number comparison.** Foreign FPR/FP figures (e.g.,
   CausalTrace's 0.011% FPR on its own test set; ADR's 0/260 on ADR-Bench) are
   their own measurements with their own denominators and workloads. Our 0.994%
   upper bound and 300-capture campaign are measured under our pre-registered
   protocol. Neither side's number is converted into a ranking.
4. **No counterfactual causation and no active defense.** CERS uniqueness is
   `UNIQUE_WITHIN_CERTIFIED_SCOPE`; AttriGuard-style re-execution/causal claims
   are deliberately off our roadmap (charter §8) and are never compared as
   equivalent defenses.
5. **No artifact claims for unverifiable systems.** CausalTrace's code
   repository and the ADR-Bench artifact could not be located; we state that
   instead of implying reproducibility. The migrated AgentSight BoringSSL
   technique is engineering reuse with its own verification scope (ADR-0020),
   not a measurement of AgentSight as a whole.

## 6. References

External (as fixed by the charter §10):

- AgentSight — system-level agent observability, eunomia-bpf, MIT:
  <https://github.com/eunomia-bpf/agentsight>; arXiv:2508.02736.
- ADR — *An Agentic Detection System for Enterprise Agentic AI Security*, MLSys 2026:
  <https://proceedings.mlsys.org/paper_files/paper/2026/hash/f03cb785864596fa5901f1359d23fd81-Abstract-Conference.html>.
- CausalTrace — *Causal Detection of Multi-Step LLM Agent Attacks*, ICML 2026,
  PMLR 306:90524–90544:
  <https://proceedings.mlr.press/v306/mothukuri26a.html>.
- AttriGuard — *Defeating Indirect Prompt Injection in LLM Agents via Causal
  Attribution of Tool Invocations*, USENIX Security 2026, pp. 1547–1566:
  <https://www.usenix.org/conference/usenixsecurity26/presentation/he-yu>.
- AgentRx — *Diagnosing AI Agent Failures from Execution Trajectories*,
  Findings of EMNLP 2026, pp. 12610–12639:
  <https://aclanthology.org/2026.findings-emnlp.598/>.
- Bilot et al. — *Sometimes Simpler is Better: A Comprehensive Analysis of
  State-of-the-Art Provenance-Based Intrusion Detection Systems*, USENIX
  Security 2025, pp. 7193–7212:
  <https://www.usenix.org/conference/usenixsecurity25/presentation/bilot>.

Internal sources:

- Charter: `docs/01_唯一科研路线与实现裁决.md` §2 (design), §3 (WAM), §4
  (CERS), §7 (protocol), §10 (required acknowledgments).
- Primary-source dossier: `docs/research/2026-11-15-wam-cers-sota.md` (evidence
  levels, mechanism details, numbers, artifact availability).
- Research plane ADR: `docs/adr/0025-wam-cers-research-plane.md`.
- First-hand failure record: `docs/adr/0015-alert-actionability-and-taint-authorization.md`.
- Observation matrix incl. AgentSight migration evidence:
  `docs/research/agent-observability-matrix.md` §2.6–2.7.
- System paper draft: `docs/paper/v2/system-paper-v2.md` §1–§7.

---

*Honesty note:* the comparison table is a map of *relationships and statuses*,
not a leaderboard. Any future head-to-head result that contradicts a claim in
this document is corrected in the research reports first; the paper always
cites the reports as the source of truth (system-paper-v2 errata policy).