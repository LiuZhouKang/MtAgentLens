import { test, expect, type Page } from '@playwright/test';

/**
 * `/sessions` Session Flight Deck — deterministic contract-v1 mocks.
 *
 * Every backend response is a Playwright route mock shaped exactly like
 * `docs/contracts/telemetry-api-v1.md`: nullable fields are present as `null`
 * (rendered `—`), measured zeros stay `0`, ambiguous pairings keep their
 * latency `null`, and `GET /spans` carries the only real span hierarchy
 * (`mtl.span.kind` + `parent_span_id`). The real static export still renders
 * the page; only the transport is mocked so assertions stay deterministic.
 */

const RUN = 'live';
const SESSION_A = 's-4001-1700000000000000000';
const SESSION_B = 's-4002-1700000000000000000';
const T0 = 1_700_000_000_000_000_000; // epoch ns used by the synthetic demo artifact
const SECOND = 1_000_000_000;

const TRACE_ID = '7a4c1e6cf908a3f1d4b7e29c5a613f08';

const DIAGNOSTICS = {
  truncated: false,
  window_start_ns: T0,
  window_end_ns: T0 + 9 * SECOND,
  unknown_fields: [],
  synthetic_ids: true,
  source: 'events_artifact',
  drops: 0,
  line_errors: 0,
  pairing: 'ambiguous',
  requests_total: 3,
  requests_paired: 1,
  requests_ambiguous: 1,
  requests_unpaired: 1,
  tools_proposed: 2,
  tools_dispatched: 1,
  tools_paired: 1,
  ttft_requests: 1,
  unattributed_effects: 1,
  open_spans: 2,
};

const STATUS = {
  schema: 'mtagentlens.status/v1',
  runtime: { health: 'ok' },
  capture: {
    protocols: ['anthropic', 'openai_chat', 'mcp'],
    tls: [
      { id: 'openssl_symbol', status: 'available' },
      { id: 'boring_ssl_pattern', status: 'verified' },
    ],
    stdio: { status: 'candidate' },
  },
  artifacts: { events: true, source: 'live' },
  activity: { sessions: 2, requests: 3, files: 1, network: 1, processes: 2, truncated: false },
  agents: [{ id: 'claude_code' }],
};

const SESSION_PRIMARY = {
  session_id: SESSION_A,
  run_id: RUN,
  derivation: 'agent_root',
  profile: 'S1',
  agent: { id: 'claude_code', name: 'Claude Code', basis: 'ownexec' },
  root_pid: 4001,
  root_start_ns: T0,
  started_at_ns: T0,
  ended_at_ns: T0 + 9 * SECOND,
  wall_ms: 9_000,
  status: 'error',
  requests: 3,
  llm_ms: 1_500,
  tool_sum_ms: 450,
  ttft_avg_ms: 320,
  ttft_requests: 1,
  pairing: 'ambiguous',
  spans: 10,
  input_tokens: 4_800,
  output_tokens: 1_360,
  cache_read_tokens: null,
  cache_write_tokens: null,
  model: 'claude-opus-5-5',
  tool_calls: 2,
  errors: 1,
  processes: 2,
  files: 1,
  network: 1,
};

const SESSION_SECONDARY = {
  session_id: SESSION_B,
  run_id: RUN,
  derivation: 'run',
  profile: 'S0',
  agent: { id: 'codex_cli', name: 'Codex CLI', basis: 'ancestorexec' },
  root_pid: null,
  root_start_ns: null,
  started_at_ns: T0 + 10 * SECOND,
  ended_at_ns: null,
  wall_ms: null,
  status: 'running',
  requests: 0,
  llm_ms: null,
  tool_sum_ms: null,
  ttft_avg_ms: null,
  ttft_requests: 0,
  pairing: 'unavailable',
  spans: 1,
  input_tokens: null,
  output_tokens: null,
  cache_read_tokens: null,
  cache_write_tokens: null,
  model: null,
  tool_calls: 0,
  errors: 0,
  processes: 0,
  files: 0,
  network: 0,
};

const SESSIONS = {
  schema: 'mtagentlens.sessions/v1',
  run_id: RUN,
  diagnostics: DIAGNOSTICS,
  data: [SESSION_PRIMARY, SESSION_SECONDARY],
};

const SESSION_DETAIL = {
  schema: 'mtagentlens.telemetry/v1',
  run_id: RUN,
  session_id: SESSION_A,
  diagnostics: DIAGNOSTICS,
  data: SESSION_PRIMARY,
};

const STATS = {
  schema: 'mtagentlens.telemetry/v1',
  run_id: RUN,
  session_id: SESSION_A,
  diagnostics: DIAGNOSTICS,
  data: {
    requests: 3,
    paired_requests: 1,
    ambiguous_requests: 1,
    unpaired_requests: 1,
    llm_ms: 1_500,
    tool_sum_ms: 450,
    tool_union_ms: 450,
    ttft_sum_ms: 320,
    ttft_requests: 1,
    decode_ms: null,
    decode_tokens: null,
    input_tokens: 4_800,
    output_tokens: 1_360,
    cache_read_tokens: null,
    cache_write_tokens: null,
    prompt_total_tokens: 4_800,
    cache_hit_rate: null,
    wall_ms: 9_000,
    derivation: 'request_paired',
    model: 'claude-opus-5-5',
  },
};

const AGENT = { id: 'claude_code', name: 'Claude Code', basis: 'ownexec' };

const TRAJECTORY_ROWS = [
  {
    row_id: 'row-0-process',
    kind: 'effect',
    timestamp_ns: T0,
    end_timestamp_ns: T0 + 4 * SECOND,
    duration_ms: 4_000,
    ttft_ms: null,
    parent_span_id: 'sp-root',
    pairing: null,
    tool_call_id: null,
    provenance: 'process:pid=4001',
    status: 'observed',
    title: 'process exec',
    detail: '/usr/local/bin/claude',
    model: null,
    input_tokens: null,
    output_tokens: null,
    tool_name: null,
    agent: AGENT,
    span_id: 'sp-proc-4001',
  },
  {
    row_id: 'row-1-request-paired',
    kind: 'request',
    timestamp_ns: T0 + 1 * SECOND,
    end_timestamp_ns: T0 + 2.5 * SECOND,
    duration_ms: 1_500,
    ttft_ms: 320,
    parent_span_id: 'sp-root',
    pairing: 'paired',
    tool_call_id: null,
    provenance: 'http_parser:ssl_ptr=987',
    status: 'ok',
    title: 'request',
    detail: null,
    model: 'claude-opus-5-5',
    input_tokens: 1_200,
    output_tokens: 340,
    tool_name: null,
    agent: AGENT,
    span_id: 'sp-req-1',
  },
  {
    row_id: 'row-2-tool-proposed',
    kind: 'tool_proposed',
    timestamp_ns: T0 + 1_600_000_000,
    end_timestamp_ns: null,
    duration_ms: null,
    ttft_ms: null,
    parent_span_id: 'sp-req-1',
    pairing: null,
    tool_call_id: 'call_1',
    provenance: null,
    status: 'proposed',
    title: 'Bash',
    detail: 'npm test',
    model: 'claude-opus-5-5',
    input_tokens: null,
    output_tokens: null,
    tool_name: 'Bash',
    agent: AGENT,
    span_id: 'sp-tool-prop-1',
  },
  {
    row_id: 'row-3-tool-dispatched',
    kind: 'tool_dispatched',
    timestamp_ns: T0 + 1_700_000_000,
    end_timestamp_ns: T0 + 2_150_000_000,
    duration_ms: 450,
    ttft_ms: null,
    parent_span_id: 'sp-tool-prop-1',
    pairing: 'paired',
    tool_call_id: 'call_1',
    provenance: 'mcp:pid=4002',
    status: 'ok',
    title: 'Bash',
    detail: 'npm test',
    model: null,
    input_tokens: null,
    output_tokens: null,
    tool_name: 'Bash',
    agent: AGENT,
    span_id: 'sp-tool-disp-1',
  },
  {
    row_id: 'row-4-request-ambiguous',
    kind: 'request',
    timestamp_ns: T0 + 3 * SECOND,
    end_timestamp_ns: null,
    duration_ms: null,
    ttft_ms: null,
    parent_span_id: 'sp-root',
    pairing: 'ambiguous',
    tool_call_id: null,
    provenance: 'http_parser:ssl_ptr=987',
    status: 'observed',
    title: 'request',
    detail: 'concurrent exchange',
    model: 'claude-opus-5-5',
    input_tokens: 1_000,
    output_tokens: 300,
    tool_name: null,
    agent: AGENT,
    span_id: 'sp-req-2',
  },
  {
    row_id: 'row-5-request-unpaired',
    kind: 'request',
    timestamp_ns: T0 + 3.5 * SECOND,
    end_timestamp_ns: null,
    duration_ms: null,
    ttft_ms: null,
    parent_span_id: 'sp-root',
    pairing: 'unpaired',
    tool_call_id: null,
    provenance: 'http_parser:ssl_ptr=987',
    status: 'observed',
    title: 'request',
    detail: 'no response witnessed',
    model: 'claude-opus-5-5',
    input_tokens: 500,
    output_tokens: null,
    tool_name: null,
    agent: AGENT,
    span_id: 'sp-req-3',
  },
  {
    row_id: 'row-6-file',
    kind: 'effect',
    timestamp_ns: T0 + 4 * SECOND,
    end_timestamp_ns: null,
    duration_ms: null,
    ttft_ms: null,
    parent_span_id: 'sp-proc-4002',
    pairing: null,
    tool_call_id: null,
    provenance: 'process:pid=4002',
    status: 'success',
    title: 'file access',
    detail: '/workspace/agent-app/src/main.ts',
    model: null,
    input_tokens: null,
    output_tokens: null,
    tool_name: null,
    agent: AGENT,
    span_id: 'sp-file-1',
  },
  {
    row_id: 'row-7-network',
    kind: 'effect',
    timestamp_ns: T0 + 4.2 * SECOND,
    end_timestamp_ns: null,
    duration_ms: null,
    ttft_ms: null,
    parent_span_id: 'sp-proc-4002',
    pairing: null,
    tool_call_id: null,
    provenance: 'process:pid=4002',
    status: 'observed',
    title: 'network call',
    detail: 'api.anthropic.com:443',
    model: null,
    input_tokens: null,
    output_tokens: null,
    tool_name: null,
    agent: AGENT,
    span_id: 'sp-net-1',
  },
];

