// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import SessionsPageClient, {
  type SessionsLoaders,
} from '@/components/sessions/sessions-page-client';
import { SessionTrace } from '@/components/sessions/session-trace';
import { SessionWaterfall } from '@/components/sessions/session-waterfall';
import type {
  Diagnostics,
  InspectorResponse,
  RunIndexEntry,
  SessionStats,
  SessionSummary,
  SessionsResponse,
  Span,
  SpansResponse,
  StatusSnapshot,
  StatsResponse,
  TrajectoryResponse,
  TrajectoryRow,
} from '@/lib/telemetry/schema';
import {
  TelemetryAuthError,
  TelemetryFetchError,
  TelemetryWarmingError,
} from '@/lib/telemetry/schema';

const routerMock = vi.hoisted(() => ({
  replace: vi.fn(),
  search: 'run=live',
}));

vi.mock('next/navigation', () => ({
  useRouter: () => ({ replace: routerMock.replace, push: vi.fn() }),
  usePathname: () => '/sessions',
  useSearchParams: () => new URLSearchParams(routerMock.search),
}));

vi.mock('@/lib/store', () => ({
  useAppStore: (selector: (state: { setPageReady: (ready: boolean) => void }) => unknown) =>
    selector({ setPageReady: () => {} }),
}));

const DIAGNOSTICS: Diagnostics = {
  truncated: false,
  window_start_ns: 1_700_000_000_000_000_000,
  window_end_ns: 1_700_000_009_000_000_000,
  unknown_fields: [],
  synthetic_ids: true,
  source: 'events_artifact',
  drops: 0,
  line_errors: 0,
  pairing: 'unavailable',
  requests_total: null,
  requests_paired: null,
  requests_ambiguous: null,
  requests_unpaired: null,
  tools_proposed: null,
  tools_dispatched: null,
  tools_paired: null,
  ttft_requests: null,
  unattributed_effects: null,
  open_spans: null,
  spans_truncated: null,
  warming: null,
  window_truncated: null,
};

const SESSION_ID = 's-4001-1700000000000000000';
const SESSION_ID_2 = 's-4002-1700000000000000000';

const SESSION = {
  session_id: SESSION_ID,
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
  root_pid: 4_001,
  root_start_ns: 1_700_000_000_000_000_000,
  wall_ms: 9_000,
  llm_ms: null,
  tool_sum_ms: null,
  ttft_avg_ms: null,
  ttft_requests: 0,
  pairing: 'unavailable',
  spans: 2,
  cost_micros: null,
  cost_currency: null,
  cost_kind: null,
  cost_price_version: null,
};

const SESSION_2 = {
  ...SESSION,
  session_id: SESSION_ID_2,
  agent: { id: 'codex_cli', name: 'Codex CLI', basis: 'ancestorexec' },
  requests: 1,
  input_tokens: 40,
  output_tokens: 10,
  errors: 0,
  status: 'ok',
  model: 'gpt-5-codex',
};

const STATUS: StatusSnapshot = {
  schema: 'mtagentlens.status/v1',
  runtime: { health: 'ok' },
  capture: {
    protocols: ['anthropic', 'openai_chat'],
    tls: [{ id: 'boring_ssl_pattern', status: 'verified' }],
    stdio: { status: 'candidate' },
  },
  artifacts: { events: true, source: 'live' },
  activity: { sessions: 1, requests: 4, files: 2, network: 2, processes: 2, truncated: false },
};

const SESSIONS_RESPONSE: SessionsResponse = {
  run_id: 'live',
  diagnostics: DIAGNOSTICS,
  data: [SESSION],
};

const STATS: SessionStats = {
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
  paired_requests: null,
  ambiguous_requests: null,
  unpaired_requests: null,
  cost_micros: null,
  cost_currency: null,
  cost_kind: null,
  cost_price_version: null,
  cost_priced_requests: 0,
};

const STATS_RESPONSE: StatsResponse = {
  run_id: 'live',
  session_id: SESSION_ID,
  diagnostics: DIAGNOSTICS,
  data: STATS,
};

function trajectoryRow(overrides: Partial<TrajectoryResponse['data'][number]> = {}) {
  return {
    row_id: 'row-0-effect',
    kind: 'effect' as const,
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
    end_timestamp_ns: null,
    duration_ms: null,
    ttft_ms: null,
    parent_span_id: null,
    pairing: null,
    tool_call_id: null,
    provenance: 'process:pid=4001',
    cost_micros: null,
    cost_currency: null,
    cost_kind: null,
    cost_price_version: null,
    ...overrides,
  };
}

const TRAJECTORY_ROWS = [
  trajectoryRow(),
  trajectoryRow({
    row_id: 'row-1-file',
    span_id: 'sp-1-file',
    kind: 'effect',
    title: 'file Read',
    detail: '/workspace/package.json',
    timestamp_ns: 1_700_000_003_000_000_000,
    status: 'low',
    provenance: 'process:pid=4001',
  }),
  trajectoryRow({
    row_id: 'row-6-request',
    span_id: 'sp-6-request',
    kind: 'request',
    title: 'anthropic messages',
    detail: 'Bash, Read',
    timestamp_ns: 1_700_000_006_000_000_000,
    status: 'ok',
    model: 'claude-opus-5-5',
    input_tokens: 1_200,
    output_tokens: 340,
    duration_ms: null,
    pairing: 'request_only',
    parent_span_id: null,
    provenance: null,
  }),
  trajectoryRow({
    row_id: 'row-7-tool',
    span_id: 'sp-7-tool',
    kind: 'tool_proposed',
    title: 'Bash',
    detail: 'npm test',
    timestamp_ns: 1_700_000_007_000_000_000,
    status: 'proposed',
    model: 'claude-opus-5-5',
    tool_name: 'Bash',
  }),
];

const TRAJECTORY_RESPONSE: TrajectoryResponse = {
  run_id: 'live',
  session_id: SESSION_ID,
  diagnostics: DIAGNOSTICS,
  next_cursor: null,
  exhausted: true,
  data: TRAJECTORY_ROWS,
};

