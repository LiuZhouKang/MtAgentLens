'use client';

import { useCallback, useEffect, useRef, useState } from 'react';
import { usePathname, useRouter, useSearchParams } from 'next/navigation';
import dynamic from 'next/dynamic';
import { useAppStore } from '@/lib/store';
import {
  SESSION_VIEWS,
  SESSION_VIEW_LABELS,
  TelemetryAuthError,
  isWarmingError,
  fetchActiveRun,
  fetchGlobalSessions,
  fetchInspector,
  fetchRuns,
  fetchSessionDetail,
  fetchSessions,
  fetchSpans,
  fetchStats,
  fetchStatus,
  fetchTrajectory,
  type Diagnostics,
  type InspectorResponse,
  type InspectorRow,
  type SessionStats,
  type SessionSummary,
  type SessionView,
  type SessionsResponse,
  type Span,
  type SpansResponse,
  type StatusSnapshot,
  type StatsResponse,
  type TrajectoryResponse,
  type TrajectoryRow,
} from '@/lib/telemetry/schema';
import { SessionAuthGate } from './session-auth-gate';
import { SessionDiagnostics } from './session-diagnostics';
import { SessionInspector } from './session-inspector';
import { SessionList } from './session-list';
import { SessionOverview } from './session-overview';
import { MemoryGraphPanel } from './memory-graph-panel';
import { LoadingRows, WorkbenchState } from './session-primitives';
import { SessionStatsPanel } from './session-stats';
import { SessionsMasthead } from './sessions-masthead';
import { SessionsStyles } from './sessions-theme';
import { SessionTrajectory } from './session-trajectory';
import { useWorkspaceSessions } from './use-workspace-sessions';
import type { WorkspaceLoaders } from './use-workspace-sessions';
import {
  CROSS_RUN,
  readWorkspaceQuery,
  withSummary,
  type SessionSort,
  type WorkspaceSession,
} from './session-workspace';

const SessionTrace = dynamic(
  () => import('./session-trace').then((module) => module.SessionTrace),
  {
    ssr: false,
    loading: () => <LoadingRows label="加载 Trace 视图…" lines={6} />,
  },
);

export type SessionsLoaders = {
  loadStatus: (signal?: AbortSignal) => Promise<StatusSnapshot>;
  loadSessions: (run: string, signal?: AbortSignal) => Promise<SessionsResponse>;
  loadTrajectory: (
    run: string,
    sessionId: string,
    options?: { limit?: number; cursor?: string | null },
    signal?: AbortSignal,
  ) => Promise<TrajectoryResponse>;
  loadStats: (run: string, sessionId: string, signal?: AbortSignal) => Promise<StatsResponse>;
  loadInspector: (
    run: string,
    sessionId: string,
    options?: { limit?: number; cursor?: string | null },
    signal?: AbortSignal,
  ) => Promise<InspectorResponse>;
  loadSpans: (
    run: string,
    sessionId: string,
    options?: { limit?: number; cursor?: string | null },
    signal?: AbortSignal,
  ) => Promise<SpansResponse>;
  loadRuns: (
    signal?: AbortSignal,
  ) => Promise<Awaited<ReturnType<typeof fetchRuns>>>;
  loadActiveRun: (
    signal?: AbortSignal,
  ) => Promise<Awaited<ReturnType<typeof fetchActiveRun>>>;
  loadGlobalSessions: (
    options?: {
      query?: string;
      sort?: 'started_desc' | 'started_asc' | 'requests_desc';
      limit?: number;
      cursor?: string | null;
    },
    signal?: AbortSignal,
  ) => Promise<Awaited<ReturnType<typeof fetchGlobalSessions>>>;
  loadSessionDetail: (
    run: string,
    sessionId: string,
    signal?: AbortSignal,
  ) => Promise<SessionSummary>;
};

export const defaultSessionsLoaders: SessionsLoaders = {
  loadStatus: fetchStatus,
  loadSessions: fetchSessions,
  loadTrajectory: fetchTrajectory,
  loadStats: fetchStats,
  loadInspector: fetchInspector,
  loadSpans: fetchSpans,
  loadRuns: fetchRuns,
  loadActiveRun: fetchActiveRun,
  loadGlobalSessions: fetchGlobalSessions,
  loadSessionDetail: async (run, sessionId, signal) => {
    const response = await fetchSessionDetail(run, sessionId, signal);
    return response.data;
  },
};

const DEFAULT_POLL_MS = 5_000;
const TRAJECTORY_LIMIT = 200;
const SPANS_LIMIT = 5_000;
/** Bounded auto-pagination: 4 pages × 5 000 spans = 20 000 (well under 8 MiB/page). */
const SPANS_AUTO_PAGES = 4;

