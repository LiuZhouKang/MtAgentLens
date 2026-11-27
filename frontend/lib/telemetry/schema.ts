/**
 * Strict parsers for the Phase 1 telemetry read model.
 *
 * The backend serves `mtagentlens.sessions/v1` (session list) and
 * `mtagentlens.telemetry/v1` (trajectory/stats/inspector) plus
 * `mtagentlens.status/v1`. Nothing here invents values: a missing nullable
 * field stays `null` (rendered as `—`), `0` is preserved as a measured zero,
 * and a wrong type throws `TelemetrySchemaError` instead of silently
 * degrading. This module is pure and runs in the node/browser test envs.
 */

export const STATUS_SCHEMA = 'mtagentlens.status/v1';
export const SESSIONS_SCHEMA = 'mtagentlens.sessions/v1';
export const TELEMETRY_SCHEMA = 'mtagentlens.telemetry/v1';
export const SPANS_SCHEMA = 'mtagentlens.spans/v1';
/** Additive cross-run index (P0 API, frozen in telemetry-api-v1 §9.5). */
export const GLOBAL_SESSIONS_SCHEMA = 'mtagentlens.sessions-index/v1';
/** Pre-freeze spelling tolerated during rollout. */
export const LEGACY_GLOBAL_SESSIONS_SCHEMA = 'mtagentlens.sessions.index/v1';

/**
 * Browser-side bearer token storage. The collector requires
 * `MTAGENTLENS_AUTH_TOKEN` for non-loopback binds (ADR-0023 §4); the token
 * lives in sessionStorage only — never in the URL, never logged.
 */
export const AUTH_TOKEN_STORAGE_KEY = 'mtlens.auth_token';

const FETCH_TIMEOUT_MS = 8_000;

export type AgentRef = {
  id: string;
  name: string;
  /** Local derivation basis (`ownexec`, `ancestorexec`, `run`, …). Never authentication. */
  basis: string;
};

export type TrajectoryKind =
  'effect' | 'request' | 'tool_proposed' | 'tool_dispatched' | 'reasoning' | 'error';

export const TRAJECTORY_KINDS: readonly TrajectoryKind[] = [
  'request',
  'tool_proposed',
  'tool_dispatched',
  'reasoning',
  'effect',
  'error',
];

export const TRAJECTORY_KIND_LABELS: Record<TrajectoryKind, string> = {
  request: '请求',
  tool_proposed: '工具提议',
  tool_dispatched: '工具派发',
  reasoning: '推理',
  effect: '效果',
  error: '错误',
};

export const SESSION_VIEWS = ['overview', 'trajectory', 'trace', 'stats', 'inspector'] as const;
export type SessionView = (typeof SESSION_VIEWS)[number];

export const SESSION_VIEW_LABELS: Record<SessionView, string> = {
  overview: '总览',
  trajectory: '轨迹',
  trace: 'Trace',
  stats: '统计',
  inspector: '检查器',
};

/** List-price cost estimate fields (telemetry-api-v1, P4). All nullable: a value
 * exists only when the model, usage and price book witness it. Never billed. */
export type CostEstimateFields = {
  cost_micros: number | null;
  cost_currency: string | null;
  cost_kind: string | null;
  cost_price_version: string | null;
};

export type SessionSummary = {
  session_id: string;
  run_id: string;
  derivation: string;
  profile: string;
  agent: AgentRef | null;
  started_at_ns: number | null;
  ended_at_ns: number | null;
  status: string;
  requests: number;
  input_tokens: number | null;
  output_tokens: number | null;
  cache_read_tokens: number | null;
  cache_write_tokens: number | null;
  model: string | null;
  tool_calls: number;
  errors: number;
  processes: number;
  files: number;
  network: number;
  // telemetry-api-v1 (all nullable: a value is only present when measured).
  root_pid: number | null;
  root_start_ns: number | null;
  wall_ms: number | null;
  llm_ms: number | null;
  tool_sum_ms: number | null;
  ttft_avg_ms: number | null;
  ttft_requests: number | null;
  pairing: string | null;
  spans: number | null;
  /** Memory span counts and witnessed reasoning bytes (paths never exported). */
  memory_reads?: number | null;
  memory_writes?: number | null;
  memory_targets?: number | null;
  reasoning_chars?: number | null;
  reasoning_requests?: number | null;
  reasoning_tokens?: number | null;
} & CostEstimateFields;

export type TrajectoryRow = {
  row_id: string;
  kind: TrajectoryKind;
  timestamp_ns: number;
  status: string;
  title: string;
  detail: string | null;
  model: string | null;
  input_tokens: number | null;
  output_tokens: number | null;
  tool_name: string | null;
  agent: AgentRef | null;
  span_id: string;
  // telemetry-api-v1 (nullable: pairing witnesses decide whether they exist).
  end_timestamp_ns: number | null;
  duration_ms: number | null;
  ttft_ms: number | null;
  parent_span_id: string | null;
  pairing: string | null;
  tool_call_id: string | null;
  provenance: string | null;
} & CostEstimateFields;

export type SessionStats = {
  requests: number;
  llm_ms: number | null;
  tool_sum_ms: number | null;
  tool_union_ms: number | null;
  ttft_sum_ms: number | null;
  ttft_requests: number;
  decode_ms: number | null;
  decode_tokens: number | null;
  input_tokens: number | null;
  output_tokens: number | null;
  cache_read_tokens: number | null;
  cache_write_tokens: number | null;
  prompt_total_tokens: number | null;
  cache_hit_rate: number | null;
  wall_ms: number | null;
  derivation: string;
  model: string | null;
  // telemetry-api-v1 request pairing counts (null when the backend has not
  // projected them yet — never coerced to 0).
  paired_requests: number | null;
  ambiguous_requests: number | null;
  unpaired_requests: number | null;
  /** Denominator for the list-price estimate: requests that had a price. */
  cost_priced_requests: number;
} & CostEstimateFields;

export type SpanKind = 'INTERNAL' | 'SERVER' | 'CLIENT' | 'PRODUCER' | 'CONSUMER';
export type SpanStatusCode = 'UNSET' | 'OK' | 'ERROR';

export const SPAN_KINDS: readonly SpanKind[] = [
  'INTERNAL',
  'SERVER',
  'CLIENT',
  'PRODUCER',
  'CONSUMER',
];

export const SPAN_STATUS_CODES: readonly SpanStatusCode[] = ['UNSET', 'OK', 'ERROR'];

/** OTLP/JSON AnyValue subset used by the frozen telemetry contract. */
export type SpanAttributeValue = {
  stringValue?: string;
  intValue?: string;
  doubleValue?: number;
  boolValue?: boolean;
  /** OTLP AnyValue array (e.g. gen_ai.response.finish_reasons). */
  arrayValue?: { values: SpanAttributeValue[] };
};

export type SpanAttribute = { key: string; value: SpanAttributeValue };

export type SpanEvent = {
  name: string;
  time_ns: number;
  attributes: SpanAttribute[];
};

export type Span = {
  trace_id: string;
  span_id: string;
  parent_span_id: string | null;
  name: string;
  kind: SpanKind;
  /** Internal canonical taxonomy; not an OpenInference export claim. */
  semantic_kind?: string | null;
  start_time_ns: number;
  end_time_ns: number | null;
  duration_ms: number | null;
  status: { code: SpanStatusCode; message: string | null };
  attributes: SpanAttribute[];
  events: SpanEvent[];
  mtl_observation_id: string | null;
  open: boolean;
};

/**
 * Display lanes for the Flight Deck waterfall. A lane is presentation derived
 * from contract fields (`mtl.kind`, `mtl.effect.kind`, `gen_ai.operation.name`)
 * plus the span name; it never invents a semantic stage. Unknown spans stay
 * `unknown` instead of being forced into a lane.
 */
export type SpanLane =
  | 'agent'
  | 'request'
  | 'tool_proposed'
  | 'tool_dispatched'
  | 'process'
  | 'file'
  | 'memory'
  | 'network'
  | 'effect'
  | 'reasoning'
  | 'error'
  | 'unknown';

export const SPAN_LANE_LABELS: Record<SpanLane, string> = {
  agent: 'Agent',
  request: '请求',
  tool_proposed: '工具提议',
  tool_dispatched: '工具派发',
  process: '进程',
  file: '文件',
  memory: '记忆',
  network: '网络',
  effect: '效果',
  reasoning: '推理',
  error: '错误',
  unknown: '未知',
};

export type SpansResponse = {
  run_id: string;
  session_id: string;
  diagnostics: Diagnostics;
  data: { trace_id: string; spans: Span[] };
  /** Keyset pagination (telemetry-api-v1 §9.2): pass next_cursor back verbatim. */
  next_cursor: string | null;
  exhausted: boolean | null;
};

export type InspectorRow = {
  seq: number;
  kind: string;
  timestamp_ns: number;
  pid: number | null;
  comm: string | null;
  summary: string;
  raw: unknown;
};

