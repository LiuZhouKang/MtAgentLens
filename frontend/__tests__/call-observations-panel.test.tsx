// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import CallObservationsPanel from '@/components/calls/call-observations-panel';
import TracesPageClient from '@/components/traces/traces-page-client';
import { useAppStore } from '@/lib/store';
import { ApiError, api } from '@/lib/api';
import { CALLS_SCHEMA, CALL_OBSERVATION_SCHEMA } from '@/lib/call-observations';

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

const AGENT = {
  id: 'claude_code',
  display_name: 'Claude Code',
  basis: 'ancestor_exec',
  depth: 1,
};

function rawEntry(
  id: string,
  overrides: Record<string, unknown> = {},
  observation: Record<string, unknown> = {},
) {
  return {
    id,
    timestamp_ns: '1700000000000000000',
    pid: 42,
    comm: 'synthetic-agent',
    source: 'http_parser',
    observation: { ...OBSERVATION, ...observation },
    ...overrides,
  };
}

function rawSnapshot(observations: unknown[] = [rawEntry('run:1:0')], overrides: object = {}) {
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

function createWrapper() {
  const queryClient = new QueryClient({
    // Normal cache semantics (no gcTime: 0): background refetch must retain the
    // last successful snapshot while a newer fetch is in flight or fails.
    defaultOptions: { queries: { retry: false } },
  });
  return {
    queryClient,
    Wrapper({ children }: { children: React.ReactNode }) {
      return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
    },
  };
}

function renderPanel() {
  const { queryClient, Wrapper } = createWrapper();
  const rendered = render(<CallObservationsPanel />, { wrapper: Wrapper });
  return { queryClient, ...rendered };
}

function resetStore() {
  useAppStore.setState({
    activeRunId: 'run-a',
    dataSource: { kind: 'run', runId: 'run-a' },
    appState: 'replay',
    alerts: [],
    dataLoading: false,
  });
}

beforeEach(() => {
  vi.restoreAllMocks();
  resetStore();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  resetStore();
});

describe('CallObservationsPanel', () => {
  it('renders unknown, zero and unsafe counters without inventing precision', async () => {
    vi.spyOn(api, 'getCalls').mockResolvedValue(
      rawSnapshot([
        rawEntry('zero', {}, { input_tokens: 0, output_tokens: null }),
        rawEntry('unsafe', {}, { input_tokens: 9007199254740993, output_tokens: null }),
        rawEntry(
          'mcp',
          {},
          {
            protocol: 'mcp',
            kind: 'mcp_response',
            status: 'completed',
            model: null,
            tool_names: ['search'],
          },
        ),
      ]),
    );
    renderPanel();

    const table = await screen.findByTestId('calls-table');
    expect(within(table).getAllByTestId('call-observation-row')).toHaveLength(3);
    expect(screen.getByTestId('usage-input_tokens').textContent).toContain('覆盖 2/3');
    expect(screen.getByTestId('usage-input_tokens').textContent).toContain('1 条无法精确表示');
    expect(screen.getByTestId('usage-output_tokens').textContent).toContain('覆盖 1/3');
    expect(screen.getByTestId('usage-output_tokens').textContent).toContain('2 条未知');
    expect(within(table).getAllByText('无法精确表示').length).toBeGreaterThan(0);
    expect(within(table).getAllByText('未知').length).toBeGreaterThan(0);
    expect(within(table).getAllByText('0').length).toBeGreaterThan(0);
    expect(within(table).getByText('协议响应完成')).toBeDefined();
    expect(screen.getByTestId('calls-mcp-note').textContent).toContain('不代表工具已执行');
  });

  it('filters by protocol, process and text and keeps window/coverage counts visible', async () => {
    vi.spyOn(api, 'getCalls').mockResolvedValue(
      rawSnapshot([
        rawEntry('a', { comm: 'alpha' }, { model: 'claude-x', tool_names: ['Read'] }),
        rawEntry(
          'b',
          { comm: 'beta' },
          { protocol: 'mcp', kind: 'mcp_response', model: null, tool_names: ['search'] },
        ),
        rawEntry(
          'c',
          { comm: 'alpha' },
          {
            protocol: 'openai_chat',
            model: 'gpt-x',
            response_id: 'resp-9',
            tool_names: [],
          },
        ),
      ]),
    );
    renderPanel();
    await screen.findByTestId('calls-table');

    fireEvent.change(screen.getByLabelText('协议筛选'), { target: { value: 'mcp' } });
    expect(screen.getAllByTestId('call-observation-row')).toHaveLength(1);
    expect(screen.getByTestId('calls-window-count').textContent).toContain('1 / 3');

    fireEvent.change(screen.getByLabelText('协议筛选'), { target: { value: 'all' } });
    fireEvent.change(screen.getByLabelText('进程筛选'), { target: { value: 'alpha' } });
    expect(screen.getAllByTestId('call-observation-row')).toHaveLength(2);

    fireEvent.change(screen.getByLabelText('文本筛选'), { target: { value: 'resp-9' } });
    expect(screen.getAllByTestId('call-observation-row')).toHaveLength(1);
    expect(screen.getByText('gpt-x')).toBeDefined();

    fireEvent.change(screen.getByLabelText('文本筛选'), { target: { value: 'no-such' } });
    expect(screen.getByTestId('calls-filtered-empty')).toBeDefined();
    expect(screen.queryByTestId('calls-table')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: '清除筛选' }));
    expect(screen.getAllByTestId('call-observation-row')).toHaveLength(3);
  });

  it('renders the inferred agent hint with its basis and marks unknown rows', async () => {
    vi.spyOn(api, 'getCalls').mockResolvedValue(
      rawSnapshot([
        rawEntry('known', { agent: AGENT }),
        rawEntry('unknown', { comm: 'other-agent' }),
      ]),
    );
    renderPanel();

    const table = await screen.findByTestId('calls-table');
    const rows = within(table).getAllByTestId('call-observation-row');
    expect(rows[0].getAttribute('data-agent-id')).toBe('claude_code');
    expect(within(rows[0]).getByText('Claude Code')).toBeDefined();
    expect(within(rows[0]).getByText(/祖先可执行/).textContent).toContain('推断');
    expect(rows[1].getAttribute('data-agent-id')).toBe('');
    expect(within(rows[1]).getByText('未知 Agent')).toBeDefined();

    const note = screen.getByTestId('calls-agent-note');
    expect(note.textContent).toContain('推断');
    expect(note.textContent).toContain('不代表认证');
  });

  it('filters by agent id and text search includes the agent display name', async () => {
    vi.spyOn(api, 'getCalls').mockResolvedValue(
      rawSnapshot([
        rawEntry('a', { agent: AGENT }),
        rawEntry('b', {
          agent: {
            id: 'openclaw',
            display_name: 'OpenClaw',
            basis: 'own_comm',
            depth: 0,
          },
        }),
        rawEntry('c'),
      ]),
    );
    renderPanel();
    await screen.findByTestId('calls-table');

    fireEvent.change(screen.getByLabelText('Agent 筛选'), {
      target: { value: 'claude_code' },
    });
    expect(screen.getAllByTestId('call-observation-row')).toHaveLength(1);
    expect(
      within(screen.getAllByTestId('call-observation-row')[0]).getByText('Claude Code'),
    ).toBeDefined();
    expect(screen.getByRole('button', { name: '清除筛选' })).toBeDefined();

    fireEvent.click(screen.getByRole('button', { name: '清除筛选' }));
    expect(screen.getAllByTestId('call-observation-row')).toHaveLength(3);
    expect((screen.getByLabelText('Agent 筛选') as HTMLSelectElement).value).toBe('all');

    fireEvent.change(screen.getByLabelText('文本筛选'), {
      target: { value: 'openclaw' },
    });
    expect(screen.getAllByTestId('call-observation-row')).toHaveLength(1);
    expect(
      within(screen.getAllByTestId('call-observation-row')[0]).getByText('OpenClaw'),
    ).toBeDefined();
  });

  it('shows an unavailable state for an unknown schema instead of zero success', async () => {
    vi.spyOn(api, 'getCalls').mockResolvedValue({ schema: 'mtagentlens.calls/v2' });
    renderPanel();

    expect(await screen.findByTestId('calls-invalid')).toBeDefined();
    expect(screen.queryByTestId('calls-table')).toBeNull();
    expect(screen.queryByText('0 条')).toBeNull();
    expect(screen.getByTestId('calls-invalid').textContent).toContain('未按 0 条成功处理');
  });

  it('distinguishes a missing artifact from an empty artifact and a failed request', async () => {
    const getCalls = vi
      .spyOn(api, 'getCalls')
      .mockRejectedValueOnce(new ApiError('not found', 404));
    const { unmount } = renderPanel();
    expect(await screen.findByTestId('calls-missing-artifact')).toBeDefined();
    expect(screen.queryByTestId('calls-empty')).toBeNull();
    unmount();
    cleanup();

    getCalls.mockReset().mockResolvedValue(rawSnapshot([]));
    renderPanel();
    expect(await screen.findByTestId('calls-empty')).toBeDefined();
    expect(screen.queryByTestId('calls-missing-artifact')).toBeNull();
  });

  it('shows a failed request with retry and recovers from the same validated parser', async () => {
    vi.spyOn(api, 'getCalls')
      .mockRejectedValueOnce(new ApiError('backend exploded', 500))
      .mockResolvedValueOnce(rawSnapshot([rawEntry('x', {}, { model: 'recovered-model' })]));
    renderPanel();

    const error = await screen.findByTestId('calls-error');
    expect(error.textContent).toContain('backend exploded');
    fireEvent.click(screen.getByRole('button', { name: '重试' }));
    await screen.findByTestId('calls-table');
    expect(screen.getByText('recovered-model')).toBeDefined();
  });

  it('keeps the last valid snapshot visible and labels it stale when a background refetch fails', async () => {
    const getCalls = vi
      .spyOn(api, 'getCalls')
      .mockResolvedValueOnce(rawSnapshot([rawEntry('a', {}, { model: 'stable-model' })]))
      .mockRejectedValueOnce(new ApiError('refetch exploded', 500));
    const { queryClient } = renderPanel();

    await screen.findByText('stable-model');
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: ['run-calls', 'run-a'] });
    });

    const stale = await screen.findByTestId('calls-stale');
    expect(stale.textContent).toContain('上一次有效快照');
    expect(stale.textContent).toContain('refetch exploded');
    expect(screen.getByText('stable-model')).toBeDefined();
    expect(screen.getByTestId('calls-table')).toBeDefined();
    expect(screen.queryByTestId('calls-error')).toBeNull();
    expect(getCalls).toHaveBeenCalledTimes(2);

    getCalls.mockResolvedValueOnce(rawSnapshot([rawEntry('a', {}, { model: 'fresh-model' })]));
    fireEvent.click(within(stale).getByRole('button', { name: '重试' }));
    await screen.findByText('fresh-model');
    await waitFor(() => expect(screen.queryByTestId('calls-stale')).toBeNull());
  });

  it('shows a fetching indicator while a live background refetch is pending', async () => {
    let finishRefetch!: (value: unknown) => void;
    vi.spyOn(api, 'getCalls')
      .mockResolvedValueOnce(rawSnapshot([rawEntry('a', {}, { model: 'stable-model' })]))
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finishRefetch = resolve;
          }),
      );
    const { queryClient } = renderPanel();

    await screen.findByText('stable-model');
    let pending!: Promise<unknown>;
    act(() => {
      pending = queryClient.refetchQueries({ queryKey: ['run-calls', 'run-a'] });
    });

    expect(await screen.findByTestId('calls-refreshing')).toBeDefined();
    expect(screen.getByText('stable-model')).toBeDefined();
    await act(async () => {
      finishRefetch(rawSnapshot([rawEntry('a', {}, { model: 'updated-model' })]));
      await pending;
    });
    await screen.findByText('updated-model');
    expect(screen.queryByTestId('calls-refreshing')).toBeNull();
  });

  it('does not inherit the previous run snapshot when the next run fetch fails', async () => {
    vi.spyOn(api, 'getCalls').mockImplementation((id: string) => {
      if (id === 'run-a') {
        return Promise.resolve(rawSnapshot([rawEntry('a', {}, { model: 'model-a' })]));
      }
      return Promise.reject(new ApiError('run-b unavailable', 500));
    });
    renderPanel();
    await screen.findByText('model-a');

    act(() => {
      useAppStore.setState({
        activeRunId: 'run-b',
        dataSource: { kind: 'run', runId: 'run-b' },
      });
    });

    expect(await screen.findByTestId('calls-error')).toBeDefined();
    expect(screen.queryByText('model-a')).toBeNull();
    expect(screen.queryByTestId('calls-stale')).toBeNull();
  });

  it('enables queries for a backend /db source associated with the active run', async () => {
    const getCalls = vi.spyOn(api, 'getCalls').mockResolvedValue(rawSnapshot());
    useAppStore.setState({
      activeRunId: 'run-db',
      dataSource: { kind: 'db', label: 'run-db', runId: 'run-db' },
    });
    renderPanel();

    expect(await screen.findByTestId('calls-table')).toBeDefined();
    expect(getCalls).toHaveBeenCalledWith('run-db');
  });

  it('keeps an imported local db unavailable even when a run id is active', async () => {
    const getCalls = vi.spyOn(api, 'getCalls').mockResolvedValue(rawSnapshot());
    useAppStore.setState({
      activeRunId: 'run-a',
      dataSource: { kind: 'db', label: 'imported.db' },
    });
    renderPanel();

    const unavailable = await screen.findByTestId('calls-source-unavailable');
    expect(unavailable.textContent).toContain('导入');
    expect(getCalls).not.toHaveBeenCalled();
  });

  it('makes the scrollable table region keyboard focusable and scrollable', async () => {
    vi.spyOn(api, 'getCalls').mockResolvedValue(rawSnapshot());
    renderPanel();

    const region = await screen.findByTestId('calls-table-scroll');
    expect(region.getAttribute('tabindex')).toBe('0');
    region.focus();
    expect(document.activeElement).toBe(region);
    fireEvent.keyDown(region, { key: 'ArrowRight' });
    expect(region.scrollLeft).toBeGreaterThan(0);
  });

  it('explains that the download is a derived value-state view without bodies', async () => {
    vi.spyOn(api, 'getCalls').mockResolvedValue(rawSnapshot());
    renderPanel();

    const note = await screen.findByTestId('calls-export-note');
    expect(note.textContent).toContain('元数据');
    expect(note.textContent).toContain('未知');
    expect(note.textContent).toContain('不含请求体');
  });

  it('does not show previous-run rows while the next run is loading', async () => {
    vi.spyOn(api, 'getCalls').mockImplementation((id: string) => {
      if (id === 'run-a') {
        return Promise.resolve(rawSnapshot([rawEntry('a', {}, { model: 'model-a' })]));
      }
      return new Promise(() => {});
    });
    renderPanel();
    await screen.findByTestId('calls-table');
    expect(screen.getByText('model-a')).toBeDefined();

    act(() => {
      useAppStore.setState({
        activeRunId: 'run-b',
        dataSource: { kind: 'run', runId: 'run-b' },
      });
    });

    await waitFor(() => expect(screen.getByTestId('calls-loading')).toBeDefined());
    expect(screen.queryByText('model-a')).toBeNull();
    expect(screen.queryByTestId('calls-table')).toBeNull();
  });

  it('explains why imported/db data sources have no call artifact', async () => {
    const getCalls = vi.spyOn(api, 'getCalls').mockResolvedValue(rawSnapshot());
    useAppStore.setState({
      activeRunId: null,
      dataSource: { kind: 'db', label: 'imported.db' },
    });
    renderPanel();

    const unavailable = await screen.findByTestId('calls-source-unavailable');
    expect(unavailable.textContent).toContain('导入');
    expect(getCalls).not.toHaveBeenCalled();
  });
});