const SPANS_RESPONSE: SpansResponse = {
  run_id: 'live',
  session_id: SESSION_ID,
  diagnostics: {
    ...DIAGNOSTICS,
    pairing: 'paired',
    requests_total: 4,
    requests_paired: 3,
    requests_ambiguous: 1,
    requests_unpaired: 0,
    tools_proposed: 4,
    tools_dispatched: 2,
    tools_paired: 2,
    open_spans: 1,
  },
  next_cursor: null,
  exhausted: true,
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
        attributes: [{ key: 'mtl.span.kind', value: { stringValue: 'agent' } }],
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
        start_time_ns: 1_700_000_006_000_000_000,
        end_time_ns: 1_700_000_008_400_000_000,
        duration_ms: 2_400,
        status: { code: 'OK', message: null },
        attributes: [
          { key: 'gen_ai.operation.name', value: { stringValue: 'chat' } },
          { key: 'gen_ai.request.model', value: { stringValue: 'claude-opus-5-5' } },
          { key: 'gen_ai.usage.input_tokens', value: { intValue: '1200' } },
          { key: 'gen_ai.usage.output_tokens', value: { intValue: '340' } },
          { key: 'mtl.span.kind', value: { stringValue: 'request' } },
        ],
        events: [],
        mtl_observation_id: 'row-6-request',
        open: false,
      },
      {
        trace_id: 'trace-1',
        span_id: 'span-tool',
        parent_span_id: 'span-request',
        name: 'Bash',
        kind: 'INTERNAL',
        start_time_ns: 1_700_000_007_000_000_000,
        end_time_ns: null,
        duration_ms: null,
        status: { code: 'UNSET', message: null },
        attributes: [
          { key: 'gen_ai.operation.name', value: { stringValue: 'execute_tool' } },
          { key: 'gen_ai.tool.name', value: { stringValue: 'Bash' } },
          { key: 'mtl.span.kind', value: { stringValue: 'tool_proposed' } },
          { key: 'mtl.duration.unknown', value: { boolValue: true } },
        ],
        events: [],
        mtl_observation_id: 'row-7-tool',
        open: true,
      },
    ],
  },
};

const INSPECTOR_RESPONSE: InspectorResponse = {
  run_id: 'live',
  session_id: SESSION_ID,
  diagnostics: DIAGNOSTICS,
  next_cursor: null,
  exhausted: true,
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
    {
      seq: 1,
      kind: 'process:EXEC',
      timestamp_ns: 1_700_000_001_000_000_000,
      pid: 4_002,
      comm: 'node',
      summary: 'process EXEC',
      raw: { source: 'process', event: 'EXEC' },
    },
    {
      seq: 2,
      kind: 'http_parser',
      timestamp_ns: 1_700_000_006_000_000_000,
      pid: 4_001,
      comm: 'claude',
      summary: 'http_parser',
      raw: { source: 'tls_capture' },
    },
    {
      seq: 3,
      kind: 'http_parser',
      timestamp_ns: 1_700_000_007_000_000_000,
      pid: 4_001,
      comm: 'claude',
      summary: 'http_parser',
      raw: { source: 'tls_capture' },
    },
  ],
};

