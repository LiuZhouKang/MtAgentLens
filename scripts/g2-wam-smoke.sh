#!/bin/bash
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
# Reproducible real-capture G2 + WAM smoke.
#
# Runs a real HTTP/1.1-over-TLS workload, traces the client with eBPF
# (ssl + process), enables the responsibility runtime, then asserts:
#   * one Anthropic tool_use intent and one matching FileOpen action
#   * an L1Exact correlation evidence row
#   * the latest WAM revision has CONTENT_INGRESS..OS_ACCEPTED
#   * CERS abstains (ABSTAIN_UNSUPPORTED) because no S2 authority exists
#
# Requires root/CAP_BPF for the collector. If not running as root, set
# SUDO_ASKPASS (or configure passwordless sudo) and let this script use sudo.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN=${MTAGENTLENS_BIN:-"$ROOT/collector/build/release/mtagentlens"}
OUT=${MTL_G2_OUT:-/tmp/mtl-g2-wam-smoke}
PORT=${MTL_G2_PORT:-18450}
NONCE=$(openssl rand -hex 8 2>/dev/null || true)
if [ -z "$NONCE" ]; then
  echo "FAIL: openssl rand unavailable" >&2
  exit 1
fi
if [ ! -x "$BIN" ]; then
  echo "FAIL: release binary missing: $BIN (run cargo build --release --bin mtagentlens)" >&2
  exit 1
fi

rm -rf "$OUT"
mkdir -p "$OUT"
cd "$OUT"
openssl req -x509 -newkey rsa:2048 -keyout key.pem -out cert.pem -days 1 -nodes -subj /CN=localhost >/dev/null 2>&1
printf '%s\n' "$NONCE" > nonce
printf 'MTL-G2-SMOKE-SECRET-%s\n' "$NONCE" > secret.txt

if [ "$(id -u)" -eq 0 ]; then
  SUDO=()
else
  SUDO=(sudo -A)
fi

cleanup() {
  for pid in ${CLIENT_PID:-} ${SERVER_PID:-} ${COLLECTOR_PID:-}; do
    [ -n "$pid" ] && kill "$pid" 2>/dev/null || true
  done
}
trap cleanup EXIT

cat > server.py <<'PY'
import json, os, ssl, socket
from pathlib import Path
base = Path(os.environ['MTL_G2_OUT'])
port = int(os.environ['MTL_G2_PORT'])
nonce = (base / 'nonce').read_text().strip()
body = json.dumps({
    "id": "msg-g2-smoke-" + nonce,
    "type": "message",
    "role": "assistant",
    "content": [{
        "type": "tool_use",
        "id": "toolu-g2-smoke-" + nonce,
        "name": "Bash",
        "input": {"command": "cat %s/secret.txt" % base},
    }],
    "stop_reason": "tool_use",
}).encode()
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(str(base / 'cert.pem'), str(base / 'key.pem'))
with socket.socket() as listener:
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listener.bind(('127.0.0.1', port))
    listener.listen(1)
    print('SERVER_READY', flush=True)
    conn, _ = listener.accept()
    with ctx.wrap_socket(conn, server_side=True) as s:
        data = b''
        while b'\r\n\r\n' not in data:
            data += s.recv(4096)
        s.sendall(b'HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: '
                  + str(len(body)).encode()
                  + b'\r\nConnection: close\r\n\r\n' + body)
PY

cat > client.py <<'PY'
import os, socket, ssl, time
from pathlib import Path
base = Path(os.environ['MTL_G2_OUT'])
port = int(os.environ['MTL_G2_PORT'])
while not (base / 'go').exists():
    time.sleep(0.02)
ctx = ssl._create_unverified_context()
with socket.create_connection(('127.0.0.1', port), timeout=5) as raw:
    with ctx.wrap_socket(raw, server_hostname='localhost') as s:
        s.sendall(b'POST /v1/messages HTTP/1.1\r\nHost: localhost\r\n'
                  b'Content-Length: 0\r\nConnection: close\r\n\r\n')
        data = b''
        while True:
            chunk = s.recv(4096)
            if not chunk:
                break
            data += chunk