export type Diagnostics = {
  truncated: boolean;
  window_start_ns: number | null;
  window_end_ns: number | null;
  unknown_fields: string[];
  synthetic_ids: boolean;
  source: string;
  drops: number;
  line_errors: number;
  pairing: string;
  // telemetry-api-v1: null means the projection has not emitted the counter
  // yet; 0 means a measured zero.
  requests_total: number | null;
  requests_paired: number | null;
  requests_ambiguous: number | null;
  requests_unpaired: number | null;
  tools_proposed: number | null;
  tools_dispatched: number | null;
  tools_paired: number | null;
  ttft_requests: number | null;
  unattributed_effects: number | null;
  open_spans: number | null;
  /** True when the per-session span cap (default 5 000, ADR-0023) elided rows. */
  spans_truncated: boolean | null;
  /** P0 runtime: projection still warming (cold run), data may be incomplete. */
  warming: boolean | null;
  /** P0 runtime: tail-window truncation (oldest events evicted). */
  window_truncated: boolean | null;
};

// ── cross-run workspace (P0 API) ────────────────────────────────────────────

export type RunArtifactAvailability = {
  events: boolean;
  database: boolean;
  alerts: boolean;
  correlation_evidence: boolean;
  evaluation: boolean;
};

/**
 * Schema-v3 run verdict served by `/api/runs` (and `/api/runs/active`).
 *
 * The backend has always served an object here; the frontend parser used to
 * accept only a string, so the whole `/api/runs` index failed for any run with
 * a recorded verdict (breaking `/sessions` and `/research/g4`). Keep the legacy
 * string form accepted so old fixtures/exports stay readable.
 */
export type RunVerdict = {
  decision: string;
  severity: string | null;
  authority: string | null;
  alert_id: string | null;
  triage_tier?: string;
  boundary_crossings?: number;
  /** Deterministic decision inputs (bounded by the backend). */
  provenance?: string[];
};

export type RunIndexEntry = {
  run_id: string;
  state: string;
  run_status: string;
  started_at_ns: number | null;
  scenario_ids: string[];
  artifact_availability: RunArtifactAvailability;
  final_verdict: RunVerdict | null;
};

/**
 * One row of `GET /api/sessions` (telemetry-api-v1 §9.5). The index is a
 * bounded subset of the session summary — it deliberately omits derivation,
 * profile, cache, errors and effect counts, so those stay `—` until the full
 * session detail (`/api/runs/:run/sessions/:id`) is fetched. Never fabricate
 * the missing counters as 0.
 */
export type SessionIndexRow = {
  run_id: string;
  session_id: string;
  agent: AgentRef | null;
  model: string | null;
  status: string;
  requests: number;
  input_tokens: number | null;
  output_tokens: number | null;
  wall_ms: number | null;
  pairing: string;
  spans: number;
  /** Memory span counts (paths never leave the backend). */
  memory_reads?: number;
  memory_writes?: number;
  memory_targets?: number;
  reasoning_chars?: number;
  started_at_ns: number | null;
};

export type GlobalSessionsPage = {
  rows: SessionIndexRow[];
  next_cursor: string | null;
  exhausted: boolean | null;
  diagnostics: Diagnostics | null;
};

export type SessionDetailResponse = {
  run_id: string;
  session_id: string;
  diagnostics: Diagnostics;
  data: SessionSummary;
};

export type SessionsResponse = {
  run_id: string;
  diagnostics: Diagnostics;
  data: SessionSummary[];
};

export type TrajectoryResponse = {
  run_id: string;
  session_id: string;
  diagnostics: Diagnostics;
  data: TrajectoryRow[];
  next_cursor: string | null;
  exhausted: boolean | null;
};

export type StatsResponse = {
  run_id: string;
  session_id: string;
  diagnostics: Diagnostics;
  data: SessionStats;
};

export type InspectorResponse = {
  run_id: string;
  session_id: string;
  diagnostics: Diagnostics;
  data: InspectorRow[];
  next_cursor: string | null;
  exhausted: boolean | null;
};

export type StatusCapability = { id: string; status: string };

export type StatusSnapshot = {
  schema: string;
  runtime: { health: string };
  capture: {
    protocols: string[];
    tls: StatusCapability[];
    stdio: { status: string };
  };
  artifacts: { events: boolean; source: string };
  activity: {
    sessions: number;
    requests: number;
    files: number;
    network: number;
    processes: number;
    truncated: boolean;
  };
};

export class TelemetrySchemaError extends Error {
  readonly path: string;

  constructor(path: string, message: string) {
    super(`${path}: ${message}`);
    this.name = 'TelemetrySchemaError';
    this.path = path;
  }
}

export class TelemetryFetchError extends Error {
  readonly status: number;

  constructor(message: string, status: number) {
    super(message);
    this.name = 'TelemetryFetchError';
    this.status = status;
  }
}

/**
 * 503 `{error:"warming", warming:true}` from a cold TelemetryRuntime. This is a
 * transient loading state (Retry-After), not "0 sessions" and not a hard error.
 */
export class TelemetryWarmingError extends TelemetryFetchError {
  constructor(message: string, status: number) {
    super(message, status);
    this.name = 'TelemetryWarmingError';
  }
}

export function isWarmingError(value: unknown): value is TelemetryWarmingError {
  return (
    value instanceof TelemetryWarmingError ||
    (value != null && (value as Error).name === 'TelemetryWarmingError')
  );
}

/** 401/403 from the collector: the UI must ask for a token, not show zeros. */
export class TelemetryAuthError extends TelemetryFetchError {
  constructor(message: string, status: number) {
    super(message, status);
    this.name = 'TelemetryAuthError';
  }
}

/** Bearer token kept by the browser (sessionStorage), never in the URL. */
export function getAuthToken(): string | null {
  if (typeof window === 'undefined') return null;
  try {
    const token = window.sessionStorage.getItem(AUTH_TOKEN_STORAGE_KEY);
    return token && token.length > 0 ? token : null;
  } catch {
    return null;
  }
}

export function setAuthToken(token: string | null): void {
  if (typeof window === 'undefined') return;
  try {
    if (token && token.length > 0) {
      window.sessionStorage.setItem(AUTH_TOKEN_STORAGE_KEY, token);
    } else {
      window.sessionStorage.removeItem(AUTH_TOKEN_STORAGE_KEY);
    }
  } catch {
    // Storage can be unavailable (privacy mode); the request then 401s again
    // and the gate re-appears — no silent fallback.
  }
}

function authHeaders(): Record<string, string> {
  const token = getAuthToken();
  return token ? { Authorization: `Bearer ${token}` } : {};
}

// ── primitive guards ─────────────────────────────────────────────────────────

type JsonObject = Record<string, unknown>;

function isRecord(value: unknown): value is JsonObject {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function recordAt(value: unknown, path: string): JsonObject {
  if (!isRecord(value)) throw new TelemetrySchemaError(path, 'expected object');
  return value;
}

function arrayAt(value: unknown, path: string): unknown[] {
  if (!Array.isArray(value)) throw new TelemetrySchemaError(path, 'expected array');
  return value;
}

function stringAt(value: unknown, path: string): string {
  if (typeof value !== 'string') throw new TelemetrySchemaError(path, 'expected string');
  return value;
}

function nonEmptyStringAt(value: unknown, path: string): string {
  const text = stringAt(value, path);
  if (text.length === 0) throw new TelemetrySchemaError(path, 'expected non-empty string');
  return text;
}

function numberAt(value: unknown, path: string): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) {
    throw new TelemetrySchemaError(path, 'expected finite number');
  }
  return value;
}

function countAt(value: unknown, path: string): number {
  const count = numberAt(value, path);
  if (!Number.isInteger(count) || count < 0) {
    throw new TelemetrySchemaError(path, 'expected non-negative integer');
  }
  return count;
}

function booleanAt(value: unknown, path: string): boolean {
  if (typeof value !== 'boolean') throw new TelemetrySchemaError(path, 'expected boolean');
  return value;
}

function nullableStringAt(value: unknown, path: string): string | null {
  if (value === null) return null;
  return stringAt(value, path);
}

function nullableNumberAt(value: unknown, path: string): number | null {
  if (value === null) return null;
  return numberAt(value, path);
}

/** `field?` contract semantics: absent and null both normalize to null. */
function optionalNumberAt(obj: JsonObject, key: string, path: string): number | null {
  if (!(key in obj) || obj[key] === null) return null;
  return numberAt(obj[key], `${path}.${key}`);
}

function optionalStringAt(obj: JsonObject, key: string, path: string): string | null {
  if (!(key in obj) || obj[key] === null) return null;
  return stringAt(obj[key], `${path}.${key}`);
}

function optionalBooleanAt(obj: JsonObject, key: string, path: string): boolean | null {
  if (!(key in obj) || obj[key] === null) return null;
  return booleanAt(obj[key], `${path}.${key}`);
}

function optionalCountAt(obj: JsonObject, key: string, path: string): number | null {
  if (!(key in obj) || obj[key] === null) return null;
  return countAt(obj[key], `${path}.${key}`);
}

