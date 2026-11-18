'use client';

import { useVirtualizer } from '@tanstack/react-virtual';
import { useEffect, useMemo, useRef, useState } from 'react';
import {
  costEstimateTitle,
  formatCacheHitRate,
  formatClockNs,
  formatCostEstimate,
  formatDurationMs,
  formatInteger,
  formatPairing,
  formatSessionStatus,
  formatTokens,
  laneForTrajectoryKind,
  pairingTone,
  type SessionStats,
  type SessionSummary,
  type TrajectoryKind,
  type TrajectoryRow,
} from '@/lib/telemetry/schema';
import {
  effectOutcome,
  effectRows,
  groupRequestRows,
  requestDisplayRows,
  tokenSegments,
  tokenTotal,
} from './session-deck-data';
import { Chip, StatusDot, toneForStatus } from './session-primitives';

const LEDGER_VIRTUALIZE_ABOVE = 200;
const LEDGER_ROW_HEIGHT = 26;

function outcomeTone(outcome: 'success' | 'failure' | 'unknown') {
  if (outcome === 'success') return 'success' as const;
  if (outcome === 'failure') return 'danger' as const;
  return 'muted' as const;
}

export function RequestLedger({
  session,
  stats,
  rows,
  loading,
}: {
  session: SessionSummary;
  stats: SessionStats | null;
  rows: TrajectoryRow[];
  loading: boolean;
}) {
  const grouped = useMemo(() => groupRequestRows(rows), [rows]);
  const requestCount = grouped.groups.length;
  const pairing = stats?.derivation === 'request_only' ? 'request_only' : (session.pairing ?? null);
  const paired = stats?.paired_requests ?? null;
  const dataKey = `${rows.length}:${rows[0]?.row_id ?? ''}`;
  const [expanded, setExpanded] = useState<Set<string>>(new Set());

  // Expand tool/effect children for small ledgers; large ledgers start
  // collapsed so the virtualized list stays cheap.
  useEffect(() => {
    const next = new Set<string>();
    if (grouped.groups.length <= 20) {
      for (const group of grouped.groups) {
        if (group.children.length > 0) next.add(group.request.span_id);
      }
    }
    setExpanded(next);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dataKey, grouped.groups.length]);

  const displayRows = useMemo(
    () => requestDisplayRows(grouped, expanded),
    [grouped, expanded],
  );
  const virtualize = displayRows.length > LEDGER_VIRTUALIZE_ABOVE;
  const scrollRef = useRef<HTMLDivElement>(null);
  // eslint-disable-next-line react-hooks/incompatible-library -- @tanstack/react-virtual is a stable external store
  const virtualizer = useVirtualizer({
    count: displayRows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => LEDGER_ROW_HEIGHT,
    overscan: 12,
    enabled: virtualize,
  });
  const childCount = grouped.groups.reduce((total, group) => total + group.children.length, 0);

  const toggleGroup = (spanId: string) => {
    setExpanded((previous) => {
      const next = new Set(previous);
      if (next.has(spanId)) next.delete(spanId);
      else next.add(spanId);
      return next;
    });
  };

  const renderRequestRow = (row: TrajectoryRow, groupIndex: number, childTotal: number) => {
    const rowPairing = row.pairing ?? pairing;
    const isExpanded = expanded.has(row.span_id);
    return (
      <tr
        key={`request:${row.row_id}`}
        data-display-type="request"
        data-testid="request-ledger-row"
      >
        <td data-col="index">
          {childTotal > 0 ? (
            <button
              type="button"
              className="deck-group-toggle"
              aria-expanded={isExpanded}
              aria-label={`${isExpanded ? '折叠' : '展开'} request ${groupIndex + 1} 的 ${childTotal} 个子行`}
              onClick={() => toggleGroup(row.span_id)}
            >
              {isExpanded ? '▾' : '▸'}
            </button>
          ) : null}
          {String(groupIndex + 1).padStart(2, '0')}
        </td>
        <td data-col="time">{formatClockNs(row.timestamp_ns)}</td>
        <td data-col="main">
          <span className="deck-ledger-main">{row.title}</span>
          {row.detail ? <span className="deck-ledger-sub">{row.detail}</span> : null}
        </td>
        <td data-col="num" data-unknown={row.duration_ms == null ? 'true' : undefined}>
          {formatDurationMs(row.duration_ms)}
        </td>
        <td data-col="num" data-unknown={row.ttft_ms == null ? 'true' : undefined}>
          {formatDurationMs(row.ttft_ms)}
        </td>
        <td data-col="num">{formatTokens(row.input_tokens)}</td>
        <td data-col="num">{formatTokens(row.output_tokens)}</td>
        <td
          data-col="num"
          className="deck-cost"
          data-priced={row.cost_micros != null ? 'true' : undefined}
          title={costEstimateTitle(row)}
        >
          {formatCostEstimate(row)}
        </td>
        <td data-col="status">
          <span className="deck-table-status" data-tone={toneForStatus(row.status)}>
            <StatusDot tone={toneForStatus(row.status)} />
            {formatSessionStatus(row.status)}
          </span>
        </td>
        <td data-col="pairing">
          <span
            className="deck-table-status"
            data-tone={rowPairing === 'request_only' ? 'warning' : pairingTone(rowPairing)}
          >
            {formatPairing(rowPairing)}
          </span>
        </td>
      </tr>
    );
  };

  const renderChildRow = (row: TrajectoryRow, depth: number) => (
    <tr
      key={`child:${row.row_id}`}
      data-display-type="child"
      data-testid="request-ledger-child-row"
      className="deck-ledger-child"
    >
      <td data-col="index" aria-hidden="true">
        <span className="deck-child-indent" style={{ paddingLeft: `${Math.min(depth, 3) * 10}px` }}>
          ↳
        </span>
      </td>
      <td data-col="time">{formatClockNs(row.timestamp_ns)}</td>
      <td data-col="main">
        <span className="deck-ledger-child-kind" data-kind={row.kind}>
          {TRAJECTORY_KIND_SHORT[row.kind as TrajectoryKind]}
        </span>
        <span className="deck-ledger-main">{row.title}</span>
        {row.tool_name ? <span className="deck-ledger-sub">{row.tool_name}</span> : null}
      </td>
      <td data-col="num" data-unknown="true">
        {formatDurationMs(row.duration_ms)}
      </td>
      <td data-col="num" data-unknown="true">
        {formatDurationMs(row.ttft_ms)}
      </td>
      <td data-col="num">{formatTokens(row.input_tokens)}</td>
      <td data-col="num">{formatTokens(row.output_tokens)}</td>
      <td
        data-col="num"
        className="deck-cost"
        data-priced={row.cost_micros != null ? 'true' : undefined}
        title={costEstimateTitle(row)}
      >
        {formatCostEstimate(row)}
      </td>
      <td data-col="status">
        <span className="deck-table-status" data-tone={toneForStatus(row.status)}>
          <StatusDot tone={toneForStatus(row.status)} />
          {formatSessionStatus(row.status)}
        </span>
      </td>
      <td data-col="pairing">
        <span className="deck-table-status" data-tone={pairingTone(row.pairing)}>
          {formatPairing(row.pairing)}
        </span>
      </td>
    </tr>
  );

  const renderDisplayRow = (displayIndex: number) => {
    const display = displayRows[displayIndex];
    if (display.type === 'request') {
      return renderRequestRow(display.request, display.groupIndex, display.childCount);
    }
    return renderChildRow(display.row, display.depth);
  };

  const virtualItems = virtualizer.getVirtualItems();

  return (
    <section className="deck-sec" data-testid="request-ledger">
      <header className="deck-sec-head">
        <span className="deck-sec-index">05</span>
        <h2 className="deck-sec-title">Request ledger</h2>
        <div className="deck-sec-meta">
          <Chip tone={pairing === 'request_only' ? 'warning' : pairingTone(pairing)} plain>
            {pairing === 'request_only' ? 'request only' : formatPairing(pairing)}
          </Chip>
          <span>
            {formatInteger(requestCount)} requests · {formatInteger(childCount)} child rows ·
            paired {formatInteger(paired)}
          </span>
        </div>
      </header>
      <div className="deck-sec-body">
        {loading && requestCount === 0 ? (
          <p className="deck-list-empty">正在读取 request 行…</p>
        ) : requestCount === 0 ? (
          <p className="deck-list-empty">trajectory 中没有 request 行。</p>
        ) : (
          <div
            className="deck-table-wrap deck-ledger-wrap"
            data-virtualized={virtualize ? 'true' : undefined}
            ref={scrollRef}
          >
            <table className="deck-table deck-request-table" data-testid="request-ledger-table">
              <caption className="deck-sr-only">
                按 request 分组的账本：request 行及其 parent_span_id 见证的 tool / effect 子行
              </caption>
              <thead>
                <tr>
                  <th scope="col" data-col="index">
                    #
                  </th>
                  <th scope="col" data-col="time">
                    start
                  </th>
                  <th scope="col" data-col="main">
                    request / child
                  </th>
                  <th scope="col" data-col="num">
                    llm
                  </th>
                  <th scope="col" data-col="num">
                    ttft
                  </th>
                  <th scope="col" data-col="num">
                    in
                  </th>
                  <th scope="col" data-col="num">
                    out
                  </th>
                  <th scope="col" data-col="num" title="list-price estimate · 未知显示 —，不是账单">
                    list price
                  </th>
                  <th scope="col" data-col="status">
                    status
                  </th>
                  <th scope="col" data-col="pairing">
                    pairing
                  </th>
                </tr>
              </thead>
              <tbody>
                {virtualize && virtualItems.length > 0 ? (
                  <tr aria-hidden="true" style={{ height: virtualItems[0].start }}>
                    <td colSpan={10} style={{ padding: 0, border: 0 }} />
                  </tr>
                ) : null}
                {virtualize
                  ? virtualItems.map((item) => renderDisplayRow(item.index))
                  : displayRows.map((_, index) => renderDisplayRow(index))}
                {virtualize && virtualItems.length > 0 ? (
                  <tr
                    aria-hidden="true"
                    style={{
                      height:
                        virtualizer.getTotalSize() -
                        (virtualItems[virtualItems.length - 1]?.end ?? 0),
                    }}
                  >
                    <td colSpan={10} style={{ padding: 0, border: 0 }} />
                  </tr>
                ) : null}
              </tbody>
            </table>
          </div>
        )}
        <p className="deck-note">
          按 <code>parent_span_id</code> 见证分组：tool / effect 行挂在所属 request 下，没有 request
          祖先的行不猜归属。duration / TTFT 未配对显示 <code>—</code>；<code>list price</code>{' '}
          是版本化 price book 的估算（<code>list_price_estimate</code>），不是账单；未知显示{' '}
          <code>—</code>，不是 0。
        </p>
      </div>
    </section>
  );
}

