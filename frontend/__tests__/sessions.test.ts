import { afterEach, describe, expect, it, vi } from 'vitest';
import { buildDeckTimeline } from '@/components/sessions/session-deck-data';
import { buildAgentPrismTraceFromRows, buildAgentPrismTraceFromSpans } from '@/lib/telemetry/trace';
import {
  SESSIONS_SCHEMA,
  SPANS_SCHEMA,
  STATUS_SCHEMA,
  TELEMETRY_SCHEMA,
  TelemetryFetchError,
  TelemetrySchemaError,
  TRAJECTORY_KIND_LABELS,
  fetchInspector,
  fetchSessions,
  fetchSpans,
  fetchStats,
  fetchStatus,
  fetchTrajectory,
  formatAgentBasis,
  formatCacheHitRate,
  formatClockNs,
  formatCompactInteger,
  formatDurationMs,
  formatInteger,
  formatPairing,
  formatSessionStatus,
  laneForTrajectoryKind,
  parseInspectorResponse,
  parseSessionsResponse,
  parseSpansResponse,
  parseStatsResponse,
  parseStatusResponse,
  parseTrajectoryResponse,
  sessionTokenTotal,
  sessionWallMs,
  spanLane,
  type SessionSummary,
  type Span,
  type TrajectoryRow,
} from '@/lib/telemetry/schema';

const DIAGNOSTICS_RAW = {
  truncated: false,
  window_start_ns: 1_700_000_000_000_000_000,
  window_end_ns: 1_794_394_000_000_000_000,
  unknown_fields: [],
  synthetic_ids: true,
  source: 'events_artifact',
  drops: 0,
  line_errors: 0,
  pairing: 'unavailable',
};

const SESSION = {
  session_id: 's-4001-1700000000000000000',
  run_id: 'live',
  derivation: 'agent_root',
  profile: 'S1',
  agent: { id: 'claude_code', name: 'Claude Code', basis: 'ownexec' },
  started_at_ns: 1_700_000_000_000_000_000,
  ended_at_ns: 1_700_000_009_000_000_000,
  status: 'error',
  requests: 4,
  input_tokens: 4_800,
  output_tokens: 1_360,
  cache_read_tokens: null,
  cache_write_tokens: null,
  model: 'claude-opus-5-5',
  tool_calls: 4,
  errors: 1,
  processes: 2,
  files: 2,
  network: 2,
  cost_micros: null,
  cost_currency: null,
  cost_kind: null,
  cost_price_version: null,
};

const SESSION_V1 = {
  ...SESSION,
  root_pid: 4_001,
  root_start_ns: 1_700_000_000_000_000_000,
  wall_ms: 9_000,
  llm_ms: 2_400,
  tool_sum_ms: 1_200,
  ttft_avg_ms: 420,
  ttft_requests: 2,
  pairing: 'paired',
  spans: 9,
};

const SESSIONS = {
  schema: SESSIONS_SCHEMA,
  run_id: 'live',
  data: [SESSION],
  diagnostics: DIAGNOSTICS_RAW,
};

const TRAJECTORY_ROW = {
  row_id: 's-4001-0-effect',
  kind: 'effect',
  timestamp_ns: 1_700_000_000_000_000_000,
  status: 'observed',
  title: 'process exec',
  detail: '/usr/local/bin/claude',
  model: null,
  input_tokens: null,
  output_tokens: null,
  tool_name: null,
  agent: { id: 'claude_code', name: 'Claude Code', basis: 'ownexec' },
  span_id: 'sp-0-effect',
};

const TRAJECTORY_ROW_V1 = {
  ...TRAJECTORY_ROW,
  end_timestamp_ns: 1_700_000_001_000_000_000,
  duration_ms: 1_000,
  ttft_ms: null,
  parent_span_id: 'sp-root',
  pairing: 'paired',
  tool_call_id: null,
  provenance: 'process:pid=4001',
};

const TRAJECTORY = {
  schema: TELEMETRY_SCHEMA,
  run_id: 'live',
  session_id: SESSION.session_id,
  data: [TRAJECTORY_ROW],
  diagnostics: DIAGNOSTICS_RAW,
};

const STATS = {
  schema: TELEMETRY_SCHEMA,
  run_id: 'live',
  session_id: SESSION.session_id,
  data: {
    requests: 4,
    llm_ms: null,
    tool_sum_ms: null,
    tool_union_ms: null,
    ttft_sum_ms: null,
    ttft_requests: 0,
    decode_ms: null,
    decode_tokens: null,
    input_tokens: 4_800,
    output_tokens: 1_360,
    cache_read_tokens: null,
    cache_write_tokens: null,
    prompt_total_tokens: 4_800,
    cache_hit_rate: null,
    wall_ms: 9_000,
    derivation: 'request_only',
    model: 'claude-opus-5-5',
  },
  diagnostics: DIAGNOSTICS_RAW,
};

const SPAN_ATTR = (key: string, value: Record<string, unknown>) => ({ key, value });

const SPAN: Span = {
  trace_id: 'trace-1',
  span_id: 'span-root',
  parent_span_id: null,
  name: 'Claude Code',
  kind: 'INTERNAL',
  start_time_ns: 1_700_000_000_000_000_000,
  end_time_ns: 1_700_000_009_000_000_000,
  duration_ms: 9_000,
  status: { code: 'OK', message: null },
  attributes: [SPAN_ATTR('mtl.span.kind', { stringValue: 'agent' })],
  events: [],
  mtl_observation_id: null,
  open: false,
};

const SPANS = {
  schema: SPANS_SCHEMA,
  run_id: 'live',
  session_id: SESSION.session_id,
  data: {
    trace_id: 'trace-1',
    spans: [
      {
        trace_id: 'trace-1',
        span_id: 'span-root',
        parent_span_id: null,
        name: 'Claude Code',
        kind: 'INTERNAL',
        start_time_ns: 1_700_000_000_000_000_000,
        end_time_ns: 1_700_000_009_000_000_000,
        duration_ms: 9_000,
        status: { code: 'OK', message: null },
        attributes: [SPAN_ATTR('mtl.span.kind', { stringValue: 'agent' })],
        events: [],
        mtl_observation_id: null,
        open: false,
      },
      {
        trace_id: 'trace-1',
        span_id: 'span-request',
        parent_span_id: 'span-root',
        name: 'anthropic claude-opus-5-5',
        kind: 'CLIENT',
        start_time_ns: '1700000006000000000',
        end_time_ns: null,
        duration_ms: null,
        status: { code: 'UNSET', message: null },
        attributes: [
          SPAN_ATTR('gen_ai.operation.name', { stringValue: 'chat' }),
          SPAN_ATTR('gen_ai.request.model', { stringValue: 'claude-opus-5-5' }),
          SPAN_ATTR('gen_ai.usage.input_tokens', { intValue: '1200' }),
          SPAN_ATTR('mtl.duration.unknown', { boolValue: true }),
        ],
        events: [
          {
            name: 'first_content',
            time_ns: 1_700_000_006_420_000_000,
            attributes: [SPAN_ATTR('mtl.effect.outcome', { stringValue: 'success' })],
          },
        ],
        mtl_observation_id: 's-4001-6-request',
        open: true,
      },
    ],
  },
  diagnostics: {
    ...DIAGNOSTICS_RAW,
    pairing: 'paired',
    requests_total: 4,
    requests_paired: 3,
    requests_ambiguous: 1,
    requests_unpaired: 0,
    tools_proposed: 4,
    tools_dispatched: 2,
    tools_paired: 2,
    ttft_requests: 2,
    unattributed_effects: 0,
    open_spans: 1,
  },
};