/**
 * u64 transported as a JSON integer (or decimal string). Nanosecond epoch
 * values exceed `Number.MAX_SAFE_INTEGER`, so callers only use these for
 * display/timeline maths where millisecond precision is enough.
 */
function u64At(value: unknown, path: string): number {
  if (typeof value === 'string') {
    if (!/^\d+$/.test(value)) {
      throw new TelemetrySchemaError(path, 'expected unsigned integer');
    }
    return Number(value);
  }
  const parsed = numberAt(value, path);
  if (!Number.isInteger(parsed) || parsed < 0) {
    throw new TelemetrySchemaError(path, 'expected unsigned integer');
  }
  return parsed;
}

function optionalU64At(obj: JsonObject, key: string, path: string): number | null {
  if (!(key in obj) || obj[key] === null) return null;
  return u64At(obj[key], `${path}.${key}`);
}

function optionalCursorAt(obj: JsonObject, path: string): string | null {
  if (!('next_cursor' in obj) || obj.next_cursor === null) return null;
  return nonEmptyStringAt(obj.next_cursor, `${path}.next_cursor`);
}

function schemaAt(obj: JsonObject, expected: string, path: string): string {
  const schema = stringAt(obj.schema, `${path}.schema`);
  if (schema !== expected) {
    throw new TelemetrySchemaError(`${path}.schema`, `expected ${expected}, got ${schema}`);
  }
  return schema;
}

function agentAt(value: unknown, path: string): AgentRef | null {
  if (value === null) return null;
  const obj = recordAt(value, path);
  return {
    id: nonEmptyStringAt(obj.id, `${path}.id`),
    name: nonEmptyStringAt(obj.name, `${path}.name`),
    basis: nonEmptyStringAt(obj.basis, `${path}.basis`),
  };
}

function diagnosticsAt(value: unknown, path: string): Diagnostics {
  const obj = recordAt(value, path);
  return {
    truncated: booleanAt(obj.truncated, `${path}.truncated`),
    window_start_ns: nullableNumberAt(obj.window_start_ns, `${path}.window_start_ns`),
    window_end_ns: nullableNumberAt(obj.window_end_ns, `${path}.window_end_ns`),
    unknown_fields: arrayAt(obj.unknown_fields, `${path}.unknown_fields`).map((field, index) =>
      stringAt(field, `${path}.unknown_fields[${index}]`),
    ),
    synthetic_ids: booleanAt(obj.synthetic_ids, `${path}.synthetic_ids`),
    source: nonEmptyStringAt(obj.source, `${path}.source`),
    drops: countAt(obj.drops, `${path}.drops`),
    line_errors: countAt(obj.line_errors, `${path}.line_errors`),
    pairing: nonEmptyStringAt(obj.pairing, `${path}.pairing`),
    requests_total: optionalCountAt(obj, 'requests_total', path),
    requests_paired: optionalCountAt(obj, 'requests_paired', path),
    requests_ambiguous: optionalCountAt(obj, 'requests_ambiguous', path),
    requests_unpaired: optionalCountAt(obj, 'requests_unpaired', path),
    tools_proposed: optionalCountAt(obj, 'tools_proposed', path),
    tools_dispatched: optionalCountAt(obj, 'tools_dispatched', path),
    tools_paired: optionalCountAt(obj, 'tools_paired', path),
    ttft_requests: optionalCountAt(obj, 'ttft_requests', path),
    unattributed_effects: optionalCountAt(obj, 'unattributed_effects', path),
    open_spans: optionalCountAt(obj, 'open_spans', path),
    spans_truncated:
      'spans_truncated' in obj && obj.spans_truncated !== null
        ? booleanAt(obj.spans_truncated, `${path}.spans_truncated`)
        : null,
    warming: optionalBooleanAt(obj, 'warming', path),
    window_truncated: optionalBooleanAt(obj, 'window_truncated', path),
  };
}

function optionalBooleanField(obj: JsonObject, key: string, path: string): boolean {
  if (!(key in obj) || obj[key] === null) return false;
  return booleanAt(obj[key], `${path}.${key}`);
}

function optionalStringArray(obj: JsonObject, key: string, path: string): string[] {
  if (!(key in obj) || obj[key] === null) return [];
  return arrayAt(obj[key], `${path}.${key}`).map((entry, index) =>
    stringAt(entry, `${path}.${key}[${index}]`),
  );
}

/** Parse the schema-v3 verdict object, accepting the legacy plain-string form. */
function parseRunVerdict(value: unknown, path: string): RunVerdict | null {
  if (value === undefined || value === null) return null;
  if (typeof value === 'string') {
    return { decision: value, severity: null, authority: null, alert_id: null };
  }
  const obj = recordAt(value, path);
  const verdict: RunVerdict = {
    decision: nonEmptyStringAt(obj.decision, `${path}.decision`),
    severity: optionalStringAt(obj, 'severity', path),
    authority: optionalStringAt(obj, 'authority', path),
    alert_id: optionalStringAt(obj, 'alert_id', path),
  };
  const tier = optionalStringAt(obj, 'triage_tier', path);
  if (tier !== null) verdict.triage_tier = tier;
  const crossings = optionalNumberAt(obj, 'boundary_crossings', path);
  if (crossings !== null) verdict.boundary_crossings = crossings;
  return verdict;
}

function runIndexEntryAt(value: unknown, path: string): RunIndexEntry {
  const obj = recordAt(value, path);
  const availability = isRecord(obj.artifact_availability) ? obj.artifact_availability : {};
  return {
    run_id: nonEmptyStringAt(obj.run_id, `${path}.run_id`),
    state: stringAt(obj.state, `${path}.state`),
    run_status: stringAt(obj.run_status, `${path}.run_status`),
    started_at_ns: optionalNumberAt(obj, 'started_at_ns', path),
    scenario_ids: optionalStringArray(obj, 'scenario_ids', path),
    artifact_availability: {
      events: optionalBooleanField(availability, 'events', `${path}.artifact_availability`),
      database: optionalBooleanField(availability, 'database', `${path}.artifact_availability`),
      alerts: optionalBooleanField(availability, 'alerts', `${path}.artifact_availability`),
      correlation_evidence: optionalBooleanField(
        availability,
        'correlation_evidence',
        `${path}.artifact_availability`,
      ),
      evaluation: optionalBooleanField(availability, 'evaluation', `${path}.artifact_availability`),
    },
    final_verdict: parseRunVerdict(obj.final_verdict, `${path}.final_verdict`),
  };
}

export function parseRunsIndex(value: unknown): RunIndexEntry[] {
  // Current backend returns a bare array; accept an envelope too so the API can
  // add pagination without breaking the deck.
  const rows = Array.isArray(value)
    ? value
    : isRecord(value) && Array.isArray(value.data)
      ? value.data
      : (() => {
          throw new TelemetrySchemaError('runs', 'expected array or { data: [] }');
        })();
  return rows.map((entry, index) => runIndexEntryAt(entry, `runs[${index}]`));
}

export function parseActiveRun(value: unknown): RunIndexEntry | null {
  if (value === null) return null;
  if (isRecord(value) && 'data' in value) {
    return value.data === null ? null : runIndexEntryAt(value.data, 'active_run.data');
  }
  return runIndexEntryAt(value, 'active_run');
}

export function parseSessionIndexRow(value: unknown, path = 'session_index'): SessionIndexRow {
  const obj = recordAt(value, path);
  return {
    run_id: nonEmptyStringAt(obj.run_id, `${path}.run_id`),
    session_id: nonEmptyStringAt(obj.session_id, `${path}.session_id`),
    agent: agentAt(obj.agent, `${path}.agent`),
    model: nullableStringAt(obj.model, `${path}.model`),
    status: nonEmptyStringAt(obj.status, `${path}.status`),
    requests: countAt(obj.requests, `${path}.requests`),
    input_tokens: nullableNumberAt(obj.input_tokens, `${path}.input_tokens`),
    output_tokens: nullableNumberAt(obj.output_tokens, `${path}.output_tokens`),
    wall_ms: nullableNumberAt(obj.wall_ms, `${path}.wall_ms`),
    pairing: nonEmptyStringAt(obj.pairing, `${path}.pairing`),
    spans: countAt(obj.spans, `${path}.spans`),
    memory_reads: optionalNumberAt(obj, 'memory_reads', path) ?? 0,
    memory_writes: optionalNumberAt(obj, 'memory_writes', path) ?? 0,
    memory_targets: optionalNumberAt(obj, 'memory_targets', path) ?? 0,
    reasoning_chars: optionalNumberAt(obj, 'reasoning_chars', path) ?? 0,
    started_at_ns: nullableNumberAt(obj.started_at_ns, `${path}.started_at_ns`),
  };
}