type PagedPayload<Row> = {
  data: Row[];
  next_cursor: string | null;
  exhausted: boolean | null;
  diagnostics: Diagnostics;
};

type PagedState<Row> = {
  key: string | null;
  rows: Row[];
  nextCursor: string | null;
  exhausted: boolean | null;
  diagnostics: Diagnostics | null;
  error: Error | null;
  loading: boolean;
  loadingMore: boolean;
};

const EMPTY_PAGED: PagedState<never> = {
  key: null,
  rows: [],
  nextCursor: null,
  exhausted: null,
  diagnostics: null,
  error: null,
  loading: false,
  loadingMore: false,
};

function isAbort(value: unknown): boolean {
  return (
    typeof value === 'object' &&
    value !== null &&
    'name' in value &&
    (value as { name?: unknown }).name === 'AbortError'
  );
}

function isAuth(value: unknown): value is TelemetryAuthError {
  return (
    value instanceof TelemetryAuthError ||
    (value != null && (value as Error).name === 'TelemetryAuthError')
  );
}

function toError(value: unknown): Error {
  if (isAbort(value)) return new Error('请求超时（8 秒）或被中断');
  if (value instanceof Error) return value;
  return new Error(String(value));
}

function readView(raw: string | null): SessionView {
  return (SESSION_VIEWS as readonly string[]).includes(raw ?? '')
    ? (raw as SessionView)
    : 'overview';
}

function readRunParam(raw: string | null): string {
  const trimmed = raw?.trim();
  if (!trimmed || trimmed === CROSS_RUN) return '';
  return trimmed;
}

/** First page + cursor append feed; a key change resets rows, stale data is kept. */
function usePagedFeed<Row, Response extends PagedPayload<Row>>(
  key: string | null,
  pageLimit: number | undefined,
  reloadKey: number,
  load: (cursor: string | null, signal?: AbortSignal) => Promise<Response>,
) {
  const loadRef = useRef(load);
  useEffect(() => {
    loadRef.current = load;
  }, [load]);

  const [state, setState] = useState<PagedState<Row>>(EMPTY_PAGED);
  const requestId = useRef(0);

  useEffect(() => {
    if (!key) return;
    const controller = new AbortController();
    let cancelled = false;
    const id = ++requestId.current;
    setState((previous) => ({
      key,
      rows: previous.key === key ? previous.rows : [],
      nextCursor: previous.key === key ? previous.nextCursor : null,
      exhausted: previous.key === key ? previous.exhausted : null,
      diagnostics: previous.key === key ? previous.diagnostics : null,
      error: null,
      loading: true,
      loadingMore: false,
    }));

    loadRef
      .current(null, controller.signal)
      .then((response) => {
        if (cancelled || requestId.current !== id) return;
        setState({
          key,
          rows: response.data,
          nextCursor: response.next_cursor,
          exhausted: response.exhausted,
          diagnostics: response.diagnostics,
          error: null,
          loading: false,
          loadingMore: false,
        });
      })
      .catch((caught: unknown) => {
        if (cancelled) return;
        setState((previous) =>
          previous.key === key ? { ...previous, error: toError(caught), loading: false } : previous,
        );
      });

    return () => {
      cancelled = true;
      controller.abort();
    };
  }, [key, pageLimit, reloadKey]);

  const visible: PagedState<Row> =
    key != null && state.key === key ? state : { ...EMPTY_PAGED, key, loading: key != null };

  const loadMore = useCallback(async () => {
    if (key == null || visible.nextCursor == null || visible.loadingMore) return;
    const cursor = visible.nextCursor;
    setState((previous) =>
      previous.key === key ? { ...previous, loadingMore: true, error: null } : previous,
    );
    try {
      const response = await loadRef.current(cursor);
      setState((previous) =>
        previous.key === key
          ? {
              ...previous,
              rows: [...previous.rows, ...response.data],
              nextCursor: response.next_cursor,
              exhausted: response.exhausted,
              diagnostics: response.diagnostics,
              loadingMore: false,
            }
          : previous,
      );
    } catch (caught) {
      setState((previous) =>
        previous.key === key
          ? { ...previous, loadingMore: false, error: toError(caught) }
          : previous,
      );
    }
  }, [key, visible.nextCursor, visible.loadingMore]);

  return {
    rows: visible.rows,
    nextCursor: visible.nextCursor,
    exhausted: visible.exhausted,
    diagnostics: visible.diagnostics,
    error: visible.error,
    loading: visible.loading,
    loadingMore: visible.loadingMore,
    loadMore,
  };
}