const INSPECTOR = {
  schema: TELEMETRY_SCHEMA,
  run_id: 'live',
  session_id: SESSION.session_id,
  data: [
    {
      seq: 0,
      kind: 'process:EXEC',
      timestamp_ns: 1_700_000_000_000_000_000,
      pid: 4_001,
      comm: 'claude',
      summary: 'process EXEC',
      raw: { source: 'process', event: 'EXEC' },
    },
  ],
  next_cursor: '1',
  exhausted: false,
  diagnostics: DIAGNOSTICS_RAW,
};

const STATUS = {
  schema: STATUS_SCHEMA,
  runtime: { health: 'ok' },
  capture: {
    protocols: ['anthropic', 'openai_chat'],
    tls: [
      { id: 'openssl_symbol', status: 'available' },
      { id: 'boring_ssl_pattern', status: 'verified' },
    ],
    stdio: { status: 'candidate' },
  },
  artifacts: { events: true, source: 'live' },
  activity: {
    sessions: 1,
    requests: 4,
    files: 2,
    network: 2,
    processes: 2,
    truncated: false,
  },
  agents: [{ id: 'claude_code' }],
};

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

describe('parseSessionsResponse', () => {
  it('parses the live sessions shape and keeps 0 distinct from null', () => {
    const parsed = parseSessionsResponse(SESSIONS);
    expect(parsed.run_id).toBe('live');
    expect(parsed.data).toHaveLength(1);
    const [session] = parsed.data;
    expect(session.requests).toBe(4);
    expect(session.errors).toBe(1);
    expect(session.input_tokens).toBe(4_800);
    expect(session.cache_read_tokens).toBeNull();
    expect(session.agent?.basis).toBe('ownexec');
    expect(parsed.diagnostics.synthetic_ids).toBe(true);
    expect(parsed.diagnostics.pairing).toBe('unavailable');
  });

  it('normalizes the new v1 fields to null when the backend lags', () => {
    const [session] = parseSessionsResponse(SESSIONS).data;
    expect(session.root_pid).toBeNull();
    expect(session.wall_ms).toBeNull();
    expect(session.llm_ms).toBeNull();
    expect(session.ttft_requests).toBeNull();
    expect(session.pairing).toBeNull();
    expect(session.spans).toBeNull();
    const diagnostics = parseSessionsResponse(SESSIONS).diagnostics;
    expect(diagnostics.requests_total).toBeNull();
    expect(diagnostics.open_spans).toBeNull();
  });

  it('parses the new v1 fields when present, including root_pid', () => {
    const payload = clone(SESSIONS) as { data: Array<Record<string, unknown>> };
    payload.data[0] = SESSION_V1;
    const [session] = parseSessionsResponse(payload).data;
    expect(session.root_pid).toBe(4_001);
    expect(session.wall_ms).toBe(9_000);
    expect(session.llm_ms).toBe(2_400);
    expect(session.tool_sum_ms).toBe(1_200);
    expect(session.ttft_avg_ms).toBe(420);
    expect(session.ttft_requests).toBe(2);
    expect(session.pairing).toBe('paired');
    expect(session.spans).toBe(9);
  });

  it('preserves a measured zero instead of nulling it', () => {
    const payload = clone(SESSIONS) as { data: Array<Record<string, unknown>> };
    payload.data[0].requests = 0;
    payload.data[0].errors = 0;
    payload.data[0].input_tokens = 0;
    const [session] = parseSessionsResponse(payload).data;
    expect(session.requests).toBe(0);
    expect(session.errors).toBe(0);
    expect(session.input_tokens).toBe(0);
  });

  it('rejects a wrong schema', () => {
    const payload = clone(SESSIONS) as { schema: string };
    payload.schema = 'mtagentlens.sessions/v2';
    expect(() => parseSessionsResponse(payload)).toThrow(TelemetrySchemaError);
  });

  it('rejects a non-numeric counter even when it looks numeric', () => {
    const payload = clone(SESSIONS) as { data: Array<Record<string, unknown>> };
    payload.data[0].requests = '4';
    expect(() => parseSessionsResponse(payload)).toThrow(/sessions\.data\[0\]\.requests/);
  });

  it('rejects a malformed agent reference', () => {
    const payload = clone(SESSIONS) as { data: Array<Record<string, unknown>> };
    payload.data[0].agent = { id: 'claude_code', basis: 'ownexec' };
    expect(() => parseSessionsResponse(payload)).toThrow(/sessions\.data\[0\]\.agent\.name/);
  });

  it('rejects a missing required field', () => {
    const payload = clone(SESSIONS) as { data: Array<Record<string, unknown>> };
    delete payload.data[0].tool_calls;
    expect(() => parseSessionsResponse(payload)).toThrow(/tool_calls/);
  });

  it('accepts an empty session list and null agent', () => {
    const payload = clone(SESSIONS) as { data: unknown[] };
    payload.data = [];
    expect(parseSessionsResponse(payload).data).toEqual([]);

    const nullable = clone(SESSIONS) as { data: Array<Record<string, unknown>> };
    nullable.data[0].agent = null;
    expect(parseSessionsResponse(nullable).data[0].agent).toBeNull();
  });
});

describe('parseTrajectoryResponse', () => {
  it('parses effect/request/tool rows', () => {
    const parsed = parseTrajectoryResponse(TRAJECTORY);
    expect(parsed.data[0].kind).toBe('effect');
    expect(parsed.data[0].detail).toBe('/usr/local/bin/claude');
    expect(parsed.data[0].model).toBeNull();
    expect(parsed.next_cursor).toBeNull();
    expect(parsed.exhausted).toBeNull();
  });

  it('normalizes v1 row fields to null when absent', () => {
    const [row] = parseTrajectoryResponse(TRAJECTORY).data;
    expect(row.end_timestamp_ns).toBeNull();
    expect(row.duration_ms).toBeNull();
    expect(row.ttft_ms).toBeNull();
    expect(row.parent_span_id).toBeNull();
    expect(row.pairing).toBeNull();
    expect(row.provenance).toBeNull();
  });

  it('parses v1 row fields when present', () => {
    const payload = clone(TRAJECTORY) as { data: Array<Record<string, unknown>> };
    payload.data[0] = TRAJECTORY_ROW_V1;
    const [row] = parseTrajectoryResponse(payload).data;
    expect(row.end_timestamp_ns).toBe(1_700_000_001_000_000_000);
    expect(row.duration_ms).toBe(1_000);
    expect(row.parent_span_id).toBe('sp-root');
    expect(row.pairing).toBe('paired');
    expect(row.provenance).toBe('process:pid=4001');
  });

  it('rejects an unknown trajectory kind (no invented turn/step rows)', () => {
    const payload = clone(TRAJECTORY) as { data: Array<Record<string, unknown>> };
    payload.data[0].kind = 'turn';
    expect(() => parseTrajectoryResponse(payload)).toThrow(/unexpected trajectory kind/);
  });

  it('rejects wrong nullable token types', () => {
    const payload = clone(TRAJECTORY) as { data: Array<Record<string, unknown>> };
    payload.data[0].input_tokens = '12';
    expect(() => parseTrajectoryResponse(payload)).toThrow(/input_tokens/);
  });

  it('parses pagination fields when present', () => {
    const payload = clone(TRAJECTORY) as Record<string, unknown>;
    payload.next_cursor = '14';
    payload.exhausted = false;
    expect(parseTrajectoryResponse(payload).next_cursor).toBe('14');
    expect(parseTrajectoryResponse(payload).exhausted).toBe(false);
  });
});

