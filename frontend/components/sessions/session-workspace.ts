/**
 * Cross-run /sessions workspace helpers.
 *
 * URL is the state (`?run=&session=&view=&q=&sort=`). The global session index
 * (`GET /api/sessions`, telemetry-api-v1 §9.5) serves a bounded subset of the
 * session summary; until a full session detail is fetched, omitted counters are
 * unknown (`—`) and never fabricated as 0. When the index endpoint is absent
 * the workspace composes from `GET /api/runs` plus per-run `/sessions` and says
 * so. Search is a literal substring match (no FTS syntax, no injection
 * surface); sorting only uses witnessed fields with null-last semantics.
 */
import {
  formatAgent,
  sessionTokenTotal,
  sessionWallMs,
  type RunIndexEntry,
  type SessionIndexRow,
  type SessionSummary,
} from '@/lib/telemetry/schema';

export const SESSION_SORTS = ['tokens', 'requests', 'wall', 'errors'] as const;
export type SessionSort = (typeof SESSION_SORTS)[number];

export const SESSION_SORT_LABELS: Record<SessionSort, string> = {
  tokens: 'Tokens',
  requests: 'Requests',
  wall: 'Wall',
  errors: 'Errors',
};

export type WorkspaceSource = 'index' | 'composed' | 'run';

/**
 * One list row. In index mode `summary` is absent (the index is a subset); the
 * full summary is fetched lazily when the row is selected. In run/composed
 * mode the full summary is already present.
 */
export type WorkspaceSession = {
  run_id: string;
  session_id: string;
  agent: SessionSummary['agent'];
  model: string | null;
  status: string;
  requests: number;
  input_tokens: number | null;
  output_tokens: number | null;
  wall_ms: number | null;
  pairing: string | null;
  spans: number | null;
  memory_reads: number;
  memory_writes: number;
  memory_targets: number;
  reasoning_chars: number;
  started_at_ns: number | null;
  summary: SessionSummary | null;
};

export const CROSS_RUN = 'all';

export const MAX_COMPOSED_RUNS = 24;
export const MAX_WORKSPACE_SESSIONS = 500;
export const INDEX_PAGE_LIMIT = 200;

export function readWorkspaceQuery(params: {
  get: (key: string) => string | null;
}): { run: string; query: string; sort: SessionSort } {
  const rawRun = (params.get('run') ?? '').trim();
  const run = rawRun === CROSS_RUN ? '' : rawRun;
  const query = (params.get('q') ?? '').trim().slice(0, 120);
  const rawSort = params.get('sort');
  const sort = (SESSION_SORTS as readonly string[]).includes(rawSort ?? '')
    ? (rawSort as SessionSort)
    : 'tokens';
  return { run, query, sort };
}

/** The index endpoint supports started_* / requests_desc only; the rest are
 * client-side sorts over the loaded (bounded) page. */
export function serverSortFor(sort: SessionSort): 'started_desc' | 'requests_desc' {
  return sort === 'requests' ? 'requests_desc' : 'started_desc';
}

export function fromSummary(summary: SessionSummary): WorkspaceSession {
  return {
    run_id: summary.run_id,
    session_id: summary.session_id,
    agent: summary.agent,
    model: summary.model,
    status: summary.status,
    requests: summary.requests,
    input_tokens: summary.input_tokens,
    output_tokens: summary.output_tokens,
    wall_ms: summary.wall_ms,
    pairing: summary.pairing,
    spans: summary.spans,
    memory_reads: 0,
    memory_writes: 0,
    memory_targets: 0,
    reasoning_chars: 0,
    started_at_ns: summary.started_at_ns,
    summary,
  };
}

export function fromIndexRow(row: SessionIndexRow): WorkspaceSession {
  return {
    run_id: row.run_id,
    session_id: row.session_id,
    agent: row.agent,
    model: row.model,
    status: row.status,
    requests: row.requests,
    input_tokens: row.input_tokens,
    output_tokens: row.output_tokens,
    wall_ms: row.wall_ms,
    pairing: row.pairing,
    spans: row.spans,
    memory_reads: row.memory_reads ?? 0,
    memory_writes: row.memory_writes ?? 0,
    memory_targets: row.memory_targets ?? 0,
    reasoning_chars: row.reasoning_chars ?? 0,
    started_at_ns: row.started_at_ns,
    summary: null,
  };
}

/** Attach a full summary to an index row (selected session detail). */
export function withSummary(item: WorkspaceSession, summary: SessionSummary): WorkspaceSession {
  return {
    ...fromSummary(summary),
    run_id: summary.run_id || item.run_id,
    memory_reads: item.memory_reads,
    memory_writes: item.memory_writes,
    memory_targets: item.memory_targets,
    reasoning_chars: item.reasoning_chars,
  };
}

export function workspaceTokens(item: WorkspaceSession): number | null {
  if (item.summary) return sessionTokenTotal(item.summary);
  if (item.input_tokens == null && item.output_tokens == null) return null;
  return (item.input_tokens ?? 0) + (item.output_tokens ?? 0);
}