const TRAJECTORY_KIND_SHORT: Record<TrajectoryKind, string> = {
  request: 'REQ',
  tool_proposed: 'TOOL',
  tool_dispatched: 'DISP',
  reasoning: 'RSN',
  effect: 'EFF',
  error: 'ERR',
};

export function EffectsLedger({ rows, loading }: { rows: TrajectoryRow[]; loading: boolean }) {
  const effects = effectRows(rows);
  const counts = effects.reduce<Record<string, number>>((acc, row) => {
    const lane = laneForTrajectoryKind(row.kind, row.title);
    acc[lane] = (acc[lane] ?? 0) + 1;
    return acc;
  }, {});

  return (
    <section className="deck-sec" data-testid="effects-ledger">
      <header className="deck-sec-head">
        <span className="deck-sec-index">06</span>
        <h2 className="deck-sec-title">Effects ledger</h2>
        <div className="deck-sec-meta">
          <span>
            proc {formatInteger(counts.process ?? 0)} · file {formatInteger(counts.file ?? 0)} · net{' '}
            {formatInteger(counts.network ?? 0)}
          </span>
        </div>
      </header>
      <div className="deck-sec-body">
        {loading && effects.length === 0 ? (
          <p className="deck-list-empty">正在读取 OS 效果…</p>
        ) : effects.length === 0 ? (
          <p className="deck-list-empty">此会话没有 process / file / network 效果行。</p>
        ) : (
          <ol className="deck-erows" aria-label="OS 效果账本">
            {effects.map((row) => {
              const lane = laneForTrajectoryKind(row.kind, row.title);
              const outcome = effectOutcome(row.status);
              return (
                <li className="deck-erow" key={row.row_id}>
                  <span className="deck-erow-time">{formatClockNs(row.timestamp_ns)}</span>
                  <span className="deck-erow-kind">
                    <span className="deck-lane-glyph" data-lane={lane} aria-hidden="true" />
                    {lane}
                  </span>
                  <span className="deck-erow-main">
                    <b>{row.title}</b>
                    <em>
                      {row.detail ?? '—'}
                      {row.provenance ? ` · ${row.provenance}` : ''}
                    </em>
                  </span>
                  <span
                    className="deck-erow-outcome"
                    data-tone={outcomeTone(outcome)}
                    title={outcome === 'unknown' ? 'OS 返回状态未上报（≠ failure）' : undefined}
                  >
                    <StatusDot tone={outcomeTone(outcome)} />
                    {outcome === 'unknown' ? 'not reported' : outcome}
                  </span>
                </li>
              );
            })}
          </ol>
        )}
        <p className="deck-note">
          outcome 来自 OS 事实的返回状态；<code>unknown</code> 保持未知。provenance
          记录该效果的归属见证（如 <code>process:pid</code>），未归属不猜。
        </p>
      </div>
    </section>
  );
}