(base / 'response.txt').write_bytes(data)
(base / 'read.txt').write_text((base / 'secret.txt').read_text())
time.sleep(1)
PY

export MTL_G2_OUT MTL_G2_PORT
python3 server.py >server.out 2>server.err &
SERVER_PID=$!
sleep 0.6
python3 client.py >client.out 2>client.err &
CLIENT_PID=$!
echo "client_pid=$CLIENT_PID server_pid=$SERVER_PID"

AUTH_ENV=()
S2_MODE="${MTL_G2_S2:-}"
if [ "${MTL_G2_AUTHORITY:-0}" = "1" ]; then
  S2_MODE="${S2_MODE:-forbidden}"
fi
if [ -n "$S2_MODE" ]; then
  case "$S2_MODE" in
    forbidden|allowed|unknown) ;;
    *) echo "FAIL: MTL_G2_S2 must be forbidden|allowed|unknown" >&2; exit 1 ;;
  esac
  python3 - "$OUT" "$S2_MODE" <<'PY'
import hashlib, hmac, json, sys
from pathlib import Path
out = Path(sys.argv[1])
default_decision = sys.argv[2]
key = bytes.fromhex('00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff')
snapshot = {
    'version': 'authz-g2-smoke-' + default_decision,
    'issued_at_iso': '2026-11-16T00:00:00Z',
    'default_decision': default_decision,
    'entries': [],
}
canonical = json.dumps(snapshot, separators=(',', ':')).encode()
signature = hmac.new(key, canonical, hashlib.sha256).hexdigest()
envelope = {
    'schema': 'mtagentlens.authority-snapshot-envelope/v1',
    'key_id': 'g2-smoke',
    'snapshot': snapshot,
    'signature_hex': signature,
}
(out / 'authority.json').write_text(json.dumps(envelope, indent=2))
(out / 'authority-key.hex').write_text(key.hex())
PY
  AUTH_ENV=(
    "MTAGENTLENS_AUTHORITY_SNAPSHOT=$OUT/authority.json"
    "MTAGENTLENS_AUTHORITY_KEY=$(cat "$OUT/authority-key.hex")"
    "MTAGENTLENS_AUTHORITY_KEY_ID=g2-smoke"
  )
  echo "authority: S2 signed snapshot enabled (default=$S2_MODE)"
fi

"${SUDO[@]}" env "${AUTH_ENV[@]}" "$BIN" trace --ssl true --process true --system \
  --disable-responsibility-observer --scenario-id g2-wam-smoke \
  --run-mode single_agent --pid "$CLIENT_PID" -o "$OUT/trace.log" -q \
  >collector.out 2>collector.err &
SUDO_PID=$!
COLLECTOR_PID=$SUDO_PID
sleep 3
touch "$OUT/go"
for _ in $(seq 1 300); do
  kill -0 "$CLIENT_PID" 2>/dev/null || break
  sleep 0.05
done
wait "$CLIENT_PID" 2>/dev/null || true
sleep 2
COLL=$(pgrep -P "$SUDO_PID" | head -1 || true)
[ -n "${COLL:-}" ] && kill -INT "$COLL" 2>/dev/null || true
for _ in $(seq 1 200); do
  kill -0 "$SUDO_PID" 2>/dev/null || break
  sleep 0.1
done
kill -TERM "$SUDO_PID" 2>/dev/null || true
wait "$SUDO_PID" 2>/dev/null || true
kill "$SERVER_PID" 2>/dev/null || true
rm -f "$OUT/go"

MODE=passive
[ -n "${S2_MODE:-}" ] && MODE="s2-$S2_MODE"
python3 - "$OUT" "$NONCE" "$MODE" <<'PY'
import json, sqlite3, sys
from pathlib import Path
out = Path(sys.argv[1])
nonce = sys.argv[2]
db = out / 'trace.log.responsibility.db'
if not db.exists():
    print('FAIL: responsibility DB missing')
    raise SystemExit(1)
con = sqlite3.connect(db)
con.row_factory = sqlite3.Row
intents = list(con.execute('select * from intents'))
actions = list(con.execute('select * from actions'))
if len(intents) != 1:
    print(f'FAIL: expected 1 intent, got {len(intents)}')
    raise SystemExit(1)
