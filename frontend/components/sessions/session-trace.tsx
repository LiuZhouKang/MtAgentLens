'use client';

import { useMemo, useState } from 'react';
import { TraceViewer } from '@/components/agent-prism/TraceViewer/TraceViewer';
import {
  buildAgentPrismTraceFromRows,
  buildAgentPrismTraceFromSpans,
  type AgentPrismTrace,
} from '@/lib/telemetry/trace';
import { computeCriticalPath, scopeRootIds, SPAN_SCOPES, SPAN_SCOPE_LABELS } from '@/lib/telemetry/critical-path';
import type { SpanScope } from '@/lib/telemetry/critical-path';
import { formatDurationMs, formatInteger } from '@/lib/telemetry/schema';
import type { SessionSummary, Span, TrajectoryRow } from '@/lib/telemetry/schema';
import { LoadingRows, WorkbenchState } from './session-primitives';

export function SessionTrace({
  session,
  spans,
  traceId,
  spansLoading,
  spansError,
  spansTruncated,
  spansHasMore = false,
  spansLoadingMore = false,
  onLoadMoreSpans,
  rows,
  rowsLoading,
  rowsError,
  onRetry,
}: {
  session: SessionSummary;
  spans: Span[] | null;
  traceId: string | null;
  spansLoading: boolean;
  spansError: Error | null;
  spansTruncated: boolean | null;
  spansHasMore?: boolean;
  spansLoadingMore?: boolean;
  onLoadMoreSpans?: () => void;
  rows: TrajectoryRow[];
  rowsLoading: boolean;
  rowsError: Error | null;
  onRetry: () => void;
}) {
  const [scope, setScope] = useState<SpanScope>('all');
  const [criticalVisible, setCriticalVisible] = useState(false);
  const hasSpans = spans != null && spans.length > 0;
  const critical = useMemo(() => computeCriticalPath(spans ?? []), [spans]);
  const roots = useMemo(
    () => (hasSpans ? scopeRootIds(spans ?? [], scope) : null),
    [hasSpans, spans, scope],
  );

  const data = useMemo<AgentPrismTrace[]>(() => {
    if (spans && spans.length > 0) {
      return [
        buildAgentPrismTraceFromSpans(session, spans, rows, {
          rootSpanIds: roots,
          criticalPathIds: criticalVisible ? critical.spanIds : null,
        }),
      ];
    }
    if (rows.length > 0) {
      return [buildAgentPrismTraceFromRows(session, rows)];
    }
    return [];
  }, [session, spans, rows, roots, criticalVisible, critical.spanIds]);

  const basis = spans && spans.length > 0 ? 'spans' : rows.length > 0 ? 'trajectory' : 'none';
  const loading = (spansLoading || rowsLoading) && data.length === 0;
  const failure = spansError ?? rowsError;
  // TraceViewer seeds its selected trace/spans state in useState and never
  // resyncs when `data` changes. The spans projection can resolve after the
  // trajectory fallback, so remount the viewer when the source identity
  // changes — otherwise the tree keeps rendering stale fallback titles.
  const viewerKey =
    basis === 'spans'
      ? `spans:${traceId ?? ''}:${spans?.[0]?.span_id ?? ''}:${spans?.length ?? 0}:${scope}:${criticalVisible ? 'cp' : 'all'}`
      : basis === 'trajectory'
        ? `trajectory:${rows[0]?.row_id ?? ''}:${rows.length}`
        : 'none';

  const visibleCount = data[0]?.traceRecord.spansCount ?? 0;
  const criticalState = critical.state;
  const criticalLabel =
    criticalState === 'unknown'
      ? 'critical path · unknown'
      : `critical · ${formatDurationMs(critical.totalMs)} · ${formatInteger(
          critical.spanIds.length,
        )} spans${critical.unknownCount > 0 ? ` · ${critical.unknownCount} unknown excluded` : ''}`;

  return (
    <div className="deck-trace" data-testid="session-trace">
      <header className="deck-trace-head">
        <div>
          <p className="deck-kicker">
            <span className="deck-kicker-rule" aria-hidden="true" />
            TRACE · AGENT PRISM · OTLP SHAPED
          </p>
          <h2 className="deck-pane-title">Span hierarchy</h2>
        </div>
        <div className="deck-trace-meta">
          <span className="deck-basis" data-basis={basis}>
            {basis === 'spans'
              ? 'SPAN PROJECTION'
              : basis === 'trajectory'
                ? 'TRAJECTORY DERIVED'
                : 'NO DATA'}
          </span>
          <span>{formatInteger(spans?.length ?? rows.length)} spans</span>
          {traceId ? (
            <span className="deck-trace-id" title={traceId}>
              trace {traceId.slice(0, 12)}…
            </span>
          ) : null}
          {spansTruncated ? (
            <span
              className="deck-truncated"
              title="每 session spans 上限 5 000（ADR-0023）；投影保留祖先"
              data-testid="trace-truncated"
            >
              TRUNCATED · 5k cap
            </span>
          ) : null}
        </div>
      </header>

      <div className="deck-trace-controls">
        <div className="deck-scope" role="group" aria-label="span scope">
          {SPAN_SCOPES.map((entry) => (
            <button
              key={entry}
              type="button"
              className="deck-scope-btn"
              aria-pressed={scope === entry}
              disabled={!hasSpans}
              title={
                entry === 'all'
                  ? '显示全部 span'
                  : entry === 'root'
                    ? '仅以无 parent 的 span 为根'
                    : '以 http pairing 见证的 request span 为根（保留其子树）'
              }
              onClick={() => setScope(entry)}
            >
              {SPAN_SCOPE_LABELS[entry]}
            </button>
          ))}
        </div>
        <button
          type="button"
          className="deck-btn deck-critical-toggle"
          aria-pressed={criticalVisible}
          disabled={!hasSpans || criticalState === 'unknown'}
          title={
            criticalState === 'unknown'
              ? '没有可用的见证 duration_ms：critical path 状态为 unknown（不填 0）'
              : `仅用见证 duration 计算；unknown 时长为 ${critical.unknownCount} 个，已排除`
          }
          data-testid="trace-critical-path"
          data-state={criticalState}
          onClick={() => setCriticalVisible((value) => !value)}
        >
          {criticalLabel}
        </button>
        <span className="deck-trace-meta-inline">
          {formatInteger(visibleCount)} in scope · {formatInteger(critical.witnessedCount)} witnessed
        </span>
        {spansHasMore && onLoadMoreSpans ? (
          <button
            type="button"
            className="deck-btn"
            data-testid="trace-load-more-spans"
            onClick={onLoadMoreSpans}
            disabled={spansLoadingMore}
          >
            {spansLoadingMore ? 'loading spans…' : 'load more spans'}
          </button>
        ) : null}
      </div>

      {basis === 'trajectory' ? (
        <p className="deck-trace-note" role="status">
          spans 投影尚未由后端提供（{spansError ? spansError.message : 'not served'}）；当前层级由
          trajectory 行推导，parent 关系待 <code>GET /spans</code> 上线后替换。
        </p>
      ) : null}

      {loading ? (
        <div className="deck-trace-state">
          <LoadingRows label="加载 Trace 视图…" lines={8} />
        </div>
      ) : null}

      {!loading && data.length === 0 ? (
        <div className="deck-trace-state">
          <WorkbenchState
            tone={failure ? 'danger' : 'muted'}
            title={failure ? 'Trace 数据不可用' : '此会话没有 span'}
            body={
              failure
                ? '无法读取 spans / trajectory，Trace 不会回退到样例或推断数据。'
                : '投影已成功返回，但当前 session 没有可展示的 span 事实。'
            }
            detail={failure?.message}
            retry={onRetry}
            testId="session-trace-error"
          />
        </div>
      ) : null}

      {data.length > 0 ? (
        <div className="sessions-agent-prism">
          <TraceViewer key={viewerKey} data={data} />
        </div>
      ) : null}
    </div>
  );
}