type SpansState = {
  key: string | null;
  spans: Span[] | null;
  traceId: string | null;
  diagnostics: Diagnostics | null;
  nextCursor: string | null;
  exhausted: boolean | null;
  error: Error | null;
  loading: boolean;
  loadingMore: boolean;
};

const EMPTY_SPANS: SpansState = {
  key: null,
  spans: null,
  traceId: null,
  diagnostics: null,
  nextCursor: null,
  exhausted: null,
  error: null,
  loading: false,
  loadingMore: false,
};

function useSpansFeed(
  key: string | null,
  reloadKey: number,
  load: (
    options: { limit?: number; cursor?: string | null },
    signal?: AbortSignal,
  ) => Promise<SpansResponse>,
) {
  const loadRef = useRef(load);
  useEffect(() => {
    loadRef.current = load;
  }, [load]);

  const [state, setState] = useState<SpansState>(EMPTY_SPANS);
  const cursorRef = useRef<string | null>(null);

  useEffect(() => {
    if (!key) return;
    const controller = new AbortController();
    let cancelled = false;
    cursorRef.current = null;
    setState((previous) => ({
      key,
      spans: previous.key === key ? previous.spans : null,
      traceId: previous.key === key ? previous.traceId : null,
      diagnostics: previous.key === key ? previous.diagnostics : null,
      nextCursor: null,
      exhausted: null,
      error: null,
      loading: true,
      loadingMore: false,
    }));
    void (async () => {
      try {
        let response = await loadRef.current({ limit: SPANS_LIMIT }, controller.signal);
        let spans = response.data.spans;
        let cursor = response.next_cursor;
        let pages = 1;
        let diagnostics = response.diagnostics;
        // Keyset-paginate until exhausted (bounded), so a >5 000-span session is
        // complete by default instead of silently stopping at page one.
        while (cursor && pages < SPANS_AUTO_PAGES && !cancelled) {
          response = await loadRef.current({ limit: SPANS_LIMIT, cursor }, controller.signal);
          spans = mergeSpans(spans, response.data.spans);
          cursor = response.next_cursor;
          diagnostics = response.diagnostics ?? diagnostics;
          pages += 1;
          if (response.exhausted === true) break;
        }
        if (cancelled) return;
        cursorRef.current = cursor;
        setState({
          key,
          spans,
          traceId: response.data.trace_id,
          diagnostics,
          nextCursor: cursor,
          exhausted: response.exhausted,
          error: null,
          loading: false,
          loadingMore: false,
        });
      } catch (caught) {
        if (cancelled) return;
        setState((previous) => ({
          ...previous,
          key,
          spans: null,
          traceId: null,
          diagnostics: null,
          nextCursor: null,
          exhausted: null,
          error: toError(caught),
          loading: false,
          loadingMore: false,
        }));
      }
    })();
    return () => {
      cancelled = true;
      controller.abort();
    };
  }, [key, reloadKey]);

  const loadMore = useCallback(async () => {
    const cursor = cursorRef.current;
    if (!key || !cursor || state.loadingMore) return;
    setState((previous) => ({ ...previous, loadingMore: true }));
    try {
      const response = await loadRef.current({ limit: SPANS_LIMIT, cursor });
      cursorRef.current = response.next_cursor;
      setState((previous) => ({
        ...previous,
        spans: mergeSpans(previous.spans, response.data.spans),
        nextCursor: response.next_cursor,
        exhausted: response.exhausted,
        diagnostics: response.diagnostics ?? previous.diagnostics,
        loadingMore: false,
      }));
    } catch (caught) {
      setState((previous) => ({
        ...previous,
        loadingMore: false,
        error: toError(caught),
      }));
    }
  }, [key, state.loadingMore]);

  const visible: SpansState =
    key != null && state.key === key ? state : { ...EMPTY_SPANS, key, loading: key != null };

  return { ...visible, loadMore };
}

/** Keyset pages are disjoint; dedupe by span_id defensively. */
function mergeSpans(previous: Span[] | null, next: Span[]): Span[] {
  if (previous == null) return next;
  const seen = new Set(previous.map((span) => span.span_id));
  return [...previous, ...next.filter((span) => !seen.has(span.span_id))];
}