const TRAJECTORY = {
  schema: 'mtagentlens.telemetry/v1',
  run_id: RUN,
  session_id: SESSION_A,
  diagnostics: DIAGNOSTICS,
  next_cursor: null,
  exhausted: true,
  data: TRAJECTORY_ROWS,
};

const INSPECTOR = {
  schema: 'mtagentlens.telemetry/v1',
  run_id: RUN,
  session_id: SESSION_A,
  diagnostics: DIAGNOSTICS,
  next_cursor: null,
  exhausted: true,
  data: [
    {
      seq: 0,
      kind: 'process:EXEC',
      timestamp_ns: T0,
      pid: 4_001,
      comm: 'claude',
      summary: 'process EXEC',
      raw: { source: 'process', event: 'EXEC' },
    },
    {
      seq: 1,
      kind: 'process:EXEC',
      timestamp_ns: T0 + SECOND,
      pid: 4_002,
      comm: 'node',
      summary: 'process EXEC',
      raw: { source: 'process', event: 'EXEC' },
    },
    {
      seq: 2,
      kind: 'http_parser',
      timestamp_ns: T0 + 3 * SECOND,
      pid: 4_001,
      comm: 'claude',
      summary: 'http_parser',
      raw: { source: 'tls_capture', protocol: 'anthropic' },
    },
    {
      seq: 3,
      kind: 'http_parser',
      timestamp_ns: T0 + 3.5 * SECOND,
      pid: 4_001,
      comm: 'claude',
      summary: 'http_parser',
      raw: { source: 'tls_capture', protocol: 'anthropic' },
    },
  ],
};

type AnyValue = {
  stringValue?: string;
  intValue?: string;
  doubleValue?: number;
  boolValue?: boolean;
};
type Attribute = { key: string; value: AnyValue };

function attr(key: string, value: string | number | boolean): Attribute {
  if (typeof value === 'number') return { key, value: { intValue: String(value) } };
  if (typeof value === 'boolean') return { key, value: { boolValue: value } };
  return { key, value: { stringValue: value } };
}

function baseAttributes(spanKind: string): Attribute[] {
  return [
    attr('service.name', 'mtagentlens'),
    attr('mtl.run.id', RUN),
    attr('mtl.session.id', SESSION_A),
    attr('mtl.profile', 'S1'),
    attr('mtl.synthetic_ids', true),
    attr('mtl.span.kind', spanKind),
  ];
}

/** Pre-order span list, contract §2: root first, parents before children. */
const SPANS = [
  {
    trace_id: TRACE_ID,
    span_id: 'sp-root',
    parent_span_id: null,
    name: `session ${SESSION_A}`,
    kind: 'INTERNAL',
    start_time_ns: T0,
    end_time_ns: T0 + 9 * SECOND,
    duration_ms: 9_000,
    status: { code: 'OK', message: null },
    attributes: baseAttributes('session'),
    events: [],
    mtl_observation_id: null,
    open: false,
  },
  {
    trace_id: TRACE_ID,
    span_id: 'sp-req-1',
    parent_span_id: 'sp-root',
    name: 'request',
    kind: 'SERVER',
    start_time_ns: T0 + 1 * SECOND,
    end_time_ns: T0 + 2.5 * SECOND,
    duration_ms: 1_500,
    status: { code: 'OK', message: null },
    attributes: [
      ...baseAttributes('request'),
      attr('mtl.pairing', 'paired'),
      attr('mtl.link.basis', 'http_pairing'),
      attr('gen_ai.request.model', 'claude-opus-5-5'),
      attr('gen_ai.usage.input_tokens', 1_200),
      attr('gen_ai.usage.output_tokens', 340),
    ],
    events: [],
    mtl_observation_id: 'row-1-request-paired',
    open: false,
  },
  {
    trace_id: TRACE_ID,
    span_id: 'sp-tool-prop-1',
    parent_span_id: 'sp-req-1',
    name: 'Bash',
    kind: 'INTERNAL',
    start_time_ns: T0 + 1_600_000_000,
    end_time_ns: null,
    duration_ms: null,
    status: { code: 'UNSET', message: null },
    attributes: [
      ...baseAttributes('tool_proposed'),
      attr('mtl.link.basis', 'request_paired'),
      attr('gen_ai.tool.name', 'Bash'),
      attr('gen_ai.tool.call.id', 'call_1'),
    ],
    events: [],
    mtl_observation_id: 'row-2-tool-proposed',
    open: false,
  },
  {
    trace_id: TRACE_ID,
    span_id: 'sp-tool-disp-1',
    parent_span_id: 'sp-tool-prop-1',
    name: 'Bash',
    kind: 'CLIENT',
    start_time_ns: T0 + 1_700_000_000,
    end_time_ns: T0 + 2_150_000_000,
    duration_ms: 450,
    status: { code: 'OK', message: null },
    attributes: [
      ...baseAttributes('tool_dispatched'),
      attr('mtl.link.basis', 'args_digest'),
      attr('mtl.protocol.family', 'mcp'),
      attr('gen_ai.tool.name', 'Bash'),
      attr('rpc.jsonrpc.request_id', 'rpc-7'),
    ],
    events: [
      {
        name: 'mcp.response',
        time_ns: T0 + 2_150_000_000,
        attributes: [attr('mcp.status', 'ok')],
      },
    ],
    mtl_observation_id: 'row-3-tool-dispatched',
    open: false,
  },
  {
    trace_id: TRACE_ID,
    span_id: 'sp-req-2',
    parent_span_id: 'sp-root',
    name: 'request',
    kind: 'SERVER',
    start_time_ns: T0 + 3 * SECOND,
    end_time_ns: null,
    duration_ms: null,
    status: { code: 'UNSET', message: null },
    attributes: [
      ...baseAttributes('request'),
      attr('mtl.pairing', 'ambiguous'),
      attr('mtl.link.basis', 'ambiguous'),
    ],
    events: [],
    mtl_observation_id: 'row-4-request-ambiguous',
    open: false,
  },
  {
    trace_id: TRACE_ID,
    span_id: 'sp-req-3',
    parent_span_id: 'sp-root',
    name: 'request',
    kind: 'SERVER',
    start_time_ns: T0 + 3.5 * SECOND,
    end_time_ns: null,
    duration_ms: null,
    status: { code: 'UNSET', message: null },
    attributes: [
      ...baseAttributes('request'),
      attr('mtl.pairing', 'unpaired'),
      attr('mtl.link.basis', 'unlinked'),
    ],
    events: [],
    mtl_observation_id: 'row-5-request-unpaired',
    open: true,
  },
  {
    trace_id: TRACE_ID,
    span_id: 'sp-proc-4001',
    parent_span_id: 'sp-root',
    name: 'claude',
    kind: 'INTERNAL',
    start_time_ns: T0,
    end_time_ns: T0 + 4 * SECOND,
    duration_ms: 4_000,
    status: { code: 'OK', message: null },
    attributes: [
      ...baseAttributes('process'),
      attr('process.pid', 4_001),
      attr('process.executable.name', 'claude'),
      attr('mtl.link.basis', 'pid_ancestry'),
    ],
    events: [],
    mtl_observation_id: 'row-0-process',
    open: false,
  },
  {
    trace_id: TRACE_ID,
    span_id: 'sp-proc-4002',
    parent_span_id: 'sp-root',
    name: 'node',
    kind: 'INTERNAL',
    start_time_ns: T0 + 500_000_000,
    end_time_ns: null,
    duration_ms: null,
    status: { code: 'UNSET', message: null },
    attributes: [
      ...baseAttributes('process'),
      attr('process.pid', 4_002),
      attr('process.executable.name', 'node'),
      attr('mtl.link.basis', 'pid_ancestry'),
    ],
    events: [],
    mtl_observation_id: null,
    open: true,
  },
  {
    trace_id: TRACE_ID,
    span_id: 'sp-file-1',
    parent_span_id: 'sp-proc-4002',
    name: 'file access',
    kind: 'INTERNAL',
    start_time_ns: T0 + 4 * SECOND,
    end_time_ns: null,
    duration_ms: null,
    status: { code: 'OK', message: null },
    attributes: [
      ...baseAttributes('file'),
      attr('mtl.effect.kind', 'file'),
      attr('mtl.effect.outcome', 'success'),
      attr('mtl.link.basis', 'pid_process'),
      attr('file.path', '/workspace/agent-app/src/main.ts'),
    ],
    events: [],
    mtl_observation_id: 'row-6-file',
    open: false,
  },
  {
    trace_id: TRACE_ID,
    span_id: 'sp-net-1',
    parent_span_id: 'sp-proc-4002',
    name: 'network call',
    kind: 'INTERNAL',
    start_time_ns: T0 + 4.2 * SECOND,
    end_time_ns: T0 + 4.4 * SECOND,
    duration_ms: 200,
    status: { code: 'UNSET', message: null },
    attributes: [
      ...baseAttributes('network'),
      attr('mtl.effect.kind', 'network'),
      attr('mtl.effect.outcome', 'unknown'),
      attr('mtl.link.basis', 'pid_process'),
      attr('server.address', 'api.anthropic.com'),
    ],
    events: [],
    mtl_observation_id: 'row-7-network',
    open: false,
  },
];

