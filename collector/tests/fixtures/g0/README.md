# G0 replay fixtures (synthetic, prediction-path only)

Copied from the local (gitignored) 17-scenario G0 batch
`env/masleuth_g0/runs/20261115-171324-72ce18c4/` by
`env/masleuth_g0/tools/sync_g0_collector_fixtures.py` so the Rust replay test is
self-contained.

Per scenario, the fixture contains **only** the prediction path:

- `collector_input/process_events.jsonl`
- `collector_input/stdio_wire.jsonl`
- `collector_input/capture_status.json`

There is deliberately **no `gt/` and no `oracles/`** in this tree: evaluation
truth stays in the gitignored G0 runs, and the replay test asserts that the
prediction path never reads it. `MANIFEST.json` records the source batch,
per-file sha256, the canonical tree sha256 and the boundary.

Synthetic capture boundary: the files come from the G0 instrumented tee
(`synthetic:true`, `ebpf:false`). Real S0 kernel capture and real S1 TLS/stdio
capture are **NOT_RUN**. No G1/G2 capture claim, no G3 detection or G4 RCA
efficacy claim, and no FPR/TPR claim is derived from these fixtures.

Regenerate (from repo root):

```bash
python3 env/masleuth_g0/tools/sync_g0_collector_fixtures.py \
  --batch-dir env/masleuth_g0/runs/<batch-id>
```
