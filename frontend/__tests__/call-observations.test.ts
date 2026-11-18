import { readFileSync } from 'node:fs';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  CALLS_SCHEMA,
  CALL_OBSERVATION_SCHEMA,
  CallObservationSchemaError,
  buildCallsMetadataExport,
  filterObservations,
  formatCount,
  formatDurationNs,
  formatTimestampNs,
  parseCallsSnapshot,
  summarizeUsage,
} from '@/lib/call-observations';
import { api } from '@/lib/api';

const OBSERVATION = {
  schema: CALL_OBSERVATION_SCHEMA,
  protocol: 'anthropic',
  kind: 'llm_response',
  status: 'completed',
  model: 'synthetic-model',
  operation: 'generate',
  response_id: 'synthetic-response',
  rpc_id: null,
  input_tokens: 10,
  output_tokens: 2,
  cache_creation_input_tokens: null,
  cache_read_input_tokens: null,
  tool_names: ['Read'],
  finish_reasons: ['tool_use'],
  streaming: false,
  latency_ns: null,
  ttft_ns: null,
};

function rawEntry(
  id = 'run:1:0',
  observation: Record<string, unknown> = {},
  extra: Record<string, unknown> = {},
) {
  return {
    id,
    timestamp_ns: '1700000000000000000',
    pid: 42,
    comm: 'synthetic-agent',
    source: 'http_parser',
    observation: { ...OBSERVATION, ...observation },
    ...extra,
  };
}

const AGENT = {
  id: 'claude_code',
  display_name: 'Claude Code',
  basis: 'ancestor_exec',
  depth: 1,
};