describe('parseStatsResponse', () => {
  it('normalizes absent optional fields to null, not zero', () => {
    const payload = clone(STATS) as { data: Record<string, unknown> };
    delete payload.data.llm_ms;
    delete payload.data.cache_hit_rate;
    const stats = parseStatsResponse(payload).data;
    expect(stats.llm_ms).toBeNull();
    expect(stats.cache_hit_rate).toBeNull();
    expect(stats.ttft_requests).toBe(0);
    expect(stats.wall_ms).toBe(9_000);
    expect(stats.derivation).toBe('request_only');
    expect(stats.paired_requests).toBeNull();
    expect(stats.ambiguous_requests).toBeNull();
    expect(stats.unpaired_requests).toBeNull();
  });

  it('parses the v1 pairing counters when present', () => {
    const payload = clone(STATS) as { data: Record<string, unknown> };
    payload.data.paired_requests = 3;
    payload.data.ambiguous_requests = 1;
    payload.data.unpaired_requests = 0;
    const stats = parseStatsResponse(payload).data;
    expect(stats.paired_requests).toBe(3);
    expect(stats.ambiguous_requests).toBe(1);
    expect(stats.unpaired_requests).toBe(0);
  });

  it('rejects a bad requests counter', () => {
    const payload = clone(STATS) as { data: Record<string, unknown> };
    payload.data.requests = null;
    expect(() => parseStatsResponse(payload)).toThrow(/stats\.data\.requests/);
  });
});

describe('parseSpansResponse', () => {
  it('parses OTLP-shaped spans, nullable ends and nullable duration', () => {
    const parsed = parseSpansResponse(SPANS);
    expect(parsed.data.trace_id).toBe('trace-1');
    expect(parsed.data.spans).toHaveLength(2);
    const root = parsed.data.spans[0];
    expect(root.parent_span_id).toBeNull();
    expect(root.kind).toBe('INTERNAL');
    expect(root.duration_ms).toBe(9_000);
    const open = parsed.data.spans[1];
    expect(open.end_time_ns).toBeNull();
    expect(open.duration_ms).toBeNull();
    expect(open.open).toBe(true);
    expect(open.start_time_ns).toBe(1_700_000_006_000_000_000);
    expect(open.attributes[0]).toEqual(SPAN_ATTR('gen_ai.operation.name', { stringValue: 'chat' }));
    expect(open.attributes[2].value.intValue).toBe('1200');
    expect(open.events[0].name).toBe('first_content');
    expect(open.events[0].time_ns).toBe(1_700_000_006_420_000_000);
    expect(open.mtl_observation_id).toBe('s-4001-6-request');
  });

  it('parses keyset pagination (next_cursor/exhausted, opaque pass-through)', () => {
    const payload = clone(SPANS) as Record<string, unknown>;
    payload.next_cursor = 'opaque-cursor';
    payload.exhausted = false;
    const parsed = parseSpansResponse(payload);
    expect(parsed.next_cursor).toBe('opaque-cursor');
    expect(parsed.exhausted).toBe(false);
    expect(parseSpansResponse(SPANS).next_cursor).toBeNull();
    expect(parseSpansResponse(SPANS).exhausted).toBeNull();
  });

  it('parses v1 diagnostics counters', () => {
    const diagnostics = parseSpansResponse(SPANS).diagnostics;
    expect(diagnostics.pairing).toBe('paired');
    expect(diagnostics.requests_total).toBe(4);
    expect(diagnostics.requests_ambiguous).toBe(1);
    expect(diagnostics.tools_dispatched).toBe(2);
    expect(diagnostics.open_spans).toBe(1);
  });

  it('rejects an unknown span kind', () => {
    const payload = clone(SPANS) as { data: { spans: Array<Record<string, unknown>> } };
    payload.data.spans[0].kind = 'PROCESS';
    expect(() => parseSpansResponse(payload)).toThrow(/unexpected span kind/);
  });

  it('rejects an unknown status code', () => {
    const payload = clone(SPANS) as {
      data: { spans: Array<{ status: { code: string } }> };
    };
    payload.data.spans[0].status.code = 'FAILED';
    expect(() => parseSpansResponse(payload)).toThrow(/unexpected span status/);
  });

  it('parses OTLP array attributes (finish_reasons) without dropping the span', () => {
    const payload = clone(SPANS) as {
      data: { spans: Array<{ attributes: Array<{ key: string; value: Record<string, unknown> }> }> };
    };
    payload.data.spans[1].attributes.push({
      key: 'gen_ai.response.finish_reasons',
      value: { arrayValue: { values: [{ stringValue: 'tool_use' }, { stringValue: 'end_turn' }] } },
    });
    const parsed = parseSpansResponse(payload);
    const attribute = parsed.data.spans[1].attributes.find(
      (entry) => entry.key === 'gen_ai.response.finish_reasons',
    );
    expect(attribute?.value.arrayValue?.values.map((entry) => entry.stringValue)).toEqual([
      'tool_use',
      'end_turn',
    ]);
  });

  it('rejects an attribute without an OTLP AnyValue', () => {
    const payload = clone(SPANS) as {
      data: {
        spans: Array<{ attributes: Array<{ key: string; value: Record<string, unknown> }> }>;
      };
    };
    payload.data.spans[0].attributes = [{ key: 'mtl.empty', value: {} }];
    expect(() => parseSpansResponse(payload)).toThrow(/OneValue|AnyValue|expected one/);
  });

  it('rejects a wrong schema and a missing spans array', () => {
    const badSchema = clone(SPANS) as { schema: string };
    badSchema.schema = 'mtagentlens.spans/v2';
    expect(() => parseSpansResponse(badSchema)).toThrow(TelemetrySchemaError);

    const noSpans = clone(SPANS) as { data: Record<string, unknown> };
    delete noSpans.data.spans;
    expect(() => parseSpansResponse(noSpans)).toThrow(/spans\.data\.spans/);
  });
});

describe('parseInspectorResponse', () => {
  it('parses raw rows with cursor/exhausted', () => {
    const parsed = parseInspectorResponse(INSPECTOR);
    expect(parsed.data[0].raw).toEqual({ source: 'process', event: 'EXEC' });
    expect(parsed.next_cursor).toBe('1');
    expect(parsed.exhausted).toBe(false);
  });

  it('accepts null pid/comm and null cursor', () => {
    const payload = clone(INSPECTOR) as {
      data: Array<Record<string, unknown>>;
      next_cursor: string | null;
      exhausted: boolean;
    };
    payload.data[0].pid = null;
    payload.data[0].comm = null;
    payload.next_cursor = null;
    payload.exhausted = true;
    const parsed = parseInspectorResponse(payload);
    expect(parsed.data[0].pid).toBeNull();
    expect(parsed.next_cursor).toBeNull();
    expect(parsed.exhausted).toBe(true);
  });

  it('rejects a row without raw JSON', () => {
    const payload = clone(INSPECTOR) as { data: Array<Record<string, unknown>> };
    delete payload.data[0].raw;
    expect(() => parseInspectorResponse(payload)).toThrow(/inspector\.data\[0\]\.raw/);
  });
});

describe('parseStatusResponse', () => {
  it('parses capture/health plus session activity', () => {
    const status = parseStatusResponse(STATUS);
    expect(status.runtime.health).toBe('ok');
    expect(status.capture.tls).toHaveLength(2);
    expect(status.capture.tls[1].status).toBe('verified');
    expect(status.activity.sessions).toBe(1);
    expect(status.artifacts.events).toBe(true);
  });

  it('rejects a non-string health field', () => {
    const payload = clone(STATUS) as { runtime: { health: unknown } };
    payload.runtime.health = 200;
    expect(() => parseStatusResponse(payload)).toThrow(/runtime\.health/);
  });
});