const SPANS_RESPONSE = {
  schema: 'mtagentlens.spans/v1',
  run_id: RUN,
  session_id: SESSION_A,
  diagnostics: DIAGNOSTICS,
  data: { trace_id: TRACE_ID, spans: SPANS },
};

type MockOptions = {
  failSessions?: boolean;
  emptySessions?: boolean;
  /**
   * Deterministic render-order regression: delaying `/spans` makes the trace
   * view mount from the trajectory-derived fallback first, which is exactly the
   * sequence that must upgrade to the witnessed span tree once /spans lands.
   */
  spansDelayMs?: number;
};

/**
 * Install the contract-v1 mock transport. A mutable `failSessions` flag lets
 * one test exercise the explicit error state and its retry recovery.
 */
async function installApi(page: Page, options: MockOptions = {}) {
  let failSessions = options.failSessions ?? false;
  const sessionsBody = options.emptySessions
    ? {
        ...SESSIONS,
        data: [],
        diagnostics: {
          ...DIAGNOSTICS,
          requests_total: 0,
          requests_paired: 0,
          requests_ambiguous: 0,
          requests_unpaired: 0,
        },
      }
    : SESSIONS;

  await page.route('**/api/**', async (route) => {
    const url = new URL(route.request().url());
    const path = url.pathname;

    if (path === '/api/status') return route.fulfill({ json: STATUS });
    if (path === '/api/runs/active') return route.fulfill({ json: { data: null } });
    if (path === '/api/runs') return route.fulfill({ json: { data: [] } });
    if (path === '/api/sessions') {
      // Progressive endpoint: default mock = not served (composition path).
      return route.fulfill({ status: 404, json: { error: 'not_found' } });
    }

    if (path.endsWith('/spans')) {
      if (options.spansDelayMs) {
        await new Promise((resolve) => setTimeout(resolve, options.spansDelayMs));
      }
      return route.fulfill({ json: SPANS_RESPONSE });
    }
    if (path.endsWith('/trajectory')) return route.fulfill({ json: TRAJECTORY });
    if (path.endsWith('/stats')) return route.fulfill({ json: STATS });
    if (path.endsWith('/inspector')) return route.fulfill({ json: INSPECTOR });

    if (path === `/api/runs/${RUN}/sessions`) {
      if (failSessions) {
        return route.fulfill({ status: 500, json: { message: 'events artifact unavailable' } });
      }
      return route.fulfill({ json: sessionsBody });
    }

    if (path.startsWith(`/api/runs/${RUN}/sessions/`)) {
      return route.fulfill({ json: SESSION_DETAIL });
    }

    return route.fulfill({ json: { data: [] } });
  });

  return {
    failNextSessionRequest() {
      failSessions = true;
    },
    recover() {
      failSessions = false;
    },
  };
}

async function openDeck(page: Page, query = '') {
  await page.goto(`/sessions?run=${RUN}${query}`, { waitUntil: 'domcontentloaded' });
  await expect(page.getByRole('heading', { name: '会话工作台' })).toBeVisible();
  await expect(page.getByTestId('session-list')).toBeVisible();
  await expect(page.getByTestId('session-identity')).toBeVisible();
}

function sessionUrl(sessionId = SESSION_A, view = '') {
  const viewParam = view ? `&view=${view}` : '';
  return `/sessions?run=${RUN}&session=${sessionId}${viewParam}`;
}