export function workspaceWall(item: WorkspaceSession): number | null {
  if (item.summary) return item.summary.wall_ms ?? sessionWallMs(item.summary);
  return item.wall_ms;
}

/** errors / derivation / profile / cache are not part of the index subset. */
export function workspaceErrors(item: WorkspaceSession): number | null {
  return item.summary?.errors ?? null;
}

export function workspaceProfile(item: WorkspaceSession): string | null {
  return item.summary?.profile ?? null;
}

export function workspaceDerivation(item: WorkspaceSession): string | null {
  return item.summary?.derivation ?? null;
}

export function workspaceCacheRead(item: WorkspaceSession): number | null {
  return item.summary?.cache_read_tokens ?? null;
}

export function workspaceCacheWrite(item: WorkspaceSession): number | null {
  return item.summary?.cache_write_tokens ?? null;
}

export function workspaceToolCalls(item: WorkspaceSession): number | null {
  return item.summary?.tool_calls ?? null;
}

/** Literal, case-insensitive substring search across the visible identity. */
export function matchesSessionQuery(item: WorkspaceSession, query: string): boolean {
  if (!query) return true;
  const needle = query.toLowerCase();
  const haystack = [
    item.session_id,
    item.run_id,
    item.agent?.id ?? '',
    item.agent?.name ?? '',
    item.model ?? '',
    item.status,
    item.summary?.profile ?? '',
    item.summary?.derivation ?? '',
  ]
    .join('\n')
    .toLowerCase();
  return haystack.includes(needle);
}

export function filterWorkspaceSessions(
  sessions: WorkspaceSession[],
  query: string,
): WorkspaceSession[] {
  if (!query) return sessions;
  return sessions.filter((item) => matchesSessionQuery(item, query));
}

function compareNullLast(left: number | null, right: number | null): number | null {
  if (left === right) return null;
  if (left == null) return 1;
  if (right == null) return -1;
  return null;
}

export function sortWorkspaceSessions(
  sessions: WorkspaceSession[],
  sort: SessionSort,
): WorkspaceSession[] {
  const sorted = [...sessions];
  sorted.sort((left, right) => {
    if (sort === 'tokens') {
      const byTokens = compareNullLast(workspaceTokens(left), workspaceTokens(right));
      if (byTokens != null) return byTokens;
    } else if (sort === 'wall') {
      const byWall = compareNullLast(workspaceWall(left), workspaceWall(right));
      if (byWall != null) return byWall;
    } else if (sort === 'errors') {
      const byErrors = compareNullLast(workspaceErrors(left), workspaceErrors(right));
      if (byErrors != null) return byErrors;
    } else if (left.requests !== right.requests) {
      return right.requests - left.requests;
    }
    const byTokens = compareNullLast(workspaceTokens(left), workspaceTokens(right));
    if (byTokens != null) return byTokens;
    if (left.requests !== right.requests) return right.requests - left.requests;
    return formatAgent(left.agent).localeCompare(formatAgent(right.agent));
  });
  return sorted;
}

/** Dedupe (run_id, session_id); prefer the entry that carries a full summary. */
export function mergeWorkspaceSessions(sessions: WorkspaceSession[]): WorkspaceSession[] {
  const byKey = new Map<string, WorkspaceSession>();
  for (const item of sessions) {
    const key = `${item.run_id}\u0000${item.session_id}`;
    const existing = byKey.get(key);
    if (!existing || (existing.summary == null && item.summary != null)) {
      byKey.set(key, item);
    }
  }
  return Array.from(byKey.values()).slice(0, MAX_WORKSPACE_SESSIONS);
}

export function eventsAvailable(run: RunIndexEntry): boolean {
  return run.artifact_availability.events;
}

/** Runs that can contribute sessions: live always, archived only with events. */
export function composableRuns(runs: RunIndexEntry[]): RunIndexEntry[] {
  const live = runs.filter((run) => run.run_id === 'live');
  const archived = runs
    .filter((run) => run.run_id !== 'live' && eventsAvailable(run))
    .sort((left, right) => (right.started_at_ns ?? 0) - (left.started_at_ns ?? 0));
  return [...live, ...archived].slice(0, MAX_COMPOSED_RUNS);
}

export function unavailableRuns(runs: RunIndexEntry[]): RunIndexEntry[] {
  return runs.filter((run) => run.run_id !== 'live' && !eventsAvailable(run));
}

export function runLabel(run: RunIndexEntry): string {
  if (run.run_id === 'live') return 'live';
  return run.run_id.length > 22 ? `${run.run_id.slice(0, 10)}…${run.run_id.slice(-8)}` : run.run_id;
}

export function runStatusLabel(run: RunIndexEntry): string {
  if (run.run_id === 'live') return 'live';
  if (run.state === 'final') return run.final_verdict?.decision ?? 'final';
  if (run.state === 'unknown') return 'unknown';
  return run.state;
}