export function TokenComposition({
  session,
  stats,
}: {
  session: SessionSummary;
  stats: SessionStats | null;
}) {
  const segments = tokenSegments(session, stats);
  const total = tokenTotal(segments);
  const known = segments.some((segment) => segment.value != null);

  return (
    <section className="deck-sec" data-testid="token-composition">
      <header className="deck-sec-head">
        <span className="deck-sec-index">07</span>
        <h2 className="deck-sec-title">Token composition</h2>
        <div className="deck-sec-meta">
          <span>total {formatTokens(known ? total : null)}</span>
          <span>cache hit {formatCacheHitRate(stats?.cache_hit_rate ?? null)}</span>
        </div>
      </header>
      <div className="deck-sec-body">
        {!known ? (
          <p className="deck-list-empty">
            provider 未上报 token usage；保持 <code>—</code>，不推断。
          </p>
        ) : (
          <>
            <div
              className="deck-comp-bar"
              role="img"
              aria-label={`token 组成：总计 ${formatTokens(total)}`}
            >
              {segments.map((segment) =>
                segment.value != null && segment.value > 0 ? (
                  <span
                    key={segment.id}
                    className="deck-comp-seg"
                    data-tone={segment.tone}
                    style={{ width: `${total > 0 ? (segment.value / total) * 100 : 0}%` }}
                  />
                ) : null,
              )}
            </div>
            <ul className="deck-comp-legend">
              {segments.map((segment) => (
                <li key={segment.id} data-tone={segment.tone}>
                  <span className="deck-comp-swatch" aria-hidden="true" />
                  <span className="deck-comp-label">{segment.label}</span>
                  <span className="deck-comp-value">
                    {formatTokens(segment.value)}
                    {segment.value != null && total > 0 ? (
                      <em>{((segment.value / total) * 100).toFixed(0)}%</em>
                    ) : null}
                  </span>
                </li>
              ))}
            </ul>
            <p className="deck-note">
              canonical <code>input_tokens</code> 是归一化 prompt total：cache read/write
              从这里扣除后展示，不重复计数；cache 缺失时该段为 <code>—</code>。
            </p>
          </>
        )}
      </div>
    </section>
  );
}
