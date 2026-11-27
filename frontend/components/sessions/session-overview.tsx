'use client';

import type { SessionStats, SessionSummary, Span, TrajectoryRow } from '@/lib/telemetry/schema';
import { EffectsLedger, RequestLedger, TokenComposition } from './session-ledgers';
import { KpiStrip, SessionIdentity } from './session-identity';
import { SessionWaterfall } from './session-waterfall';
import { MemoryLedger } from './session-memory-ledger';
import { LogicalDelegationsPanel } from './logical-delegations-panel';

export function SessionOverview({
  session,
  stats,
  statsError,
  pairing,
  spans,
  traceId,
  spansLoading,
  spansTruncated,
  spansHasMore,
  spansLoadingMore,
  onLoadMoreSpans,
  rows,
  rowsLoading,
  rowsError,
  onRetryRows,
}: {
  session: SessionSummary;
  stats: SessionStats | null;
  statsError: Error | null;
  pairing: string | null;
  spans: Span[] | null;
  traceId: string | null;
  spansLoading: boolean;
  spansTruncated: boolean | null;
  spansHasMore: boolean;
  spansLoadingMore: boolean;
  onLoadMoreSpans: () => void;
  rows: TrajectoryRow[];
  rowsLoading: boolean;
  rowsError: Error | null;
  onRetryRows: () => void;
}) {
  return (
    <div className="deck-pane" data-testid="session-overview">
      <SessionIdentity
        session={session}
        stats={stats}
        pairing={pairing}
        spanCount={spans ? spans.length : null}
      />
      <KpiStrip session={session} stats={stats} requests={session.requests} />

      <SessionWaterfall
        session={session}
        spans={spans}
        spansLoading={spansLoading}
        spansTruncated={spansTruncated}
        spansHasMore={spansHasMore}
        spansLoadingMore={spansLoadingMore}
        onLoadMoreSpans={onLoadMoreSpans}
        traceId={traceId}
        rows={rows}
        rowsLoading={rowsLoading}
        rowsError={rowsError}
        onRetry={onRetryRows}
      />

      <div className="deck-grid2">
        <RequestLedger session={session} stats={stats} rows={rows} loading={rowsLoading} />
        <EffectsLedger rows={rows} loading={rowsLoading} />
      </div>

      <MemoryLedger run={session.run_id} sessionId={session.session_id} />
      <LogicalDelegationsPanel run={session.run_id} />

      <TokenComposition session={session} stats={stats} />

      {statsError ? (
        <p className="deck-note" role="status">
          stats 端点暂时不可用（{statsError.message}）；以上展示仍来自 run-scoped session 投影与
          trajectory。
        </p>
      ) : null}

      <p className="deck-footnote">
        数据源：
        <code>
          /api/runs/{'{run}'}/sessions/{'{id}'}/trajectory
        </code>{' '}
        · <code>/stats</code> · <code>/spans</code>。缺失字段显示 <code>—</code>，0 与 null
        严格区分；不推断 turn/step，不补未知时延。
      </p>
    </div>
  );
}