export function parseGlobalSessions(value: unknown): GlobalSessionsPage {
  const envelope = isRecord(value) ? value : null;
  if (envelope != null && 'schema' in envelope) {
    const schema = stringAt(envelope.schema, 'global_sessions.schema');
    if (schema !== GLOBAL_SESSIONS_SCHEMA && schema !== LEGACY_GLOBAL_SESSIONS_SCHEMA) {
      throw new TelemetrySchemaError(
        'global_sessions.schema',
        `unexpected sessions index schema "${schema}"`,
      );
    }
  }
  const rows = Array.isArray(value)
    ? value
    : envelope && Array.isArray(envelope.data)
      ? envelope.data
      : (() => {
          throw new TelemetrySchemaError('global_sessions', 'expected array or { data: [] }');
        })();
  return {
    rows: rows.map((entry, index) => parseSessionIndexRow(entry, `global_sessions[${index}]`)),
    next_cursor: optionalCursorAt(envelope ?? {}, 'global_sessions'),
    exhausted: optionalBooleanAt(envelope ?? {}, 'exhausted', 'global_sessions'),
    diagnostics: envelope && isRecord(envelope.diagnostics)
      ? diagnosticsAt(envelope.diagnostics, 'global_sessions.diagnostics')
      : null,
  };
}

export function parseSessionDetailResponse(value: unknown): SessionDetailResponse {
  const obj = recordAt(value, 'session_detail');
  schemaAt(obj, TELEMETRY_SCHEMA, 'session_detail');
  return {
    run_id: nonEmptyStringAt(obj.run_id, 'session_detail.run_id'),
    session_id: nonEmptyStringAt(obj.session_id, 'session_detail.session_id'),
    diagnostics: diagnosticsAt(obj.diagnostics, 'session_detail.diagnostics'),
    data: parseSessionSummary(obj.data, 'session_detail.data'),
  };
}

function spanAttributeValueAt(value: unknown, path: string): SpanAttributeValue {
  const rawValue = recordAt(value, path);
  const parsed: SpanAttributeValue = {};
  const stringValue = optionalStringAt(rawValue, 'stringValue', path);
  if (stringValue !== null) parsed.stringValue = stringValue;
  const intValue = optionalStringAt(rawValue, 'intValue', path);
  if (intValue !== null) parsed.intValue = intValue;
  const doubleValue = optionalNumberAt(rawValue, 'doubleValue', path);
  if (doubleValue !== null) parsed.doubleValue = doubleValue;
  const boolValue = optionalBooleanAt(rawValue, 'boolValue', path);
  if (boolValue !== null) parsed.boolValue = boolValue;
  if ('arrayValue' in rawValue && rawValue.arrayValue !== null) {
    const array = recordAt(rawValue.arrayValue, `${path}.arrayValue`);
    parsed.arrayValue = {
      values: arrayAt(array.values, `${path}.arrayValue.values`).map((entry, index) =>
        spanAttributeValueAt(entry, `${path}.arrayValue.values[${index}]`),
      ),
    };
  }
  if (Object.keys(parsed).length === 0) {
    throw new TelemetrySchemaError(path, 'expected one OTLP AnyValue field');
  }
  return parsed;
}

function spanAttributeAt(value: unknown, path: string): SpanAttribute {
  const obj = recordAt(value, path);
  return {
    key: nonEmptyStringAt(obj.key, `${path}.key`),
    value: spanAttributeValueAt(obj.value, `${path}.value`),
  };
}

function spanAttributesAt(value: unknown, path: string): SpanAttribute[] {
  return arrayAt(value, path).map((entry, index) => spanAttributeAt(entry, `${path}[${index}]`));
}

export function parseSpan(value: unknown, path = 'span'): Span {
  const obj = recordAt(value, path);
  const kind = nonEmptyStringAt(obj.kind, `${path}.kind`);
  if (!(SPAN_KINDS as readonly string[]).includes(kind)) {
    throw new TelemetrySchemaError(`${path}.kind`, `unexpected span kind "${kind}"`);
  }
  const status = recordAt(obj.status, `${path}.status`);
  const code = nonEmptyStringAt(status.code, `${path}.status.code`);
  if (!(SPAN_STATUS_CODES as readonly string[]).includes(code)) {
    throw new TelemetrySchemaError(`${path}.status.code`, `unexpected span status "${code}"`);
  }
  const events = arrayAt(obj.events, `${path}.events`).map((entry, index) => {
    const eventPath = `${path}.events[${index}]`;
    const event = recordAt(entry, eventPath);
    return {
      name: nonEmptyStringAt(event.name, `${eventPath}.name`),
      time_ns: u64At(event.time_ns, `${eventPath}.time_ns`),
      attributes: spanAttributesAt(event.attributes, `${eventPath}.attributes`),
    };
  });
  return {
    trace_id: nonEmptyStringAt(obj.trace_id, `${path}.trace_id`),
    span_id: nonEmptyStringAt(obj.span_id, `${path}.span_id`),
    parent_span_id: nullableStringAt(obj.parent_span_id, `${path}.parent_span_id`),
    name: nonEmptyStringAt(obj.name, `${path}.name`),
    kind: kind as SpanKind,
    semantic_kind: optionalStringAt(obj, 'semantic_kind', path),
    start_time_ns: u64At(obj.start_time_ns, `${path}.start_time_ns`),
    end_time_ns: optionalU64At(obj, 'end_time_ns', path),
    duration_ms: optionalNumberAt(obj, 'duration_ms', path),
    status: {
      code: code as SpanStatusCode,
      message: nullableStringAt(status.message, `${path}.status.message`),
    },
    attributes: spanAttributesAt(obj.attributes, `${path}.attributes`),
    events,
    mtl_observation_id: optionalStringAt(obj, 'mtl_observation_id', path),
    open: booleanAt(obj.open, `${path}.open`),
  };
}

// ── domain parsers ───────────────────────────────────────────────────────────

function costFieldsAt(obj: Record<string, unknown>, path: string): CostEstimateFields {
  return {
    cost_micros: optionalNumberAt(obj, 'cost_micros', path),
    cost_currency: optionalStringAt(obj, 'cost_currency', path),
    cost_kind: optionalStringAt(obj, 'cost_kind', path),
    cost_price_version: optionalStringAt(obj, 'cost_price_version', path),
  };
}

export function parseSessionSummary(value: unknown, path = 'session'): SessionSummary {
  const obj = recordAt(value, path);
  return {
    session_id: nonEmptyStringAt(obj.session_id, `${path}.session_id`),
    run_id: nonEmptyStringAt(obj.run_id, `${path}.run_id`),
    derivation: nonEmptyStringAt(obj.derivation, `${path}.derivation`),
    profile: nonEmptyStringAt(obj.profile, `${path}.profile`),
    agent: agentAt(obj.agent, `${path}.agent`),
    started_at_ns: nullableNumberAt(obj.started_at_ns, `${path}.started_at_ns`),
    ended_at_ns: nullableNumberAt(obj.ended_at_ns, `${path}.ended_at_ns`),
    status: nonEmptyStringAt(obj.status, `${path}.status`),
    requests: countAt(obj.requests, `${path}.requests`),
    input_tokens: nullableNumberAt(obj.input_tokens, `${path}.input_tokens`),
    output_tokens: nullableNumberAt(obj.output_tokens, `${path}.output_tokens`),
    cache_read_tokens: nullableNumberAt(obj.cache_read_tokens, `${path}.cache_read_tokens`),
    cache_write_tokens: nullableNumberAt(obj.cache_write_tokens, `${path}.cache_write_tokens`),
    model: nullableStringAt(obj.model, `${path}.model`),
    tool_calls: countAt(obj.tool_calls, `${path}.tool_calls`),
    errors: countAt(obj.errors, `${path}.errors`),
    processes: countAt(obj.processes, `${path}.processes`),
    files: countAt(obj.files, `${path}.files`),
    network: countAt(obj.network, `${path}.network`),
    root_pid: optionalCountAt(obj, 'root_pid', path),
    root_start_ns: optionalU64At(obj, 'root_start_ns', path),
    wall_ms: optionalNumberAt(obj, 'wall_ms', path),
    llm_ms: optionalNumberAt(obj, 'llm_ms', path),
    tool_sum_ms: optionalNumberAt(obj, 'tool_sum_ms', path),
    ttft_avg_ms: optionalNumberAt(obj, 'ttft_avg_ms', path),
    ttft_requests: optionalCountAt(obj, 'ttft_requests', path),
    pairing: optionalStringAt(obj, 'pairing', path),
    spans: optionalCountAt(obj, 'spans', path),
    memory_reads: optionalCountAt(obj, 'memory_reads', path),
    memory_writes: optionalCountAt(obj, 'memory_writes', path),
    memory_targets: optionalCountAt(obj, 'memory_targets', path),
    reasoning_chars: optionalCountAt(obj, 'reasoning_chars', path),
    reasoning_requests: optionalCountAt(obj, 'reasoning_requests', path),
    reasoning_tokens: optionalCountAt(obj, 'reasoning_tokens', path),
    ...costFieldsAt(obj, path),
  };
}