describe('span lane derivation (presentation only, witness first)', () => {
  const withAttrs = (
    attributes: Span['attributes'],
    name = 'x',
    parent: string | null = 'p',
  ): Span => ({
    ...SPAN,
    name,
    parent_span_id: parent,
    attributes,
  });

  it('uses the witnessed mtl.span.kind first', () => {
    expect(
      spanLane(withAttrs([SPAN_ATTR('mtl.span.kind', { stringValue: 'tool_proposed' })])),
    ).toBe('tool_proposed');
    expect(spanLane(withAttrs([SPAN_ATTR('mtl.kind', { stringValue: 'file' })]))).toBe('file');
  });

  it('uses the backend semantic kind for memory before path heuristics', () => {
    const span = withAttrs([SPAN_ATTR('mtl.effect.kind', { stringValue: 'file' })]);
    expect(spanLane({ ...span, semantic_kind: 'memory' })).toBe('memory');
    expect(spanLane({ ...span, semantic_kind: 'memory_read' })).toBe('memory');
    expect(spanLane({ ...span, semantic_kind: 'memory_write' })).toBe('memory');
  });

  it('falls back to mtl.effect.kind and gen_ai.operation.name', () => {
    expect(spanLane(withAttrs([SPAN_ATTR('mtl.effect.kind', { stringValue: 'network' })]))).toBe(
      'network',
    );
    expect(spanLane(withAttrs([SPAN_ATTR('gen_ai.operation.name', { stringValue: 'chat' })]))).toBe(
      'request',
    );
    expect(
      spanLane(withAttrs([SPAN_ATTR('gen_ai.operation.name', { stringValue: 'execute_tool' })])),
    ).toBe('tool_proposed');
  });

  it('classifies by name only when nothing was witnessed, never as a semantic stage', () => {
    expect(spanLane(withAttrs([], 'tool proposed: Bash'))).toBe('tool_proposed');
    expect(spanLane(withAttrs([], 'process exec'))).toBe('process');
    expect(spanLane(withAttrs([], 'network connect'))).toBe('network');
    expect(spanLane(withAttrs([], 'mystery'))).toBe('effect');
  });

  it('maps trajectory kinds to ledger lanes', () => {
    expect(laneForTrajectoryKind('request')).toBe('request');
    expect(laneForTrajectoryKind('tool_dispatched')).toBe('tool_dispatched');
    expect(laneForTrajectoryKind('effect', 'file Read')).toBe('file');
    expect(laneForTrajectoryKind('effect', 'network connect')).toBe('network');
  });
});

describe('duration unknown vs measured zero', () => {
  const session = () => parseSessionsResponse(SESSIONS).data[0];
  const pointSpan: Span = {
    ...SPAN,
    span_id: 'point',
    name: 'tool proposed: Bash',
    parent_span_id: 'closed',
    start_time_ns: 1_700_000_006_000_000_000,
    end_time_ns: 1_700_000_006_000_000_000,
    duration_ms: 0,
    attributes: [SPAN_ATTR('mtl.span.kind', { stringValue: 'tool_proposed' })],
  };
  const openSpan: Span = {
    ...SPAN,
    span_id: 'open',
    name: 'process exec',
    parent_span_id: 'closed',
    start_time_ns: 1_700_000_006_000_000_000,
    end_time_ns: 1_700_000_007_100_000_000,
    duration_ms: 1_100,
    open: true,
    attributes: [SPAN_ATTR('mtl.span.kind', { stringValue: 'process' })],
  };
  const closedSpan: Span = {
    ...SPAN,
    span_id: 'closed',
    parent_span_id: null,
    start_time_ns: 1_700_000_000_000_000_000,
    end_time_ns: 1_700_000_002_400_000_000,
    duration_ms: 2_400,
  };

  it('renders point spans (end == start) as open-ended, never 0 ms', () => {
    const timeline = buildDeckTimeline(session(), [pointSpan], []);
    const entry = timeline.entries[0];
    expect(entry.endNs).toBeNull();
    expect(entry.durationMs).toBeNull();
    expect(entry.open).toBe(true);
  });

  it('renders open spans as unknown even when a finite end sneaks in', () => {
    const timeline = buildDeckTimeline(session(), [openSpan], []);
    expect(timeline.entries[0].durationMs).toBeNull();
    expect(timeline.entries[0].endNs).toBeNull();
  });

  it('keeps a measured duration for a closed span', () => {
    const timeline = buildDeckTimeline(session(), [closedSpan], []);
    expect(timeline.entries[0].durationMs).toBe(2_400);
    expect(timeline.entries[0].open).toBe(false);
  });

  it('filters entries by state lane while keeping the full window', () => {
    const timeline = buildDeckTimeline(
      session(),
      [closedSpan, pointSpan, openSpan],
      [],
      null,
      'tool',
    );
    expect(timeline.entries.map((entry) => entry.spanId)).toEqual(['point']);
    expect(timeline.windowStartNs).toBe(closedSpan.start_time_ns);
  });

  it('flags unknown durations for Agent Prism and leaves closed spans measured', () => {
    const built = buildAgentPrismTraceFromSpans(session(), [closedSpan, pointSpan, openSpan], []);
    const flatten = (spans: typeof built.spans): typeof built.spans =>
      spans.flatMap((span) => [span, ...flatten(span.children ?? [])]);
    const all = flatten(built.spans);
    const unknownFor = (id: string) => {
      const span = all.find((entry) => entry.id === id);
      const attribute = span?.attributes?.find((item) => item.key === 'mtl.duration.unknown');
      return attribute?.value.boolValue;
    };
    expect(unknownFor('closed')).toBe(false);
    expect(unknownFor('point')).toBe(true);
    expect(unknownFor('open')).toBe(true);
  });

  it('applies the same rule to the trajectory-derived fallback', () => {
    const rows =
      parseSessionsResponse(SESSIONS).data.length > 0
        ? parseTrajectoryResponse({
            ...TRAJECTORY,
            data: [
              TRAJECTORY_ROW,
              {
                ...TRAJECTORY_ROW_V1,
                row_id: 'row-point',
                span_id: 'sp-point',
                kind: 'tool_proposed',
                title: 'tool proposed: Bash',
                timestamp_ns: 1_700_000_006_000_000_000,
                end_timestamp_ns: 1_700_000_006_000_000_000,
                duration_ms: 0,
              },
            ],
          }).data
        : [];
    const built = buildAgentPrismTraceFromRows(session(), rows);
    const all = built.spans.flatMap((span) => [span, ...(span.children ?? [])]);
    const point = all.find((span) => span.title === 'tool proposed: Bash');
    const attribute = point?.attributes?.find((item) => item.key === 'mtl.duration.unknown');
    expect(attribute?.value.boolValue).toBe(true);
  });
});