const LIVE_RUN: RunIndexEntry = {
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

function makeLoaders(overrides: Partial<SessionsLoaders> = {}): SessionsLoaders {
  return {
    loadStatus: vi.fn(async () => STATUS),
    loadSessions: vi.fn(async () => SESSIONS_RESPONSE),
    loadStats: vi.fn(async () => STATS_RESPONSE),
    loadTrajectory: vi.fn(async () => TRAJECTORY_RESPONSE),
    loadInspector: vi.fn(async () => INSPECTOR_RESPONSE),
    loadSpans: vi.fn(async () => SPANS_RESPONSE),
    loadRuns: vi.fn(async () => [LIVE_RUN]),
    loadActiveRun: vi.fn(async () => LIVE_RUN),
    loadGlobalSessions: vi.fn(async () => {
      throw new TelemetryFetchError('HTTP 404', 404);
    }),
    loadSessionDetail: vi.fn(async () => SESSION),
    ...overrides,
  };
}

beforeEach(() => {
  routerMock.search = 'run=live';
  routerMock.replace.mockClear();
  // Agent Prism's responsive hook reads matchMedia; jsdom does not ship it.
  if (!window.matchMedia) {
    Object.defineProperty(window, 'matchMedia', {
      writable: true,
      value: (query: string) => ({
        matches: false,
        media: query,
        onchange: null,
        addEventListener: () => {},
        removeEventListener: () => {},
        addListener: () => {},
        removeListener: () => {},
        dispatchEvent: () => false,
      }),
    });
  }
});

afterEach(() => {
  cleanup();
});

describe('sessions workbench — overview', () => {
  it('renders the flight deck shell, identity, KPIs, span waterfall and diagnostics rail', async () => {
    const loaders = makeLoaders();
    const { container } = render(<SessionsPageClient loaders={loaders} pollIntervalMs={0} />);

    expect(screen.getByRole('heading', { name: '会话工作台' })).toBeTruthy();
    await waitFor(() => {
      expect(within(screen.getByTestId('session-list')).getByText('Claude Code')).toBeTruthy();
    });

    expect(screen.getByTestId('session-identity')).toBeTruthy();
    expect(screen.getByTestId('overview-requests').textContent).toBe('4');
    expect(screen.getByTestId('overview-input').textContent).toBe('4,800');
    expect(screen.getByTestId('overview-output').textContent).toBe('1,360');
    expect(screen.getByTestId('session-diagnostics')).toBeTruthy();
    expect(screen.getByTestId('request-ledger')).toBeTruthy();
    expect(screen.getByTestId('effects-ledger')).toBeTruthy();
    expect(screen.getByTestId('token-composition')).toBeTruthy();
    // Null cache values are unknown, never a fabricated zero.
    expect(
      within(screen.getByTestId('session-diagnostics')).getAllByText('—').length,
    ).toBeGreaterThan(0);
    // The retired L0–L6 ladder must not appear anywhere on the page.
    expect(container.textContent ?? '').not.toMatch(/\bL[0-6]\b/);
    // The list DOM lands one commit before its passive effects fire, so the
    // first fetch is not observable yet. Wait for it instead of racing it.
    await waitFor(() => {
      expect(loaders.loadStats).toHaveBeenCalledTimes(1);
      expect(loaders.loadSpans).toHaveBeenCalledTimes(1);
      expect(loaders.loadTrajectory).toHaveBeenCalledTimes(1);
    });
  });

  it('renders the real span projection with lanes and opens an inline span detail', async () => {
    render(<SessionsPageClient loaders={makeLoaders()} pollIntervalMs={0} />);

    const waterfall = await screen.findByTestId('session-waterfall');
    await waitFor(() => {
      expect(within(waterfall).getByText('SPAN PROJECTION')).toBeTruthy();
    });
    expect(within(waterfall).getByText('anthropic claude-opus-5-5')).toBeTruthy();
    expect(within(waterfall).getByText('Bash')).toBeTruthy();

    fireEvent.click(within(waterfall).getByText('anthropic claude-opus-5-5'));
    const detail = await screen.findByTestId('waterfall-detail');
    expect(within(detail).getByText('span-request')).toBeTruthy();
    expect(within(detail).getByText('span-root')).toBeTruthy();
    expect(within(detail).getByText(/gen_ai.request.model/)).toBeTruthy();

    fireEvent.keyDown(document, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByTestId('waterfall-detail')).toBeNull();
    });
  });

  it('falls back to the trajectory-derived timeline when /spans is not served', async () => {
    const loaders = makeLoaders({
      loadSpans: vi.fn(async () => {
        throw new Error('Asset not found');
      }),
    });
    render(<SessionsPageClient loaders={loaders} pollIntervalMs={0} />);

    const waterfall = await screen.findByTestId('session-waterfall');
    await waitFor(() => {
      expect(within(waterfall).getByText('TRAJECTORY DERIVED')).toBeTruthy();
    });
    expect(await within(waterfall).findByText('process exec')).toBeTruthy();
    expect(await within(waterfall).findByText('file Read')).toBeTruthy();
    // The page still renders the ledgers instead of failing closed.
    expect(screen.getByTestId('request-ledger')).toBeTruthy();
  });

  it('defaults to the ranked first session, not the backend order', async () => {
    const runLevel = {
      ...SESSION,
      session_id: 's-run-1700000000000000000',
      derivation: 'run',
      profile: 'S0',
      agent: null,
      requests: 0,
      input_tokens: null,
      output_tokens: null,
      status: 'unknown',
    };
    const loaders = makeLoaders({
      // Backend order puts the empty run-level session first.
      loadSessions: vi.fn(async () => ({ ...SESSIONS_RESPONSE, data: [runLevel, SESSION] })),
    });
    render(<SessionsPageClient loaders={loaders} pollIntervalMs={0} />);

    await waitFor(() => {
      expect(within(screen.getByTestId('session-identity')).getByText('Claude Code')).toBeTruthy();
    });
    expect(within(screen.getByTestId('session-identity')).queryByText('未知 Agent')).toBeNull();
    // The redirect fires from a passive effect, which React may flush after the
    // DOM assertion above. Wait for it instead of sampling once, otherwise the
    // test fails only when the suite runs under load.
    await waitFor(() => {
      expect(routerMock.replace).toHaveBeenCalledWith(
        `/sessions?run=live&session=${SESSION_ID}`,
        { scroll: false },
      );
    });
  });

  it('selects sessions with the keyboard in the ranked rail', async () => {
    const loaders = makeLoaders({
      loadSessions: vi.fn(async () => ({ ...SESSIONS_RESPONSE, data: [SESSION, SESSION_2] })),
    });
    render(<SessionsPageClient loaders={loaders} pollIntervalMs={0} />);

    const list = await screen.findByTestId('session-list');
    await waitFor(() => {
      expect(within(list).getByText('Claude Code')).toBeTruthy();
      expect(within(list).getByText('Codex CLI')).toBeTruthy();
    });
    const first = screen.getByTestId('session-item-0');
    fireEvent.keyDown(first, { key: 'ArrowDown' });
    await waitFor(() => {
      expect(routerMock.replace).toHaveBeenCalledWith(
        `/sessions?run=live&session=${SESSION_ID_2}`,
        { scroll: false },
      );
    });
  });

  it('canonicalizes the session query once the list resolves', async () => {
    render(<SessionsPageClient loaders={makeLoaders()} pollIntervalMs={0} />);
    await waitFor(() => {
      expect(routerMock.replace).toHaveBeenCalledWith(`/sessions?run=live&session=${SESSION_ID}`, {
        scroll: false,
      });
    });
  });

  it('shows an explicit empty state for a run without sessions', async () => {
    const loaders = makeLoaders({
      loadSessions: vi.fn(async () => ({ ...SESSIONS_RESPONSE, data: [] })),
    });
    render(<SessionsPageClient loaders={loaders} pollIntervalMs={0} />);
    await waitFor(() => {
      expect(screen.getByTestId('sessions-empty')).toBeTruthy();
    });
  });

  it('renders an error state and recovers on retry', async () => {
    const loadSessions = vi
      .fn<NonNullable<SessionsLoaders['loadSessions']>>()
      .mockRejectedValueOnce(new Error('upstream unavailable'))
      .mockResolvedValue(SESSIONS_RESPONSE);
    const loaders = makeLoaders({ loadSessions });
    render(<SessionsPageClient loaders={loaders} pollIntervalMs={0} />);

    await waitFor(() => {
      expect(screen.getByTestId('sessions-error')).toBeTruthy();
    });
    expect(screen.getByText('upstream unavailable')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: '重试' }));
    await waitFor(() => {
      expect(within(screen.getByTestId('session-list')).getByText('Claude Code')).toBeTruthy();
    });
    expect(screen.queryByTestId('sessions-error')).toBeNull();
  });

  it('keeps the last good data and flags it stale when a refresh fails', async () => {
    const loadSessions = vi
      .fn<NonNullable<SessionsLoaders['loadSessions']>>()
      .mockResolvedValueOnce(SESSIONS_RESPONSE)
      .mockRejectedValue(new Error('refresh failed'));
    const loaders = makeLoaders({ loadSessions });
    render(<SessionsPageClient loaders={loaders} pollIntervalMs={40} />);

    await waitFor(() => {
      expect(screen.getByTestId('sessions-stale')).toBeTruthy();
    });
    expect(within(screen.getByTestId('session-list')).getByText('Claude Code')).toBeTruthy();
    expect(screen.getByTestId('overview-requests').textContent).toBe('4');
  });
});