export function parseTrajectoryRow(value: unknown, path = 'trajectory'): TrajectoryRow {
  const obj = recordAt(value, path);
  const kind = nonEmptyStringAt(obj.kind, `${path}.kind`);
  if (!(TRAJECTORY_KINDS as readonly string[]).includes(kind)) {
    throw new TelemetrySchemaError(`${path}.kind`, `unexpected trajectory kind "${kind}"`);
  }
  return {
    row_id: nonEmptyStringAt(obj.row_id, `${path}.row_id`),
    kind: kind as TrajectoryKind,
    timestamp_ns: numberAt(obj.timestamp_ns, `${path}.timestamp_ns`),
    status: nonEmptyStringAt(obj.status, `${path}.status`),
    title: nonEmptyStringAt(obj.title, `${path}.title`),
    detail: nullableStringAt(obj.detail, `${path}.detail`),
    model: nullableStringAt(obj.model, `${path}.model`),
    input_tokens: nullableNumberAt(obj.input_tokens, `${path}.input_tokens`),
    output_tokens: nullableNumberAt(obj.output_tokens, `${path}.output_tokens`),
    tool_name: nullableStringAt(obj.tool_name, `${path}.tool_name`),
    agent: agentAt(obj.agent, `${path}.agent`),
    span_id: nonEmptyStringAt(obj.span_id, `${path}.span_id`),
    end_timestamp_ns: optionalU64At(obj, 'end_timestamp_ns', path),
    duration_ms: optionalNumberAt(obj, 'duration_ms', path),
    ttft_ms: optionalNumberAt(obj, 'ttft_ms', path),
    parent_span_id: optionalStringAt(obj, 'parent_span_id', path),
    pairing: optionalStringAt(obj, 'pairing', path),
    tool_call_id: optionalStringAt(obj, 'tool_call_id', path),
    provenance: optionalStringAt(obj, 'provenance', path),
    ...costFieldsAt(obj, path),
  };
}

export function parseSessionStats(value: unknown, path = 'stats'): SessionStats {
  const obj = recordAt(value, path);
  return {
    requests: countAt(obj.requests, `${path}.requests`),
    llm_ms: optionalNumberAt(obj, 'llm_ms', path),
    tool_sum_ms: optionalNumberAt(obj, 'tool_sum_ms', path),
    tool_union_ms: optionalNumberAt(obj, 'tool_union_ms', path),
    ttft_sum_ms: optionalNumberAt(obj, 'ttft_sum_ms', path),
    ttft_requests: countAt(obj.ttft_requests, `${path}.ttft_requests`),
    decode_ms: optionalNumberAt(obj, 'decode_ms', path),
    decode_tokens: optionalNumberAt(obj, 'decode_tokens', path),
    input_tokens: optionalNumberAt(obj, 'input_tokens', path),
    output_tokens: optionalNumberAt(obj, 'output_tokens', path),
    cache_read_tokens: optionalNumberAt(obj, 'cache_read_tokens', path),
    cache_write_tokens: optionalNumberAt(obj, 'cache_write_tokens', path),
    prompt_total_tokens: optionalNumberAt(obj, 'prompt_total_tokens', path),
    cache_hit_rate: optionalNumberAt(obj, 'cache_hit_rate', path),
    wall_ms: optionalNumberAt(obj, 'wall_ms', path),
    derivation: nonEmptyStringAt(obj.derivation, `${path}.derivation`),
    model: optionalStringAt(obj, 'model', path),
    paired_requests: optionalCountAt(obj, 'paired_requests', path),
    ambiguous_requests: optionalCountAt(obj, 'ambiguous_requests', path),
    unpaired_requests: optionalCountAt(obj, 'unpaired_requests', path),
    cost_priced_requests: optionalCountAt(obj, 'cost_priced_requests', path) ?? 0,
    ...costFieldsAt(obj, path),
  };
}

export function parseInspectorRow(value: unknown, path = 'inspector'): InspectorRow {
  const obj = recordAt(value, path);
  if (!('raw' in obj)) throw new TelemetrySchemaError(`${path}.raw`, 'missing required field');
  return {
    seq: countAt(obj.seq, `${path}.seq`),
    kind: nonEmptyStringAt(obj.kind, `${path}.kind`),
    timestamp_ns: numberAt(obj.timestamp_ns, `${path}.timestamp_ns`),
    pid: obj.pid === undefined ? null : nullableNumberAt(obj.pid, `${path}.pid`),
    comm: obj.comm === undefined ? null : nullableStringAt(obj.comm, `${path}.comm`),
    summary: stringAt(obj.summary, `${path}.summary`),
    raw: obj.raw,
  };
}

export function parseSessionsResponse(value: unknown): SessionsResponse {
  const obj = recordAt(value, 'sessions');
  schemaAt(obj, SESSIONS_SCHEMA, 'sessions');
  return {
    run_id: nonEmptyStringAt(obj.run_id, 'sessions.run_id'),
    diagnostics: diagnosticsAt(obj.diagnostics, 'sessions.diagnostics'),
    data: arrayAt(obj.data, 'sessions.data').map((row, index) =>
      parseSessionSummary(row, `sessions.data[${index}]`),
    ),
  };
}

export function parseTrajectoryResponse(value: unknown): TrajectoryResponse {
  const obj = recordAt(value, 'trajectory');
  schemaAt(obj, TELEMETRY_SCHEMA, 'trajectory');
  return {
    run_id: nonEmptyStringAt(obj.run_id, 'trajectory.run_id'),
    session_id: nonEmptyStringAt(obj.session_id, 'trajectory.session_id'),
    diagnostics: diagnosticsAt(obj.diagnostics, 'trajectory.diagnostics'),
    data: arrayAt(obj.data, 'trajectory.data').map((row, index) =>
      parseTrajectoryRow(row, `trajectory.data[${index}]`),
    ),
    next_cursor: optionalCursorAt(obj, 'trajectory'),
    exhausted: optionalBooleanAt(obj, 'exhausted', 'trajectory'),
  };
}

export function parseStatsResponse(value: unknown): StatsResponse {
  const obj = recordAt(value, 'stats');
  schemaAt(obj, TELEMETRY_SCHEMA, 'stats');
  return {
    run_id: nonEmptyStringAt(obj.run_id, 'stats.run_id'),
    session_id: nonEmptyStringAt(obj.session_id, 'stats.session_id'),
    diagnostics: diagnosticsAt(obj.diagnostics, 'stats.diagnostics'),
    data: parseSessionStats(obj.data, 'stats.data'),
  };
}

export function parseInspectorResponse(value: unknown): InspectorResponse {
  const obj = recordAt(value, 'inspector');
  schemaAt(obj, TELEMETRY_SCHEMA, 'inspector');
  return {
    run_id: nonEmptyStringAt(obj.run_id, 'inspector.run_id'),
    session_id: nonEmptyStringAt(obj.session_id, 'inspector.session_id'),
    diagnostics: diagnosticsAt(obj.diagnostics, 'inspector.diagnostics'),
    data: arrayAt(obj.data, 'inspector.data').map((row, index) =>
      parseInspectorRow(row, `inspector.data[${index}]`),
    ),
    next_cursor: optionalCursorAt(obj, 'inspector'),
    exhausted: optionalBooleanAt(obj, 'exhausted', 'inspector'),
  };
}

export function parseSpansResponse(value: unknown): SpansResponse {
  const obj = recordAt(value, 'spans');
  schemaAt(obj, SPANS_SCHEMA, 'spans');
  const data = recordAt(obj.data, 'spans.data');
  return {
    run_id: nonEmptyStringAt(obj.run_id, 'spans.run_id'),
    session_id: nonEmptyStringAt(obj.session_id, 'spans.session_id'),
    diagnostics: diagnosticsAt(obj.diagnostics, 'spans.diagnostics'),
    data: {
      trace_id: nonEmptyStringAt(data.trace_id, 'spans.data.trace_id'),
      spans: arrayAt(data.spans, 'spans.data.spans').map((span, index) =>
        parseSpan(span, `spans.data.spans[${index}]`),
      ),
    },
    next_cursor: optionalCursorAt(obj, 'spans'),
    exhausted: optionalBooleanAt(obj, 'exhausted', 'spans'),
  };
}

export function parseStatusResponse(value: unknown): StatusSnapshot {
  const obj = recordAt(value, 'status');
  schemaAt(obj, STATUS_SCHEMA, 'status');
  const runtime = recordAt(obj.runtime, 'status.runtime');
  const capture = recordAt(obj.capture, 'status.capture');
  const stdio = recordAt(capture.stdio, 'status.capture.stdio');
  const artifacts = recordAt(obj.artifacts, 'status.artifacts');
  const activity = recordAt(obj.activity, 'status.activity');
  return {
    schema: STATUS_SCHEMA,
    runtime: { health: nonEmptyStringAt(runtime.health, 'status.runtime.health') },
    capture: {
      protocols: arrayAt(capture.protocols, 'status.capture.protocols').map((protocol, index) =>
        nonEmptyStringAt(protocol, `status.capture.protocols[${index}]`),
      ),
      tls: arrayAt(capture.tls, 'status.capture.tls').map((item, index) => {
        const entry = recordAt(item, `status.capture.tls[${index}]`);
        return {
          id: nonEmptyStringAt(entry.id, `status.capture.tls[${index}].id`),
          status: nonEmptyStringAt(entry.status, `status.capture.tls[${index}].status`),
        };
      }),
      stdio: { status: nonEmptyStringAt(stdio.status, 'status.capture.stdio.status') },
    },
    artifacts: {
      events: booleanAt(artifacts.events, 'status.artifacts.events'),
      source: nonEmptyStringAt(artifacts.source, 'status.artifacts.source'),
    },
    activity: {
      sessions: countAt(activity.sessions, 'status.activity.sessions'),
      requests: countAt(activity.requests, 'status.activity.requests'),
      files: countAt(activity.files, 'status.activity.files'),
      network: countAt(activity.network, 'status.activity.network'),
      processes: countAt(activity.processes, 'status.activity.processes'),
      truncated: booleanAt(activity.truncated, 'status.activity.truncated'),
    },
  };
}