test.describe('sessions flight deck — overview', () => {
  test('rail, identity, KPI and diagnostics project contract values', async ({ page }) => {
    await installApi(page);
    await openDeck(page);

    // Session rail: ranked by tokens, status and totals come from the summary.
    const rail = page.getByTestId('session-list');
    await expect(rail).toContainText('Claude Code');
    await expect(rail).toContainText('Codex CLI');
    await expect(page.getByTestId('session-item-0')).toContainText('REQ 3');
    await expect(page.getByTestId('session-item-0')).toContainText('TOK 6,160');
    await expect(page.getByTestId('session-item-0')).toContainText('ERR 1');
    await expect(rail).toContainText('REQ 3');
    await expect(rail).toContainText('TOK 6,160');
    await expect(page.getByTestId('sessions-live')).toContainText('LIVE');

    // Identity: root pid / wall / spans / basis are witnessed, not guessed.
    const identity = page.getByTestId('session-identity');
    await expect(identity).toContainText('Claude Code');
    await expect(identity).toContainText('claude-opus-5-5');
    await expect(identity).toContainText('4,001');
    await expect(identity).toContainText('9.00 s');
    await expect(identity).toContainText('spans 10');
    await expect(identity).toContainText('Agent root');
    await expect(identity).toContainText('自有执行');
    await expect(identity).toContainText('pairing · 并发歧义');

    // KPI strip: unknown is —, zero stays 0.
    await expect(page.getByTestId('overview-requests')).toHaveText('3');
    await expect(page.getByTestId('overview-tokens')).toHaveText('6,160');
    await expect(page.getByTestId('overview-input')).toHaveText('4,800');
    await expect(page.getByTestId('overview-output')).toHaveText('1,360');
    await expect(page.getByTestId('overview-wall-source')).toHaveText('wall_ms');
    const kpis = page.getByRole('region', { name: '会话关键指标' });
    await expect(kpis).toContainText('9.00 s');
    await expect(kpis).toContainText('1.50 s');
    await expect(kpis).toContainText('320 ms');
    await expect(kpis).toContainText('paired 1 / 3 req');
    await expect(kpis).toContainText('n 1 · content tokens');
    await expect(kpis).toContainText('4,800');

    // Diagnostics rail: pairing counters and tools never substitute 0 for unknown.
    const diagnostics = page.getByTestId('session-diagnostics');
    await expect(diagnostics).toContainText('并发歧义');
    await expect(diagnostics).toContainText('paired 1');
    await expect(diagnostics).toContainText('ambiguous 1');
    await expect(diagnostics).toContainText('unpaired 1');
    await expect(diagnostics).toContainText('request_paired');
    await expect(diagnostics).toContainText('events_artifact');
    await expect(diagnostics).toContainText('open spans');
    await expect(diagnostics).toContainText('unattributed');
    await expect(diagnostics).toContainText('ttft n');
    await expect(diagnostics).toContainText('proposed');
    await expect(diagnostics).toContainText('dispatched');

    const body = await page.locator('body').innerText();
    expect(body).not.toMatch(/\bL[0-6]\b/);
    expect(body).not.toContain('L0–L6');
  });

  test('hero waterfall renders the /spans hierarchy with lanes and honest durations', async ({
    page,
  }) => {
    await installApi(page);
    await openDeck(page);

    const hero = page.getByTestId('session-waterfall');
    await expect(hero).toBeVisible();
    await expect(hero).toContainText('SPAN PROJECTION');
    await expect(hero).toContainText('10 spans');
    await expect(hero).toContainText('trace ' + TRACE_ID.slice(0, 10));
    await expect(hero).not.toContainText('TRAJECTORY DERIVED');

    // Lane legend counts are derived from witnessed mtl.span.kind values.
    const legend = hero.getByRole('list', { name: 'span 类型分布' });
    await expect(legend).toContainText('Agent');
    await expect(legend).toContainText('请求');
    await expect(legend).toContainText('工具提议');
    await expect(legend).toContainText('工具派发');
    await expect(legend).toContainText('进程');
    await expect(legend).toContainText('文件');
    await expect(legend).toContainText('网络');

    await expect(page.locator('[data-testid^="waterfall-row-"]')).toHaveCount(10);
    expect(await page.locator('[data-testid^="waterfall-row-"][data-lane="request"]').count()).toBe(
      3,
    );
    expect(await page.locator('[data-testid^="waterfall-row-"][data-lane="process"]').count()).toBe(
      2,
    );
    expect(await page.locator('[data-testid^="waterfall-row-"][data-lane="file"]').count()).toBe(1);
    expect(await page.locator('[data-testid^="waterfall-row-"][data-lane="network"]').count()).toBe(
      1,
    );

    // Measured 1500ms is 1.50 s; unknown durations are — and never 0 ms.
    const requestRows = page.locator('[data-testid^="waterfall-row-"][data-lane="request"]');
    await expect(requestRows.nth(0)).toContainText('1.50 s');
    await expect(requestRows.nth(1)).toContainText('—');
    await expect(requestRows.nth(2)).toContainText('—');
    await expect(page.getByText(/^0 ms$/)).toHaveCount(0);
    await expect(page.getByText(/^0ms$/)).toHaveCount(0);

    // Clicking a span reveals attributes / provenance / pairing witnesses.
    await expect(page.getByTestId('waterfall-detail')).toHaveCount(0);
    await requestRows.nth(0).click();
    const detail = page.getByTestId('waterfall-detail');
    await expect(detail).toBeVisible();
    await expect(detail).toContainText('mtl.span.kind');
    await expect(detail).toContainText('http_pairing');
    await expect(detail).toContainText('mtl.pairing');
    await expect(detail).toContainText('1.50 s');
    await expect(detail).not.toContainText('spans 投影尚未由后端提供');

    await page.getByRole('button', { name: '关闭 span 详情' }).click();
    await expect(detail).toHaveCount(0);
  });

  test('request ledger keeps paired, ambiguous and unpaired rows distinct', async ({ page }) => {
    await installApi(page);
    await openDeck(page);

    const ledger = page.getByTestId('request-ledger');
    await expect(ledger).toBeVisible();
    await expect(ledger).toContainText('3 requests');
    await expect(ledger).toContainText('paired 1');

    const rows = ledger.locator('[data-display-type="request"]');
    await expect(rows).toHaveCount(3);
    // children are grouped under their request via witnessed parent_span_id.
    await expect(ledger.locator('[data-display-type="child"]')).toHaveCount(2);
    // Paired: llm + ttft are witnessed numbers.
    await expect(rows.nth(0)).toContainText('1.50 s');
    await expect(rows.nth(0)).toContainText('320 ms');
    await expect(rows.nth(0)).toContainText('1,200');
    await expect(rows.nth(0)).toContainText('340');
    await expect(rows.nth(0)).toContainText('已配对');
    // Cost is unknown until the price book API lands: —, never 0.
    await expect(rows.nth(0).locator('.deck-cost')).toHaveText('—');
    // Ambiguous: latency stays unknown (—), pairing is explicit.
    await expect(rows.nth(1)).toContainText('并发歧义');
    await expect(rows.nth(1)).toContainText('—');
    // Unpaired: no completion witnessed, output tokens unknown.
    await expect(rows.nth(2)).toContainText('未配对');
    await expect(rows.nth(2)).toContainText('500');
    await expect(rows.nth(2)).toContainText('—');
    await expect(page.getByText(/^0 ms$/)).toHaveCount(0);
  });

  test('effects ledger and token composition stay honest about unknowns', async ({ page }) => {
    await installApi(page);
    await openDeck(page);

    const effects = page.getByTestId('effects-ledger');
    await expect(effects).toContainText('proc 1 · file 1 · net 1');
    await expect(effects).toContainText('process exec');
    await expect(effects).toContainText('/usr/local/bin/claude');
    await expect(effects).toContainText('file access');
    await expect(effects).toContainText('process:pid=4001');
    await expect(effects).toContainText('not reported');
    await expect(effects).toContainText('success');

    const tokens = page.getByTestId('token-composition');
    await expect(tokens).toContainText('total 6,160');
    await expect(tokens).toContainText('cache hit —');
    await expect(tokens).toContainText('4,800');
    await expect(tokens).toContainText('1,360');
    // Cache read/write were not reported: the segment value is —, not 0.
    await expect(tokens).toContainText('Cache read');
    await expect(tokens).toContainText('—');
  });

  test('selecting the second session re-scopes identity without inventing values', async ({
    page,
  }) => {
    await installApi(page);
    await openDeck(page);
    await expect(page.getByTestId('session-identity')).toContainText('Claude Code');

    await page.getByTestId('session-item-1').click();
    await expect(page).toHaveURL(new RegExp(`session=${SESSION_B}`));
    const identity = page.getByTestId('session-identity');
    await expect(identity).toContainText('Codex CLI');
    await expect(identity).toContainText('进行中');
    await expect(identity).toContainText('0');
    await expect(identity).toContainText('—');
  });
});

test.describe('sessions flight deck — trajectory', () => {
  test('event ledger rows and drawer expose pairing provenance (no turn/step)', async ({
    page,
  }) => {
    await installApi(page);
    await page.goto(sessionUrl(SESSION_A, 'trajectory'), { waitUntil: 'domcontentloaded' });

    const panel = page.getByTestId('session-trajectory');
    await expect(panel).toBeVisible();
    await expect(panel).toContainText('EVENT LEDGER · NOT INFERRED TURN/STEP');
    await expect(panel).toContainText('process exec');
    await expect(panel).toContainText('请求');
    await expect(panel).toContainText('工具提议');
    await expect(panel).toContainText(/已加载全部 8 行/);

    // Filter by kind keeps counts deterministic.
    const filters = panel.getByRole('group', { name: '按事件类型筛选' });
    await filters.getByRole('button', { name: /请求/ }).click();
    await expect(panel).toContainText('3 行');
    await filters.getByRole('button', { name: /全部/ }).click();

    // The ambiguous request row keeps duration/timing unknown.
    await panel
      .getByRole('button', { name: /请求，request，/ })
      .nth(1)
      .click();
    const drawer = page.getByTestId('trajectory-drawer');
    await expect(drawer).toBeVisible();
    await expect(drawer).toContainText('row-4-request-ambiguous');
    await expect(drawer).toContainText('并发歧义');
    await expect(drawer).toContainText('duration');
    await expect(drawer).toContainText('—');
    await expect(drawer).toContainText('RAW JSON');

    await page.keyboard.press('Escape');
    await expect(drawer).toHaveCount(0);
  });
});