describe('sessions workbench — trajectory', () => {
  it('renders the event ledger and opens the detail drawer', async () => {
    routerMock.search = `run=live&session=${SESSION_ID}&view=trajectory`;
    render(<SessionsPageClient loaders={makeLoaders()} pollIntervalMs={0} />);

    await waitFor(() => {
      expect(screen.getByTestId('session-trajectory')).toBeTruthy();
      expect(screen.getByText('process exec')).toBeTruthy();
    });
    expect(screen.getByText('anthropic messages')).toBeTruthy();
    expect(screen.queryByText('tool_proposed')).toBeNull();
    expect(screen.getAllByText('工具提议').length).toBeGreaterThan(0);

    fireEvent.click(screen.getByRole('button', { name: /process exec/ }));
    const drawer = await screen.findByTestId('trajectory-drawer');
    expect(within(drawer).getByText('row-0-effect')).toBeTruthy();
    expect(within(drawer).getByText(/RAW JSON/)).toBeTruthy();
    expect(within(drawer).getByText('process:pid=4001')).toBeTruthy();

    fireEvent.keyDown(document, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByTestId('trajectory-drawer')).toBeNull();
    });
  });

  it('filters the ledger by kind', async () => {
    routerMock.search = `run=live&session=${SESSION_ID}&view=trajectory`;
    render(<SessionsPageClient loaders={makeLoaders()} pollIntervalMs={0} />);
    await waitFor(() => {
      expect(screen.getByText('process exec')).toBeTruthy();
    });

    const group = screen.getByRole('group', { name: '按事件类型筛选' });
    fireEvent.click(within(group).getByRole('button', { name: /请求/ }));
    await waitFor(() => {
      expect(screen.queryByText('process exec')).toBeNull();
    });
    expect(screen.getByText('anthropic messages')).toBeTruthy();
  });
});

describe('sessions workbench — stats', () => {
  it('renders request-only stats plus the per-request ledger with — cells', async () => {
    routerMock.search = `run=live&session=${SESSION_ID}&view=stats`;
    render(<SessionsPageClient loaders={makeLoaders()} pollIntervalMs={0} />);

    const panel = await screen.findByTestId('session-stats');
    await waitFor(() => {
      expect(within(panel).getByText('9.00 s')).toBeTruthy();
    });
    expect(within(panel).getAllByText('request only').length).toBeGreaterThan(0);
    expect(within(panel).getByRole('rowheader', { name: 'Cache hit' })).toBeTruthy();
    expect(within(panel).getByRole('rowheader', { name: 'Cache read' })).toBeTruthy();
    expect(within(panel).getByText('LLM 请求数（request 单位，不是 turn/step）')).toBeTruthy();
    expect(within(panel).getAllByText('—').length).toBeGreaterThanOrEqual(4);
    // Per-request ledger shows the request row with unknown durations as —.
    await waitFor(() => {
      expect(within(panel).getByText('anthropic messages')).toBeTruthy();
    });
  });
});

describe('sessions workbench — inspector', () => {
  it('lists raw events, filters by type and reports exhaustion', async () => {
    routerMock.search = `run=live&session=${SESSION_ID}&view=inspector`;
    render(<SessionsPageClient loaders={makeLoaders()} pollIntervalMs={0} />);

    const panel = await screen.findByTestId('session-inspector');
    await waitFor(() => {
      expect(within(panel).getAllByText('已加载全部 4 条 · exhausted').length).toBeGreaterThan(0);
    });

    fireEvent.change(screen.getByLabelText('事件类型'), { target: { value: 'http_parser' } });
    await waitFor(() => {
      expect(within(panel).getByText('2/4 条')).toBeTruthy();
    });

    fireEvent.click(within(panel).getAllByRole('button', { name: /http_parser/ })[0]);
    const drawer = await screen.findByTestId('inspector-drawer');
    expect(within(drawer).getByText(/tls_capture/)).toBeTruthy();
  });

  it('renders an inspector error without hiding the shell', async () => {
    routerMock.search = `run=live&session=${SESSION_ID}&view=inspector`;
    const loaders = makeLoaders({
      loadInspector: vi.fn(async () => {
        throw new Error('inspector offline');
      }),
    });
    render(<SessionsPageClient loaders={loaders} pollIntervalMs={0} />);
    await waitFor(() => {
      expect(screen.getByTestId('inspector-error')).toBeTruthy();
    });
  });
});

describe('sessions workbench — trace', () => {
  it('remounts the Agent Prism tree when the spans projection replaces the fallback', async () => {
    const props = {
      session: SESSION,
      spansLoading: false,
      spansTruncated: null,
      rows: TRAJECTORY_ROWS,
      rowsLoading: false,
      rowsError: null,
      onRetry: () => {},
    } as const;
    const { rerender } = render(
      <SessionTrace
        {...props}
        spans={null}
        traceId={null}
        spansError={new Error('spans not served')}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId('session-trace').textContent ?? '').toContain('TRAJECTORY DERIVED');
    });
    const fallbackTitles = screen
      .getAllByRole('treeitem')
      .map((item) => item.textContent ?? '')
      .join(' | ');
    expect(fallbackTitles).toContain('process exec');

    rerender(
      <SessionTrace
        {...props}
        spans={SPANS_RESPONSE.data.spans}
        traceId={SPANS_RESPONSE.data.trace_id}
        spansError={null}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId('session-trace').textContent ?? '').toContain('SPAN PROJECTION');
      const titles = screen
        .getAllByRole('treeitem')
        .map((item) => item.textContent ?? '')
        .join(' | ');
      expect(titles).toContain('anthropic claude-opus-5-5');
      expect(titles).not.toContain('process exec');
    });
  });

  it('renders the Agent Prism tree from /spans with unknown durations as —', async () => {
    routerMock.search = `run=live&session=${SESSION_ID}&view=trace`;
    render(<SessionsPageClient loaders={makeLoaders()} pollIntervalMs={0} />);

    const panel = await screen.findByTestId('session-trace');
    await waitFor(() => {
      expect(panel.textContent ?? '').toContain('anthropic claude-opus-5-5');
    });
    expect(within(panel).getByText('SPAN PROJECTION')).toBeTruthy();
    // The vendored badge patch labels contract lanes instead of UNKNOWN.
    expect(within(panel).getAllByText('REQUEST').length).toBeGreaterThan(0);
    expect(within(panel).getAllByText('TOOL PROPOSED').length).toBeGreaterThan(0);
    expect(within(panel).getAllByText('—').length).toBeGreaterThan(0);
    expect(panel.textContent ?? '').not.toContain('0ms');
  });
});