describe('formatting: unknown is — and measured zero stays 0', () => {
  it('formats counts', () => {
    expect(formatInteger(null)).toBe('—');
    expect(formatInteger(undefined)).toBe('—');
    expect(formatInteger(0)).toBe('0');
    expect(formatInteger(4_800)).toBe('4,800');
  });

  it('formats compact rail counts', () => {
    expect(formatCompactInteger(null)).toBe('—');
    expect(formatCompactInteger(999)).toBe('999');
    expect(formatCompactInteger(12_400)).toBe('12k');
    expect(formatCompactInteger(1_400_000)).toBe('1.4M');
  });

  it('formats durations', () => {
    expect(formatDurationMs(null)).toBe('—');
    expect(formatDurationMs(0)).toBe('0 ms');
    expect(formatDurationMs(42)).toBe('42 ms');
    expect(formatDurationMs(9_000)).toBe('9.00 s');
  });

  it('formats cache hit rate without inventing a denominator', () => {
    expect(formatCacheHitRate(null)).toBe('—');
    expect(formatCacheHitRate(0)).toBe('0.0%');
    expect(formatCacheHitRate(0.625)).toBe('62.5%');
  });

  it('formats pairing states without claiming a pairing', () => {
    expect(formatPairing(null)).toBe('—');
    expect(formatPairing('paired')).toBe('已配对');
    expect(formatPairing('ambiguous')).toBe('并发歧义');
    expect(formatPairing('request_only')).toBe('request only');
  });

  it('formats the UTC clock from nanosecond timestamps deterministically', () => {
    expect(formatClockNs(null)).toBe('—');
    expect(formatClockNs(1_700_000_000_000_000_000)).toBe('22:13:20.000');
  });

  it('derives wall clock only when both session bounds exist', () => {
    const session = parseSessionsResponse(SESSIONS).data[0];
    expect(sessionWallMs(session)).toBe(9_000);
    expect(sessionWallMs({ ...session, ended_at_ns: null })).toBeNull();
    expect(sessionTokenTotal(session)).toBe(6_160);
    expect(sessionTokenTotal({ ...session, input_tokens: null, output_tokens: null })).toBeNull();
  });

  it('labels local inference bases without claiming authentication', () => {
    expect(formatAgentBasis('ownexec')).toBe('自有执行');
    expect(formatAgentBasis('ancestorexec')).toBe('祖先执行');
    expect(formatAgentBasis('own_exec')).toBe('自有执行');
    expect(formatAgentBasis('custom')).toBe('custom');
    expect(formatSessionStatus('error')).toBe('错误');
    expect(formatSessionStatus('OK')).toBe('正常');
  });

  it('never exposes the retired L0–L6 ladder', () => {
    const surface = JSON.stringify({
      labels: TRAJECTORY_KIND_LABELS,
      status: formatSessionStatus('error'),
      basis: formatAgentBasis('ownexec'),
    });
    expect(surface).not.toMatch(/\bL[0-6]\b/);
  });
});

describe('fetch helpers', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  function stubFetch(body: unknown, status = 200) {
    const fetchMock = vi.fn(async (_url: string, _init?: RequestInit) => ({
      ok: status >= 200 && status < 300,
      status,
      json: async () => body,
    }));
    vi.stubGlobal('fetch', fetchMock);
    return fetchMock;
  }

  it('requests the run-scoped sessions endpoint and parses it', async () => {
    const fetchMock = stubFetch(SESSIONS);
    const response = await fetchSessions('live');
    expect(fetchMock).toHaveBeenCalledWith('/api/runs/live/sessions', expect.anything());
    expect(response.data[0].session_id).toBe(SESSION.session_id);
  });

  it('builds limit/cursor queries for trajectory and inspector', async () => {
    const fetchMock = stubFetch(TRAJECTORY);
    await fetchTrajectory('live', SESSION.session_id, { limit: 25, cursor: '50' });
    expect(fetchMock.mock.calls[0][0]).toBe(
      `/api/runs/live/sessions/${SESSION.session_id}/trajectory?limit=25&cursor=50`,
    );

    const inspectorFetch = stubFetch(INSPECTOR);
    await fetchInspector('live', SESSION.session_id, { limit: 100 });
    expect(inspectorFetch.mock.calls[0][0]).toBe(
      `/api/runs/live/sessions/${SESSION.session_id}/inspector?limit=100`,
    );
  });

  it('fetches stats and status', async () => {
    const fetchMock = stubFetch(STATS);
    expect((await fetchStats('live', SESSION.session_id)).data.wall_ms).toBe(9_000);

    stubFetch(STATUS);
    expect((await fetchStatus()).runtime.health).toBe('ok');
    expect(fetchMock).toHaveBeenCalled();
  });

  it('fetches the spans projection through the single telemetry parser', async () => {
    const fetchMock = stubFetch(SPANS);
    const response = await fetchSpans('live', SESSION.session_id);
    expect(fetchMock.mock.calls[0][0]).toBe(`/api/runs/live/sessions/${SESSION.session_id}/spans`);
    expect(response.data.spans[1].open).toBe(true);
  });

  it('rejects a non-2xx response with the server message', async () => {
    stubFetch({ message: 'unknown run' }, 404);
    await expect(fetchSessions('nope')).rejects.toBeInstanceOf(TelemetryFetchError);
  });

  it('rejects a response that violates the schema instead of degrading', async () => {
    const bad = clone(SESSIONS) as { data: Array<Record<string, unknown>> };
    bad.data[0].requests = 'many';
    stubFetch(bad);
    await expect(fetchSessions('live')).rejects.toBeInstanceOf(TelemetrySchemaError);
  });
});

// ── P5: cross-run workspace, auth, critical path, grouping ──────────────────

import {
  computeCriticalPath,
  scopeRootIds,
  SPAN_SCOPES,
} from '@/lib/telemetry/critical-path';
import { groupRequestRows, requestDisplayRows } from '@/components/sessions/session-deck-data';
import {
  composableRuns,
  filterWorkspaceSessions,
  fromIndexRow,
  fromSummary,
  matchesSessionQuery,
  mergeWorkspaceSessions,
  readWorkspaceQuery,
  serverSortFor,
  sortWorkspaceSessions,
  unavailableRuns,
  SESSION_SORTS,
} from '@/components/sessions/session-workspace';
import {
  AUTH_TOKEN_STORAGE_KEY,
  TelemetryAuthError,
  TelemetryWarmingError,
  costEstimateTitle,
  formatCostCoverage,
  formatCostEstimate,
  isListPriceEstimate,
  isWarmingError,
  getAuthToken,
  parseActiveRun,
  parseGlobalSessions,
  parseRunsIndex,
  parseSessionDetailResponse,
  parseSessionIndexRow,
  setAuthToken,
  type RunIndexEntry,
} from '@/lib/telemetry/schema';

const RUN: RunIndexEntry = {
  run_id: 'live',
  state: 'running',
  run_status: 'running',
  started_at_ns: null,
  scenario_ids: [],
  artifact_availability: {
    events: true,
    database: false,
    alerts: false,
    correlation_evidence: false,
    evaluation: false,
  },
  final_verdict: null,
};

function archivedRun(runId: string, events: boolean, startedAt: number): RunIndexEntry {
  return {
    ...RUN,
    run_id: runId,
    state: 'final',
    run_status: 'completed',
    started_at_ns: startedAt,
    artifact_availability: { ...RUN.artifact_availability, events },
    final_verdict: { decision: 'ok', severity: null, authority: null, alert_id: null },
  };
}

function sessionWith(overrides: Record<string, unknown>) {
  return {
    ...SESSION,
    cache_read_tokens: null,
    cache_write_tokens: null,
    root_pid: null,
    root_start_ns: null,
    wall_ms: null,
    llm_ms: null,
    tool_sum_ms: null,
    ttft_avg_ms: null,
    ttft_requests: null,
    pairing: null,
    spans: null,
    ...overrides,
  };
}