// ── transport ────────────────────────────────────────────────────────────────

async function fetchJson(url: string, signal?: AbortSignal): Promise<unknown> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), FETCH_TIMEOUT_MS);
  const forwardAbort = () => controller.abort();
  signal?.addEventListener('abort', forwardAbort, { once: true });
  try {
    const res = await fetch(url, {
      signal: controller.signal,
      headers: authHeaders(),
      // Same-origin static export: never send cookies to third parties.
      credentials: 'same-origin',
    });
    if (!res.ok) {
      let message = `HTTP ${res.status}`;
      let body: unknown = null;
      try {
        body = await res.json();
        if (isRecord(body) && typeof body.message === 'string') message = body.message;
      } catch {
        // Keep the status-based message; a non-JSON error body is still an error.
      }
      if (res.status === 401 || res.status === 403) {
        throw new TelemetryAuthError(message, res.status);
      }
      if (
        res.status === 503 &&
        isRecord(body) &&
        (body.warming === true || body.error === 'warming')
      ) {
        throw new TelemetryWarmingError(
          'projection warming（冷 run 尚未就绪）；Retry-After 后自动重试',
          503,
        );
      }
      throw new TelemetryFetchError(message, res.status);
    }
    return (await res.json()) as unknown;
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener('abort', forwardAbort);
  }
}

function runPath(run: string): string {
  return `/api/runs/${encodeURIComponent(run)}`;
}

function sessionPath(run: string, sessionId: string): string {
  return `${runPath(run)}/sessions/${encodeURIComponent(sessionId)}`;
}

function pageQuery(limit?: number, cursor?: string | null): string {
  const params = new URLSearchParams();
  if (limit != null) params.set('limit', String(limit));
  if (cursor) params.set('cursor', cursor);
  const query = params.toString();
  return query ? `?${query}` : '';
}

/** Raw JSON fetch (auth headers included) for additive research-plane routes. */
export async function fetchJsonBody(path: string, signal?: AbortSignal): Promise<unknown> {
  return fetchJson(path, signal);
}

export async function fetchStatus(signal?: AbortSignal): Promise<StatusSnapshot> {
  return parseStatusResponse(await fetchJson('/api/status', signal));
}

export async function fetchRuns(signal?: AbortSignal): Promise<RunIndexEntry[]> {
  return parseRunsIndex(await fetchJson('/api/runs', signal));
}

export async function fetchActiveRun(signal?: AbortSignal): Promise<RunIndexEntry | null> {
  return parseActiveRun(await fetchJson('/api/runs/active', signal));
}

/**
 * Cross-run session index. The endpoint is P0 work (bounded keyset); a 404 is
 * an expected "not served yet" signal and the caller composes from
 * `/api/runs` + per-run `/sessions` instead.
 */
export async function fetchGlobalSessions(
  options: {
    /** Literal query phrase; the server lowercases and substring-matches. */
    query?: string;
    sort?: 'started_desc' | 'started_asc' | 'requests_desc';
    limit?: number;
    cursor?: string | null;
  } = {},
  signal?: AbortSignal,
): Promise<GlobalSessionsPage> {
  const params = new URLSearchParams();
  if (options.query) params.set('query', options.query);
  if (options.sort) params.set('sort', options.sort);
  if (options.limit != null) params.set('limit', String(options.limit));
  if (options.cursor) params.set('cursor', options.cursor);
  const query = params.toString();
  return parseGlobalSessions(await fetchJson(`/api/sessions${query ? `?${query}` : ''}`, signal));
}

export async function fetchSessionDetail(
  run: string,
  sessionId: string,
  signal?: AbortSignal,
): Promise<SessionDetailResponse> {
  return parseSessionDetailResponse(await fetchJson(sessionPath(run, sessionId), signal));
}

export async function fetchSessions(run: string, signal?: AbortSignal): Promise<SessionsResponse> {
  return parseSessionsResponse(await fetchJson(`${runPath(run)}/sessions`, signal));
}

export async function fetchTrajectory(
  run: string,
  sessionId: string,
  options: { limit?: number; cursor?: string | null } = {},
  signal?: AbortSignal,
): Promise<TrajectoryResponse> {
  const url = `${sessionPath(run, sessionId)}/trajectory${pageQuery(options.limit, options.cursor)}`;
  return parseTrajectoryResponse(await fetchJson(url, signal));
}

export async function fetchStats(
  run: string,
  sessionId: string,
  signal?: AbortSignal,
): Promise<StatsResponse> {
  return parseStatsResponse(await fetchJson(`${sessionPath(run, sessionId)}/stats`, signal));
}

export async function fetchInspector(
  run: string,
  sessionId: string,
  options: { limit?: number; cursor?: string | null } = {},
  signal?: AbortSignal,
): Promise<InspectorResponse> {
  const url = `${sessionPath(run, sessionId)}/inspector${pageQuery(options.limit, options.cursor)}`;
  return parseInspectorResponse(await fetchJson(url, signal));
}

export async function fetchSpans(
  run: string,
  sessionId: string,
  options: { limit?: number; cursor?: string | null } = {},
  signal?: AbortSignal,
): Promise<SpansResponse> {
  const url = `${sessionPath(run, sessionId)}/spans${pageQuery(options.limit, options.cursor)}`;
  return parseSpansResponse(await fetchJson(url, signal));
}

export type StateInterval = {
  state: string;
  span_id: string;
  parent_span_id: string | null;
  name: string;
  start_ns: number;
  end_ns: number | null;
  open: boolean;
};

export type StateSummary = {
  state: string;
  intervals: number;
  duration_ns: number;
  open: number;
};

export type MemoryGraphTarget = {
  target_digest: string;
  reads: number;
  writes: number;
  sessions: number;
  first_ns: number;
  last_ns: number;
  session_keys: string[];
  write_then_read?: boolean;
  first_write_session?: string | null;
  first_read_session?: string | null;
  session_timeline?: {
    session_key: string;
    reads: number;
    writes: number;
    first_ns: number;
    last_ns: number;
  }[];
};

export type MemoryGraphResponse = {
  schema: string;
  data: MemoryGraphTarget[];
  diagnostics: { scanned: number; warming: number; truncated: boolean };
};

export async function fetchMemoryGraph(
  options: {
    minWrites?: number;
    minSessions?: number;
    sort?: 'writes' | 'sessions' | 'recent';
    limit?: number;
  } = {},
  signal?: AbortSignal,
): Promise<MemoryGraphResponse> {
  const params = new URLSearchParams();
  if (options.minWrites != null) params.set('min_writes', String(options.minWrites));
  if (options.minSessions != null) params.set('min_sessions', String(options.minSessions));
  if (options.sort) params.set('sort', options.sort);
  if (options.limit != null) params.set('limit', String(options.limit));
  const query = params.toString();
  return parseMemoryGraph(await fetchJson(`/api/memory${query ? `?${query}` : ''}`, signal));
}