// ── P5: cross-run workspace, auth, trace UX, ledgers ──────────────────────

const ARCHIVED_RUN: RunIndexEntry = {
  run_id: '20261028-demo',
  state: 'final',
  run_status: 'completed',
  started_at_ns: 1_700_000_000_000_000_000,
  scenario_ids: ['demo'],
  artifact_availability: {
    events: true,
    database: false,
    alerts: false,
    correlation_evidence: false,
    evaluation: false,
  },
  final_verdict: { decision: 'ok', severity: null, authority: null, alert_id: null },
};

const SESSION_R2: SessionSummary = {
  ...SESSION,
  session_id: 's-5001-1700000000000000000',
  run_id: '20261028-demo',
  agent: { id: 'codex_cli', name: 'Codex CLI', basis: 'own_exec' },
  model: 'gpt-5-codex',
  requests: 9,
  input_tokens: 900,
  output_tokens: 100,
  errors: 0,
  status: 'ok',
};

function crossRunLoaders(overrides: Partial<SessionsLoaders> = {}): SessionsLoaders {
  return makeLoaders({
    loadRuns: vi.fn(async () => [LIVE_RUN, ARCHIVED_RUN]),
    loadActiveRun: vi.fn(async () => LIVE_RUN),
    loadSessions: vi.fn(async (run: string) =>
      run === 'live'
        ? SESSIONS_RESPONSE
        : { ...SESSIONS_RESPONSE, run_id: '20261028-demo', data: [SESSION_R2] },
    ),
    ...overrides,
  });
}

function spanFixture(overrides: Partial<Span>): Span {
  return {
    trace_id: 'trace-1',
    span_id: 'span-x',
    parent_span_id: null,
    name: 'span',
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
  };
}

function largeSpans(count: number): Span[] {
  const start = 1_700_000_000_000_000_000;
  const spans: Span[] = [
    spanFixture({
      span_id: 'root',
      name: 'session root',
      start_time_ns: start,
      end_time_ns: start + 9_000_000_000,
      duration_ms: 9_000,
      attributes: [{ key: 'mtl.span.kind', value: { stringValue: 'session' } }],
    }),
  ];
  for (let index = 0; index < count; index += 1) {
    const at = start + index * 5_000_000;
    spans.push(
      spanFixture({
        span_id: `span-${index}`,
        parent_span_id: 'root',
        name: `process ${index}`,
        start_time_ns: at,
        end_time_ns: at + 2_000_000,
        duration_ms: 2,
        attributes: [{ key: 'mtl.span.kind', value: { stringValue: 'process' } }],
      }),
    );
  }
  return spans;
}