test.describe('sessions flight deck — trace', () => {
  test('Agent Prism renders the witnessed /spans tree (depth > 1, unknown = —)', async ({
    page,
  }) => {
    await installApi(page, { spansDelayMs: 400 });
    await page.goto(sessionUrl(SESSION_A, 'trace'), { waitUntil: 'domcontentloaded' });

    const panel = page.getByTestId('session-trace');
    await expect(panel).toBeVisible();
    await expect(panel).toContainText('SPAN PROJECTION');
    await expect(panel).toContainText('10 spans');
    await expect(panel).not.toContainText('TRAJECTORY DERIVED');
    await expect(panel).not.toContainText('spans 投影尚未由后端提供');

    // Real hierarchy: the tool dispatch sits three levels below the session root.
    const cards = panel.locator('[role="treeitem"]');
    await expect(cards).toHaveCount(10);
    await expect(panel.locator('[role="treeitem"][aria-label*="at level 1"]')).not.toHaveCount(0);
    await expect(panel.locator('[role="treeitem"][aria-label*="at level 3"]')).not.toHaveCount(0);

    // Unknown durations are — (never 0ms), measured ones are rendered.
    await expect(panel.getByText('—').first()).toBeVisible();
    await expect(page.getByText(/^0ms$/)).toHaveCount(0);
    await expect(panel).toContainText('Bash');
    await expect(panel).toContainText('file access');
    await expect(panel).toContainText('network call');
  });
});

test.describe('sessions flight deck — stats', () => {
  test('request_paired derivation shows paired/ambiguous/unpaired counts and null latencies', async ({
    page,
  }) => {
    await installApi(page);
    await page.goto(sessionUrl(SESSION_A, 'stats'), { waitUntil: 'domcontentloaded' });

    const panel = page.getByTestId('session-stats');
    await expect(panel).toBeVisible();
    await expect(panel).toContainText('request_paired');
    await expect(panel).toContainText('derivation · request_paired');

    await expect(panel.getByRole('rowheader', { name: 'Paired requests' })).toBeVisible();
    await expect(panel.getByRole('rowheader', { name: 'Ambiguous' })).toBeVisible();
    await expect(panel.getByRole('rowheader', { name: 'Unpaired' })).toBeVisible();
    await expect(panel.getByRole('rowheader', { name: 'LLM ms' })).toBeVisible();
    await expect(panel.getByRole('rowheader', { name: 'Cache read' })).toBeVisible();

    const rowValue = (label: string) =>
      panel
        .getByRole('row', { name: new RegExp(label) })
        .locator('td')
        .first();
    await expect(rowValue('Paired requests')).toHaveText('1');
    await expect(rowValue('Ambiguous')).toHaveText('1');
    await expect(rowValue('Unpaired')).toHaveText('1');
    await expect(rowValue('LLM ms')).toHaveText('1.50 s');
    await expect(rowValue('Tool sum')).toHaveText('450 ms');
    await expect(rowValue('Cache read')).toHaveText('—');

    // Per-request ledger mirrors trajectory rows and their pairing witnesses.
    const ledger = panel.getByRole('table', { name: /逐 request 统计与配对状态/ });
    await expect(ledger.locator('tbody tr')).toHaveCount(3);
    await expect(ledger.locator('tbody tr').nth(0)).toContainText('已配对');
    await expect(ledger.locator('tbody tr').nth(1)).toContainText('并发歧义');
    await expect(ledger.locator('tbody tr').nth(2)).toContainText('未配对');
    await expect(page.getByText(/^0 ms$/)).toHaveCount(0);
  });

  test('list-price cost shows $X.XX est. with priced k/n; unknown stays —', async ({ page }) => {
    await installApi(page);
    await page.route('**/stats', (route) =>
      route.fulfill({
        json: {
          ...STATS,
          data: {
            ...STATS.data,
            cost_micros: 1_234_000,
            cost_currency: 'USD',
            cost_kind: 'list_price_estimate',
            cost_price_version: '2026-11-01',
            cost_priced_requests: 2,
          },
        },
      }),
    );
    await page.route('**/trajectory**', (route) =>
      route.fulfill({
        json: {
          ...TRAJECTORY,
          data: TRAJECTORY_ROWS.map((row, index) =>
            index === TRAJECTORY_ROWS.findIndex((entry) => entry.kind === 'request')
              ? {
                  ...row,
                  cost_micros: 420_000,
                  cost_currency: 'USD',
                  cost_kind: 'list_price_estimate',
                  cost_price_version: '2026-11-01',
                }
              : {
                  ...row,
                  cost_micros: null,
                  cost_currency: null,
                  cost_kind: null,
                  cost_price_version: null,
                },
          ),
        },
      }),
    );
    await page.goto(sessionUrl(SESSION_A, 'stats'), { waitUntil: 'domcontentloaded' });
    const panel = page.getByTestId('session-stats');
    await expect(panel.getByRole('rowheader', { name: 'List-price est.' })).toBeVisible();
    const rowValue = (label: string) =>
      panel
        .getByRole('row', { name: new RegExp(label) })
        .locator('td')
        .first();
    await expect(rowValue('List-price est.')).toHaveText('$1.23 est.');
    await expect(panel).toContainText('priced 2/3');
    await expect(panel).toContainText('不是账单');
    const ledger = panel
      .getByRole('table', { name: /逐 request 统计与配对状态/ })
      .locator('tbody tr');
    await expect(ledger.nth(0).locator('.deck-cost')).toHaveText('$0.42 est.');
    await expect(ledger.nth(1).locator('.deck-cost')).toHaveText('—');
    // The session-level KPI shortens the value so it does not ellipsize; the
    // "EST." label and foot carry the estimate semantics.
    await page.goto(sessionUrl(SESSION_A), { waitUntil: 'domcontentloaded' });
    const costKpi = page.getByTestId('overview-cost').locator('..');
    await expect(page.getByTestId('overview-cost')).toHaveText('$1.23');
    await expect(costKpi).toContainText('LIST PRICE EST.');
    await expect(costKpi).toContainText('priced 2/3');
  });
});

test.describe('sessions flight deck — inspector', () => {
  test('raw event filter, raw JSON detail and exhausted state', async ({ page }) => {
    await installApi(page);
    await page.goto(sessionUrl(SESSION_A, 'inspector'), { waitUntil: 'domcontentloaded' });

    const panel = page.getByTestId('session-inspector');
    await expect(panel).toBeVisible();
    await expect(panel.getByTestId('inspector-exhausted')).toContainText('exhausted');

    await page.getByLabel('事件类型').selectOption('http_parser');
    await expect(panel).toContainText('2/4 条');

    await panel
      .getByRole('button', { name: /http_parser/ })
      .first()
      .click();
    const drawer = page.getByTestId('inspector-drawer');
    await expect(drawer).toBeVisible();
    await expect(drawer).toContainText('tls_capture');
    await expect(drawer).toContainText('RAW JSON');
  });
});

test.describe('sessions flight deck — states', () => {
  test('view tabs switch panes and keep the URL canonical', async ({ page }) => {
    await installApi(page);
    await openDeck(page);
    await expect(page.getByTestId('session-overview')).toBeVisible();

    const tabs = page.getByRole('navigation', { name: '会话视图' });
    await tabs.getByRole('button', { name: 'Trace', exact: true }).click();
    await expect(page).toHaveURL(/view=trace/);
    await expect(page.getByTestId('session-trace')).toBeVisible();

    await tabs.getByRole('button', { name: '统计', exact: true }).click();
    await expect(page).toHaveURL(/view=stats/);
    await expect(page.getByTestId('session-stats')).toBeVisible();

    await tabs.getByRole('button', { name: '总览', exact: true }).click();
    await expect(page).not.toHaveURL(/view=/);
    await expect(page.getByTestId('session-overview')).toBeVisible();
  });

  test('empty run is an explicit empty state, not a zero-filled dashboard', async ({ page }) => {
    await installApi(page, { emptySessions: true });
    await page.goto(`/sessions?run=${RUN}`, { waitUntil: 'domcontentloaded' });
    const empty = page.getByTestId('sessions-empty');
    await expect(empty).toBeVisible();
    await expect(empty).toContainText('此 run 没有可展示的会话');
    await expect(page.getByTestId('session-overview')).toHaveCount(0);
  });

  test('failed session list is explicit and retry recovers', async ({ page }) => {
    const api = await installApi(page, { failSessions: true });
    await page.goto(`/sessions?run=${RUN}`, { waitUntil: 'domcontentloaded' });

    const errorState = page.getByTestId('sessions-error');
    await expect(errorState).toBeVisible();
    await expect(errorState).toContainText('无法读取 run-scoped 会话');
    await expect(errorState).toContainText('events artifact unavailable');

    api.recover();
    await errorState.getByRole('button', { name: '重试' }).click();
    await expect(page.getByTestId('session-list')).toBeVisible();
    await expect(page.getByTestId('overview-requests')).toHaveText('3');
  });
});