function ViewTabs({
  view,
  onChange,
}: {
  view: SessionView;
  onChange: (view: SessionView) => void;
}) {
  return (
    <nav className="deck-tabs" aria-label="会话视图">
      {SESSION_VIEWS.map((entry) => (
        <button
          key={entry}
          type="button"
          className="deck-tab"
          aria-current={view === entry ? 'page' : undefined}
          onClick={() => onChange(entry)}
        >
          {SESSION_VIEW_LABELS[entry]}
        </button>
      ))}
    </nav>
  );
}

export default function SessionsPageClient({
  loaders = defaultSessionsLoaders,
  pollIntervalMs = DEFAULT_POLL_MS,
}: {
  loaders?: SessionsLoaders;
  pollIntervalMs?: number;
}) {
  const router = useRouter();
  const pathname = usePathname();
  const searchParams = useSearchParams();
  const setPageReady = useAppStore((state) => state.setPageReady);

  useEffect(() => {
    setPageReady(true);
  }, [setPageReady]);

  const queryString = searchParams.toString();
  const view = readView(searchParams.get('view'));
  const runParam = readRunParam(searchParams.get('run'));
  const { query, sort } = readWorkspaceQuery(searchParams);
  const sessionParam = searchParams.get('session');
  const crossRun = runParam === '';

  const loadersRef = useRef(loaders);
  useEffect(() => {
    loadersRef.current = loaders;
  }, [loaders]);

  const updateQuery = useCallback(
    (patch: {
      run?: string;
      session?: string | null;
      view?: SessionView;
      q?: string;
      sort?: SessionSort;
    }) => {
      const params = new URLSearchParams(queryString);
      if (patch.run !== undefined) {
        if (patch.run === '') params.set('run', CROSS_RUN);
        else params.set('run', patch.run);
      }
      if (patch.session !== undefined) {
        if (patch.session === null || patch.session === '') params.delete('session');
        else params.set('session', patch.session);
      }
      if (patch.view !== undefined) {
        if (patch.view === 'overview') params.delete('view');
        else params.set('view', patch.view);
      }
      if (patch.q !== undefined) {
        if (patch.q) params.set('q', patch.q);
        else params.delete('q');
      }
      if (patch.sort !== undefined) {
        if (patch.sort === 'tokens') params.delete('sort');
        else params.set('sort', patch.sort);
      }
      const next = params.toString();
      router.replace(next ? `${pathname}?${next}` : pathname, { scroll: false });
    },
    [pathname, queryString, router],
  );

  // ── /api/status (capture health) ─────────────────────────────────────────
  const [status, setStatus] = useState<StatusSnapshot | null>(null);
  const [statusError, setStatusError] = useState<Error | null>(null);
  const [statusAuth, setStatusAuth] = useState<number | null>(null);
  const [refreshKey, setRefreshKey] = useState(0);

  useEffect(() => {
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const tick = async () => {
      try {
        const snapshot = await loadersRef.current.loadStatus();
        if (cancelled) return;
        setStatus(snapshot);
        setStatusError(null);
        setStatusAuth(null);
      } catch (caught) {
        if (cancelled) return;
        if (isAuth(caught)) {
          setStatusAuth(caught.status);
        } else {
          setStatusError(toError(caught));
        }
      }
      if (pollIntervalMs > 0 && !cancelled) timer = setTimeout(tick, pollIntervalMs);
    };
    void tick();
    return () => {
      cancelled = true;
      if (timer) clearTimeout(timer);
    };
  }, [pollIntervalMs, refreshKey, runParam]);

  const workspaceLoaders: WorkspaceLoaders = {
    loadRuns: loaders.loadRuns,
    loadActiveRun: loaders.loadActiveRun,
    loadGlobalSessions: loaders.loadGlobalSessions,
    loadRunSessions: loaders.loadSessions,
  };
  const workspace = useWorkspaceSessions({
    run: runParam,
    query,
    sort,
    loaders: workspaceLoaders,
    pollIntervalMs,
    refreshKey,
  });

  const sessionRows = workspace.sessions;
  const selectedWorkspace: WorkspaceSession | null =
    (sessionParam
      ? workspace.allSessions.find((entry) => entry.session_id === sessionParam)
      : null) ??
    sessionRows[0] ??
    workspace.allSessions[0] ??
    null;
  const selectedId = selectedWorkspace?.session_id ?? null;
  const apiRun = selectedWorkspace?.run_id ?? (crossRun ? '' : runParam);
  const selectionKey = apiRun && selectedId ? `${apiRun}:${selectedId}` : null;

  // Index rows are a subset (telemetry-api-v1 §9.5): the full session summary
  // (derivation/profile/cache/counts) is fetched lazily on selection. Until it
  // lands the identity panel shows a loading state, never invented zeros.
  const [detailState, setDetailState] = useState<{
    key: string | null;
    summary: SessionSummary | null;
    error: Error | null;
    loading: boolean;
  }>({ key: null, summary: null, error: null, loading: false });

  useEffect(() => {
    if (!selectionKey || !apiRun || !selectedId) return;
    if (selectedWorkspace?.summary != null) return;
    let cancelled = false;
    const controller = new AbortController();
    setDetailState({ key: selectionKey, summary: null, error: null, loading: true });
    loadersRef.current
      .loadSessionDetail(apiRun, selectedId, controller.signal)
      .then((summary) => {
        if (cancelled) return;
        setDetailState({ key: selectionKey, summary, error: null, loading: false });
      })
      .catch((caught: unknown) => {
        if (cancelled) return;
        setDetailState({
          key: selectionKey,
          summary: null,
          error: toError(caught),
          loading: false,
        });
      });
    return () => {
      cancelled = true;
      controller.abort();
    };
  }, [selectionKey, apiRun, selectedId, selectedWorkspace?.summary]);

  const detailSummary =
    detailState.key === selectionKey ? detailState.summary : null;
  const selectedSession: SessionSummary | null =
    selectedWorkspace?.summary ?? detailSummary;
  const detailLoading =
    detailState.key === selectionKey && detailState.loading && selectedSession == null;
  const detailError =
    detailState.key === selectionKey ? detailState.error : null;
  // Once the detail lands, the rail row can show the full counters (errors etc.)
  // instead of the index subset's `—`, without refetching the whole list.
  const displayRows =
    detailSummary == null || selectedWorkspace == null || selectedWorkspace.summary != null
      ? workspace.sessions
      : workspace.sessions.map((item) =>
          item.run_id === selectedWorkspace.run_id &&
          item.session_id === selectedWorkspace.session_id
            ? withSummary(item, detailSummary)
            : item,
        );

  // A 503 warming runtime is a transient load state: retry automatically.
  useEffect(() => {
    if (!isWarmingError(detailError)) return;
    const timer = setTimeout(() => setRefreshKey((key) => key + 1), 3_000);
    return () => clearTimeout(timer);
  }, [detailError]);

  useEffect(() => {
    if (!selectedId || selectedId === sessionParam) return;
    updateQuery({ session: selectedId });
  }, [selectedId, sessionParam, updateQuery]);

  const retryAll = useCallback(() => {
    setRefreshKey((key) => key + 1);
    workspace.refresh();
  }, [workspace]);

  // ── session-scoped feeds ────────────────────────────────────────────────
  const [statsKeyVersion, setStatsKeyVersion] = useState(0);
  const [statsState, setStatsState] = useState<{
    key: string | null;
    data: SessionStats | null;
    diagnostics: Diagnostics | null;
    error: Error | null;
    loading: boolean;
  }>({ key: null, data: null, diagnostics: null, error: null, loading: false });
  const statsKey =
    (view === 'overview' || view === 'stats') && selectionKey ? selectionKey : null;

  useEffect(() => {
    if (!statsKey || !apiRun || !selectedId) return;
    let cancelled = false;
    const controller = new AbortController();
    setStatsState((previous) => ({
      key: statsKey,
      data: previous.key === statsKey ? previous.data : null,
      diagnostics: previous.key === statsKey ? previous.diagnostics : null,
      error: null,
      loading: true,
    }));
    loadersRef.current
      .loadStats(apiRun, selectedId, controller.signal)
      .then((response) => {
        if (cancelled) return;
        setStatsState({
          key: statsKey,
          data: response.data,
          diagnostics: response.diagnostics,
          error: null,
          loading: false,
        });
      })
      .catch((caught: unknown) => {
        if (cancelled) return;
        setStatsState((previous) =>
          previous.key === statsKey
            ? { ...previous, error: toError(caught), loading: false }
            : previous,
        );
      });
    return () => {
      cancelled = true;
      controller.abort();
    };
  }, [apiRun, selectedId, statsKey, statsKeyVersion]);

  const statsData = statsState.key === statsKey ? statsState.data : null;
  const statsDiagnostics = statsState.key === statsKey ? statsState.diagnostics : null;
  const statsError = statsState.key === statsKey ? statsState.error : null;
  const statsLoading = statsState.key === statsKey ? statsState.loading : statsKey != null;

  const [trajectoryReload, setTrajectoryReload] = useState(0);
  const trajectoryKey =
    (view === 'overview' || view === 'trajectory' || view === 'trace' || view === 'stats') &&
    selectionKey
      ? selectionKey
      : null;
  const trajectory = usePagedFeed<TrajectoryRow, TrajectoryResponse>(
    trajectoryKey,
    TRAJECTORY_LIMIT,
    trajectoryReload,
    (cursor, signal) =>
      loadersRef.current.loadTrajectory(
        apiRun,
        selectedId!,
        { limit: TRAJECTORY_LIMIT, cursor },
        signal,
      ),
  );

  const [spansReload, setSpansReload] = useState(0);
  const spansKey =
    (view === 'overview' || view === 'trace') && selectionKey ? selectionKey : null;
  const spansFeed = useSpansFeed(spansKey, spansReload, (options, signal) =>
    loadersRef.current.loadSpans(apiRun, selectedId!, options, signal),
  );

  const [inspectorLimit, setInspectorLimit] = useState(50);
  const [inspectorReload, setInspectorReload] = useState(0);
  const inspectorKey = view === 'inspector' && selectionKey ? selectionKey : null;
  const inspector = usePagedFeed<InspectorRow, InspectorResponse>(
    inspectorKey,
    inspectorLimit,
    inspectorReload,
    (cursor, signal) =>
      loadersRef.current.loadInspector(apiRun, selectedId!, { limit: inspectorLimit, cursor }, signal),
  );

  const changeView = useCallback(
    (next: SessionView) => {
      updateQuery({ view: next });
    },
    [updateQuery],
  );

  const selectSession = useCallback(
    (sessionId: string) => {
      updateQuery({ session: sessionId });
    },
    [updateQuery],
  );

  const changeRun = useCallback(
    (nextRun: string) => {
      updateQuery({ run: nextRun, session: null });
    },
    [updateQuery],
  );

  // Per-feed warming → bounded automatic retry (same semantics as the runtime).
  useEffect(() => {
    const timers: Array<ReturnType<typeof setTimeout>> = [];
    if (isWarmingError(statsError)) {
      timers.push(setTimeout(() => setStatsKeyVersion((key) => key + 1), 3_000));
    }
    if (isWarmingError(trajectory.error)) {
      timers.push(setTimeout(() => setTrajectoryReload((key) => key + 1), 3_000));
    }
    if (isWarmingError(spansFeed.error)) {
      timers.push(setTimeout(() => setSpansReload((key) => key + 1), 3_000));
    }
    if (isWarmingError(inspector.error)) {
      timers.push(setTimeout(() => setInspectorReload((key) => key + 1), 3_000));
    }
    return () => {
      for (const timer of timers) clearTimeout(timer);
    };
  }, [statsError, trajectory.error, spansFeed.error, inspector.error]);

  const diagnosticsForRail = spansDiagnosticsFor(
    spansFeed.diagnostics,
    statsDiagnostics,
    workspace.indexAvailable ? null : null,
  );
  const authStatus = workspace.phase === 'auth' ? workspace.authStatus : statusAuth;
  const sessionError = workspace.error ?? (status == null ? statusError : null);
  const hasSessions = sessionRows.length > 0;
  const filteredOut = query.length > 0 && workspace.allSessions.length > 0 && sessionRows.length === 0;
  const shellClass =
    view === 'overview'
      ? 'deck-shell deck-shell--overview'
      : view === 'trace'
        ? 'deck-shell deck-shell--trace'
        : 'deck-shell deck-shell--solo';

  return (
    <div className="deck-root" data-testid="sessions-page">
      <SessionsStyles />
      <SessionsMasthead
        run={crossRun ? CROSS_RUN : runParam}
        crossRun={crossRun}
        runs={workspace.runs}
        workspaceSource={workspace.source}
        onRunChange={changeRun}
        authRequired={authStatus != null}
        status={status}
        sessionCount={workspace.allSessions.length}
        session={selectedSession}
        error={sessionError}
        isFetching={workspace.isFetching}
        lastSyncMs={workspace.lastSyncMs}
        onRetry={retryAll}
      />

      {authStatus != null ? (
        <SessionAuthGate status={authStatus} onSubmit={() => retryAll()} />
      ) : (
        <>
          {workspace.phase === 'warming' ? (
            <div className="deck-root-state">
              <WorkbenchState
                tone="warning"
                title="投影正在预热（warming）"
                body="collector 的 TelemetryRuntime 还没有发布快照（冷 run / rotation）。这是临时加载态，不是 0 会话；页面会按 Retry-After 语义自动重试。"
                detail={workspace.error?.message}
                retry={retryAll}
                testId="sessions-warming"
              />
            </div>
          ) : null}

          {workspace.phase === 'error' && workspace.allSessions.length === 0 ? (
            <div className="deck-root-state">
              <WorkbenchState
                tone="danger"
                title={crossRun ? '无法读取 run 集合 / 会话索引' : '无法读取 run-scoped 会话'}
                body="会话端点不可用。本页不会回退到样例数据或第二数据源；组合模式需要 /api/runs 与 per-run /sessions 至少一个可用。"
                detail={workspace.error?.message}
                retry={retryAll}
                testId="sessions-error"
              />
            </div>
          ) : null}

          {workspace.phase === 'loading' && workspace.allSessions.length === 0 ? (
            <div className="deck-root-state">
              <LoadingRows
                label={crossRun ? '正在组合跨 run 会话…' : '正在读取会话列表…'}
                lines={5}
              />
            </div>
          ) : null}

          {(workspace.phase === 'ready' || workspace.allSessions.length > 0) && (
            <>
              <ViewTabs view={view} onChange={changeView} />
              <MemoryGraphPanel />

              {!hasSessions && !filteredOut ? (
                <div className="deck-root-state">
                  <WorkbenchState
                    tone="muted"
                    title={crossRun ? '当前 run 集合没有可展示的会话' : '此 run 没有可展示的会话'}
                    body={
                      workspace.unavailable.length > 0
                        ? `${workspace.unavailable.length} 个 run 不可读或没有 events artifact，已从组合中排除；这不是 0 请求的错误结论。`
                        : '投影成功返回 0 个 session。可能尚未出现 agent root 进程，或当前 run 处于 artifact-only 模式；这不是 0 请求的错误结论。'
                    }
                    testId="sessions-empty"
                  />
                </div>
              ) : (
                <div className={shellClass}>
                  <SessionList
                    sessions={displayRows}
                    selectedId={selectedId}
                    onSelect={selectSession}
                    loading={workspace.isFetching}
                    crossRun={crossRun}
                    source={workspace.source}
                    query={query}
                    sort={sort}
                    onQueryChange={(next) => updateQuery({ q: next })}
                    onSortChange={(next) => updateQuery({ sort: next })}
                    unavailableCount={workspace.unavailable.length}
                    hasMore={workspace.nextCursor != null}
                    loadingMore={workspace.loadingMore}
                    onLoadMore={() => void workspace.loadMore()}
                    warming={workspace.warming}
                  />

                  <div className={`deck-center${view === 'trace' ? ' deck-center--fixed' : ''}`} tabIndex={0} aria-label="会话工作区">
                    {!filteredOut && !selectedSession && (detailLoading || detailError) ? (
                      detailError ? (
                        <div className="deck-root-state">
                          <WorkbenchState
                            tone={isWarmingError(detailError) ? 'warning' : 'danger'}
                            title={
                              isWarmingError(detailError)
                                ? 'session 详情仍在预热'
                                : '无法读取 session 详情'
                            }
                            body={
                              isWarmingError(detailError)
                                ? 'TelemetryRuntime 尚未发布该 run 的快照；自动重试中（不显示 0 值）。'
                                : '索引行只包含会话摘要子集；完整 identity / KPI 需要 session detail 端点。'
                            }
                            detail={detailError.message}
                            retry={() => setRefreshKey((key) => key + 1)}
                            testId="session-detail-error"
                          />
                        </div>
                      ) : (
                        <div className="deck-root-state">
                          <LoadingRows label="加载 session 详情…" lines={5} />
                        </div>
                      )
                    ) : null}
                    {filteredOut ? (
                      <div className="deck-root-state">
                        <WorkbenchState
                          tone="muted"
                          title="没有匹配的会话"
                          body={`当前搜索 “${query}” 在 ${workspace.allSessions.length} 个已加载会话中没有匹配。搜索只做字面子串匹配（agent / model / session id）。`}
                          retry={() => updateQuery({ q: '' })}
                          testId="sessions-filter-empty"
                        />
                      </div>
                    ) : null}
                    {!filteredOut && view === 'overview' && selectedSession ? (
                      <SessionOverview
                        session={selectedSession}
                        stats={statsData}
                        statsError={statsError}
                        pairing={diagnosticsForRail?.pairing ?? null}
                        spans={spansFeed.spans}
                        traceId={spansFeed.traceId}
                        spansLoading={spansFeed.loading}
                        spansTruncated={spansFeed.diagnostics?.spans_truncated ?? null}
                        spansHasMore={spansFeed.nextCursor != null}
                        spansLoadingMore={spansFeed.loadingMore}
                        onLoadMoreSpans={() => void spansFeed.loadMore()}
                        rows={trajectory.rows}
                        rowsLoading={trajectory.loading}
                        rowsError={trajectory.error}
                        onRetryRows={() => setTrajectoryReload((key) => key + 1)}
                      />
                    ) : null}

                    {!filteredOut && view === 'trajectory' ? (
                      <SessionTrajectory
                        rows={trajectory.rows}
                        loading={trajectory.loading}
                        error={trajectory.error}
                        nextCursor={trajectory.nextCursor}
                        exhausted={trajectory.exhausted}
                        loadingMore={trajectory.loadingMore}
                        onRetry={() => setTrajectoryReload((key) => key + 1)}
                        onLoadMore={() => void trajectory.loadMore()}
                      />
                    ) : null}

                    {!filteredOut && view === 'trace' && selectedSession ? (
                      <SessionTrace
                        session={selectedSession}
                        spans={spansFeed.spans}
                        traceId={spansFeed.traceId}
                        spansLoading={spansFeed.loading}
                        spansError={spansFeed.error}
                        spansTruncated={spansFeed.diagnostics?.spans_truncated ?? null}
                        spansHasMore={spansFeed.nextCursor != null}
                        spansLoadingMore={spansFeed.loadingMore}
                        onLoadMoreSpans={() => void spansFeed.loadMore()}
                        rows={trajectory.rows}
                        rowsLoading={trajectory.loading}
                        rowsError={trajectory.error}
                        onRetry={() => {
                          setSpansReload((key) => key + 1);
                          setTrajectoryReload((key) => key + 1);
                        }}
                      />
                    ) : null}

                    {!filteredOut && view === 'stats' ? (
                      <SessionStatsPanel
                        stats={statsData}
                        loading={statsLoading}
                        error={statsError}
                        rows={trajectory.rows}
                        rowsLoading={trajectory.loading}
                        onRetry={() => {
                          setStatsKeyVersion((key) => key + 1);
                          setTrajectoryReload((key) => key + 1);
                        }}
                      />
                    ) : null}

                    {!filteredOut && view === 'inspector' ? (
                      <SessionInspector
                        rows={inspector.rows}
                        loading={inspector.loading}
                        error={inspector.error}
                        exhausted={inspector.exhausted}
                        nextCursor={inspector.nextCursor}
                        loadingMore={inspector.loadingMore}
                        limit={inspectorLimit}
                        onLimitChange={(limit) => {
                          setInspectorLimit(limit);
                          setInspectorReload((key) => key + 1);
                        }}
                        onRetry={() => setInspectorReload((key) => key + 1)}
                        onLoadMore={() => void inspector.loadMore()}
                      />
                    ) : null}
                  </div>

                  {!filteredOut && view === 'overview' && selectedSession ? (
                    <SessionDiagnostics
                      status={status}
                      session={selectedSession}
                      stats={statsData}
                      diagnostics={diagnosticsForRail}
                      onViewChange={changeView}
                    />
                  ) : null}
                </div>
              )}

              {workspace.source === 'index' && workspace.warming ? (
                <p className="deck-compose-note" data-testid="workspace-warming-note">
                  索引 <code>diagnostics.warming=true</code>：有冷 run 仍在预热，当前列表只含已就绪
                  run 的行；页面会自动重试（不会把缺失行当成 0 会话）。
                </p>
              ) : null}
              {workspace.loadMoreError ? (
                <p className="deck-compose-note" role="alert" data-testid="workspace-loadmore-error">
                  加载下一页失败：{workspace.loadMoreError}（游标必须原样回传；非法游标返回
                  400，不会静默返回错误页）
                </p>
              ) : null}
              {workspace.source === 'composed' ? (
                <p className="deck-compose-note" data-testid="workspace-composed-note">
                  跨 run 列表由 <code>/api/runs</code> + 每 run <code>/sessions</code> 组合（
                  {workspace.runs.length} runs）：
                  <code>GET /api/sessions</code> 索引不可用或返回空时，这是有界、可解释的回退路径。
                </p>
              ) : null}

              <p className="deck-footnote deck-footnote--root">
                数据源：<code>/api/runs</code> · <code>/api/sessions</code>（若已提供）· session-scoped
                telemetry 端点。缺失字段显示 <code>—</code>，0 与 null 严格区分；不推断 turn/step。
              </p>
            </>
          )}
        </>
      )}
    </div>
  );
}

function spansDiagnosticsFor(
  spans: Diagnostics | null,
  stats: Diagnostics | null,
  sessions: Diagnostics | null,
): Diagnostics | null {
  if (spans) return spans;
  if (stats) return stats;
  return sessions;
}
