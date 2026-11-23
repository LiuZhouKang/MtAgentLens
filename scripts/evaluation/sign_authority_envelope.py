#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Sign an authority snapshot envelope for G4 S2 captures.

Wrapper around the collector's `sign_authority_snapshot` contract
(`authority_import.rs`): the envelope schema is
`mtagentlens.authority-snapshot-envelope/v1`, the signature is lowercase-hex
HMAC-SHA256 over the canonical snapshot JSON (serde_json struct serialization,
field order preserved, no extra whitespace).

The collector loads it via `MTAGENTLENS_AUTHORITY_SNAPSHOT` (path) +
`MTAGENTLENS_AUTHORITY_KEY` (hex) + optional `MTAGENTLENS_AUTHORITY_KEY_ID`.
`load_authority_from_env` verifies the signature and rejects tampering.

Usage:
    python3 scripts/evaluation/sign_authority_envelope.py \
        --snapshot /path/to/snapshot.json \
        --key-hex 0707070707070707070707070707070707070707070707070707070707070707 \
        --key-id k1 --out /tmp/authority.envelope.json
"""

from __future__ import annotations

import argparse
import hashlib
import hmac
import json
import sys
from pathlib import Path

ENVELOPE_SCHEMA = "mtagentlens.authority-snapshot-envelope/v1"

# Order matters: serde_json serializes struct fields in declaration order.
_SNAPSHOT_FIELDS = ("version", "issued_at_iso", "default_decision", "entries")
_ENTRY_FIELDS = ("subject", "action", "resource", "decision")


def canonical_snapshot(snapshot: dict) -> bytes:
    """Render the snapshot exactly as serde_json::to_vec would (compact, field order)."""
    def entry(e: dict) -> str:
        parts = []
        for f in _ENTRY_FIELDS:
            v = e.get(f)
            if v is not None:
                parts.append(f'"{f}":{json.dumps(v, ensure_ascii=False, separators=(",", ":"))}')
        return "{" + ",".join(parts) + "}"

    parts = []
    for f in _SNAPSHOT_FIELDS:
        v = snapshot.get(f)
        if v is None:
            continue
        if f == "entries":
            parts.append('"entries":[' + ",".join(entry(e) for e in v) + "]")
        else:
            parts.append(f'"{f}":{json.dumps(v, ensure_ascii=False, separators=(",", ":"))}')
    return ("{" + ",".join(parts) + "}").encode("utf-8")


def sign(snapshot: dict, key: bytes, key_id: str | None) -> dict:
    canonical = canonical_snapshot(snapshot)
    signature = hmac.new(key, canonical, hashlib.sha256).hexdigest()
    return {
        "schema": ENVELOPE_SCHEMA,
        "key_id": key_id,
        "snapshot": snapshot,
        "signature_hex": signature,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--snapshot", required=True, help="path to authority snapshot JSON")
    parser.add_argument("--key-hex", required=True, help="HMAC key as lowercase hex")
    parser.add_argument("--key-id", default=None)
    parser.add_argument("--out", required=True)
    args = parser.parse_args()

    snapshot = json.loads(Path(args.snapshot).read_text(encoding="utf-8"))
    try:
        key = bytes.fromhex(args.key_hex)
    except ValueError:
        print("--key-hex must be valid hex", file=sys.stderr)
        return 2
    envelope = sign(snapshot, key, args.key_id)
    Path(args.out).write_text(
        json.dumps(envelope, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    print(f"wrote envelope to {args.out} (canonical {len(canonical_snapshot(snapshot))} B)")
    return 0


if __name__ == "__main__":
    sys.exit(main())