test.describe('sessions flight deck — mobile', () => {
  test.use({ viewport: { width: 390, height: 844 } });

  test('stacks single-column at 390x844 without horizontal overflow', async ({ page }) => {
    await installApi(page);
    await openDeck(page);

    const overflow = await page.evaluate(() => {
      const root = document.documentElement;
      return root.scrollWidth - root.clientWidth;
    });
    expect(overflow).toBeLessThanOrEqual(1);

    const rail = await page.getByTestId('session-list').boundingBox();
    const overview = await page.getByTestId('session-overview').boundingBox();
    expect(rail).not.toBeNull();
    expect(overview).not.toBeNull();
    if (rail && overview) expect(overview.y).toBeGreaterThanOrEqual(rail.y + rail.height - 2);

    await expect(page.getByTestId('overview-requests')).toHaveText('3');
    await expect(page.getByTestId('session-diagnostics')).toBeVisible();
  });
});

// ── P5: cross-run workspace, auth, critical path, virtualization ───────────

const ARCHIVED_EVENTS_RUN = {
  run_id: '20261028-030854-1f6c3f295e31',
  state: 'final',
  run_status: 'completed',
  started_at_ns: T0 - 60 * SECOND,
  scenario_ids: ['demo'],
  artifact_availability: {
    database: false,
    events: true,
    alerts: false,
    correlation_evidence: false,
    evaluation: false,
  },
  final_verdict: { decision: 'ok', severity: null, authority: null, alert_id: null },
};

const ARCHIVED_NO_EVENTS_RUN = {
  ...ARCHIVED_EVENTS_RUN,
  run_id: '20261001-000000-abcdef123456',
  artifact_availability: { ...ARCHIVED_EVENTS_RUN.artifact_availability, events: false },
};

const LIVE_RUN = {
  run_id: RUN,
  state: 'running',
  run_status: 'running',
  started_at_ns: null,
  scenario_ids: [],
  artifact_availability: {
    database: false,
    events: true,
    alerts: false,
    correlation_evidence: false,
    evaluation: false,
  },
  final_verdict: null,
};

const ARCHIVED_SESSIONS = {
  schema: 'mtagentlens.sessions/v1',
  run_id: ARCHIVED_EVENTS_RUN.run_id,
  diagnostics: {
    ...DIAGNOSTICS,
    requests_total: 1,
    requests_paired: 1,
    requests_ambiguous: 0,
    requests_unpaired: 0,
  },
  data: [
    {
      ...SESSION_PRIMARY,
      run_id: ARCHIVED_EVENTS_RUN.run_id,
      session_id: 's-9001-1700000000000000000',
      agent: { id: 'codex_cli', name: 'Codex CLI', basis: 'own_exec' },
      model: 'gpt-5-codex',
      requests: 1,
      input_tokens: 500,
      output_tokens: 120,
      pairing: 'paired',
      status: 'ok',
    },
  ],
};

async function installRuns(page: Page, runs: unknown[]) {
  await page.route('**/api/runs/active', (route) => route.fulfill({ json: { data: null } }));
  await page.route('**/api/runs', (route) => route.fulfill({ json: runs }));
  await page.route(`**/api/runs/${ARCHIVED_EVENTS_RUN.run_id}/sessions`, (route) =>
    route.fulfill({ json: ARCHIVED_SESSIONS }),
  );
}

function largeSpansResponse(count: number) {
  const spans: Array<Record<string, unknown>> = [
    {
      trace_id: TRACE_ID,
      span_id: 'sp-root',
      parent_span_id: null,
      name: 'Claude Code · session',
      kind: 'INTERNAL',
      start_time_ns: T0,
      end_time_ns: T0 + 9 * SECOND,
      duration_ms: 9_000,
      status: { code: 'OK', message: null },
      attributes: [
        { key: 'mtl.span.kind', value: { stringValue: 'session' } },
        { key: 'service.name', value: { stringValue: 'mtagentlens' } },
      ],
      events: [],
      mtl_observation_id: null,
      open: false,
    },
  ];
  for (let index = 0; index < count - 1; index += 1) {
    const start = T0 + (index % 9000) * 1_000_000;
    spans.push({
      trace_id: TRACE_ID,
      span_id: `sp-large-${index}`,
      parent_span_id: 'sp-root',
      name: `process ${index}`,
      kind: 'INTERNAL',
      start_time_ns: start,
      end_time_ns: start + 2_000_000,
      duration_ms: 2,
      status: { code: 'UNSET', message: null },
      attributes: [
        { key: 'mtl.span.kind', value: { stringValue: 'process' } },
        { key: 'process.pid', value: { intValue: String(4_001 + index) } },
      ],
      events: [],
      mtl_observation_id: null,
      open: false,
    });
  }
  return {
    schema: 'mtagentlens.spans/v1',
    run_id: RUN,
    session_id: SESSION_A,
    diagnostics: { ...DIAGNOSTICS, spans_truncated: true },
    data: { trace_id: TRACE_ID, spans },
  };
}

test.describe('sessions flight deck — cross-run workspace', () => {
  test('composes /api/runs + per-run sessions when the index endpoint is absent', async ({
    page,
  }) => {
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await installApi(page);
    await installRuns(page, [LIVE_RUN, ARCHIVED_EVENTS_RUN, ARCHIVED_NO_EVENTS_RUN]);
    await page.route('**/api/sessions**', (route) =>
      route.fulfill({ status: 404, json: { message: 'not implemented' } }),
    );

    await page.goto('/sessions?run=all', { waitUntil: 'domcontentloaded' });
    const rail = page.getByTestId('session-list');
    await expect(rail).toContainText('Claude Code');
    await expect(rail).toContainText('Codex CLI');
    await expect(rail).toContainText('COMPOSED');
    await expect(page.getByTestId('workspace-composed-note')).toBeVisible();
    // Runs without an events artifact never contribute sessions, and the UI
    // says so instead of pretending the run is empty.
    await expect(rail).toContainText('1 个 run 不可读或无 events artifact');
    // The scope selector lists every run including unavailable ones.
    const select = page.getByLabel('scope');
    await expect(select.locator('option')).toHaveCount(4);
    await expect(select.locator('option', { hasText: 'no events artifact' })).toHaveCount(1);
    expect(errors).toEqual([]);
  });

  test('consumes the bounded /api/sessions index when served (keyset load more)', async ({
    page,
  }) => {
    await installApi(page);
    await installRuns(page, [LIVE_RUN, ARCHIVED_EVENTS_RUN]);
    let calls = 0;
    const indexRow = (overrides: Record<string, unknown>) => ({
      run_id: RUN,
      session_id: SESSION_A,
      agent: { id: 'claude_code', name: 'Claude Code', basis: 'own_exec' },
      model: 'claude-opus-5-5',
      status: 'error',
      requests: 3,
      input_tokens: 4_800,
      output_tokens: 1_360,
      wall_ms: 9_000,
      pairing: 'ambiguous',
      spans: 10,
      started_at_ns: T0,
      ...overrides,
    });
    await page.route('**/api/sessions**', async (route) => {
      calls += 1;
      const url = new URL(route.request().url());
      const cursor = url.searchParams.get('cursor');
      await route.fulfill({
        json: {
          schema: 'mtagentlens.sessions-index/v1',
          data: cursor
            ? [
                indexRow({
                  run_id: ARCHIVED_EVENTS_RUN.run_id,
                  session_id: 's-index-2',
                  agent: { id: 'codex_cli', name: 'Codex CLI', basis: 'own_exec' },
                  model: 'gpt-5-codex',
                  ...{},
                }),
              ]
            : [indexRow({})],
          next_cursor: cursor ? null : 'cursor-2',
          exhausted: false,
          diagnostics: { ...DIAGNOSTICS, warming: true, window_truncated: false },
        },
      });
    });

    // Gate the lazy detail fetch so the index-subset paint is deterministic.
    let releaseDetail!: () => void;
    const detailGate = new Promise<void>((resolve) => {
      releaseDetail = resolve;
    });
    await page.route('**/api/runs/live/sessions/*', async (route) => {
      await detailGate;
      await route.fulfill({ json: SESSION_DETAIL });
    });

    await page.goto('/sessions?run=all', { waitUntil: 'domcontentloaded' });
    const rail = page.getByTestId('session-list');
    await expect(rail).toContainText('INDEX');
    await expect(page.getByTestId('workspace-composed-note')).toHaveCount(0);
    await expect(rail).toContainText('Claude Code');
    // Index subset omits errors: rail shows — and the detail is fetched lazily.
    await expect(page.getByTestId('session-item-0')).toContainText('ERR —');
    releaseDetail();
    await expect(page.getByTestId('session-identity')).toContainText('Claude Code');
    // Warming cold runs are surfaced instead of silently returning fewer rows.
    await expect(rail).toContainText('WARMING');
    await expect(page.getByTestId('workspace-warming-note')).toBeVisible();
    await page.getByRole('button', { name: '加载更多会话' }).click();
    await expect(rail).toContainText('Codex CLI');
    expect(calls).toBeGreaterThanOrEqual(2);
  });

  test('search/sort live in the URL and filter the workspace literally', async ({ page }) => {
    await installApi(page);
    await installRuns(page, [LIVE_RUN, ARCHIVED_EVENTS_RUN]);
    await page.route('**/api/sessions**', (route) =>
      route.fulfill({ status: 404, json: { message: 'not implemented' } }),
    );
    await page.goto('/sessions?run=all', { waitUntil: 'domcontentloaded' });
    const rail = page.getByTestId('session-list');
    await expect(rail).toContainText('Codex CLI');

    await page.getByLabel('搜索会话（agent / model / session id）').fill('gpt-5');
    await expect(page).toHaveURL(/q=gpt-5/);
    await expect(rail).toContainText('Codex CLI');
    await expect(rail).not.toContainText('Claude Code');
    // Literal search: quotes/OR are data, not FTS syntax, so no match.
    await page.getByLabel('搜索会话（agent / model / session id）').fill('"claude" OR x');
    await expect(page.getByTestId('sessions-filter-empty')).toBeVisible();

    await page.getByLabel('搜索会话（agent / model / session id）').fill('');
    await page
      .getByRole('group', { name: '会话排序' })
      .getByRole('button', { name: 'Wall' })
      .click();
    await expect(page).toHaveURL(/sort=wall/);
  });

  test('401 renders an explicit token gate instead of a fake empty deck', async ({ page }) => {
    let authed = false;
    await page.route('**/api/**', async (route) => {
      if (!authed) {
        await route.fulfill({ status: 401, json: { message: 'MTAGENTLENS_AUTH_TOKEN required' } });
        return;
      }
      const path = new URL(route.request().url()).pathname;
      if (path === '/api/status') return route.fulfill({ json: STATUS });
      if (path === '/api/runs') return route.fulfill({ json: [LIVE_RUN] });
      if (path === '/api/runs/active') return route.fulfill({ json: { data: null } });
      if (path === `/api/runs/${RUN}/sessions`) return route.fulfill({ json: SESSIONS });
      return route.fulfill({ json: { data: [] } });
    });

    await page.goto('/sessions?run=live', { waitUntil: 'domcontentloaded' });
    const gate = page.getByTestId('sessions-auth-required');
    await expect(gate).toBeVisible();
    await expect(gate).toContainText('MTAGENTLENS_AUTH_TOKEN');
    await expect(page.getByTestId('overview-requests')).toHaveCount(0);
    await expect(page.getByTestId('session-list')).toHaveCount(0);

    authed = true;
    await page.getByLabel('访问令牌').fill('e2e-token');
    await page.getByRole('button', { name: '保存并重连' }).click();
    await expect(page.getByTestId('session-list')).toBeVisible();
    await expect(page.getByTestId('overview-requests')).toHaveText('3');
  });
});