describe('run index / global sessions parsers (P0 API)', () => {
  it('parses the current bare-array /api/runs shape and an envelope', () => {
    const bare = parseRunsIndex([RUN]);
    expect(bare[0].run_id).toBe('live');
    expect(bare[0].artifact_availability.events).toBe(true);
    expect(bare[0].started_at_ns).toBeNull();
    const enveloped = parseRunsIndex({ data: [archivedRun('r-1', false, 1_700_000_000_000_000_000)] });
    expect(enveloped[0].run_id).toBe('r-1');
    expect(enveloped[0].artifact_availability.events).toBe(false);
  });

  it('rejects a malformed run entry instead of degrading silently', () => {
    expect(() => parseRunsIndex([{ run_id: '', state: 'x', run_status: 'y' }])).toThrow(
      /runs\[0\]\.run_id/,
    );
    expect(() => parseRunsIndex('nope')).toThrow(/runs/);
  });

  it('parses the schema-v3 final_verdict object served by /api/runs', () => {
    const parsed = parseRunsIndex([
      {
        ...RUN,
        state: 'final',
        final_verdict: {
          decision: 'Uncertain',
          severity: 'Warning',
          authority: 'Unavailable',
          alert_id: null,
          triage_tier: 'low',
          boundary_crossings: 4,
        },
      },
    ]);
    expect(parsed[0].final_verdict).toEqual({
      decision: 'Uncertain',
      severity: 'Warning',
      authority: 'Unavailable',
      alert_id: null,
      triage_tier: 'low',
      boundary_crossings: 4,
    });
  });

  it('accepts the legacy string final_verdict form', () => {
    const parsed = parseRunsIndex([{ ...RUN, final_verdict: 'ok' }]);
    expect(parsed[0].final_verdict).toEqual({
      decision: 'ok',
      severity: null,
      authority: null,
      alert_id: null,
    });
  });

  it('parses /api/runs/active (null and wrapped data)', () => {
    expect(parseActiveRun({ data: null })).toBeNull();
    expect(parseActiveRun(null)).toBeNull();
    expect(parseActiveRun(RUN)?.run_id).toBe('live');
    expect(parseActiveRun({ data: RUN })?.run_id).toBe('live');
  });

  const INDEX_ROW = {
    run_id: 'live',
    session_id: 's-alpha',
    agent: { id: 'claude_code', name: 'Claude Code', basis: 'own_exec' },
    model: 'claude-opus-5-5',
    status: 'completed',
    requests: 3,
    input_tokens: 1_200,
    output_tokens: 340,
    wall_ms: 9_000,
    pairing: 'paired',
    spans: 12,
    started_at_ns: 1_700_000_000_000_000_000,
  };

  it('parses the /api/sessions index (frozen §9.5 shape) with keyset cursor', () => {
    const parsed = parseGlobalSessions({
      schema: 'mtagentlens.sessions-index/v1',
      data: [INDEX_ROW],
      next_cursor: 'cursor-1',
      exhausted: false,
      diagnostics: {
        ...DIAGNOSTICS_RAW,
        warming: true,
        window_truncated: false,
      },
    });
    expect(parsed.rows).toHaveLength(1);
    expect(parsed.rows[0].run_id).toBe('live');
    expect(parsed.rows[0].requests).toBe(3);
    expect(parsed.rows[0].pairing).toBe('paired');
    expect(parsed.next_cursor).toBe('cursor-1');
    expect(parsed.exhausted).toBe(false);
    expect(parsed.diagnostics?.warming).toBe(true);
    expect(parsed.diagnostics?.window_truncated).toBe(false);

    const bare = parseGlobalSessions([{ ...INDEX_ROW, run_id: 'r-2', session_id: 'b' }]);
    expect(bare.rows[0].run_id).toBe('r-2');
    expect(bare.next_cursor).toBeNull();
  });

  it('rejects an unknown index schema and malformed rows (single DTO entry)', () => {
    expect(() =>
      parseGlobalSessions({ schema: 'mtagentlens.sessions-index/v2', data: [] }),
    ).toThrow(/unexpected sessions index schema/);
    expect(() => parseGlobalSessions({ data: [{ session_id: 'x' }] })).toThrow(
      /global_sessions\[0\]/,
    );
    expect(() => parseSessionIndexRow({ ...INDEX_ROW, requests: '3' })).toThrow(
      /session_index\.requests/,
    );
  });

  it('parses the full session detail envelope (index → full summary)', () => {
    const detail = parseSessionDetailResponse({
      schema: TELEMETRY_SCHEMA,
      run_id: 'live',
      session_id: SESSION.session_id,
      diagnostics: DIAGNOSTICS_RAW,
      data: SESSION_V1,
    });
    expect(detail.data.session_id).toBe(SESSION.session_id);
    expect(detail.data.profile).toBe('S1');
    expect(detail.data.derivation).toBe('agent_root');
  });

  it('parses diagnostics.spans_truncated when served', () => {
    const payload = clone(SPANS) as { diagnostics: Record<string, unknown> };
    payload.diagnostics.spans_truncated = true;
    expect(parseSpansResponse(payload).diagnostics.spans_truncated).toBe(true);
    expect(parseSpansResponse(SPANS).diagnostics.spans_truncated).toBeNull();
  });
});

describe('auth states (401/403 → explicit token gate, never fake zeros)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('throws TelemetryAuthError for 401 and 403', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => ({ ok: false, status: 401, json: async () => ({ message: 'token required' }) })),
    );
    await expect(fetchSessions('live')).rejects.toBeInstanceOf(TelemetryAuthError);
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => ({ ok: false, status: 403, json: async () => ({}) })),
    );
    await expect(fetchSessions('live')).rejects.toMatchObject({ status: 403 });
  });

  it('sends the sessionStorage bearer token and never puts it in the URL', async () => {
    const store = new Map<string, string>();
    vi.stubGlobal('window', {
      sessionStorage: {
        getItem: (key: string) => store.get(key) ?? null,
        setItem: (key: string, value: string) => store.set(key, value),
        removeItem: (key: string) => store.delete(key),
      },
    });
    setAuthToken('secret-token');
    expect(getAuthToken()).toBe('secret-token');
    expect(store.get(AUTH_TOKEN_STORAGE_KEY)).toBe('secret-token');

    const fetchMock = vi.fn(async (_url: string, _init?: RequestInit) => ({
      ok: true,
      status: 200,
      json: async () => SESSIONS,
    }));
    vi.stubGlobal('fetch', fetchMock);
    await fetchSessions('live');
    const [, init] = fetchMock.mock.calls[0];
    expect((init?.headers as Record<string, string>).Authorization).toBe('Bearer secret-token');
    expect(String(fetchMock.mock.calls[0][0])).not.toContain('secret-token');

    setAuthToken(null);
    expect(getAuthToken()).toBeNull();
  });

  it('maps 503 warming to a transient warming error, not an empty deck', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => ({
        ok: false,
        status: 503,
        json: async () => ({ error: 'warming', warming: true, diagnostics: { warming: true } }),
      })),
    );
    await expect(fetchSessions('live')).rejects.toBeInstanceOf(TelemetryWarmingError);
    try {
      await fetchSessions('live');
    } catch (error) {
      expect(isWarmingError(error)).toBe(true);
      expect((error as Error).message).toContain('warming');
    }
  });

  it('formats list-price estimates with coverage and never fakes $0.00', () => {
    expect(formatCostEstimate(null)).toBe('—');
    expect(formatCostEstimate({ cost_micros: null, cost_currency: null, cost_kind: null })).toBe('—');
    // A measured/priced zero is real.
    expect(
      formatCostEstimate({ cost_micros: 0, cost_currency: 'USD', cost_kind: 'list_price_estimate' }),
    ).toBe('$0.00 est.');
    // Tiny but non-zero is not rounded to free.
    expect(
      formatCostEstimate({
        cost_micros: 420,
        cost_currency: 'USD',
        cost_kind: 'list_price_estimate',
      }),
    ).toBe('< $0.01 est.');
    expect(
      formatCostEstimate({
        cost_micros: 1_234_000,
        cost_currency: 'USD',
        cost_kind: 'list_price_estimate',
      }),
    ).toBe('$1.23 est.');
    expect(
      formatCostEstimate({
        cost_micros: 1_234_000,
        cost_currency: 'EUR',
        cost_kind: 'list_price_estimate',
      }),
    ).toBe('EUR 1.23 est.');
    expect(formatCostCoverage(3, 4)).toBe('priced 3/4');
    expect(formatCostCoverage(null, 4)).toBe('priced —');
    expect(formatCostCoverage(2, null)).toBe('priced 2');
    expect(isListPriceEstimate({ cost_kind: 'list_price_estimate' })).toBe(true);
    expect(isListPriceEstimate({ cost_kind: 'billed' })).toBe(false);
    expect(costEstimateTitle(null)).toContain('未知');
    expect(
      costEstimateTitle({
        cost_micros: 1_234_000,
        cost_currency: 'USD',
        cost_kind: 'list_price_estimate',
        cost_price_version: '2026-11-01',
      }),
    ).toContain('不是账单');
  });
});

