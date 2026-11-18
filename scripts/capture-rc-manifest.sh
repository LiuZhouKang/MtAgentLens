#!/bin/bash
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
# Freeze the evidence needed to identify one real-capture RC:
# binary hash, kernel/userspace, git state, and the CI summary hash.
# This script does NOT run captures; point it at an existing summary.json.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN=${MTAGENTLENS_BIN:-"$ROOT/collector/build/release/mtagentlens"}
SUMMARY=${MTL_G2_SUMMARY:-/tmp/mtl-g2-ci/summary.json}
OUT=${MTL_G2_RC_OUT:-/tmp/mtl-g2-rc}
if [ ! -x "$BIN" ]; then
  echo "FAIL: release binary missing: $BIN" >&2
  exit 1
fi
if [ ! -f "$SUMMARY" ]; then
  echo "FAIL: CI summary missing: $SUMMARY" >&2
  exit 1
fi
mkdir -p "$OUT"

binary_sha=$(sha256sum "$BIN" | awk '{print $1}')
binary_size=$(stat -c '%s' "$BIN")
summary_sha=$(sha256sum "$SUMMARY" | awk '{print $1}')
git_head=$(git -C "$ROOT" rev-parse HEAD 2>/dev/null || echo unknown)
git_dirty=$(git -C "$ROOT" status --porcelain 2>/dev/null | wc -l | tr -d ' ')
kernel=$(uname -r)
arch=$(uname -m)
os_release=$(sed -n 's/^PRETTY_NAME=//p' /etc/os-release 2>/dev/null | tr -d '"' || echo unknown)
openssl_version=$(openssl version 2>/dev/null || echo unavailable)
python_version=$(python3 --version 2>&1 || echo unavailable)
node_version=$(node --version 2>/dev/null || echo unavailable)
cap_eff=$(awk '/CapEff/ {print $2}' /proc/self/status 2>/dev/null || echo unknown)
cap_eff_sudo=unknown
if [ -n "${SUDO_ASKPASS:-}" ]; then
  cap_eff_sudo=$(sudo -A awk '/CapEff/ {print $2}' /proc/self/status 2>/dev/null || echo unknown)
fi
captured_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)

python3 - "$SUMMARY" "$OUT/environment_manifest.json" "$binary_sha" \
  "$binary_size" "$summary_sha" "$git_head" "$git_dirty" "$kernel" "$arch" \
  "$os_release" "$openssl_version" "$python_version" "$node_version" "$cap_eff" "$cap_eff_sudo" \
  "$captured_at" "$BIN" <<'PY'
import hashlib, json, sys
from pathlib import Path

(summary_path, out_path, binary_sha, binary_size, summary_sha, git_head,
 git_dirty, kernel, arch, os_release, openssl, python_version, node_version,
 cap_eff, cap_eff_sudo, captured_at, binary_path) = sys.argv[1:]

summary = json.loads(Path(summary_path).read_text())
if summary.get('status') != 'PASS':
    print('FAIL: CI summary is not PASS')
    raise SystemExit(1)
expected = ('passive', 'forbidden', 'allowed', 'unknown')
modes = summary.get('modes') or {}
if not modes and summary.get('runs'):
    modes = summary['runs'][0].get('modes') or {}
consistency = summary.get('consistency') or {}
if not consistency:
    consistency = {}
missing = [mode for mode in expected if mode not in modes]
if missing:
    print(f'FAIL: CI summary missing modes {missing}')
    raise SystemExit(1)
for mode in expected:
    info = consistency.get(mode) or {}
    if not info.get('stable'):
        print(f'FAIL: mode {mode} is not marked stable in the summary')
        raise SystemExit(1)
if summary.get('release_sha256') != binary_sha:
    print('FAIL: binary hash does not match CI summary')
    raise SystemExit(1)

manifest = {
    'schema': 'mtagentlens.capture-rc-manifest/v1',
    'status': 'frozen',
    'captured_at': captured_at,
    'binary': {
        'path': binary_path,
        'sha256': binary_sha,
        'size_bytes': int(binary_size),
    },
    'ci_summary': {'path': summary_path, 'sha256': summary_sha},
    'environment': {
        'kernel': kernel,
        'arch': arch,
        'os_release': os_release,
        'openssl': openssl,
        'python': python_version,
        'node': node_version,
        'cap_eff': cap_eff,
        'cap_eff_via_sudo': cap_eff_sudo,
        'capture_requires_root_or_caps': True,
    },
    'workspace': {
        'git_head': git_head,
        'git_dirty_entries': int(git_dirty),
        'note': 'dirty workspace is recorded verbatim; this is not a commit',
    },
    'capture_modes': list(expected),
    'consistency': consistency,
    'boundaries': [
        'smoke stability only; not G3 detection or G4 attribution performance',
        'no attack/benign split or calibration/test',
        'S2 test HMAC key is local-only; production must use a KMS-backed key',
        'HTTP/3/QUIC is not supported',
    ],
}
Path(out_path).write_text(json.dumps(manifest, indent=2))
print(json.dumps({'status': 'frozen', 'manifest': out_path,
                  'release_sha256': binary_sha,
                  'ci_summary_sha256': summary_sha}))
PY

echo "manifest: $OUT/environment_manifest.json"