describe('sessions workbench — cross-run workspace', () => {
  it('composes runs when /api/sessions is not served and marks the fallback', async () => {
    routerMock.search = '';
    render(<SessionsPageClient loaders={crossRunLoaders()} pollIntervalMs={0} />);

    const list = await screen.findByTestId('session-list');
    await waitFor(() => {
      expect(within(list).getByText('Claude Code')).toBeTruthy();
      expect(within(list).getByText('Codex CLI')).toBeTruthy();
    });
    expect(within(list).getByText('COMPOSED')).toBeTruthy();
    expect(screen.getByTestId('workspace-composed-note')).toBeTruthy();
    // Cross-run rows carry their owning run id.
    expect(within(list).getByText('20261028-demo')).toBeTruthy();
    expect(screen.getByLabelText('scope')).toBeTruthy();
  });

  it('consumes the bounded index endpoint (INDEX, subset fields, lazy detail, load more)', async () => {
    routerMock.search = 'run=all';
    const indexRow = (sessionId: string, runId: string, agentName: string, model: string) => ({
      run_id: runId,
      session_id: sessionId,
      agent: { id: 'agent', name: agentName, basis: 'own_exec' },
      model,
      status: 'completed',
      requests: 3,
      input_tokens: 1_000,
      output_tokens: 200,
      wall_ms: 4_500,
      pairing: 'paired',
      spans: 4,
      started_at_ns: 1_700_000_000_000_000_000,
    });
    const loadGlobalSessions = vi.fn(
      async (_options?: {
        query?: string;
        sort?: string;
        limit?: number;
        cursor?: string | null;
      }) => ({
        rows: [
          indexRow(SESSION_ID, 'live', 'Claude Code', 'claude-opus-5-5'),
          ...(_options?.cursor
            ? [indexRow('s-5001-1700000000000000000', '20261028-demo', 'Codex CLI', 'gpt-5-codex')]
            : []),
        ],
        next_cursor: _options?.cursor ? null : 'cursor-2',
        exhausted: false,
        diagnostics: {
          ...DIAGNOSTICS,
          warming: true,
          window_truncated: false,
        },
      }),
    );
    const loadSessionDetail = vi.fn(async () => SESSION);
    render(
      <SessionsPageClient
        loaders={crossRunLoaders({ loadGlobalSessions, loadSessionDetail })}
        pollIntervalMs={0}
      />,
    );

    const list = await screen.findByTestId('session-list');
    await waitFor(() => {
      expect(within(list).getByText('INDEX')).toBeTruthy();
    });
    expect(screen.queryByTestId('workspace-composed-note')).toBeNull();
    // Selecting an index row lazily fetches the full summary for identity/KPI.
    await waitFor(() => {
      expect(loadSessionDetail).toHaveBeenCalledWith('live', SESSION_ID, expect.anything());
      expect(within(screen.getByTestId('session-identity')).getByText('Claude Code')).toBeTruthy();
    });
    // WARMING is surfaced, not hidden.
    expect(screen.getByText('WARMING')).toBeTruthy();
    expect(screen.getByTestId('workspace-warming-note')).toBeTruthy();

    const more = within(list).getByRole('button', { name: '加载更多会话' });
    fireEvent.click(more);
    await waitFor(() => {
      expect(loadGlobalSessions).toHaveBeenCalledTimes(2);
    });
    expect(loadGlobalSessions.mock.calls[1][0]).toMatchObject({ cursor: 'cursor-2' });
  });

  it('keeps index-subset fields unknown until the detail resolves', async () => {
    routerMock.search = 'run=all';
    const loadGlobalSessions = vi.fn(async () => ({
      rows: [
        {
          run_id: 'live',
          session_id: SESSION_ID,
          agent: { id: 'claude_code', name: 'Claude Code', basis: 'own_exec' },
          model: 'claude-opus-5-5',
          status: 'completed',
          requests: 3,
          input_tokens: 1_000,
          output_tokens: 200,
          wall_ms: 4_500,
          pairing: 'paired',
          spans: 4,
          started_at_ns: 1_700_000_000_000_000_000,
        },
      ],
      next_cursor: null,
      exhausted: true,
      diagnostics: null,
    }));
    // Never resolves: the index row must stay a subset (no invented errors).
    const loadSessionDetail = vi.fn(() => new Promise<SessionSummary>(() => {}));
    render(
      <SessionsPageClient
        loaders={crossRunLoaders({ loadGlobalSessions, loadSessionDetail })}
        pollIntervalMs={0}
      />,
    );
    const list = await screen.findByTestId('session-list');
    await waitFor(() => {
      expect(within(list).getByText('INDEX')).toBeTruthy();
    });
    expect(screen.getByTestId('session-item-0').textContent).toContain('ERR —');
    // profile is also absent from the index subset.
    expect(screen.getByTestId('session-item-0').textContent).not.toContain('S1');
    expect(screen.queryByTestId('session-identity')).toBeNull();
  });

  it('keeps search and sort in the URL state', async () => {
    routerMock.search = 'run=all';
    render(<SessionsPageClient loaders={crossRunLoaders()} pollIntervalMs={0} />);
    const list = await screen.findByTestId('session-list');
    await waitFor(() => expect(within(list).getByText('Claude Code')).toBeTruthy());

    const search = screen.getByLabelText('搜索会话（agent / model / session id）');
    fireEvent.change(search, { target: { value: 'gpt' } });
    await waitFor(() => {
      const urls = routerMock.replace.mock.calls.map((call) => String(call[0]));
      expect(urls.some((url) => url.includes('q=gpt'))).toBe(true);
    });

    const sortGroup = within(list).getByRole('group', { name: '会话排序' });
    fireEvent.click(within(sortGroup).getByRole('button', { name: 'Requests' }));
    await waitFor(() => {
      const urls = routerMock.replace.mock.calls.map((call) => String(call[0]));
      expect(urls.some((url) => url.includes('sort=requests'))).toBe(true);
    });
  });

  it('filters the composed workspace by a literal query', async () => {
    routerMock.search = 'run=all&q=codex';
    render(<SessionsPageClient loaders={crossRunLoaders()} pollIntervalMs={0} />);
    const list = await screen.findByTestId('session-list');
    await waitFor(() => {
      expect(within(list).getByText('Codex CLI')).toBeTruthy();
    });
    expect(within(list).queryByText('Claude Code')).toBeNull();
  });

  it('switches scope back to a single run and clears the selected session', async () => {
    routerMock.search = 'run=all&session=' + SESSION_ID;
    render(<SessionsPageClient loaders={crossRunLoaders()} pollIntervalMs={0} />);
    const list = await screen.findByTestId('session-list');
    await waitFor(() => expect(within(list).getByText('Claude Code')).toBeTruthy());

    fireEvent.change(screen.getByLabelText('scope'), { target: { value: 'live' } });
    await waitFor(() => {
      const urls = routerMock.replace.mock.calls.map((call) => String(call[0]));
      expect(
        urls.some((url) => url.startsWith('/sessions?run=live') && !url.includes('session=')),
      ).toBe(true);
    });
  });
});

describe('sessions workbench — warming runtime', () => {
  it('renders an explicit warming state instead of a zero-session dashboard', async () => {
    routerMock.search = 'run=live';
    const loadSessions = vi.fn(async () => {
      throw new TelemetryWarmingError('projection warming', 503);
    });
    render(<SessionsPageClient loaders={makeLoaders({ loadSessions })} pollIntervalMs={0} />);
    const warming = await screen.findByTestId('sessions-warming');
    expect(warming.textContent).toContain('warming');
    expect(screen.queryByTestId('sessions-empty')).toBeNull();
    expect(screen.queryByTestId('overview-requests')).toBeNull();
  });

  it('auto-paginates /spans until exhausted and labels the result', async () => {
    routerMock.search = `run=live&session=${SESSION_ID}&view=trace`;
    const pageOne = {
      ...SPANS_RESPONSE,
      data: { trace_id: 'trace-1', spans: SPANS_RESPONSE.data.spans.slice(0, 2) },
      next_cursor: 'spans-cursor-1',
      exhausted: false,
    };
    const pageTwo = {
      ...SPANS_RESPONSE,
      data: { trace_id: 'trace-1', spans: SPANS_RESPONSE.data.spans.slice(2) },
      next_cursor: null,
      exhausted: true,
    };
    const loadSpans = vi.fn(
      async (
        _run: string,
        _sessionId: string,
        options?: { limit?: number; cursor?: string | null },
      ) => (options?.cursor ? pageTwo : pageOne),
    );
    render(<SessionsPageClient loaders={makeLoaders({ loadSpans })} pollIntervalMs={0} />);
    const panel = await screen.findByTestId('session-trace');
    await waitFor(() => {
      expect(within(panel).getAllByRole('treeitem')).toHaveLength(3);
    });
    expect(loadSpans.mock.calls.length).toBeGreaterThanOrEqual(2);
    expect(loadSpans.mock.calls[1][2]).toMatchObject({ cursor: 'spans-cursor-1' });
    expect(within(panel).queryByTestId('trace-load-more-spans')).toBeNull();
  });
});