describe('critical path (witnessed durations only)', () => {
  const START = 1_700_000_000_000_000_000;
  const base = (overrides: Partial<Span>): Span => {
    const duration = overrides.duration_ms === undefined ? 1_000 : overrides.duration_ms;
    const end =
      duration == null
        ? null
        : START + Math.round((duration as number) * 1_000_000);
    return {
      trace_id: 't',
      span_id: 'x',
      parent_span_id: null,
      name: 'x',
      kind: 'INTERNAL',
      start_time_ns: START,
      end_time_ns: end,
      duration_ms: 1_000,
      status: { code: 'OK', message: null },
      attributes: [],
      events: [],
      mtl_observation_id: null,
      open: false,
      ...overrides,
      ...(overrides.duration_ms === undefined ? {} : { end_time_ns: end }),
    };
  };

  it('finds the longest witnessed root→leaf chain and reports complete', () => {
    const spans = [
      base({ span_id: 'root', duration_ms: 100 }),
      base({ span_id: 'a', parent_span_id: 'root', duration_ms: 60 }),
      base({ span_id: 'a1', parent_span_id: 'a', duration_ms: 30 }),
      base({ span_id: 'b', parent_span_id: 'root', duration_ms: 20 }),
    ];
    const result = computeCriticalPath(spans);
    expect(result.state).toBe('complete');
    expect(result.totalMs).toBe(100);
    expect(result.spanIds).toEqual(['root', 'a', 'a1']);
    expect(result.unknownCount).toBe(0);
    expect(result.witnessedCount).toBe(4);
  });

  it('excludes unknown durations and reports partial (never 0)', () => {
    const spans = [
      base({ span_id: 'root', duration_ms: 100 }),
      base({ span_id: 'a', parent_span_id: 'root', duration_ms: null, end_time_ns: null, open: true }),
      base({ span_id: 'a1', parent_span_id: 'a', duration_ms: 30 }),
    ];
    const result = computeCriticalPath(spans);
    expect(result.state).toBe('partial');
    expect(result.totalMs).toBe(100);
    expect(result.unknownCount).toBe(1);
    expect(result.spanIds).toEqual(['root', 'a', 'a1']);
  });

  it('returns unknown (null total) when nothing is witnessed', () => {
    const spans = [
      base({ span_id: 'root', duration_ms: null, end_time_ns: null, open: true }),
      base({ span_id: 'a', parent_span_id: 'root', duration_ms: null, end_time_ns: null, open: true }),
    ];
    const result = computeCriticalPath(spans);
    expect(result.state).toBe('unknown');
    expect(result.totalMs).toBeNull();
    expect(result.witnessedCount).toBe(0);
  });
});

describe('span scope (All / Root / Entrypoint)', () => {
  const base = (overrides: Partial<Span>): Span => ({
    trace_id: 't',
    span_id: 'x',
    parent_span_id: null,
    name: 'x',
    kind: 'INTERNAL',
    start_time_ns: 1_700_000_000_000_000_000,
    end_time_ns: 1_700_000_001_000_000_000,
    duration_ms: 1_000,
    status: { code: 'OK', message: null },
    attributes: [],
    events: [],
    mtl_observation_id: null,
    open: false,
    ...overrides,
  });

  const spans = [
    base({ span_id: 'root', attributes: [{ key: 'mtl.span.kind', value: { stringValue: 'session' } }] }),
    base({
      span_id: 'request',
      parent_span_id: 'root',
      attributes: [{ key: 'mtl.span.kind', value: { stringValue: 'request' } }],
    }),
    base({
      span_id: 'tool',
      parent_span_id: 'request',
      attributes: [{ key: 'mtl.span.kind', value: { stringValue: 'tool_proposed' } }],
    }),
  ];

  it('keeps all roots / only parentless roots / re-roots at request spans', () => {
    expect(SPAN_SCOPES).toEqual(['all', 'root', 'entrypoint']);
    expect(scopeRootIds(spans, 'all')).toBeNull();
    expect(Array.from(scopeRootIds(spans, 'root') ?? [])).toEqual(['root']);
    expect(Array.from(scopeRootIds(spans, 'entrypoint') ?? [])).toEqual(['request']);
  });
});

describe('request ledger grouping by witnessed parent_span_id', () => {
  const rowBase: TrajectoryRow = {
    row_id: 'row',
    kind: 'effect',
    timestamp_ns: 1_700_000_000_000_000_000,
    status: 'observed',
    title: 'title',
    detail: null,
    model: null,
    input_tokens: null,
    output_tokens: null,
    tool_name: null,
    agent: null,
    span_id: 'sp',
    end_timestamp_ns: null,
    duration_ms: null,
    ttft_ms: null,
    parent_span_id: null,
    pairing: null,
    tool_call_id: null,
    provenance: null,
    cost_micros: null,
    cost_currency: null,
    cost_kind: null,
    cost_price_version: null,
  };
  const request: TrajectoryRow = {
    ...rowBase,
    row_id: 'req',
    span_id: 'sp-req',
    kind: 'request',
    duration_ms: 1_200,
    end_timestamp_ns: rowBase.timestamp_ns + 1_200_000_000,
  };
  const tool: TrajectoryRow = {
    ...rowBase,
    row_id: 'tool',
    span_id: 'sp-tool',
    kind: 'tool_proposed',
    parent_span_id: 'sp-req',
    timestamp_ns: request.timestamp_ns + 1,
  };
  const dispatch: TrajectoryRow = {
    ...tool,
    row_id: 'dispatch',
    span_id: 'sp-dispatch',
    kind: 'tool_dispatched',
    parent_span_id: 'sp-tool',
    timestamp_ns: request.timestamp_ns + 2,
  };
  const orphan: TrajectoryRow = { ...rowBase, row_id: 'orphan', span_id: 'sp-orphan' };

  it('attaches descendants to their request with witnessed depth, leaves orphans unassigned', () => {
    const grouped = groupRequestRows([request, tool, dispatch, orphan]);
    expect(grouped.groups).toHaveLength(1);
    expect(grouped.groups[0].children.map((child) => [child.row.row_id, child.depth])).toEqual([
      ['tool', 1],
      ['dispatch', 2],
    ]);
    expect(grouped.unassigned.map((row) => row.row_id)).toEqual(['orphan']);
    expect(grouped.witnessed).toBe(true);
  });

  it('builds display rows only for expanded groups', () => {
    const grouped = groupRequestRows([request, tool, dispatch]);
    expect(requestDisplayRows(grouped, new Set()).map((row) => row.type)).toEqual(['request']);
    expect(
      requestDisplayRows(grouped, new Set(['sp-req'])).map((row) =>
        row.type === 'child' ? row.row.row_id : 'request',
      ),
    ).toEqual(['request', 'tool', 'dispatch']);
  });

  it('does not guess grouping without parent links', () => {
    const noLink = { ...tool, parent_span_id: null };
    const grouped = groupRequestRows([request, noLink]);
    expect(grouped.groups[0].children).toHaveLength(0);
    expect(grouped.unassigned).toHaveLength(1);
    expect(grouped.witnessed).toBe(false);
  });
});

