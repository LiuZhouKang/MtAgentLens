'use client';

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  TelemetryAuthError,
  isWarmingError,
  type Diagnostics,
  type GlobalSessionsPage,
  type RunIndexEntry,
  type SessionsResponse,
} from '@/lib/telemetry/schema';
import {
  MAX_WORKSPACE_SESSIONS,
  composableRuns,
  filterWorkspaceSessions,
  fromIndexRow,
  fromSummary,
  mergeWorkspaceSessions,
  serverSortFor,
  sortWorkspaceSessions,
  unavailableRuns,
  INDEX_PAGE_LIMIT,
  type SessionSort,
  type WorkspaceSession,
  type WorkspaceSource,
} from './session-workspace';

/**
 * Workspace loaders are injected so tests can drive deterministic mocks. The
 * page passes the real telemetry fetchers by default.
 */
export type WorkspaceLoaders = {
  loadRuns: (signal?: AbortSignal) => Promise<RunIndexEntry[]>;
  loadActiveRun: (signal?: AbortSignal) => Promise<RunIndexEntry | null>;
  loadGlobalSessions: (
    options: {
      query?: string;
      sort?: 'started_desc' | 'started_asc' | 'requests_desc';
      limit?: number;
      cursor?: string | null;
    },
    signal?: AbortSignal,
  ) => Promise<GlobalSessionsPage>;
  loadRunSessions: (run: string, signal?: AbortSignal) => Promise<SessionsResponse>;
};

export type WorkspacePhase = 'loading' | 'ready' | 'error' | 'auth' | 'warming';

export type WorkspaceState = {
  phase: WorkspacePhase;
  sessions: WorkspaceSession[];
  allSessions: WorkspaceSession[];
  runs: RunIndexEntry[];
  activeRun: RunIndexEntry | null;
  source: WorkspaceSource;
  unavailable: RunIndexEntry[];
  indexAvailable: boolean;
  nextCursor: string | null;
  exhausted: boolean | null;
  loadingMore: boolean;
  loadMore: () => void;
  error: Error | null;
  authStatus: number | null;
  lastSyncMs: number | null;
  isFetching: boolean;
  refresh: () => void;
  truncated: boolean;
  diagnostics: Diagnostics | null;
  /** Cold archived runs not yet projected: index rows are incomplete, not zero. */
  warming: boolean;
  /** Invalid cursor from a "load more" (400) — the current page is kept. */
  loadMoreError: string | null;
};

const COMPOSE_CONCURRENCY = 4;
const CROSS_RUN_POLL_MS = 15_000;
const WARMING_POLL_MS = 5_000;

function isAuthError(value: unknown): value is TelemetryAuthError {
  return (
    value instanceof TelemetryAuthError ||
    (value != null && (value as Error).name === 'TelemetryAuthError')
  );
}

async function mapLimit<T, R>(
  items: T[],
  limit: number,
  worker: (item: T, signal: AbortSignal) => Promise<R>,
  signal: AbortSignal,
): Promise<Array<{ ok: true; value: R } | { ok: false; error: unknown }>> {
  const results: Array<{ ok: true; value: R } | { ok: false; error: unknown }> = new Array(
    items.length,
  );
  let cursor = 0;
  const run = async () => {
    while (cursor < items.length) {
      const index = cursor;
      cursor += 1;
      if (signal.aborted) return;
      try {
        results[index] = { ok: true, value: await worker(items[index], signal) };
      } catch (error) {
        results[index] = { ok: false, error };
      }
    }
  };
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, run));
  return results;
}

