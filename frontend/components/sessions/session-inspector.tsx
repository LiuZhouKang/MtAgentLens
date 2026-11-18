'use client';

import { useMemo, useState } from 'react';
import {
  formatClockNs,
  formatInteger,
  formatTimestampTitle,
  type InspectorRow,
} from '@/lib/telemetry/schema';
import { DetailDrawer, DefinitionRow, LoadingRows, WorkbenchState } from './session-primitives';

const LIMIT_OPTIONS = [25, 50, 100];

export function SessionInspector({
  rows,
  loading,
  error,
  exhausted,
  nextCursor,
  loadingMore,
  limit,
  onLimitChange,
  onRetry,
  onLoadMore,
}: {
  rows: InspectorRow[];
  loading: boolean;
  error: Error | null;
  exhausted: boolean | null;
  nextCursor: string | null;
  loadingMore: boolean;
  limit: number;
  onLimitChange: (limit: number) => void;
  onRetry: () => void;
  onLoadMore: () => void;
}) {
  const [kind, setKind] = useState('all');
  const [selected, setSelected] = useState<InspectorRow | null>(null);

  const kinds = useMemo(() => {
    const counts = new Map<string, number>();
    for (const row of rows) counts.set(row.kind, (counts.get(row.kind) ?? 0) + 1);
    return Array.from(counts.entries()).sort((a, b) => a[0].localeCompare(b[0]));
  }, [rows]);

  const visible = useMemo(
    () => (kind === 'all' ? rows : rows.filter((row) => row.kind === kind)),
    [rows, kind],
  );

  return (
    <div className="deck-pane" data-testid="session-inspector">
      <header className="deck-pane-head">
        <div>
          <p className="deck-kicker">
            <span className="deck-kicker-rule" aria-hidden="true" />
            INSPECTOR · RAW EVENTS · LOCAL ARTIFACT
          </p>
          <h2 className="deck-pane-title">Inspector · raw events</h2>
        </div>
        <div className="deck-pane-head-meta">
          <span>
            {formatInteger(visible.length)}/{formatInteger(rows.length)} 条
          </span>
          <span>limit · cursor</span>
        </div>
      </header>

      <div className="deck-inspector-bar">
        <div className="deck-field">
          <label htmlFor="inspector-kind">事件类型</label>
          <select
            id="inspector-kind"
            className="deck-select"
            value={kind}
            onChange={(event) => setKind(event.target.value)}
          >
            <option value="all">全部类型 ({rows.length})</option>
            {kinds.map(([entry, count]) => (
              <option key={entry} value={entry}>
                {entry} ({count})
              </option>
            ))}
          </select>
        </div>
        <div className="deck-field">
          <label htmlFor="inspector-limit">每页 limit</label>
          <select
            id="inspector-limit"
            className="deck-select"
            value={limit}
            onChange={(event) => onLimitChange(Number(event.target.value))}
          >
            {LIMIT_OPTIONS.map((value) => (
              <option key={value} value={value}>
                {value}
              </option>
            ))}
          </select>
        </div>
        {nextCursor ? null : (
          <span
            className="deck-span-status"
            data-state={exhausted ? 'exhausted' : undefined}
            data-testid="inspector-exhausted"
            role="status"
            aria-live="polite"
          >
            {exhausted === true
              ? 'exhausted'
              : exhausted === false
                ? `已加载 ${formatInteger(rows.length)} 条 · 还有更多`
                : `已加载 ${formatInteger(rows.length)} 条 · exhausted 未知`}
          </span>
        )}
        <button type="button" className="deck-btn" onClick={onRetry} disabled={loading}>
          重新读取
        </button>
      </div>

      <div className="deck-sec-body deck-sec-body--flush">
        {loading && rows.length === 0 ? (
          <LoadingRows label="正在读取 inspector…" lines={7} />
        ) : null}

        {error && rows.length === 0 ? (
          <WorkbenchState
            tone="danger"
            title="无法读取 inspector"
            body="raw event 端点不可用；检查器只展示本地 artifact 分页，不会回退到样例数据。"
            detail={error.message}
            retry={onRetry}
            testId="inspector-error"
          />
        ) : null}

        {!loading && !error && rows.length === 0 ? (
          <WorkbenchState
            tone="muted"
            title="此会话没有 raw event"
            body="投影已成功返回，但当前 session 窗口内没有可展示的原始事件。"
            testId="inspector-empty"
          />
        ) : null}

        {rows.length > 0 ? (
          <>
            {error ? (
              <div className="deck-banner" role="alert">
                <span>刷新失败，显示最后一次成功读取的 raw event。</span>
                <span className="deck-banner-detail">{error.message}</span>
                <button type="button" className="deck-btn" onClick={onRetry}>
                  重试
                </button>
              </div>
            ) : null}
            <div className="deck-ihead-row" aria-hidden="true">
              <span>seq</span>
              <span>time</span>
              <span>type</span>
              <span>summary</span>
              <span>comm · pid</span>
            </div>
            <ol className="deck-inspector-list" aria-label="raw event 行">
              {visible.map((row) => (
                <li key={`${row.seq}-${row.kind}`}>
                  <button
                    type="button"
                    className="deck-irow"
                    aria-label={`seq ${row.seq}，${row.kind}，${row.summary}`}
                    aria-haspopup="dialog"
                    aria-expanded={selected?.seq === row.seq && selected?.kind === row.kind}
                    onClick={() => setSelected(row)}
                  >
                    <span className="deck-irow-seq">{formatInteger(row.seq)}</span>
                    <span className="deck-irow-time" title={formatTimestampTitle(row.timestamp_ns)}>
                      {formatClockNs(row.timestamp_ns)}
                    </span>
                    <span className="deck-irow-kind">{row.kind}</span>
                    <span className="deck-irow-summary">{row.summary}</span>
                    <span className="deck-irow-comm" title={row.comm ?? undefined}>
                      {row.comm ?? '—'}
                      {row.pid != null ? `:${formatInteger(row.pid)}` : ''}
                    </span>
                  </button>
                </li>
              ))}
            </ol>

            {visible.length === 0 ? (
              <p className="deck-list-empty">当前类型筛选没有 raw event。</p>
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
                    ? `已加载全部 ${formatInteger(rows.length)} 条 · exhausted`
                    : `已加载 ${formatInteger(rows.length)} 条`}
                </span>
              )}
            </div>
          </>
        ) : null}
      </div>

      {selected ? (
        <DetailDrawer
          kicker={`INSPECTOR · ${selected.kind}`}
          title={selected.summary || selected.kind}
          onClose={() => setSelected(null)}
          testId="inspector-drawer"
        >
          <dl className="deck-facts deck-facts--stack" aria-label="raw event 字段">
            <DefinitionRow label="seq" value={formatInteger(selected.seq)} />
            <DefinitionRow label="kind" value={selected.kind} />
            <DefinitionRow label="时间 (UTC)" value={formatClockNs(selected.timestamp_ns)} />
            <DefinitionRow
              label="进程"
              value={selected.pid != null ? formatInteger(selected.pid) : '—'}
            />
            <DefinitionRow label="comm" value={selected.comm ?? '—'} />
            <DefinitionRow label="summary" value={selected.summary} mono={false} />
            <DefinitionRow label="timestamp_ns" value={formatInteger(selected.timestamp_ns)} />
          </dl>
          <h3 className="deck-kv-title">RAW JSON</h3>
          <pre className="deck-json">{JSON.stringify(selected.raw, null, 2)}</pre>
        </DetailDrawer>
      ) : null}
    </div>
  );
}
