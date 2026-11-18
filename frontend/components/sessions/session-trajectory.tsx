'use client';

import { useMemo, useState } from 'react';
import {
  formatAgent,
  formatAgentBasis,
  formatClockNs,
  formatDurationMs,
  formatInteger,
  formatPairing,
  formatSessionStatus,
  formatTimestampTitle,
  formatTokens,
  TRAJECTORY_KINDS,
  TRAJECTORY_KIND_LABELS,
  type TrajectoryKind,
  type TrajectoryRow,
} from '@/lib/telemetry/schema';
import {
  DetailDrawer,
  DefinitionRow,
  LoadingRows,
  StatusDot,
  toneForStatus,
  WorkbenchState,
} from './session-primitives';

type KindFilter = 'all' | TrajectoryKind;

function tokenLabel(row: TrajectoryRow): string {
  if (row.input_tokens == null && row.output_tokens == null) return '—';
  return `${formatTokens(row.input_tokens)} / ${formatTokens(row.output_tokens)}`;
}

export function SessionTrajectory({
  rows,
  loading,
  error,
  nextCursor,
  exhausted,
  loadingMore,
  onRetry,
  onLoadMore,
}: {
  rows: TrajectoryRow[];
  loading: boolean;
  error: Error | null;
  nextCursor: string | null;
  exhausted: boolean | null;
  loadingMore: boolean;
  onRetry: () => void;
  onLoadMore: () => void;
}) {
  const [activeKind, setActiveKind] = useState<KindFilter>('all');
  const [selected, setSelected] = useState<TrajectoryRow | null>(null);

  const counts = useMemo(() => {
    const next: Record<string, number> = { all: rows.length };
    for (const kind of TRAJECTORY_KINDS) next[kind] = 0;
    for (const row of rows) next[row.kind] = (next[row.kind] ?? 0) + 1;
    return next;
  }, [rows]);

  const visible = useMemo(
    () => (activeKind === 'all' ? rows : rows.filter((row) => row.kind === activeKind)),
    [rows, activeKind],
  );

  return (
    <div className="deck-pane" data-testid="session-trajectory">
      <header className="deck-pane-head">
        <div>
          <p className="deck-kicker">
            <span className="deck-kicker-rule" aria-hidden="true" />
            EVENT LEDGER · NOT INFERRED TURN/STEP
          </p>
          <h2 className="deck-pane-title">Trajectory · 事件账本</h2>
        </div>
        <div className="deck-pane-head-meta">
          <span>{formatInteger(visible.length)} 行</span>
          <span>trajectory</span>
        </div>
      </header>

      <div className="deck-filter-row" role="group" aria-label="按事件类型筛选">
        <button
          type="button"
          className="deck-filter"
          aria-pressed={activeKind === 'all'}
          onClick={() => setActiveKind('all')}
        >
          全部 <span>{counts.all}</span>
        </button>
        {TRAJECTORY_KINDS.map((kind) => (
          <button
            key={kind}
            type="button"
            className="deck-filter"
            aria-pressed={activeKind === kind}
            onClick={() => setActiveKind(kind)}
          >
            {TRAJECTORY_KIND_LABELS[kind]} <span>{counts[kind] ?? 0}</span>
          </button>
        ))}
      </div>

      <div className="deck-sec-body deck-sec-body--flush">
        {loading && rows.length === 0 ? (
          <LoadingRows label="正在读取 trajectory…" lines={6} />
        ) : null}

        {error && rows.length === 0 ? (
          <WorkbenchState
            tone="danger"
            title="无法读取 trajectory"
            body="事件账本端点不可用，本页不会臆造 turn/step 行。确认 collector 的 session projection 后重试。"
            detail={error.message}
            retry={onRetry}
            testId="trajectory-error"
          />
        ) : null}

        {!loading && !error && rows.length === 0 ? (
          <WorkbenchState
            tone="muted"
            title="此会话没有事件行"
            body="投影已成功返回，但当前 session 没有 request / tool / effect 事实。"
            testId="trajectory-empty"
          />
        ) : null}

        {rows.length > 0 ? (
          <>
            {error ? (
              <div className="deck-banner" role="alert">
                <span>刷新失败，显示最后一次成功读取的账本。</span>
                <span className="deck-banner-detail">{error.message}</span>
                <button type="button" className="deck-btn" onClick={onRetry}>
                  重试
                </button>
              </div>
            ) : null}
            <div className="deck-lhead-row" aria-hidden="true">
              <span>time</span>
              <span>kind</span>
              <span>agent</span>
              <span>event</span>
              <span>model</span>
              <span>dur / pairing</span>
              <span>in / out</span>
              <span>status</span>
            </div>
            <ol className="deck-ledger" aria-label="事件账本行">
              {visible.map((row) => (
                <li key={row.row_id}>
                  <button
                    type="button"
                    className="deck-lrow"
                    aria-label={`${TRAJECTORY_KIND_LABELS[row.kind]}，${row.title}，${formatClockNs(
                      row.timestamp_ns,
                    )} UTC`}
                    aria-haspopup="dialog"
                    aria-expanded={selected?.row_id === row.row_id}
                    onClick={() => setSelected(row)}
                  >
                    <span className="deck-lrow-time" title={formatTimestampTitle(row.timestamp_ns)}>
                      {formatClockNs(row.timestamp_ns)}
                    </span>
                    <span className="deck-lrow-kind" data-kind={row.kind}>
                      {TRAJECTORY_KIND_LABELS[row.kind]}
                    </span>
                    <span className="deck-lrow-agent">
                      {formatAgent(row.agent)}
                      {row.agent ? ` · ${formatAgentBasis(row.agent.basis)}` : ''}
                    </span>
                    <span className="deck-lrow-main">
                      <span className="deck-lrow-title">{row.title}</span>
                      {row.detail ? <span className="deck-lrow-detail">{row.detail}</span> : null}
                    </span>
                    <span className="deck-lrow-model">{row.model ?? '—'}</span>
                    <span className="deck-lrow-duration">
                      {row.kind === 'request'
                        ? formatDurationMs(row.duration_ms)
                        : formatPairing(row.pairing)}
                    </span>
                    <span className="deck-lrow-tokens">{tokenLabel(row)}</span>
                    <span className="deck-lrow-status" data-tone={toneForStatus(row.status)}>
                      <StatusDot tone={toneForStatus(row.status)} />
                      {formatSessionStatus(row.status)}
                    </span>
                  </button>
                </li>
              ))}
            </ol>

            {visible.length === 0 ? (
              <p className="deck-list-empty">当前筛选类型没有事件行。</p>
            ) : null}

            <div className="deck-load-row">
              {nextCursor ? (
                <button
                  type="button"
                  className="deck-btn"
                  onClick={onLoadMore}
                  disabled={loadingMore}
                >
                  {loadingMore ? '加载中…' : '加载更多'}
                </button>
              ) : (
                <span className="deck-span-status" data-state={exhausted ? 'exhausted' : undefined}>
                  {exhausted === true
                    ? `已加载全部 ${formatInteger(rows.length)} 行 · exhausted`
                    : `已加载 ${formatInteger(rows.length)} 行`}
                </span>
              )}
            </div>
          </>
        ) : null}
      </div>

      {selected ? (
        <DetailDrawer
          kicker={`TRAJECTORY · ${TRAJECTORY_KIND_LABELS[selected.kind]}`}
          title={selected.title}
          onClose={() => setSelected(null)}
          testId="trajectory-drawer"
        >
          <dl className="deck-facts deck-facts--stack" aria-label="事件行字段">
            <DefinitionRow label="row_id" value={selected.row_id} />
            <DefinitionRow label="kind" value={selected.kind} />
            <DefinitionRow label="时间 (UTC)" value={formatClockNs(selected.timestamp_ns)} />
            <DefinitionRow label="status" value={formatSessionStatus(selected.status)} />
            <DefinitionRow label="Agent" value={formatAgent(selected.agent)} />
            <DefinitionRow
              label="basis"
              value={selected.agent ? formatAgentBasis(selected.agent.basis) : '—'}
            />
            <DefinitionRow label="模型" value={selected.model ?? '—'} />
            <DefinitionRow label="工具" value={selected.tool_name ?? '—'} />
            <DefinitionRow label="输入 tokens" value={formatTokens(selected.input_tokens)} />
            <DefinitionRow label="输出 tokens" value={formatTokens(selected.output_tokens)} />
            <DefinitionRow
              label="duration"
              value={formatDurationMs(selected.duration_ms)}
              tone={selected.duration_ms == null ? 'warning' : undefined}
            />
            <DefinitionRow
              label="ttft"
              value={formatDurationMs(selected.ttft_ms)}
              tone={selected.ttft_ms == null ? 'warning' : undefined}
            />
            <DefinitionRow label="end_timestamp_ns" value={selected.end_timestamp_ns ?? '—'} />
            <DefinitionRow label="span_id" value={selected.span_id} />
            <DefinitionRow label="parent_span_id" value={selected.parent_span_id ?? '—'} />
            <DefinitionRow label="pairing" value={formatPairing(selected.pairing)} />
            <DefinitionRow label="tool_call_id" value={selected.tool_call_id ?? '—'} />
            <DefinitionRow label="provenance" value={selected.provenance ?? '—'} />
            <DefinitionRow label="detail" value={selected.detail ?? '—'} mono={false} />
          </dl>
          <h3 className="deck-kv-title">RAW JSON</h3>
          <pre className="deck-json">{JSON.stringify(selected, null, 2)}</pre>
        </DetailDrawer>
      ) : null}
    </div>
  );
}