function parseMemoryGraph(value: unknown): MemoryGraphResponse {
  const obj = recordAt(value, 'memory_graph');
  const data = arrayAt(obj.data, 'memory_graph.data').map((entry, index) => {
    const path = `memory_graph.data[${index}]`;
    const row = recordAt(entry, path);
    return {
      target_digest: nonEmptyStringAt(row.target_digest, `${path}.target_digest`),
      reads: countAt(row.reads, `${path}.reads`),
      writes: countAt(row.writes, `${path}.writes`),
      sessions: countAt(row.sessions, `${path}.sessions`),
      first_ns: u64At(row.first_ns, `${path}.first_ns`),
      last_ns: u64At(row.last_ns, `${path}.last_ns`),
      session_keys: arrayAt(row.session_keys, `${path}.session_keys`).map((key, keyIndex) =>
        nonEmptyStringAt(key, `${path}.session_keys[${keyIndex}]`),
      ),
      write_then_read:
        typeof row.write_then_read === 'boolean' ? row.write_then_read : undefined,
      first_write_session: optionalStringAt(row, 'first_write_session', path),
      first_read_session: optionalStringAt(row, 'first_read_session', path),
      session_timeline: Array.isArray(row.session_timeline)
        ? row.session_timeline.map((entry, entryIndex) => {
            const entryPath = `${path}.session_timeline[${entryIndex}]`;
            const item = recordAt(entry, entryPath);
            return {
              session_key: nonEmptyStringAt(item.session_key, `${entryPath}.session_key`),
              reads: countAt(item.reads, `${entryPath}.reads`),
              writes: countAt(item.writes, `${entryPath}.writes`),
              first_ns: u64At(item.first_ns, `${entryPath}.first_ns`),
              last_ns: u64At(item.last_ns, `${entryPath}.last_ns`),
            };
          })
        : undefined,
    } satisfies MemoryGraphTarget;
  });
  const diagnostics = recordAt(obj.diagnostics, 'memory_graph.diagnostics');
  return {
    schema: nonEmptyStringAt(obj.schema, 'memory_graph.schema'),
    data,
    diagnostics: {
      scanned: countAt(diagnostics.scanned, 'memory_graph.diagnostics.scanned'),
      warming: countAt(diagnostics.warming, 'memory_graph.diagnostics.warming'),
      truncated: booleanAt(diagnostics.truncated, 'memory_graph.diagnostics.truncated'),
    },
  };
}

export type MemoryTarget = {
  target_digest: string;
  reads: number;
  writes: number;
  first_ns: number;
  last_ns: number;
  span_ids: string[];
};

export type MemoryResponse = {
  schema: string;
  run_id: string;
  session_id: string;
  data: MemoryTarget[];
  diagnostics: Diagnostics;
};

export async function fetchSessionMemory(
  run: string,
  sessionId: string,
  signal?: AbortSignal,
): Promise<MemoryResponse> {
  return parseMemoryResponse(await fetchJson(`${sessionPath(run, sessionId)}/memory`, signal));
}

function parseMemoryResponse(value: unknown): MemoryResponse {
  const obj = recordAt(value, 'memory');
  const data = arrayAt(obj.data, 'memory.data').map((entry, index) => {
    const path = `memory.data[${index}]`;
    const row = recordAt(entry, path);
    return {
      target_digest: nonEmptyStringAt(row.target_digest, `${path}.target_digest`),
      reads: countAt(row.reads, `${path}.reads`),
      writes: countAt(row.writes, `${path}.writes`),
      first_ns: u64At(row.first_ns, `${path}.first_ns`),
      last_ns: u64At(row.last_ns, `${path}.last_ns`),
      span_ids: arrayAt(row.span_ids, `${path}.span_ids`).map((id, idIndex) =>
        nonEmptyStringAt(id, `${path}.span_ids[${idIndex}]`),
      ),
    } satisfies MemoryTarget;
  });
  return {
    schema: nonEmptyStringAt(obj.schema, 'memory.schema'),
    run_id: nonEmptyStringAt(obj.run_id, 'memory.run_id'),
    session_id: nonEmptyStringAt(obj.session_id, 'memory.session_id'),
    data,
    diagnostics: diagnosticsAt(obj.diagnostics, 'memory.diagnostics'),
  };
}

export type StatesResponse = {
  schema: string;
  run_id: string;
  session_id: string;
  data: StateInterval[];
  summary: StateSummary[];
  dominant_state?: string | null;
  dominant_duration_ns?: number | null;
  diagnostics: Diagnostics;
};

export async function fetchStates(
  run: string,
  sessionId: string,
  signal?: AbortSignal,
): Promise<StatesResponse> {
  return parseStatesResponse(await fetchJson(`${sessionPath(run, sessionId)}/states`, signal));
}

function parseStatesResponse(value: unknown): StatesResponse {
  const obj = recordAt(value, 'states');
  const data = arrayAt(obj.data, 'states.data').map((entry, index) => {
    const path = `states.data[${index}]`;
    const row = recordAt(entry, path);
    return {
      state: nonEmptyStringAt(row.state, `${path}.state`),
      span_id: nonEmptyStringAt(row.span_id, `${path}.span_id`),
      parent_span_id: nullableStringAt(row.parent_span_id, `${path}.parent_span_id`),
      name: nonEmptyStringAt(row.name, `${path}.name`),
      start_ns: u64At(row.start_ns, `${path}.start_ns`),
      end_ns: optionalU64At(row, 'end_ns', path),
      open: booleanAt(row.open, `${path}.open`),
    } satisfies StateInterval;
  });
  const summary = arrayAt(obj.summary, 'states.summary').map((entry, index) => {
    const path = `states.summary[${index}]`;
    const row = recordAt(entry, path);
    return {
      state: nonEmptyStringAt(row.state, `${path}.state`),
      intervals: u64At(row.intervals, `${path}.intervals`),
      duration_ns: u64At(row.duration_ns, `${path}.duration_ns`),
      open: u64At(row.open, `${path}.open`),
    } satisfies StateSummary;
  });
  return {
    schema: nonEmptyStringAt(obj.schema, 'states.schema'),
    run_id: nonEmptyStringAt(obj.run_id, 'states.run_id'),
    session_id: nonEmptyStringAt(obj.session_id, 'states.session_id'),
    data,
    summary,
    dominant_state: optionalStringAt(obj, 'dominant_state', 'states'),
    dominant_duration_ns: optionalCountAt(obj, 'dominant_duration_ns', 'states'),
    diagnostics: diagnosticsAt(obj.diagnostics, 'states.diagnostics'),
  };
}

// ── formatting (null/undefined are unknown → `—`; 0 is a measured zero) ──────

const DASH = '—';

function groupDigits(value: number): string {
  const sign = value < 0 ? '-' : '';
  const [whole, fraction] = Math.abs(value).toString().split('.');
  const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ',');
  return fraction ? `${sign}${grouped}.${fraction}` : `${sign}${grouped}`;
}

export function formatInteger(value: number | null | undefined): string {
  if (value == null) return DASH;
  return groupDigits(value);
}

export function formatTokens(value: number | null | undefined): string {
  return formatInteger(value);
}

/**
 * List-price estimate, never billed: `$1.23 est.`; unknown is `—` (never
 * `$0.00`). Amounts below one cent are shown as `< $0.01 est.` so a real tiny
 * estimate is not silently rounded to free.
 */
export function formatCostEstimate(
  cost: Pick<CostEstimateFields, 'cost_micros' | 'cost_currency' | 'cost_kind'> | null | undefined,
): string {
  if (!cost || cost.cost_micros == null || !Number.isFinite(cost.cost_micros)) return DASH;
  const currency = cost.cost_currency ?? 'USD';
  const value = cost.cost_micros / 1_000_000;
  if (value > 0 && value < 0.01) return currency === 'USD' ? '< $0.01 est.' : `< ${currency} 0.01 est.`;
  const amount =
    currency === 'USD' ? `$${value.toFixed(2)}` : `${currency} ${value.toFixed(2)}`;
  return `${amount} est.`;
}

/** Cost cell title: label the estimate basis honestly. */
export function costEstimateTitle(cost: CostEstimateFields | null | undefined): string {
  if (!cost || cost.cost_micros == null) {
    return '没有见证 model+usage+price 的 request；成本未知（不显示 $0.00）';
  }
  const kind = cost.cost_kind ?? 'unknown_kind';
  const version = cost.cost_price_version ?? 'unknown_version';
  return `list-price estimate · ${kind} · price ${version} · 不是账单`;
}

/** `priced 3/3` coverage denominator; unknown denominator shows `—`. */
export function formatCostCoverage(
  priced: number | null | undefined,
  total: number | null | undefined,
): string {
  if (priced == null) return 'priced —';
  if (total == null) return `priced ${formatInteger(priced)}`;
  return `priced ${formatInteger(priced)}/${formatInteger(total)}`;
}

/** True when the backend explicitly labels the value a list-price estimate. */
export function isListPriceEstimate(
  cost: { cost_kind?: string | null } | null | undefined,
): boolean {
  return cost?.cost_kind === 'list_price_estimate';
}

export function formatDurationMs(value: number | null | undefined): string {
  if (value == null) return DASH;
  if (Math.abs(value) < 1000) return `${formatInteger(value)} ms`;
  return `${(value / 1000).toFixed(2)} s`;
}

export function formatCacheHitRate(value: number | null | undefined): string {
  if (value == null) return DASH;
  return `${(value * 100).toFixed(1)}%`;
}

function pad(value: number, width = 2): string {
  return String(value).padStart(width, '0');
}

/** Deterministic UTC clock (the artifact timestamps are synthetic/epoch ns). */
export function formatClockNs(value: number | null | undefined): string {
  if (value == null) return DASH;
  const date = new Date(value / 1_000_000);
  if (Number.isNaN(date.getTime())) return DASH;
  return `${pad(date.getUTCHours())}:${pad(date.getUTCMinutes())}:${pad(date.getUTCSeconds())}.${pad(date.getUTCMilliseconds(), 3)}`;
}

