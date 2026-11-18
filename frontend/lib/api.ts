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
  /** Schema v3: the run's single aggregated verdict. Absent on legacy runs. */
  final_verdict?: {
    decision: 'Safe' | 'Unsafe' | 'Uncertain';
    severity: string | null;
    authority: string | null;
    alert_id: string | null;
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

  getAlerts: (id: string) => fetchJson<ResponsibilityAlert[]>(`/api/runs/${id}/alerts?lean=1`),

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