describe('sessions workbench — auth gate', () => {
  it('renders a token gate for 401 and reconnects after the token is supplied', async () => {
    routerMock.search = 'run=live';
    const loadSessions = vi
      .fn<NonNullable<SessionsLoaders['loadSessions']>>()
      .mockRejectedValueOnce(new TelemetryAuthError('token required', 401))
      .mockResolvedValue(SESSIONS_RESPONSE);
    render(<SessionsPageClient loaders={makeLoaders({ loadSessions })} pollIntervalMs={0} />);

    const gate = await screen.findByTestId('sessions-auth-required');
    expect(gate.textContent).toContain('MTAGENTLENS_AUTH_TOKEN');
    // Never a fake 0-request dashboard while unauthenticated.
    expect(screen.queryByTestId('session-identity')).toBeNull();
    expect(screen.queryByTestId('overview-requests')).toBeNull();

    fireEvent.change(screen.getByLabelText('访问令牌'), { target: { value: 'secret-token' } });
    fireEvent.click(screen.getByRole('button', { name: '保存并重连' }));
    await waitFor(() => {
      expect(within(screen.getByTestId('session-list')).getByText('Claude Code')).toBeTruthy();
    });
    expect(window.sessionStorage.getItem('mtlens.auth_token')).toBe('secret-token');
    window.sessionStorage.removeItem('mtlens.auth_token');
  });
});

describe('sessions workbench — request ledger grouping/cost', () => {
  function groupedTrajectory(requestOverrides: Partial<TrajectoryRow> = {}): TrajectoryResponse {
    const request = trajectoryRow({
      row_id: 'req-1',
      span_id: 'sp-req-1',
      kind: 'request',
      title: 'anthropic messages',
      duration_ms: 1_200,
      end_timestamp_ns: 1_700_000_007_200_000_000,
      pairing: 'paired',
      parent_span_id: null,
      ...requestOverrides,
    });
    const tool: TrajectoryRow = trajectoryRow({
      row_id: 'tool-1',
      span_id: 'sp-tool-1',
      kind: 'tool_proposed',
      title: 'Bash',
      timestamp_ns: 1_700_000_006_100_000_000,
      parent_span_id: 'sp-req-1',
      tool_name: 'Bash',
    });
    return {
      ...TRAJECTORY_RESPONSE,
      data: [request, tool, ...TRAJECTORY_ROWS.filter((row) => row.kind === 'effect')],
    };
  }

  it('groups child rows under their request and shows cost as —', async () => {
    routerMock.search = `run=live&session=${SESSION_ID}`;
    const loaders = makeLoaders({
      loadTrajectory: vi.fn(async () => groupedTrajectory()),
    });
    render(<SessionsPageClient loaders={loaders} pollIntervalMs={0} />);

    const ledger = await screen.findByTestId('request-ledger');
    await waitFor(() => {
      expect(within(ledger).getAllByTestId('request-ledger-child-row').length).toBe(1);
    });
    const requestRow = ledger.querySelector('[data-display-type="request"]');
    expect(requestRow?.querySelector('.deck-cost')?.textContent).toBe('—');
    // Collapsing the group hides the child row.
    fireEvent.click(within(ledger).getByRole('button', { name: /折叠 request/ }));
    await waitFor(() => {
      expect(within(ledger).queryAllByTestId('request-ledger-child-row')).toHaveLength(0);
    });
  });

  it('renders list-price estimates with a priced denominator and never claims billed', async () => {
    const pricedStats: SessionStats = {
      ...STATS,
      cost_micros: 1_234_000,
      cost_currency: 'USD',
      cost_kind: 'list_price_estimate',
      cost_price_version: '2026-11-01',
      cost_priced_requests: 2,
    };
    const pricedTrajectory = groupedTrajectory({
      cost_micros: 420_000,
      cost_currency: 'USD',
      cost_kind: 'list_price_estimate',
      cost_price_version: '2026-11-01',
    });
    routerMock.search = `run=live&session=${SESSION_ID}&view=stats`;
    const first = render(
      <SessionsPageClient
        loaders={makeLoaders({
          loadStats: vi.fn(async () => ({ ...STATS_RESPONSE, data: pricedStats })),
          loadTrajectory: vi.fn(async () => pricedTrajectory),
        })}
        pollIntervalMs={0}
      />,
    );
    const statsPanel = await screen.findByTestId('session-stats');
    await waitFor(() => {
      expect(within(statsPanel).getByText('List-price est.')).toBeTruthy();
    });
    expect(statsPanel.textContent).toContain('$1.23 est.');
    expect(statsPanel.textContent).toContain('priced 2/4');
    expect(statsPanel.textContent).toContain('不是账单');
    // Per-request priced row shows the estimate; unknown rows stay —.
    const ledger = within(statsPanel).getByRole('table', { name: /逐 request 统计与配对状态/ });
    await waitFor(() => {
      expect(within(ledger).getAllByRole('row').length).toBeGreaterThan(1);
    });
    expect(ledger.textContent).toContain('$0.42 est.');
    expect(ledger.textContent).toContain('—');
    first.unmount();

    // Overview request ledger uses the same list-price semantics.
    routerMock.search = `run=live&session=${SESSION_ID}`;
    render(
      <SessionsPageClient
        loaders={makeLoaders({
          loadStats: vi.fn(async () => ({ ...STATS_RESPONSE, data: pricedStats })),
          loadTrajectory: vi.fn(async () => pricedTrajectory),
        })}
        pollIntervalMs={0}
      />,
    );
    const overview = await screen.findByTestId('request-ledger');
    await waitFor(() => {
      expect(overview.querySelector('[data-display-type="request"] .deck-cost')?.textContent).toBe(
        '$0.42 est.',
      );
    });
    // Session-level list-price KPI mirrors the stats sum + coverage denominator.
    await waitFor(() => {
      // The KPI value is shortened so it does not ellipsize; the "EST." label
      // and the "not billed" foot carry the estimate semantics.
      expect(screen.getByTestId('overview-cost').textContent).toBe('$1.23');
    });
    const costKpi = screen.getByTestId('overview-cost').closest('.deck-kpi');
    expect(costKpi?.textContent).toContain('LIST PRICE EST.');
    expect(costKpi?.textContent).toContain('priced 2/4');
    expect(costKpi?.textContent).toContain('not billed');
  });
});

