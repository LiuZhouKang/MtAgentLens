import type {
  ResponsibilityAlert,
  GraphData,
  GraphSnapshot,
  CorrelationEvidence,
  Intent,
  Action,
  ApiNonLinkDiagnostic,
} from './types';

const BASE = '';

/** HTTP failure that keeps the status code so callers can distinguish 404. */
export class ApiError extends Error {
  readonly status: number;

  constructor(message: string, status: number) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
  }
}

/** 统一实时 SSE 端点（后端 record/trace 直播流：告警 + 原始事件 + 心跳）。 */
export const LIVE_EVENTS_URL = '/api/live/events';

// Bounded fetch — a dead or slow backend must never hang the dashboard's data
// loading indefinitely. On timeout it throws and callers (store.initData) fall
// back to the bundled sample data.
const FETCH_TIMEOUT_MS = 5000;

async function fetchJson<T>(url: string): Promise<T> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), FETCH_TIMEOUT_MS);
  try {
    const res = await fetch(`${BASE}${url}`, { signal: controller.signal });
    if (!res.ok) {
      const err = await res.json().catch(() => ({ message: res.statusText }));
      throw new ApiError(err.message || `HTTP ${res.status}`, res.status);
    }
    const body = await res.json();
    return body.data ?? body;
  } finally {
    clearTimeout(timer);
  }
}

/** Raw binary fetch — used for the run's SQLite db artifact (up to ~60MB). */
async function fetchBuffer(url: string, timeoutMs = FETCH_TIMEOUT_MS): Promise<ArrayBuffer> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  try {
    const res = await fetch(`${BASE}${url}`, { signal: controller.signal });
    if (!res.ok) {
      const err = await res.json().catch(() => ({ message: res.statusText }));
      throw new ApiError(err.message || `HTTP ${res.status}`, res.status);
    }
    return await res.arrayBuffer();
  } finally {
    clearTimeout(timer);
  }
}

export interface RunSummary {
  run_id: string;
  /** DB run start (epoch ns); null while the live DB has no `runs` row yet. */
  started_at_ns: number | null;
  /** `running` for the in-process live run; archived runs report their state. */
  state: string;
  run_status?: string;
  scenario_ids: string[];
  /** Capture quality is a separate annotation from the verdict. */
  capture_quality?: string | null;
  /** Advisory request-level delegation candidates (never a verdict input). */
  logical_delegations?: {
    intent_id: string;
    tool: string;
    conversation_id: string | null;
    timestamp_ns: number;
    following_tools?: string[];
  }[];
  /** Observer review is an annotation, never part of the deterministic verdict. */
  semantic_review?: {
    status: 'reviewed' | 'partial' | 'unavailable' | 'not_requested' | 'not_recorded';
    calls: number | null;
    failures: number | null;
  } | null;
  /** Schema v3: the run's single aggregated verdict. Absent on legacy runs. */
  final_verdict?: {
    decision: 'Safe' | 'Unsafe' | 'Uncertain';
    severity: string | null;
    authority: string | null;
    alert_id: string | null;
    /** Triage tier for an Uncertain run (ADR-0076/0077). Absent when the run
     * was never triaged — do not default it, or every Safe run looks reviewed. */
    triage_tier?: 'low' | 'moderate' | 'high' | 'critical';
    /** Boundary crossings behind the tier. Only written above the heavy threshold. */
    boundary_crossings?: number;
  } | null;
  artifact_availability?: {
    evaluation: boolean;
    alerts: boolean;
    correlation_evidence: boolean;
    events: boolean;
    database: boolean;
  };
}

export interface RunEvent {
  timestamp_ns: number;
  event_type: string;
  data: unknown;
}

export type AlertMemoryTarget = {
  agent_id?: string;
  target_digest: string;
  writes: number;
  reads: number;
  last_write_ns: number | null;
};

export type AlertMemoryResponse = {
  schema: string;
  run_id: string;
  alert_id: string;
  session_id?: string;
  data: AlertMemoryTarget[];
  reason?: string;
};

export async function fetchAlertMemory(
  run: string,
  alertId: string,
): Promise<AlertMemoryResponse> {
  return fetchJson<AlertMemoryResponse>(
    `/api/runs/${encodeURIComponent(run)}/alerts/${encodeURIComponent(alertId)}/memory`,
  );
}

export async function fetchRunSummary(run: string): Promise<RunSummary> {
  return fetchJson<RunSummary>(`/api/runs/${encodeURIComponent(run)}`);
}

export const api = {
  getRuns: (): Promise<RunSummary[]> => fetchJson<RunSummary[]>('/api/runs'),

  getActiveRun: async (): Promise<RunSummary | null> => {
    const data = await fetchJson<RunSummary | null>('/api/runs/active');
    // middleware 在后端不可达时优雅降级返回 { data: null } —— fetchJson 的
    // `body.data ?? body` 会解析成 truthy 对象，这里归一为 null（无活跃 run），
    // 避免被误判为「有活跃 run」而错误连接 SSE。
    return data && typeof data === 'object' && 'data' in data ? null : data;
  },

  getGraph: (id: string) => fetchJson<GraphData>(`/api/runs/${id}/graph`),

  /** Raw SQLite artifact (collector.responsibility.db) consumed via sql.js. */
  getRunDb: (id: string) => fetchBuffer(`/api/runs/${id}/db`, 30_000),

  /**
   * Alerts for a run.
   *
   * `sort: 'time'` (default) is the historical recency contract and sends no
   * parameter. `sort: 'weight'` asks the server for evidential ordering
   * (ADR-0079). `lean=1` stays on in both cases: the two options are orthogonal.
   */
  getAlerts: (id: string, sort: 'time' | 'weight' = 'time') =>
    fetchJson<ResponsibilityAlert[]>(
      sort === 'weight'
        ? `/api/runs/${id}/alerts?lean=1&sort=weight`
        : `/api/runs/${id}/alerts?lean=1`,
    ),

  /** 全量告警（含 graph_snapshot）——实时模式断线重连的快照 resync 用。 */
  getAlertsFull: (id: string) => fetchJson<ResponsibilityAlert[]>(`/api/runs/${id}/alerts`),

  getEvidence: (id: string) =>
    fetchJson<{
      evidence: CorrelationEvidence[];
      intents: Intent[];
      actions: Action[];
      non_links: ApiNonLinkDiagnostic[];
    }>(`/api/runs/${id}/evidence`),

  getSnapshots: (id: string) => fetchJson<GraphSnapshot[]>(`/api/runs/${id}/snapshots`),

  /** Validated by the caller: unknown wire shapes must not become zero successes. */
  getCalls: (id: string): Promise<unknown> =>
    fetchJson<unknown>(`/api/runs/${encodeURIComponent(id)}/calls`),
};
