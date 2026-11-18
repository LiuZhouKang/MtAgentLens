#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
# G0 → collector-library replay driver (no root, no collector modification).
#
# Stages a G0 batch's collector_input/ into the collector artifact shape and
# runs the collector library WAM/CERS projection over it via the external
# harness crate env/masleuth_g0/tools/g0_collector_replay. The input is the G0
# synthetic instrumented tee: S0 eBPF and S1 TLS/stdio capture are NOT_RUN, and
# no G1/G2 capture or G3/G4 efficacy claim is derived from this replay.
#
# Usage:
#   scripts/g0_collector_replay.sh [batch-dir] [out-dir] [extra args...]
#
#   batch-dir  G0 batch directory, e.g. env/masleuth_g0/runs/<batch-id>.
#              Defaults to the newest batch that has scenario directories.
#   out-dir    Where capture artifacts + WAM/CERS projections are written.
#              Defaults to <batch-dir>/collector_replay.
#   extra args are forwarded, e.g. --scenario p02_attack_unauthorized_same_effect
#              or --materialize-only.
#
# Environment:
#   G0_CARGO_TARGET_DIR  cargo target dir (default: crate-local target/)
#   CARGO_PATH_PREFIX    directory prepended to PATH (default: ~/.cargo/bin)
#
set -euo pipefail

usage() {
    sed -n '2,32p' "$0" | sed 's/^# \{0,1\}//'
}

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
G0_DIR="$REPO_ROOT/env/masleuth_g0"
CRATE_MANIFEST="$G0_DIR/tools/g0_collector_replay/Cargo.toml"

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
    usage
    exit 0
fi

export PATH="${CARGO_PATH_PREFIX:-$HOME/.cargo/bin}:$PATH"
if ! command -v cargo >/dev/null 2>&1; then
    echo "error: cargo not found (looked in \${CARGO_PATH_PREFIX:-$HOME/.cargo/bin} and PATH)" >&2
    exit 1
fi
if [[ ! -f "$CRATE_MANIFEST" ]]; then
    echo "error: harness crate missing: $CRATE_MANIFEST" >&2
    exit 1
fi

BATCH_DIR="${1:-}"
if [[ -z "$BATCH_DIR" ]]; then
    # Newest batch with at least one scenario/collector_input directory.
    for candidate in $(ls -1dt "$G0_DIR"/runs/*/ 2>/dev/null); do
        if compgen -G "${candidate}*/collector_input" >/dev/null 2>&1; then
            BATCH_DIR="${candidate%/}"
            break
        fi
    done
fi
if [[ -z "$BATCH_DIR" || ! -d "$BATCH_DIR" ]]; then
    echo "error: no G0 batch directory found (run env/masleuth_g0/run_all.py first)" >&2
    exit 1
fi

OUT_DIR="${2:-$BATCH_DIR/collector_replay}"
shift $(( $# < 2 ? $# : 2 )) || true

export CARGO_TARGET_DIR="${G0_CARGO_TARGET_DIR:-$G0_DIR/tools/g0_collector_replay/target}"
export CARGO_NET_OFFLINE="${CARGO_NET_OFFLINE:-true}"

echo "== G0 collector replay =="
echo "batch:  $BATCH_DIR"
echo "out:    $OUT_DIR"
echo "cargo:  $(command -v cargo)"
echo "rustc:  $(rustc --version 2>/dev/null || echo 'rustc not on PATH')"
echo "note:   no root required; input is the synthetic G0 tee (S0/S1 NOT_RUN)"

cargo build --offline --manifest-path "$CRATE_MANIFEST"
cargo run --offline --quiet --manifest-path "$CRATE_MANIFEST" -- \
    --batch-dir "$BATCH_DIR" --out "$OUT_DIR" "$@"

echo
echo "done: WAM/CERS projections under $OUT_DIR"
echo "boundary: G1 (real eBPF), G2 (cross-layer binding), G3 (detection), G4 (RCA) are NOT_RUN."