describe('sessions workbench — spans truncation', () => {
  const truncated: SpansResponse = {
    ...SPANS_RESPONSE,
    next_cursor: null,
    exhausted: true,
    diagnostics: { ...SPANS_RESPONSE.diagnostics, spans_truncated: true },
  };

  it('shows the projection truncation badge on the hero and in Trace', async () => {
    routerMock.search = `run=live&session=${SESSION_ID}`;
    render(
      <SessionsPageClient
        loaders={makeLoaders({ loadSpans: vi.fn(async () => truncated) })}
        pollIntervalMs={0}
      />,
    );
    expect(await screen.findByTestId('waterfall-truncated')).toBeTruthy();
  });

  it('shows the projection truncation badge in the Trace header', async () => {
    routerMock.search = `run=live&session=${SESSION_ID}&view=trace`;
    render(
      <SessionsPageClient
        loaders={makeLoaders({ loadSpans: vi.fn(async () => truncated) })}
        pollIntervalMs={0}
      />,
    );
    expect(await screen.findByTestId('trace-truncated')).toBeTruthy();
  });
});

describe('sessions workbench — trace scope and critical path', () => {
  it('re-roots the tree for Root/Entrypoint scope', async () => {
    routerMock.search = `run=live&session=${SESSION_ID}&view=trace`;
    render(<SessionsPageClient loaders={makeLoaders()} pollIntervalMs={0} />);
    const panel = await screen.findByTestId('session-trace');
    await waitFor(() => {
      expect(within(panel).getAllByRole('treeitem')).toHaveLength(3);
    });

    // Root scope keeps the trace roots and their witnessed descendants.
    fireEvent.click(within(panel).getByRole('button', { name: 'Root' }));
    await waitFor(() => {
      expect(within(panel).getAllByRole('treeitem')).toHaveLength(3);
    });

    // Entrypoint re-roots at the witnessed request span: the session/process
    // ancestors are dropped (2 remaining: request + tool).
    fireEvent.click(within(panel).getByRole('button', { name: 'Entrypoint' }));
    await waitFor(() => {
      expect(within(panel).getAllByRole('treeitem')).toHaveLength(2);
    });
  });

  it('computes critical path from witnessed durations only and highlights it', async () => {
    routerMock.search = `run=live&session=${SESSION_ID}&view=trace`;
    render(<SessionsPageClient loaders={makeLoaders()} pollIntervalMs={0} />);
    const panel = await screen.findByTestId('session-trace');
    const toggle = await within(panel).findByTestId('trace-critical-path');
    expect(toggle.textContent).toContain('critical');
    expect(toggle.getAttribute('data-state')).toBe('partial');
    expect(panel.textContent ?? '').toContain('witnessed');

    fireEvent.click(toggle);
    await waitFor(() => {
      expect(panel.querySelectorAll('[data-critical="true"]').length).toBeGreaterThan(0);
    });
    expect(toggle.getAttribute('aria-pressed')).toBe('true');
  });

  it('reports critical path unknown (never 0) when no duration is witnessed', async () => {
    routerMock.search = `run=live&session=${SESSION_ID}&view=trace`;
    const unknownSpans: Span[] = [
      spanFixture({ span_id: 'root', open: true, end_time_ns: null, duration_ms: null }),
      spanFixture({
        span_id: 'child',
        parent_span_id: 'root',
        open: true,
        end_time_ns: null,
        duration_ms: null,
      }),
    ];
    const unknownSpansResponse: SpansResponse = {
      ...SPANS_RESPONSE,
      next_cursor: null,
      exhausted: true,
      data: { trace_id: 'trace-1', spans: unknownSpans },
    };
    render(
      <SessionsPageClient
        loaders={makeLoaders({ loadSpans: vi.fn(async () => unknownSpansResponse) })}
        pollIntervalMs={0}
      />,
    );
    const toggle = await screen.findByTestId('trace-critical-path');
    expect(toggle.textContent).toContain('unknown');
    expect(toggle.hasAttribute('disabled')).toBe(true);
    expect(screen.getByTestId('session-trace').textContent ?? '').not.toMatch(/critical · 0 ms/);
  });

  it('virtualizes a 5 000-span trace without mounting all rows', async () => {
    const spans = largeSpans(4_999);
    const response: SpansResponse = {
      ...SPANS_RESPONSE,
      next_cursor: null,
      exhausted: true,
      data: { trace_id: 'trace-large', spans },
    };
    render(
      <SessionTrace
        session={SESSION}
        spans={response.data.spans}
        traceId={response.data.trace_id}
        spansLoading={false}
        spansError={null}
        spansTruncated
        rows={[]}
        rowsLoading={false}
        rowsError={null}
        onRetry={() => {}}
      />,
    );
    const virtual = await screen.findByTestId('virtual-tree');
    expect(virtual.getAttribute('data-row-count')).toBe('5000');
    // jsdom has no layout height, so only the virtual window is mounted (often
    // zero rows) — the point is that 5 000 cards are not mounted at once.
    await waitFor(() => {
      expect(screen.queryAllByRole('treeitem').length).toBeLessThan(5000);
    });
    expect(screen.getByTestId('session-trace').textContent).toContain('5k cap');
    expect(virtual.textContent ?? '').toContain('virtualized');
  });
});

describe('sessions workbench — waterfall zoom/virtualization', () => {
  it('exposes time zoom controls and virtualizes hundreds of rows', async () => {
    const spans = largeSpans(299);
    render(
      <SessionWaterfall
        session={SESSION}
        spans={spans}
        spansLoading={false}
        spansTruncated={null}
        traceId="trace-large"
        rows={[]}
        rowsLoading={false}
        rowsError={null}
        onRetry={() => {}}
      />,
    );
    const rows = await screen.findByTestId('waterfall-rows');
    expect(rows.getAttribute('data-virtualized')).toBe('true');
    expect(screen.queryByTestId('waterfall-zoom-label')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: '放大时间轴' }));
    await waitFor(() => {
      expect(screen.getByTestId('waterfall-zoom-label')).toBeTruthy();
    });
    fireEvent.click(screen.getByRole('button', { name: '重置时间轴缩放' }));
    await waitFor(() => {
      expect(screen.queryByTestId('waterfall-zoom-label')).toBeNull();
    });
  });
});