test.describe('sessions flight deck — critical path and scope', () => {
  test('critical path uses witnessed durations and highlights the path', async ({ page }) => {
    await installApi(page);
    await page.goto(sessionUrl(SESSION_A, 'trace'), { waitUntil: 'domcontentloaded' });
    const panel = page.getByTestId('session-trace');
    const toggle = panel.getByTestId('trace-critical-path');
    await expect(toggle).toBeVisible();
    await expect(toggle).toContainText('critical');
    await expect(panel).toContainText('witnessed');
    await expect(toggle).not.toHaveAttribute('data-state', 'unknown');
    await toggle.click();
    await expect(toggle).toHaveAttribute('aria-pressed', 'true');
    await expect(panel.locator('[data-critical="true"]')).not.toHaveCount(0);
  });

  test('critical path is "unknown" (never 0) when no duration is witnessed', async ({ page }) => {
    await installApi(page);
    const unknownSpans = {
      ...SPANS_RESPONSE,
      data: {
        trace_id: TRACE_ID,
        spans: SPANS.map((span) => ({
          ...span,
          end_time_ns: null,
          duration_ms: null,
          open: true,
        })),
      },
    };
    await page.route('**/spans**', (route) => route.fulfill({ json: unknownSpans }));
    await page.goto(sessionUrl(SESSION_A, 'trace'), { waitUntil: 'domcontentloaded' });
    const toggle = page.getByTestId('trace-critical-path');
    await expect(toggle).toContainText('unknown');
    await expect(toggle).toBeDisabled();
    await expect(page.getByTestId('session-trace')).not.toContainText('critical · 0 ms');
  });

  test('span scope Root/Entrypoint re-roots the witnessed tree', async ({ page }) => {
    await installApi(page);
    await page.goto(sessionUrl(SESSION_A, 'trace'), { waitUntil: 'domcontentloaded' });
    const panel = page.getByTestId('session-trace');
    const cards = panel.locator('[role="treeitem"]');
    await expect(cards).toHaveCount(10);

    await panel.getByRole('button', { name: 'Root' }).click();
    await expect(cards).toHaveCount(10);
    await panel.getByRole('button', { name: 'Entrypoint' }).click();
    // Entrypoint re-roots at witnessed request spans: session/process ancestors
    // are dropped, leaving the request roots plus their descendants.
    await expect(cards).toHaveCount(5);
    // The critical-path toggle survives scope changes.
    await expect(panel.getByTestId('trace-critical-path')).toBeVisible();
  });
});

test.describe('sessions flight deck — large traces & waterfall zoom', () => {
  test.use({ viewport: { width: 1440, height: 900 } });

  test('a 5 000-span trace is virtualized and stays responsive', async ({ page }) => {
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await installApi(page);
    const large = largeSpansResponse(5_000);
    await page.route('**/spans**', (route) => route.fulfill({ json: large }));

    const started = Date.now();
    await page.goto(sessionUrl(SESSION_A, 'trace'), { waitUntil: 'domcontentloaded' });
    const panel = page.getByTestId('session-trace');
    await expect(panel).toContainText('SPAN PROJECTION');
    await expect(panel.getByTestId('virtual-tree')).toBeVisible();
    await expect(panel.getByTestId('virtual-tree')).toHaveAttribute('data-row-count', '5000');
    // Only the virtual window is mounted, never 5 000 cards.
    await expect(panel.locator('[role="treeitem"]')).not.toHaveCount(5_000);
    await expect(panel).toContainText('TRUNCATED · 5k cap');
    // Keyboard navigation across virtual rows does not throw.
    await panel.locator('[role="treeitem"]').first().focus();
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('ArrowDown');
    expect(Date.now() - started).toBeLessThan(20_000);
    expect(errors).toEqual([]);
  });

  test('spans keyset pagination auto-loads until exhausted without duplicates', async ({
    page,
  }) => {
    await installApi(page);
    let spansCalls = 0;
    const cursors: Array<string | null> = [];
    await page.route('**/spans**', async (route) => {
      spansCalls += 1;
      const url = new URL(route.request().url());
      const cursor = url.searchParams.get('cursor');
      cursors.push(cursor);
      const first = SPANS.slice(0, 4);
      const rest = SPANS.slice(4);
      await route.fulfill({
        json: {
          ...SPANS_RESPONSE,
          data: { trace_id: TRACE_ID, spans: cursor ? rest : first },
          next_cursor: cursor ? null : 'spans-cursor-1',
          exhausted: cursor != null,
        },
      });
    });
    await page.goto(sessionUrl(SESSION_A, 'trace'), { waitUntil: 'domcontentloaded' });
    const panel = page.getByTestId('session-trace');
    // Auto-pagination walks next_cursor until exhausted: all 10 rows, no dupes.
    await expect(panel.locator('[role="treeitem"]')).toHaveCount(10);
    await expect(panel.getByTestId('trace-load-more-spans')).toHaveCount(0);
    expect(spansCalls).toBeGreaterThanOrEqual(2);
    // Cursor passed back verbatim (opaque keyset), never parsed client-side.
    expect(cursors[1]).toBe('spans-cursor-1');
  });

  test('a warming runtime (503) renders a loading state, never a zero deck', async ({ page }) => {
    await page.route('**/api/**', (route) =>
      route.fulfill({
        status: 503,
        headers: { 'Retry-After': '1' },
        json: { error: 'warming', warming: true, diagnostics: { warming: true } },
      }),
    );
    await page.goto('/sessions?run=live', { waitUntil: 'domcontentloaded' });
    const warming = page.getByTestId('sessions-warming');
    await expect(warming).toBeVisible();
    await expect(warming).toContainText('warming');
    await expect(page.getByTestId('sessions-empty')).toHaveCount(0);
    await expect(page.getByTestId('overview-requests')).toHaveCount(0);
  });

  test('waterfall supports drag time-zoom with a reset control', async ({ page }) => {
    await installApi(page);
    await openDeck(page);
    const hero = page.getByTestId('session-waterfall');
    await expect(page.getByTestId('waterfall-zoom-label')).toHaveCount(0);

    // Drag across the ruler selects a time window.
    const ruler = hero.getByRole('group', { name: /时间轴：拖动选择缩放窗口/ });
    const box = await ruler.boundingBox();
    if (box) {
      await page.mouse.move(box.x + box.width * 0.2, box.y + box.height / 2);
      await page.mouse.down();
      await page.mouse.move(box.x + box.width * 0.6, box.y + box.height / 2, { steps: 6 });
      await page.mouse.up();
    }
    await expect(page.getByTestId('waterfall-zoom-label')).toBeVisible();
    await page.getByRole('button', { name: '重置时间轴缩放' }).click();
    await expect(page.getByTestId('waterfall-zoom-label')).toHaveCount(0);

    // Keyboard-accessible zoom buttons work too.
    await page.getByRole('button', { name: '放大时间轴' }).click();
    await expect(page.getByTestId('waterfall-zoom-label')).toBeVisible();
  });
});