describe('TracesPageClient call observation entry', () => {
  it('keeps the call panel visible for an API run with zero responsibility alerts', async () => {
    vi.spyOn(api, 'getCalls').mockResolvedValue(rawSnapshot());
    vi.spyOn(api, 'getEvidence').mockResolvedValue({
      evidence: [],
      intents: [],
      actions: [],
      non_links: [],
    });

    render(<TracesPageClient />, { wrapper: createWrapper().Wrapper });

    expect(await screen.findByTestId('calls-table')).toBeDefined();
    expect(screen.getByText('暂无追踪数据')).toBeDefined();
    expect(screen.getByTestId('call-observations-panel')).toBeDefined();
  });

  it('treats a backend-downloaded db with the active run id as calls-eligible with zero alerts', async () => {
    const getCalls = vi.spyOn(api, 'getCalls').mockResolvedValue(rawSnapshot());
    vi.spyOn(api, 'getEvidence').mockResolvedValue({
      evidence: [],
      intents: [],
      actions: [],
      non_links: [],
    });
    useAppStore.setState({
      activeRunId: 'run-db',
      dataSource: { kind: 'db', label: 'run-db', runId: 'run-db' },
      alerts: [],
    });

    render(<TracesPageClient />, { wrapper: createWrapper().Wrapper });

    expect(await screen.findByTestId('calls-table')).toBeDefined();
    expect(getCalls).toHaveBeenCalledWith('run-db');
    await waitFor(() => expect(useAppStore.getState().pageReady).toBe(true));
    expect(screen.getByText('暂无追踪数据')).toBeDefined();
  });
});
