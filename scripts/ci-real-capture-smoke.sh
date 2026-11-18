#!/bin/bash
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
# Optional root-runner job: run the real-capture G2/WAM smoke in all authority
# polarity modes, repeat it a configurable number of times, bind the result to
# one fixed release binary, and emit a machine-readable summary. This is
# deliberately NOT part of scripts/verify.sh: it needs root/CAP_BPF, real
# processes and local ports.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN=${MTAGENTLENS_BIN:-"$ROOT/collector/build/release/mtagentlens"}
OUT=${MTL_G2_CI_OUT:-/tmp/mtl-g2-ci}
REPEAT=${MTL_G2_CI_REPEAT:-1}
if [ ! -x "$BIN" ]; then
  echo "FAIL: release binary missing: $BIN" >&2
  exit 1
fi
if ! [[ "$REPEAT" =~ ^[0-9]+$ ]] || [ "$REPEAT" -lt 1 ]; then
  echo "FAIL: MTL_G2_CI_REPEAT must be a positive integer" >&2
  exit 1
fi
sha=$(sha256sum "$BIN" | awk '{print $1}')
rm -rf "$OUT"
mkdir -p "$OUT"

run_mode() {
  local run=$1 mode=$2 port=$3
  local dir="$OUT/run-$run/$mode"
  local data="$dir/data"
  mkdir -p "$dir"
  local -a envs=("MTL_G2_OUT=$data" "MTL_G2_PORT=$port")
  if [ "$mode" != "passive" ]; then
    envs+=("MTL_G2_S2=$mode")
  fi
  echo "== run=$run mode=$mode port=$port"
  env "${envs[@]}" \
    SUDO_ASKPASS="${SUDO_ASKPASS:-}" \
    MTAGENTLENS_BIN="$BIN" \
    "$ROOT/scripts/g2-wam-smoke.sh" >"$dir/run.log" 2>&1
  if [ $? -ne 0 ]; then
    tail -20 "$dir/run.log"
    echo "FAIL: run=$run mode=$mode" >&2
    return 1
  fi
  grep '^{' "$dir/run.log" | tail -1 >"$dir/result.json"
}

for run in $(seq 1 "$REPEAT"); do
  base=$((18470 + run * 10))
  run_mode "$run" passive "$base"
  run_mode "$run" forbidden "$((base + 1))"
  run_mode "$run" allowed "$((base + 2))"
  run_mode "$run" unknown "$((base + 3))"
done

python3 - "$OUT" "$sha" "$(uname -r)" "$REPEAT" <<'PY'
import json, sys
from pathlib import Path

out = Path(sys.argv[1])
sha = sys.argv[2]
kernel = sys.argv[3]
repeat = int(sys.argv[4])
modes = ('passive', 'forbidden', 'allowed', 'unknown')
summary = {
    'schema': 'mtagentlens.real-capture-ci/v1',
    'status': 'PASS',
    'release_sha256': sha,
    'kernel': kernel,
    'repeat': repeat,
    'runs': [],
    'consistency': {},
}
signatures = {mode: set() for mode in modes}
for run in range(1, repeat + 1):
    run_result = {'run': run, 'modes': {}}
    for mode in modes:
        path = out / f'run-{run}' / mode / 'result.json'
        if not path.exists():
            print(f'FAIL: missing result {path}')
            raise SystemExit(1)
        result = json.loads(path.read_text())
        if result.get('status') != 'PASS':
            print(f'FAIL: {path} status={result.get("status")}')
            raise SystemExit(1)
        run_result['modes'][mode] = result
        signature = (
            tuple(result.get('wam_latest_stages', [])),
            result.get('wam_decision'),
            result.get('cers_result'),
            result.get('cers_uniqueness'),
        )
        signatures[mode].add(signature)
    summary['runs'].append(run_result)

for mode, values in signatures.items():
    stable = len(values) == 1
    summary['consistency'][mode] = {
        'stable': stable,
        'distinct_signatures': len(values),
    }
    if not stable:
        print(f'FAIL: mode {mode} is not stable across {repeat} runs: {values}')
        raise SystemExit(1)

(out / 'summary.json').write_text(json.dumps(summary, indent=2))
print(json.dumps({
    'status': 'PASS',
    'release_sha256': sha,
    'repeat': repeat,
    'consistency': summary['consistency'],
}))
PY

echo "summary: $OUT/summary.json"
