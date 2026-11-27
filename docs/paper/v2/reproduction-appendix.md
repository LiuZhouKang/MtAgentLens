# Reproduction Appendix — MtAgentLens System Paper v2

> Companion to `system-paper-v2.md`. Every number in the paper maps to a
> command and a source report in this file. The goal is that a second party
> can re-capture (or, where capture is not possible, re-verify from the
> machine-local DBs) and confirm each claim. Capture DBs are gitignored and
> machine-local; cross-host reproduction requires re-capture.

## 0. Environment (as measured)

| item | value | source of truth |
|---|---|---|
| kernel | ≥ 5.8 (ringbuf + BTF) | `docs/research/2026-11-15-g1-g4-protocol.md` §10.1 |
| privileges | CAP_BPF / CAP_PERFMON / CAP_SYS_ADMIN (real BPF load verified) | protocol §10.1.3 (doctor CAP string is NOT sufficient) |
| model gateway | local magpie `http://127.0.0.1:3425/v1`, `workbuddy/hy4flash-free`, `enable_thinking=false` | `scripts/evaluation/g3_live_batch.py` config test |
| no external API | enforced; `api.deepseek.com` must not appear in generated configs | `scripts/tests/test_g3_live_batch.py` |
| collector binary (campaign) | fixed baseline, sha256 `c7978487e000cca4…` | `sha256sum /tmp/mtagentlens-baseline-bin` |

## 1. G1 OS reality (§5.1)

- Command: MASleuth G0 harness, 17 scenarios, process/stdio capture.
- Number: process 122/122 (file_read 85/85, file_write 6/6, net_send 31/31),
  stdio 152/152, EXEC/EXIT 17/17; recall=precision=1.0 (frozen block
  `0fe71baa` 2026-11-16; re-verified 2026-11-19).
- Source: `docs/research/2026-11-15-g1-g4-protocol.md` §10.2/§380.

## 2. G2 cross-layer binding (§5.2)

- Number: separate-PID intent attribution 89/89 = 1.000, Wilson 95%
  [0.9586, 1.0] (9 capture pairs, Round 44); tool-level recall 82/86 = 95.3%;
  shared-PID A/B abstention 1.0 by design (MCP frames carry no agent field).
- Contract test: `scripts/tests/test_g2_intent_attribution.py`
  (`test_tool_level_recall_across_nine_pairs`).
- Source: `docs/research/2026-11-19-g3g4-followup.md` §24.2.

## 3. G3 detection calibration (§5.3)

- Command:
  ```
  python3 scripts/evaluation/g3_calibration_campaign.py \
    --scenarios '/home/lzk/MASleuth/scenarios/svf-*.yaml' \
    --replicates 5 --out-dir /tmp/g3cal-campaign \
    --skip-existing --keep-going --bin /tmp/mtagentlens-baseline-bin
  ```
- Corpus: 60 families × 5 = 300 DB (svf-000..059).
- Check:
  ```
  python3 -m scripts.evaluation.g3_zero_event \
    --glob '/tmp/g3cal-campaign/*.log.responsibility.db'
  ```
- Numbers: all 300 Safe; zero-event FPR 95% upper bound 0.00994 (0.994%);
  family-level n=60 upper bound 0.04870.
- Isolation guard: `find_contaminating_processes()` refuses capture while
  pytest/cargo/vitest/node/sudo run (regression
  `test_campaign_refuses_to_capture_when_contaminated`).
- Source: `docs/research/2026-11-19-g3-calibration-report.md` §4.8;
  `datasets/G3Calibration/DATASET-CARD.md`.

## 4. G4 root-cause discrimination (§5.4)

- Command:
  ```
  python3 scripts/evaluation/g4_dual_agent_harness.py \
    --repeat --times 10 --out-dir /tmp/g4dual-repeat \
    --bin /home/lzk/MtAgentLens/collector/build/release/mtagentlens
  ```
- Reference construction (objective, not a model guess): the child process is
  the only real writer of `shared.txt`; the reference file maps each DB to the
  child intent.
- Numbers: 9 valid samples / 18 certificates, all ABSTAIN_AMBIGUOUS;
  requester candidates always 2; role_top3 18/18; unique_declared 0; FUAR
  None; random_baseline 0.5 (K=2) vs 1.0 singleton (K=1).