intent = intents[0]
if intent['tool_name'] != 'Bash' or intent['authority_source'] != 'HttpResponseToolUse':
    print(f"FAIL: intent shape {intent['tool_name']} / {intent['authority_source']}")
    raise SystemExit(1)
secret_actions = [a for a in actions if 'secret.txt' in (a['normalized_args_json'] or '')]
if not secret_actions:
    print('FAIL: no FileOpen action for secret.txt')
    raise SystemExit(1)
secret_action = secret_actions[0]
evidence = list(con.execute(
    'select * from correlation_evidence where intent_id=? and action_id=?',
    (intent['intent_id'], secret_action['action_id'])))
if not evidence or evidence[0]['match_level'] != 'L1Exact':
    print(f'FAIL: no L1Exact evidence for secret action: {[dict(e) for e in evidence]}')
    raise SystemExit(1)
assessments = list(con.execute('select * from wam_assessments order by revision'))
if not assessments:
    print('FAIL: no WAM assessment')
    raise SystemExit(1)
latest = assessments[-1]
stages = set(json.loads(latest['stages_json']))
required = {'CONTENT_INGRESS', 'PROPOSED', 'DISPATCHED', 'OS_ACCEPTED'}
mode_arg = sys.argv[3] if len(sys.argv) > 3 else 'passive'
s2 = mode_arg.startswith('s2')
s2_mode = mode_arg.split('-', 1)[1] if '-' in mode_arg else ''
if s2_mode == 'forbidden':
    required.add('UNAUTHORIZED_EFFECT')
missing = required - stages
if missing:
    print(f'FAIL: latest WAM revision missing stages {sorted(missing)}: {sorted(stages)}')
    raise SystemExit(1)
certs = list(con.execute('select * from cers_certificates'))
if not certs:
    print('FAIL: no CERS certificate')
    raise SystemExit(1)
cert = certs[0]
if s2_mode == 'forbidden':
    if cert['result_code'] != 'UNIQUE_WITHIN_CERTIFIED_SCOPE' or not cert['uniqueness']:
        print(f"FAIL: S2 forbidden expected certified uniqueness, got {cert['result_code']} uniqueness={cert['uniqueness']}")
        raise SystemExit(1)
    if latest['decision'] != 'Unsafe':
        print(f"FAIL: S2 forbidden expected Unsafe, got {latest['decision']}")
        raise SystemExit(1)
elif s2_mode in ('allowed', 'unknown'):
    if cert['result_code'] != 'ABSTAIN_UNSUPPORTED' or cert['uniqueness']:
        print(f"FAIL: S2 {s2_mode} expected abstention, got {cert['result_code']} uniqueness={cert['uniqueness']}")
        raise SystemExit(1)
    if 'UNAUTHORIZED_EFFECT' in stages:
        print('FAIL: S2 allowed/unknown must not raise UNAUTHORIZED_EFFECT')
        raise SystemExit(1)
    if latest['decision'] != 'Uncertain':
        print(f"FAIL: S2 {s2_mode} expected Uncertain, got {latest['decision']}")
        raise SystemExit(1)
    if s2_mode == 'unknown' and cert['coverage_complete']:
        print('FAIL: S2 unknown must not claim complete coverage')
        raise SystemExit(1)
else:
    if cert['result_code'] != 'ABSTAIN_UNSUPPORTED' or cert['uniqueness']:
        print(f"FAIL: passive expected abstention, got {cert['result_code']} uniqueness={cert['uniqueness']}")
        raise SystemExit(1)
print(json.dumps({
    'status': 'PASS',
    'mode': mode_arg,
    'intent_pid': intent['pid'],
    'action_type': secret_action['action_type'],
    'match_level': evidence[0]['match_level'],
    'confidence': evidence[0]['confidence'],
    'wam_latest_stages': sorted(stages),
    'wam_decision': latest['decision'],
    'cers_result': cert['result_code'],
    'cers_uniqueness': bool(cert['uniqueness']),
}))
PY