export function useWorkspaceSessions({
  run,
  query,
  sort,
  loaders,
  pollIntervalMs = 5_000,
  refreshKey,
}: {
  run: string;
  query: string;
  sort: SessionSort;
  loaders: WorkspaceLoaders;
  pollIntervalMs?: number;
  refreshKey: number;
}): WorkspaceState {
  const crossRun = run.length === 0;
  const [state, setState] = useState<{
    phase: WorkspacePhase;
    allSessions: WorkspaceSession[];
    runs: RunIndexEntry[];
    activeRun: RunIndexEntry | null;
    source: WorkspaceSource;
    unavailable: RunIndexEntry[];
    indexAvailable: boolean;
    nextCursor: string | null;
    exhausted: boolean | null;
    error: Error | null;
    authStatus: number | null;
    lastSyncMs: number | null;
    isFetching: boolean;
    truncated: boolean;
    diagnostics: Diagnostics | null;
    warming: boolean;
    loadMoreError: string | null;
  }>({
    phase: 'loading',
    allSessions: [],
    runs: [],
    activeRun: null,
    source: crossRun ? 'composed' : 'run',
    unavailable: [],
    indexAvailable: false,
    nextCursor: null,
    exhausted: null,
    error: null,
    authStatus: null,
    lastSyncMs: null,
    isFetching: true,
    truncated: false,
    diagnostics: null,
    warming: false,
    loadMoreError: null,
  });
  const [localRefresh, setLocalRefresh] = useState(0);
  const [extraSessions, setExtraSessions] = useState<WorkspaceSession[]>([]);
  const [loadingMore, setLoadingMore] = useState(false);
  const loadersRef = useRef(loaders);
  useEffect(() => {
    loadersRef.current = loaders;
  }, [loaders]);
  const cursorRef = useRef<string | null>(null);

  const bump = useCallback(() => setLocalRefresh((value) => value + 1), []);

  useEffect(() => {
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const controller = new AbortController();
    cursorRef.current = null;
    setExtraSessions([]);

    const load = async () => {
      setState((previous) => ({ ...previous, isFetching: true }));
      try {
        const runsPromise = loadersRef.current.loadRuns(controller.signal).catch((error) => {
          if (isAuthError(error)) throw error;
          return [] as RunIndexEntry[];
        });
        const activePromise = loadersRef.current
          .loadActiveRun(controller.signal)
          .catch(() => null);

        if (!crossRun) {
          const [runs, active, sessions] = await Promise.all([
            runsPromise,
            activePromise,
            loadersRef.current.loadRunSessions(run, controller.signal),
          ]);
          if (cancelled) return;
          setState({
            phase: 'ready',
            allSessions: sessions.data.slice(0, MAX_WORKSPACE_SESSIONS).map(fromSummary),
            runs: mergeRuns(runs, active, sessions.run_id),
            activeRun: active,
            source: 'run',
            unavailable: [],
            indexAvailable: false,
            nextCursor: null,
            exhausted: true,
            error: null,
            authStatus: null,
            lastSyncMs: Date.now(),
            isFetching: false,
            truncated: sessions.data.length > MAX_WORKSPACE_SESSIONS,
            diagnostics: sessions.diagnostics ?? null,
            warming: sessions.diagnostics?.warming === true,
            loadMoreError: null,
          });
          return;
        }

        // Cross-run: prefer the bounded index endpoint, compose otherwise.
        const [runs, active] = await Promise.all([runsPromise, activePromise]);
        if (cancelled) return;
        const merged = mergeRuns(runs, active, null);
        let indexed: GlobalSessionsPage | null = null;
        try {
          indexed = await loadersRef.current.loadGlobalSessions(
            { query, sort: serverSortFor(sort), limit: INDEX_PAGE_LIMIT },
            controller.signal,
          );
        } catch (error) {
          if (isAuthError(error)) throw error;
          indexed = null;
        }
        if (cancelled) return;

        if (indexed != null) {
          cursorRef.current = indexed.next_cursor;
          setState({
            phase: 'ready',
            allSessions: indexed.rows
              .slice(0, MAX_WORKSPACE_SESSIONS)
              .map(fromIndexRow),
            runs: merged,
            activeRun: active,
            source: 'index',
            unavailable: unavailableRuns(merged),
            indexAvailable: true,
            nextCursor: indexed.next_cursor,
            exhausted: indexed.exhausted,
            error: null,
            authStatus: null,
            lastSyncMs: Date.now(),
            isFetching: false,
            truncated: indexed.rows.length >= MAX_WORKSPACE_SESSIONS,
            diagnostics: indexed.diagnostics ?? null,
            warming: indexed.diagnostics?.warming === true,
            loadMoreError: null,
          });
          return;
        }

        const candidates = composableRuns(merged);
        const results = await mapLimit(
          candidates,
          COMPOSE_CONCURRENCY,
          (entry, signal) => loadersRef.current.loadRunSessions(entry.run_id, signal),
          controller.signal,
        );
        if (cancelled) return;
        const composed: WorkspaceSession[] = [];
        const failedRuns: RunIndexEntry[] = [];
        results.forEach((result, index) => {
          if (result.ok) {
            composed.push(...result.value.data.map(fromSummary));
          } else if (isAuthError(result.error)) {
            throw result.error;
          } else {
            failedRuns.push(candidates[index]);
          }
        });
        setState({
          phase: 'ready',
          allSessions: mergeWorkspaceSessions(composed),
          runs: merged,
          activeRun: active,
          source: 'composed',
          unavailable: [...unavailableRuns(merged), ...failedRuns],
          indexAvailable: false,
          nextCursor: null,
          exhausted: true,
          error: null,
          authStatus: null,
          lastSyncMs: Date.now(),
          isFetching: false,
          truncated: merged.length > candidates.length,
          diagnostics: null,
          warming: false,
          loadMoreError: null,
        });
      } catch (error) {
        if (cancelled) return;
        if (isWarmingError(error)) {
          setState((previous) => ({
            ...previous,
            phase: 'warming',
            error: error instanceof Error ? error : new Error(String(error)),
            isFetching: false,
          }));
          return;
        }
        const auth = isAuthError(error);
        setState((previous) => ({
          ...previous,
          phase: auth ? 'auth' : 'error',
          error: auth ? null : error instanceof Error ? error : new Error(String(error)),
          authStatus: auth ? (error as TelemetryAuthError).status : null,
          isFetching: false,
        }));
      }
    };

    const tick = async () => {
      await load();
      if (cancelled) return;
      const interval = state.warming || state.phase === 'warming'
        ? WARMING_POLL_MS
        : crossRun
          ? Math.max(pollIntervalMs, CROSS_RUN_POLL_MS)
          : pollIntervalMs;
      if (interval > 0) timer = setTimeout(tick, interval);
    };
    void tick();

    return () => {
      cancelled = true;
      controller.abort();
      if (timer) clearTimeout(timer);
    };
    // `state.warming` intentionally not a dependency: it only adjusts the next
    // poll interval, read from the latest closure.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [run, crossRun, query, sort, refreshKey, localRefresh, pollIntervalMs]);

  const loadMore = useCallback(async () => {
    const cursor = cursorRef.current;
    if (!cursor || loadingMore || state.phase !== 'ready') return;
    setLoadingMore(true);
    try {
      const page = await loadersRef.current.loadGlobalSessions({
        query,
        sort: serverSortFor(sort),
        limit: INDEX_PAGE_LIMIT,
        cursor,
      });
      cursorRef.current = page.next_cursor;
      setExtraSessions((previous) => [...previous, ...page.rows.map(fromIndexRow)]);
      setState((previous) => ({
        ...previous,
        nextCursor: page.next_cursor,
        exhausted: page.exhausted,
        loadMoreError: null,
      }));
    } catch (error) {
      setState((previous) => ({
        ...previous,
        loadMoreError: error instanceof Error ? error.message : String(error),
      }));
    } finally {
      setLoadingMore(false);
    }
  }, [loadingMore, query, sort, state.phase]);

  const allSessions = useMemo(
    () => mergeWorkspaceSessions([...state.allSessions, ...extraSessions]),
    [state.allSessions, extraSessions],
  );
  const sessions = useMemo(
    () => sortWorkspaceSessions(filterWorkspaceSessions(allSessions, query), sort),
    [allSessions, query, sort],
  );

  return {
    phase: state.phase,
    sessions,
    allSessions,
    runs: state.runs,
    activeRun: state.activeRun,
    source: state.source,
    unavailable: state.unavailable,
    indexAvailable: state.indexAvailable,
    nextCursor: state.nextCursor,
    exhausted: state.exhausted,
    loadingMore,
    loadMore,
    error: state.error,
    authStatus: state.authStatus,
    lastSyncMs: state.lastSyncMs,
    isFetching: state.isFetching,
    refresh: bump,
    truncated: state.truncated,
    diagnostics: state.diagnostics,
    warming: state.warming,
    loadMoreError: state.loadMoreError,
  };
}

function mergeRuns(
  runs: RunIndexEntry[],
  active: RunIndexEntry | null,
  runId: string | null,
): RunIndexEntry[] {
  const byId = new Map<string, RunIndexEntry>();
  for (const run of runs) byId.set(run.run_id, run);
  if (active) byId.set(active.run_id, active);
  if (runId && !byId.has(runId)) {
    byId.set(runId, {
      run_id: runId,
      state: 'unknown',
      run_status: 'unknown',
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
    });
  }
  return Array.from(byId.values());
}