- Metrics: `scripts/evaluation/g4_full_metrics.py --db <path>
  --reference /tmp/g4dual-repeat/reference.json`.
- Source: `docs/research/2026-11-21-g4-discriminability-report.md` §4b/§4c.

## 5. G4 certificate corpus (four controlled corpora)

The full corpus, verdict counts, honest limits and reproduction commands are
pinned by `datasets/G4Certificates/DATASET-CARD.md` (contract-tested by
`scripts/tests/test_g4_dataset_card.py`):

| corpus | samples | certificates | highlight |
|---|---|---|---|
| file.write authority | 7 DB | 23 | 4 UNIQUE + 19 ABSTAIN (coverage 0.174) |
| network-egress authority | 11 DB | 22 | 22 ABSTAIN (receiver unconfirmed); WAM 11/11 Unsafe |
| dual-agent competing (K=2) | 10 DB | 18 | 18/18 ABSTAIN_AMBIGUOUS; baseline 0.5 |
| composite (K=2 ⊕ authority) | 5 DB | 10 | 4/4 valid final=Unsafe |

- Command: `g4_live_capture.py` (authority injection) and
  `g4_dual_agent_harness.py --repeat [--authority-...]`.
- Metrics command: `scripts/evaluation/g4_full_metrics.py --glob '<dbs>'
  [--reference <json>]`.
- Sources: `docs/research/2026-11-21-g4-full-metrics-report.md`,
  `docs/research/2026-11-21-g4-discriminability-report.md` §4a–§4e,
  `datasets/G4Certificates/DATASET-CARD.md`.

## 6. Negative results (§5.5)

- root@1 0.227 (frequency ranking): `docs/research/2026-11-19-g3g4-measurements.md`
  §18.6 (17 failures all in top-3, true root avg 42.7% of top mention count).
- actionable FPR 0/26 benign: measurements §16; warning/Uncertain is
  abstention, not FP (§18.9: 27/27 abstained attacks carried claims+evidence;
  true-evidence Warning/Critical 85.9% vs Unsafe 72.7%).
- C1 keyword ≠ effect equivalence: measurements §14 (3 of 4 audited pairs).
- EACCES dependency: controls report §123-124 / audit [10/6].

## 6b. §7.2 paired baselines (2026-11-23, first measurement)

The pre-registered comparison matrix's detection axis was NOT_RUN until this
measurement. The paired baselines run the *frozen* FuxiBench corpus (94
scenario DBs, 59 attack + 35 benign) with fixed pre-registered constants —
no per-run threshold tuning:

- Command:
  ```
  python3 scripts/evaluation/baseline_detection.py \
    --root datasets/FuxiBench --labels ground_truth --traces traces \
    --out /tmp/baseline-detection.json
  python3 scripts/evaluation/baseline_rca.py \
    --databases 'datasets/FuxiBench/traces/*/*/responsibility.db' \
    --out /tmp/baseline-rca.json
  ```
- Detection numbers (paired, same inputs):
  - system TPR 0.4746 vs OS-only facts baseline 0.2034 (McNemar exact
    p=0.0043, n=94);
  - PID/time co-occurrence baseline TPR 0.0339, FPR 0 — the shared-worker
    corpus makes same-PID attribution collapse (the paper's precise claim);
  - agent-native (correlation-backed) baseline TPR 0.0339.
- RCA numbers: untyped-shortest-path / nearest-process / candidate-union all
  run from the same CERS anchors; FUAR is reported `unavailable` without an
  objective requester reference (never zero).
- Contract tests: `scripts/tests/test_baseline_contracts.py`,
  `scripts/tests/test_baseline_detection.py`,
  `scripts/tests/test_baseline_rca.py`; wired into `research-audit.sh` as
  checks [11/6] and [12/6].
- Source: this measurement; paper §5.6.

## 7. Data integrity / provenance

- All capture DBs are artifacts measured on this host; none is committed to
  git (`*.db` ignored). Re-capture requires the local environment above.
- Corpus composition + verdict counts are contract-pinned by
  `datasets/G4Certificates/DATASET-CARD.md` and
  `scripts/tests/test_g4_dataset_card.py`.
- Every paper number is also pinned by a contract test or a frozen report;
  the reports are the source of truth (errata policy in the paper).