function rawSnapshot(observations: unknown[] = [rawEntry()], overrides: object = {}) {
  return {
    schema: CALLS_SCHEMA,
    scope: 'events_artifact',
    observations,
    total_observations: observations.length,
    omitted_observations: 0,
    incomplete_tail: false,
    rotated_logs_included: false,
    ...overrides,
  };
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe('parseCallsSnapshot', () => {
  it('parses the exact calls snapshot shape and keeps decimal timestamp strings', () => {
    const snapshot = parseCallsSnapshot(rawSnapshot());
    expect(snapshot.schema).toBe(CALLS_SCHEMA);
    expect(snapshot.scope).toBe('events_artifact');
    expect(snapshot.observations).toHaveLength(1);
    const record = snapshot.observations[0];
    expect(record.timestamp_ns).toBe('1700000000000000000');
    expect(record.observation.protocol).toBe('anthropic');
    expect(record.observation.kind).toBe('llm_response');
    expect(record.observation.status).toBe('completed');
    expect(record.observation.input_tokens).toEqual({ state: 'known', value: 10 });
    expect(record.observation.cache_read_input_tokens).toEqual({ state: 'unknown' });
    expect(record.observation.latency_ns).toEqual({ state: 'unknown' });
    expect(formatTimestampNs(record.timestamp_ns)).toBe('2023-11-14 22:13:20.000');
  });

  it('defaults the optional process-fact truncation flag and parses it when present', () => {
    expect(parseCallsSnapshot(rawSnapshot()).process_facts_truncated).toBe(false);
    expect(
      parseCallsSnapshot(rawSnapshot([], { process_facts_truncated: true }))
        .process_facts_truncated,
    ).toBe(true);
  });

  it('distinguishes unknown, actual zero and unsafe numeric counters', () => {
    const snapshot = parseCallsSnapshot(
      rawSnapshot([
        rawEntry('zero', { input_tokens: 0, output_tokens: null }),
        rawEntry('unsafe', {
          input_tokens: 9007199254740993,
          output_tokens: 2,
          latency_ns: 9007199254740993,
        }),
      ]),
    );
    const [zero, unsafe] = snapshot.observations;
    expect(zero.observation.input_tokens).toEqual({ state: 'known', value: 0 });
    expect(zero.observation.output_tokens).toEqual({ state: 'unknown' });
    expect(unsafe.observation.input_tokens).toEqual({ state: 'unrepresentable' });
    expect(unsafe.observation.output_tokens).toEqual({ state: 'known', value: 2 });
    expect(unsafe.observation.latency_ns).toEqual({ state: 'unrepresentable' });
    expect(formatCount(zero.observation.input_tokens)).toBe('0');
    expect(formatCount(zero.observation.output_tokens)).toBe('未知');
    expect(formatCount(unsafe.observation.input_tokens)).toBe('无法精确表示');
    expect(formatDurationNs(unsafe.observation.latency_ns)).toBe('无法精确表示');
  });

  it.each([
    ['wrong envelope schema', rawSnapshot([], { schema: 'mtagentlens.calls/v2' })],
    ['unknown scope', rawSnapshot([], { scope: 'database' })],
    ['unknown protocol', rawSnapshot([rawEntry('x', { protocol: 'cohere' })])],
    ['unknown kind', rawSnapshot([rawEntry('x', { kind: 'tool_result' })])],
    ['unknown status', rawSnapshot([rawEntry('x', { status: 'success' })])],
    ['numeric timestamp', rawSnapshot([{ ...rawEntry(), timestamp_ns: 1700000000000000000 }])],
    ['non-array observations', rawSnapshot('nope' as unknown as unknown[])],
    ['missing coverage flag', rawSnapshot([], { incomplete_tail: undefined })],
    ['negative count', rawSnapshot([rawEntry('x', { input_tokens: -1 })])],
    ['fractional count', rawSnapshot([rawEntry('x', { output_tokens: 1.5 })])],
    ['bad rpc id type', rawSnapshot([rawEntry('x', { rpc_id: { type: 'uuid', value: 'a' } })])],
    [
      'non-decimal rpc number',
      rawSnapshot([rawEntry('x', { rpc_id: { type: 'number', value: '1.2' } })]),
    ],
    [
      'fractional negative rpc number',
      rawSnapshot([rawEntry('x', { rpc_id: { type: 'number', value: '-1.5' } })]),
    ],
    [
      'exponent rpc number',
      rawSnapshot([rawEntry('x', { rpc_id: { type: 'number', value: '1e3' } })]),
    ],
    [
      'plus-signed rpc number',
      rawSnapshot([rawEntry('x', { rpc_id: { type: 'number', value: '+7' } })]),
    ],
    ['bad observation schema', rawSnapshot([rawEntry('x', { schema: 'other' })])],
    ['missing streaming flag', rawSnapshot([rawEntry('x', { streaming: undefined })])],
    ['missing tool_names', rawSnapshot([rawEntry('x', { tool_names: undefined })])],
    ['missing finish_reasons', rawSnapshot([rawEntry('x', { finish_reasons: undefined })])],
    ['missing tool_names array value', rawSnapshot([rawEntry('x', { tool_names: null })])],
    ['duplicate observation ids', rawSnapshot([rawEntry('dup'), rawEntry('dup')])],
    [
      'total that ignores omitted records',
      rawSnapshot([rawEntry('x')], { total_observations: 2, omitted_observations: 0 }),
    ],
    [
      'retained rows above the 1000-record cap',
      rawSnapshot(Array.from({ length: 1001 }, (_, index) => rawEntry(`cap-${index}`))),
    ],
  ])('rejects %s instead of reporting a zero-success snapshot', (_name, raw) => {
    expect(() => parseCallsSnapshot(raw)).toThrow(CallObservationSchemaError);
  });

  it('accepts a valid empty artifact response as empty, not unavailable', () => {
    const snapshot = parseCallsSnapshot(rawSnapshot([]));
    expect(snapshot.observations).toEqual([]);
    expect(snapshot.total_observations).toEqual({ state: 'known', value: 0 });
  });

  it('accepts exactly 1000 retained rows and reconciles total = retained + omitted', () => {
    const rows = Array.from({ length: 1000 }, (_, index) => rawEntry(`cap-${index}`));
    const snapshot = parseCallsSnapshot(
      rawSnapshot(rows, { total_observations: 1003, omitted_observations: 3 }),
    );
    expect(snapshot.observations).toHaveLength(1000);
    expect(snapshot.total_observations).toEqual({ state: 'known', value: 1003 });
    expect(snapshot.omitted_observations).toEqual({ state: 'known', value: 3 });
  });

  it('keeps unsafe or absent coverage counts unknown instead of fabricating precision', () => {
    const snapshot = parseCallsSnapshot(
      rawSnapshot([rawEntry()], {
        total_observations: 9007199254740993,
        omitted_observations: null,
      }),
    );
    expect(snapshot.total_observations).toEqual({ state: 'unrepresentable' });
    expect(snapshot.omitted_observations).toEqual({ state: 'unknown' });
  });

  it('parses a known agent hint and keeps absent/null agent as null', () => {
    const snapshot = parseCallsSnapshot(
      rawSnapshot([
        rawEntry('known', {}, { agent: AGENT }),
        rawEntry('absent'),
        rawEntry('null', {}, { agent: null }),
      ]),
    );
    expect(snapshot.observations[0].agent).toEqual(AGENT);
    expect(snapshot.observations[1].agent).toBeNull();
    expect(snapshot.observations[2].agent).toBeNull();
  });

  it('accepts every documented agent match basis', () => {
    const bases = ['own_exec', 'own_comm', 'ancestor_exec', 'ancestor_comm', 'event_comm'];
    const snapshot = parseCallsSnapshot(
      rawSnapshot(
        bases.map((basis, index) => rawEntry(`basis-${index}`, {}, { agent: { ...AGENT, basis } })),
      ),
    );
    expect(snapshot.observations.map((entry) => entry.agent?.basis)).toEqual(bases);
  });

  it.each([
    ['unknown basis', { ...AGENT, basis: 'kernel_trace' }],
    ['missing basis', { id: AGENT.id, display_name: AGENT.display_name, depth: 1 }],
    ['fractional depth', { ...AGENT, depth: 1.5 }],
    ['negative depth', { ...AGENT, depth: -1 }],
    ['string depth', { ...AGENT, depth: '1' }],
    ['missing depth', { id: AGENT.id, display_name: AGENT.display_name, basis: AGENT.basis }],
    ['empty id', { ...AGENT, id: '' }],
    ['empty display_name', { ...AGENT, display_name: '' }],
    ['non-object agent', 'claude_code'],
  ])('rejects an agent hint with %s instead of silently dropping it', (_name, agent) => {
    expect(() => parseCallsSnapshot(rawSnapshot([rawEntry('bad', {}, { agent })]))).toThrow(
      CallObservationSchemaError,
    );
  });
});

describe('summarizeUsage', () => {
  it('aggregates only representable samples and reports per-field coverage', () => {
    const snapshot = parseCallsSnapshot(
      rawSnapshot([
        rawEntry('a', { input_tokens: 0, output_tokens: 2, cache_read_input_tokens: 7 }),
        rawEntry('b', { input_tokens: 10, output_tokens: null }),
        rawEntry('c', { input_tokens: null, output_tokens: 9007199254740993 }),
        rawEntry('d', { input_tokens: 9007199254740993 }),
      ]),
    );
    const usage = summarizeUsage(snapshot.observations);
    expect(usage.sample_count).toBe(4);
    expect(usage.fields.input_tokens).toEqual({
      sum: BigInt(10),
      known: 2,
      unknown: 1,
      unrepresentable: 1,
    });
    expect(usage.fields.output_tokens).toEqual({
      sum: BigInt(4),
      known: 2,
      unknown: 1,
      unrepresentable: 1,
    });
    expect(usage.fields.cache_read_input_tokens).toEqual({
      sum: BigInt(7),
      known: 1,
      unknown: 3,
      unrepresentable: 0,
    });
  });

  it('reports zero-coverage instead of a fabricated zero total', () => {
    const snapshot = parseCallsSnapshot(rawSnapshot([rawEntry('x', { input_tokens: null })]));
    const usage = summarizeUsage(snapshot.observations);
    expect(usage.fields.input_tokens).toEqual({
      sum: BigInt(0),
      known: 0,
      unknown: 1,
      unrepresentable: 0,
    });
  });
});

describe('filterObservations', () => {
  const snapshot = parseCallsSnapshot(
    rawSnapshot([
      rawEntry(
        'a',
        {
          protocol: 'anthropic',
          model: 'claude-x',
          tool_names: ['Read'],
        },
        { agent: AGENT },
      ),
      rawEntry(
        'b',
        {
          protocol: 'mcp',
          kind: 'mcp_response',
          model: null,
          tool_names: ['search'],
          response_id: null,
        },
        {
          agent: {
            id: 'openclaw',
            display_name: 'OpenClaw',
            basis: 'own_comm',
            depth: 0,
          },
        },
      ),
      rawEntry('c', {
        protocol: 'openai_chat',
        model: 'gpt-x',
        operation: 'generate',
        response_id: 'resp-9',
        tool_names: [],
      }),
    ]),
  );

  it('filters by protocol, process and text without changing the source records', () => {
    expect(
      filterObservations(snapshot.observations, {
        protocol: 'mcp',
        process: 'all',
        agent: 'all',
        text: '',
      }),
    ).toHaveLength(1);
    expect(
      filterObservations(snapshot.observations, {
        protocol: 'all',
        process: 'synthetic-agent',
        agent: 'all',
        text: '',
      }),
    ).toHaveLength(3);
    expect(
      filterObservations(snapshot.observations, {
        protocol: 'all',
        process: 'all',
        agent: 'all',
        text: 'read',
      }),
    ).toHaveLength(1);
    expect(
      filterObservations(snapshot.observations, {
        protocol: 'openai_chat',
        process: 'all',
        agent: 'all',
        text: 'resp-9',
      }),
    ).toHaveLength(1);
    expect(
      filterObservations(snapshot.observations, {
        protocol: 'anthropic',
        process: 'all',
        agent: 'all',
        text: 'search',
      }),
    ).toHaveLength(0);
  });

  it('filters by agent id and joins agent id/display_name into text search', () => {
    expect(
      filterObservations(snapshot.observations, {
        protocol: 'all',
        process: 'all',
        agent: 'claude_code',
        text: '',
      }),
    ).toEqual([snapshot.observations[0]]);
    expect(
      filterObservations(snapshot.observations, {
        protocol: 'all',
        process: 'all',
        agent: 'not-a-known-agent',
        text: '',
      }),
    ).toHaveLength(0);
    expect(
      filterObservations(snapshot.observations, {
        protocol: 'all',
        process: 'all',
        agent: 'all',
        text: 'openclaw',
      }),
    ).toEqual([snapshot.observations[1]]);
    expect(
      filterObservations(snapshot.observations, {
        protocol: 'all',
        process: 'all',
        agent: 'all',
        text: 'claude code',
      }),
    ).toEqual([snapshot.observations[0]]);
  });
});

describe('buildCallsMetadataExport', () => {
  it('exports only validated metadata from the same records and drops unvalidated payload keys', () => {
    const raw = rawSnapshot([
      rawEntry(
        'run:1:0',
        {
          body: 'secret request body',
          args: { token: 'secret' },
          headers: { authorization: 'secret' },
        },
        { agent: AGENT },
      ),
    ]);
    const snapshot = parseCallsSnapshot(raw);
    const exported = JSON.parse(buildCallsMetadataExport(snapshot, 'run-1'));
    const text = JSON.stringify(exported);
    expect(text).not.toContain('secret');
    expect(exported.run_id).toBe('run-1');
    expect(exported.schema).toBe('mtagentlens.calls-view/v1');
    expect(exported.source_schema).toBe(CALLS_SCHEMA);
    expect(exported.observations[0].observation.schema).toBe(
      'mtagentlens.call-observation-view/v1',
    );
    expect(exported.observations[0].observation.source_schema).toBe(
      'mtagentlens.call-observation/v1',
    );
    expect(exported.scope).toBe('events_artifact');
    expect(exported.observations).toHaveLength(1);
    expect(exported.observations[0].observation.input_tokens).toEqual({
      state: 'known',
      value: 10,
    });
    expect(exported.observations[0].agent).toEqual(AGENT);
    expect(exported.observations[0].observation).not.toHaveProperty('agent');
    expect(exported.coverage.total_observations).toEqual({ state: 'known', value: 1 });
  });

  it('exports a null agent for a row whose agent hint is absent', () => {
    const snapshot = parseCallsSnapshot(rawSnapshot([rawEntry('unknown')]));
    const exported = JSON.parse(buildCallsMetadataExport(snapshot, 'run-1'));
    expect(exported.observations[0].agent).toBeNull();
  });
});

it('preserves signed integer MCP ids independently of string ids', () => {
  const snapshot = parseCallsSnapshot(
    rawSnapshot([
      rawEntry('negative-number', {
        protocol: 'mcp',
        kind: 'mcp_request',
        rpc_id: { type: 'number', value: '-7' },
      }),
      rawEntry('negative-string', {
        protocol: 'mcp',
        kind: 'mcp_request',
        rpc_id: { type: 'string', value: '-7' },
      }),
    ]),
  );
  expect(snapshot.observations[0].observation.rpc_id).toEqual({ type: 'number', value: '-7' });
  expect(snapshot.observations[1].observation.rpc_id).toEqual({ type: 'string', value: '-7' });
});

describe('api.getCalls', () => {
  it('encodes the run id in the calls endpoint', async () => {
    const fetchMock = vi.fn().mockResolvedValue({
      ok: true,
      json: async () => ({ data: rawSnapshot() }),
    });
    vi.stubGlobal('fetch', fetchMock);

    const body = await api.getCalls('run /1?x=2');
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(fetchMock.mock.calls[0][0]).toBe('/api/runs/run%20%2F1%3Fx%3D2/calls');
    expect(body).toEqual(rawSnapshot());
  });

  it('turns a real 404 response into a status-bearing ApiError', async () => {
    // Exercise the real fetchJson path (Response object, status and body
    // parsing), not just a mocked ApiError instance.
    const fetchMock = vi.fn().mockResolvedValue(
      new Response(JSON.stringify({ message: 'artifact missing' }), {
        status: 404,
        headers: { 'content-type': 'application/json' },
      }),
    );
    vi.stubGlobal('fetch', fetchMock);

    await expect(api.getCalls('missing-run')).rejects.toMatchObject({
      name: 'ApiError',
      status: 404,
      message: 'artifact missing',
    });
  });
});

const FIXTURE_URL = new URL(
  '../../collector/tests/fixtures/call_observation_v1.json',
  import.meta.url,
);

it('parses the shared cross-language call observation golden fixture with no wrapper', () => {
  // A missing fixture must fail, never skip: a skipped golden is not evidence
  // that the Rust and TypeScript parsers agree.
  const raw = JSON.parse(readFileSync(FIXTURE_URL, 'utf8'));
  const snapshot = parseCallsSnapshot(raw);
  expect(snapshot.observations).toHaveLength(1);
  expect(snapshot.total_observations).toEqual({ state: 'known', value: 1 });
  expect(snapshot.omitted_observations).toEqual({ state: 'known', value: 0 });
  expect(snapshot.incomplete_tail).toBe(false);
  expect(snapshot.rotated_logs_included).toBe(false);

  const record = snapshot.observations[0];
  expect(record.id).toBe('run:1:0');
  expect(typeof record.id).toBe('string');
  expect(record.timestamp_ns).toBe('1700000000000000000');
  expect(typeof record.timestamp_ns).toBe('string');
  expect(record.pid).toBe(42);
  expect(record.comm).toBe('synthetic-agent');
  expect(record.source).toBe('http_parser');
  expect(record.agent).toBeNull();
  expect(record.observation.rpc_id).toBeNull();
  expect(record.observation.schema).toBe(CALL_OBSERVATION_SCHEMA);
  expect(record.observation.protocol).toBe('anthropic');
  expect(record.observation.kind).toBe('llm_response');
  expect(record.observation.status).toBe('completed');
  expect(record.observation.input_tokens).toEqual({ state: 'known', value: 10 });
  expect(record.observation.output_tokens).toEqual({ state: 'known', value: 2 });
  expect(record.observation.tool_names).toEqual(['Read']);
  expect(record.observation.finish_reasons).toEqual(['tool_use']);
  expect(record.observation.streaming).toBe(false);
});