// ── P10: investigation research plane (WAM/CERS) ───────────────────────────

const RESEARCH_COVERAGE = {
  gaps: ['authority_snapshot_missing'],
  nodes: 5,
  edges: 6,
  truncated: false,
  scope_reduced: false,
};

const RESEARCH_WAM = {
  schema: 'mtagentlens.wam/v1',
  run_id: RUN,
  data: {
    assessments: [
      {
        schema: 'mtagentlens.wam/v1',
        claim_key: 'claim:g0',
        revision: 1,
        supersedes_revision: null,
        stages: ['CONTENT_INGRESS', 'PROPOSED'],
        witnesses: [
          {
            stage: 'CONTENT_INGRESS',
            witness_id: SESSION_A,
            witness_kind: 'tls_frame',
            observed_at_ns: T0,
            evidence_refs: [SESSION_A],
            match_level: 'exact',
          },
        ],
        rules: ['R2_INSTRUCTION_TO_ACTION'],
        decision: 'Uncertain',
        actionable: false,
        authority: null,
        coverage: RESEARCH_COVERAGE,
        refuted_by: [],
        scope_reduced: false,
        evicted: false,
        research_preview: 'g0_only',
      },
    ],
    coverage: RESEARCH_COVERAGE,
    staged_claims: 1,
    unstaged_facts: 2,
    research_preview: 'g0_only',
    live_actionable: false,
    reason: null,
  },
};

const RESEARCH_CERS = {
  schema: 'mtagentlens.cers/v1',
  run_id: RUN,
  data: {
    certificates: [
      {
        schema: 'mtagentlens.cers/v1',
        claim_key: 'claim:g0',
        anchor_node: SESSION_A,
        result: { code: 'ABSTAIN_AMBIGUOUS' },
        uniqueness: false,
        roles: [
          {
            role: 'logical_requester',
            resolved: false,
            value: null,
            candidates: [SESSION_A, 's-other'],
            missing: ['requester_witness'],
          },
        ],
        alternatives: [],
        competing: [],
        missing_evidence: ['requester_witness'],
        coverage: RESEARCH_COVERAGE,
        budget_state: 'ok',
        usage: { nodes: 5, edges: 6, depth: 3, candidates: 2, assignments: 0, elapsed_ms: 1 },
        stages: ['CONTENT_INGRESS'],
      },
    ],
    summary: { total: 1 },
    research_preview: 'g0_only',
    live_actionable: false,
    reason: null,
  },
};

async function installResearchPage(page: Page) {
  await page.route('**/api/**', (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path === '/api/status') return route.fulfill({ json: STATUS });
    if (path === '/api/runs') return route.fulfill({ json: [LIVE_RUN] });
    if (path === '/api/runs/active') return route.fulfill({ json: { data: LIVE_RUN } });
    if (path.endsWith('/alerts')) return route.fulfill({ json: [] });
    if (path.endsWith('/graph')) return route.fulfill({ json: { nodes: [], edges: [] } });
    if (path.endsWith('/db')) return route.fulfill({ status: 404, json: { error: 'not_found' } });
    if (path.endsWith('/evidence')) {
      return route.fulfill({ json: { data: [], next_cursor: null, exhausted: true } });
    }
    if (path.endsWith('/wam')) return route.fulfill({ json: RESEARCH_WAM });
    if (path.endsWith('/cers')) return route.fulfill({ json: RESEARCH_CERS });
    return route.fulfill({ json: { data: [] } });
  });
}

test.describe('investigation research plane — mocks', () => {
  test('renders g0_only banner, WAM stages, CERS abstention and evidence link', async ({
    page,
  }) => {
    await installResearchPage(page);
    await page.goto('/investigations', { waitUntil: 'domcontentloaded' });
    const banner = page.getByTestId('research-plane-banner');
    await expect(banner).toContainText('G0 synthetic validated');
    await expect(banner).toContainText('G1–G4 NOT_RUN');
    await expect(banner).toContainText('live actionable disabled');
    await expect(banner).toContainText('research_preview=g0_only');

    const assessment = page.getByTestId('research-wam-assessment');
    await expect(assessment).toContainText('claim:g0');
    await expect(assessment).toContainText('actionable=false');
    const stages = page.getByTestId('research-wam-stage');
    await expect(stages).toHaveCount(6);
    await expect(stages.first()).toContainText('已见证');
    await expect(stages.last()).toContainText('未见证');
    // Witness evidence ref that *is* a session id links into the deck.
    const link = page.getByTestId('research-evidence-link').first();
    await expect(link).toHaveAttribute('href', new RegExp(`session=${SESSION_A}`));

    const certificate = page.getByTestId('research-cers-certificate');
    await expect(certificate).toContainText('弃权 · 竞争解释');
    await expect(certificate).toContainText('uniqueness=false');
    await expect(certificate).toContainText('逻辑请求者');
    await expect(page.getByTestId('research-cers')).not.toContainText('唯一根因');
  });

  test('unavailable research DB is explicit, never zeroed findings', async ({ page }) => {
    await installResearchPage(page);
    await page.route('**/api/runs/*/wam', (route) =>
      route.fulfill({
        json: {
          schema: 'mtagentlens.wam/v1',
          run_id: RUN,
          data: {
            assessments: [],
            coverage: { gaps: [], nodes: 0, edges: 0, truncated: false, scope_reduced: false },
            staged_claims: 0,
            unstaged_facts: 0,
            research_preview: 'unavailable',
            live_actionable: false,
            reason: 'database_missing',
          },
        },
      }),
    );
    await page.route('**/api/runs/*/cers', (route) =>
      route.fulfill({
        json: {
          schema: 'mtagentlens.cers/v1',
          run_id: RUN,
          data: {
            certificates: [],
            summary: {},
            research_preview: 'unavailable',
            live_actionable: false,
            reason: 'database_missing',
          },
        },
      }),
    );
    await page.goto('/investigations', { waitUntil: 'domcontentloaded' });
    await expect(page.getByTestId('research-wam-unavailable')).toContainText('database_missing');
    await expect(page.getByTestId('research-cers-unavailable')).toContainText('database_missing');
    await expect(page.getByTestId('research-wam-empty')).toHaveCount(0);
  });

  test('actionable=true is flagged as a contract violation, not surfaced as an alert', async ({
    page,
  }) => {
    await installResearchPage(page);
    await page.route('**/api/runs/*/wam', (route) =>
      route.fulfill({
        json: {
          ...RESEARCH_WAM,
          data: {
            ...RESEARCH_WAM.data,
            live_actionable: true,
            assessments: RESEARCH_WAM.data.assessments.map((entry) => ({
              ...entry,
              actionable: true,
            })),
          },
        },
      }),
    );
    await page.goto('/investigations', { waitUntil: 'domcontentloaded' });
    await expect(page.getByTestId('research-plane-banner')).toContainText('异常');
    await expect(page.getByTestId('research-plane')).toContainText('ENABLED（异常）');
  });
});