describe('workspace search / sort / URL state', () => {
  const sessions = [
    fromSummary(
      sessionWith({ run_id: 'live', session_id: 's-alpha', requests: 3, input_tokens: 1_000, output_tokens: 200, agent: { id: 'claude_code', name: 'Claude Code', basis: 'own_exec' }, model: 'claude-opus-5-5', wall_ms: 9_000, errors: 1 }) as SessionSummary,
    ),
    fromSummary(
      sessionWith({ run_id: 'r-2', session_id: 's-beta', requests: 9, input_tokens: null, output_tokens: null, agent: { id: 'codex_cli', name: 'Codex CLI', basis: 'ancestor_exec' }, model: 'gpt-5-codex', wall_ms: 2_000, errors: 0 }) as SessionSummary,
    ),
  ];

  it('searches literal substrings across agent, model, run and session ids', () => {
    expect(matchesSessionQuery(sessions[0], 'claude')).toBe(true);
    expect(matchesSessionQuery(sessions[0], 'CLAUDE-OPUS')).toBe(true);
    expect(matchesSessionQuery(sessions[0], 's-alpha')).toBe(true);
    expect(matchesSessionQuery(sessions[0], 'r-2')).toBe(false);
    expect(filterWorkspaceSessions(sessions, 'codex')).toEqual([sessions[1]]);
    expect(filterWorkspaceSessions(sessions, '')).toHaveLength(2);
  });

  it('sorts by tokens/requests/wall/errors with null-last semantics', () => {
    expect(sortWorkspaceSessions(sessions, 'tokens')[0].session_id).toBe('s-alpha');
    expect(sortWorkspaceSessions(sessions, 'requests')[0].session_id).toBe('s-beta');
    expect(sortWorkspaceSessions(sessions, 'wall')[0].session_id).toBe('s-alpha');
    expect(sortWorkspaceSessions(sessions, 'errors')[0].session_id).toBe('s-alpha');
    expect(serverSortFor('tokens')).toBe('started_desc');
    expect(serverSortFor('requests')).toBe('requests_desc');
    expect(SESSION_SORTS).toEqual(['tokens', 'requests', 'wall', 'errors']);
    // Deterministic: no mutation of the input.
    expect(sessions.map((session) => session.session_id)).toEqual(['s-alpha', 's-beta']);
  });

  it('keeps index-subset fields unknown instead of fabricating zeros', () => {
    const item = fromIndexRow({
      run_id: 'live',
      session_id: 's-index',
      agent: null,
      model: null,
      status: 'running',
      requests: 0,
      input_tokens: null,
      output_tokens: null,
      wall_ms: null,
      pairing: 'unavailable',
      spans: 0,
      started_at_ns: null,
    });
    expect(item.summary).toBeNull();
    expect(item.requests).toBe(0);
    expect(sortWorkspaceSessions([item], 'errors')).toHaveLength(1);
    expect(filterWorkspaceSessions([item], 's-index')).toHaveLength(1);
  });

  it('dedupes (run_id, session_id) and caps the workspace', () => {
    const merged = mergeWorkspaceSessions([sessions[0], sessions[0], sessions[1]]);
    expect(merged).toHaveLength(2);
  });

  it('parses URL state and defaults invalid sort to tokens', () => {
    const params = new URLSearchParams('run=all&q=%20claude%20&sort=wall');
    const parsed = readWorkspaceQuery(params);
    expect(parsed.run).toBe('');
    expect(parsed.query).toBe('claude');
    expect(parsed.sort).toBe('wall');
    const invalid = readWorkspaceQuery(new URLSearchParams('run=&q=&sort=bogus'));
    expect(invalid.run).toBe('');
    expect(invalid.sort).toBe('tokens');
  });

  it('orders composable runs (live first, events only) and surfaces unavailable runs', () => {
    const runs = [
      archivedRun('r-old', true, 1),
      archivedRun('r-new', true, 3),
      archivedRun('r-no-events', false, 2),
      RUN,
    ];
    const composable = composableRuns(runs).map((run) => run.run_id);
    expect(composable[0]).toBe('live');
    expect(composable).toContain('r-new');
    expect(composable).not.toContain('r-no-events');
    expect(unavailableRuns(runs).map((run) => run.run_id)).toEqual(['r-no-events']);
  });
});

describe('trace scope re-rooting + critical path attribute', () => {
  const session = () => parseSessionsResponse(SESSIONS).data[0];
  const mk = (overrides: Partial<Span>): Span => ({
    trace_id: 't',
    span_id: 'x',
    parent_span_id: null,
    name: 'x',
    kind: 'INTERNAL',
    start_time_ns: 1_700_000_000_000_000_000,
    end_time_ns: 1_700_000_001_000_000_000,
    duration_ms: 1_000,
    status: { code: 'OK', message: null },
    attributes: [],
    events: [],
    mtl_observation_id: null,
    open: false,
    ...overrides,
  });

  it('re-roots the forest at the scoped entrypoint and keeps descendants', () => {
    const spans = [
      mk({ span_id: 'root', attributes: [{ key: 'mtl.span.kind', value: { stringValue: 'session' } }] }),
      mk({ span_id: 'process', parent_span_id: 'root' }),
      mk({
        span_id: 'request',
        parent_span_id: 'process',
        attributes: [{ key: 'mtl.span.kind', value: { stringValue: 'request' } }],
      }),
      mk({ span_id: 'tool', parent_span_id: 'request', duration_ms: 100 }),
    ];
    const scoped = buildAgentPrismTraceFromSpans(session(), spans, [], {
      rootSpanIds: new Set(['request']),
    });
    expect(scoped.traceRecord.spansCount).toBe(2);
    const root = scoped.spans[0];
    expect(root.title).toBe('x');
    expect(root.children?.map((child) => child.id)).toContain('tool');
  });

  it('marks only witnessed critical-path spans with mtl.critical_path', () => {
    const spans = [mk({ span_id: 'root' }), mk({ span_id: 'a', parent_span_id: 'root' })];
    const built = buildAgentPrismTraceFromSpans(session(), spans, [], {
      criticalPathIds: ['root'],
    });
    const all = built.spans.flatMap((span) => [span, ...(span.children ?? [])]);
    const attr = (id: string) =>
      all
        .find((span) => span.id === id)
        ?.attributes?.find((attribute) => attribute.key === 'mtl.critical_path')?.value.boolValue;
    expect(attr('root')).toBe(true);
    expect(attr('a')).toBeUndefined();
  });
});