export function formatUtcDateNs(value: number | null | undefined): string {
  if (value == null) return DASH;
  const date = new Date(value / 1_000_000);
  if (Number.isNaN(date.getTime())) return DASH;
  return `${date.getUTCFullYear()}-${pad(date.getUTCMonth() + 1)}-${pad(date.getUTCDate())}`;
}

/** Session wall clock derived only when both bounds exist; otherwise unknown. */
export function sessionWallMs(session: SessionSummary): number | null {
  if (session.started_at_ns == null || session.ended_at_ns == null) return null;
  return (session.ended_at_ns - session.started_at_ns) / 1_000_000;
}

export function formatSessionStatus(status: string): string {
  const labels: Record<string, string> = {
    ok: '正常',
    OK: '正常',
    running: '进行中',
    completed: '已完成',
    error: '错误',
    ERROR: '错误',
    UNSET: '未定',
    unknown: '未知',
    observed: '已观测',
    proposed: '已提议',
    dispatched: '已派发',
    success: '成功',
    failure: '失败',
    pending: '待定',
    low: '低',
    medium: '中',
    high: '高',
    critical: '严重',
  };
  return labels[status] ?? status;
}

export function formatDerivation(derivation: string): string {
  const labels: Record<string, string> = {
    agent_root: 'Agent root',
    run: 'Run 级',
    import: '导入',
    request_only: 'request only',
  };
  return labels[derivation] ?? derivation;
}

/**
 * Local evidence basis, verbatim from the backend. The live projection emits
 * `ownexec`/`ancestorexec`; both spellings are tolerated, and this is a local
 * inference basis — never authentication.
 */
export function formatAgentBasis(basis: string): string {
  const labels: Record<string, string> = {
    ownexec: '自有执行',
    own_exec: '自有执行',
    own_comm: '自有 comm',
    ancestorexec: '祖先执行',
    ancestor_exec: '祖先执行',
    ancestor_comm: '祖先 comm',
    event_comm: '事件 comm',
    run: 'run 级',
  };
  return labels[basis] ?? basis;
}

export function formatAgent(agent: AgentRef | null): string {
  return agent ? agent.name : '未知 Agent';
}

export function formatTimestampTitle(value: number | null | undefined): string {
  if (value == null) return DASH;
  const date = new Date(value / 1_000_000);
  if (Number.isNaN(date.getTime())) return DASH;
  return date.toISOString();
}

export function sessionIdShort(sessionId: string): string {
  return sessionId.length > 22 ? `${sessionId.slice(0, 10)}…${sessionId.slice(-8)}` : sessionId;
}

/** Compact counts for dense rails (`6.2k`, `1.4M`); unknown stays `—`. */
export function formatCompactInteger(value: number | null | undefined): string {
  if (value == null) return DASH;
  const abs = Math.abs(value);
  if (abs >= 1_000_000) return `${(value / 1_000_000).toFixed(abs >= 10_000_000 ? 0 : 1)}M`;
  if (abs >= 10_000) return `${Math.round(value / 1_000)}k`;
  return groupDigits(value);
}

export function formatPairing(value: string | null | undefined): string {
  if (value == null) return DASH;
  const labels: Record<string, string> = {
    paired: '已配对',
    partial: '部分配对',
    ambiguous: '并发歧义',
    unpaired: '未配对',
    unavailable: '不可用',
    request_only: 'request only',
  };
  return labels[value] ?? value;
}

export function pairingTone(
  value: string | null | undefined,
): 'success' | 'warning' | 'danger' | 'muted' {
  if (value === 'paired') return 'success';
  if (value === 'partial') return 'warning';
  if (value === 'ambiguous') return 'danger';
  if (value == null || value === 'unavailable') return 'muted';
  return 'warning';
}

export function formatSpanKind(kind: SpanKind): string {
  const labels: Record<SpanKind, string> = {
    INTERNAL: 'INTERNAL',
    SERVER: 'SERVER',
    CLIENT: 'CLIENT',
    PRODUCER: 'PRODUCER',
    CONSUMER: 'CONSUMER',
  };
  return labels[kind];
}

export function formatSpanStatus(code: SpanStatusCode): string {
  const labels: Record<SpanStatusCode, string> = {
    UNSET: '未定',
    OK: '正常',
    ERROR: '错误',
  };
  return labels[code];
}

export function formatSpanCode(code: string): string {
  const labels: Record<string, string> = {
    OK: '正常',
    ERROR: '错误',
    UNSET: '未定',
  };
  return labels[code] ?? code;
}

/** Reads one OTLP AnyValue attribute, preferring string-ish display text. */
export function spanAttributeText(span: Span, key: string): string | null {
  const attribute = span.attributes.find((entry) => entry.key === key);
  if (!attribute) return null;
  const value = attribute.value;
  if (value.stringValue != null) return value.stringValue;
  if (value.intValue != null) return value.intValue;
  if (value.doubleValue != null) return String(value.doubleValue);
  if (value.boolValue != null) return value.boolValue ? 'true' : 'false';
  if (value.arrayValue != null) return spanAttributeListText(value.arrayValue.values);
  return null;
}

function spanAttributeListText(values: SpanAttributeValue[]): string | null {
  const parts = values.map((entry) => {
    if (entry.stringValue != null) return entry.stringValue;
    if (entry.intValue != null) return entry.intValue;
    if (entry.doubleValue != null) return String(entry.doubleValue);
    if (entry.boolValue != null) return entry.boolValue ? 'true' : 'false';
    return '—';
  });
  return parts.length > 0 ? parts.join(', ') : null;
}

function laneFromKind(kind: string): SpanLane {
  // W1 labels the synthetic session root `mtl.span.kind=session`; that is the
  // same display lane as the agent root.
  if (kind === 'session' || kind === 'agent') return 'agent';
  if (kind === 'request') return 'request';
  if (kind === 'tool_proposed') return 'tool_proposed';
  if (kind === 'tool_dispatched') return 'tool_dispatched';
  if (kind === 'process') return 'process';
  if (kind === 'file') return 'file';
  if (kind === 'memory') return 'memory';
  if (kind === 'network' || kind === 'http') return 'network';
  if (kind === 'reasoning') return 'reasoning';
  if (kind === 'error') return 'error';
  if (kind === 'effect') return 'effect';
  return 'unknown';
}

/**
 * Presentation-only span lane. Witnessed fields win over name heuristics; a
 * span without evidence stays `unknown` (it is never guessed into a stage).
 */
export function spanLane(span: Span): SpanLane {
  // The backend's canonical semantic kind wins over path/name heuristics.
  if (span.semantic_kind?.startsWith('memory')) return 'memory';
  if (span.semantic_kind === 'reasoning') return 'reasoning';
  const explicit = spanAttributeText(span, 'mtl.kind') ?? spanAttributeText(span, 'mtl.span.kind');
  if (explicit) {
    const lane = laneFromKind(explicit);
    if (lane !== 'unknown') return lane;
  }
  const effectKind = spanAttributeText(span, 'mtl.effect.kind');
  if (effectKind) {
    const lane = laneFromKind(effectKind);
    if (lane !== 'unknown') return lane;
  }
  const operation = spanAttributeText(span, 'gen_ai.operation.name');
  if (operation === 'chat' || operation === 'text_completion' || operation === 'generate_content') {
    return 'request';
  }
  if (operation === 'execute_tool') {
    return 'tool_proposed';
  }
  if (operation === 'invoke_agent') return 'agent';

  const name = span.name.toLowerCase();
  if (/tool[\s_.-]*propos/.test(name)) return 'tool_proposed';
  if (/dispatch|mcp[\s_.-]*(request|call)/.test(name)) return 'tool_dispatched';
  if (/reason/.test(name)) return 'reasoning';
  if (/request|chat|completion|anthropic|openai|gemini|llm/.test(name)) return 'request';
  if (/process|exec|spawn|exit|fork/.test(name)) return 'process';
  if (/file|read|write|open|unlink/.test(name)) return 'file';
  if (/network|connect|socket/.test(name)) return 'network';
  if (span.parent_span_id == null) return 'agent';
  return 'effect';
}

/** Lane for a trajectory ledger row (kinds are already witnessed). */
export function laneForTrajectoryKind(kind: TrajectoryKind, title = ''): SpanLane {
  if (kind === 'effect') {
    const text = title.toLowerCase();
    if (/process|exec|spawn|exit|fork/.test(text)) return 'process';
    if (/file|read|write|open|unlink/.test(text)) return 'file';
    if (/network|connect|socket|http/.test(text)) return 'network';
    return 'effect';
  }
  return laneFromKind(kind);
}

export function sessionTokenTotal(session: SessionSummary): number | null {
  if (session.input_tokens == null && session.output_tokens == null) return null;
  return (session.input_tokens ?? 0) + (session.output_tokens ?? 0);
}

/** Wall clock prefers the projection value, then the observable bounds. */
export function sessionWallValue(
  session: SessionSummary,
  stats: SessionStats | null | undefined,
): number | null {
  if (stats?.wall_ms != null) return stats.wall_ms;
  if (session.wall_ms != null) return session.wall_ms;
  return sessionWallMs(session);
}
