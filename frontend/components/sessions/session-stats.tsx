'use client';

import {
  costEstimateTitle,
  formatCacheHitRate,
  formatClockNs,
  formatCostCoverage,
  formatCostEstimate,
  formatDerivation,
  formatDurationMs,
  formatInteger,
  formatPairing,
  formatSessionStatus,
  formatTokens,
  pairingTone,
  type SessionStats,
  type TrajectoryRow,
} from '@/lib/telemetry/schema';
import { requestRows } from './session-deck-data';
import { Chip, LoadingRows, StatusDot, toneForStatus, WorkbenchState } from './session-primitives';

type Row = {
  key: string;
  label: string;
  value: string;
  note: string;
  emphasis?: boolean;
  tone?: 'dim';
};

export function SessionStatsPanel({
  stats,
  loading,
  error,
  rows,
  rowsLoading,
  onRetry,
}: {
  stats: SessionStats | null;
  loading: boolean;
  error: Error | null;
  rows: TrajectoryRow[];
  rowsLoading: boolean;
  onRetry: () => void;
}) {
  const requests = requestRows(rows);
  const derivation = stats?.derivation ?? null;
  const requestOnly = derivation === 'request_only';
  const ttftAvg =
    stats?.ttft_sum_ms != null && stats.ttft_requests > 0
      ? stats.ttft_sum_ms / stats.ttft_requests
      : null;

  const metrics: Row[] = stats
    ? [
        {
          key: 'requests',
          label: 'Requests',
          value: formatInteger(stats.requests),
          note: 'LLM 请求数（request 单位，不是 turn/step）',
          emphasis: true,
        },
        {
          key: 'paired',
          label: 'Paired requests',
          value: formatInteger(stats.paired_requests),
          note: '已配对 request；unknown 时显示 —',
        },
        {
          key: 'ambiguous',
          label: 'Ambiguous',
          value: formatInteger(stats.ambiguous_requests),
          note: '并发歧义，时延保持 null',
        },
        {
          key: 'unpaired',
          label: 'Unpaired',
          value: formatInteger(stats.unpaired_requests),
          note: '未见完成事件的 request',
        },
        {
          key: 'llm',
          label: 'LLM ms',
          value: formatDurationMs(stats.llm_ms),
          note: '仅已配对请求的墙钟之和',
        },
        {
          key: 'tool_sum',
          label: 'Tool sum',
          value: formatDurationMs(stats.tool_sum_ms),
          note: '仅已配对 MCP request→response',
        },
        {
          key: 'tool_union',
          label: 'Tool union',
          value: formatDurationMs(stats.tool_union_ms),
          note: '配对区间并集，并行不重复',
        },
        {
          key: 'wall',
          label: 'Wall',
          value: formatDurationMs(stats.wall_ms),
          note: 'session 墙钟；缺失时由起止推导',
        },
        {
          key: 'input',
          label: 'Input tokens',
          value: formatTokens(stats.input_tokens),
          note: '归一化 prompt total；provider 未上报时为 —',
        },
        {
          key: 'output',
          label: 'Output tokens',
          value: formatTokens(stats.output_tokens),
          note: 'provider 上报的 completion tokens',
        },
        {
          key: 'cache_read',
          label: 'Cache read',
          value: formatTokens(stats.cache_read_tokens),
          note: 'provider 上报的缓存读取 token',
        },
        {
          key: 'cache_write',
          label: 'Cache write',
          value: formatTokens(stats.cache_write_tokens),
          note: 'provider 上报的缓存写入 token',
        },
        {
          key: 'cache_hit',
          label: 'Cache hit',
          value: formatCacheHitRate(stats.cache_hit_rate),
          note: 'cache_read / prompt_total；分母缺失时为 —',
        },
        {
          key: 'prompt_total',
          label: 'Prompt total',
          value: formatTokens(stats.prompt_total_tokens),
          note: '上下文展示用 prompt 总量',
        },
        {
          key: 'cost',
          label: 'List-price est.',
          value: formatCostEstimate(stats),
          note: `list-price estimate · ${formatCostCoverage(
            stats.cost_priced_requests,
            stats.requests,
          )} · 不是账单`,
        },
        {
          key: 'ttft',
          label: 'First content requests',
          value: formatInteger(stats.ttft_requests),
          note: '首内容 token 请求数；均值为各请求和 / 该分母',
        },
        {
          key: 'model',
          label: 'Model',
          value: stats.model ?? '—',
          note: 'provider 原始 response model',
        },
      ]
    : [];

  return (
    <div className="deck-pane" data-testid="session-stats">
      <header className="deck-pane-head">
        <div>
          <p className="deck-kicker">
            <span className="deck-kicker-rule" aria-hidden="true" />
            STATS · REQUEST ACCOUNTING
          </p>
          <h2 className="deck-pane-title">请求统计</h2>
        </div>
        <div className="deck-pane-head-meta">
          <Chip tone={requestOnly ? 'warning' : 'success'} plain>
            {formatDerivation(derivation ?? 'unknown')}
          </Chip>
          <span>derivation · {derivation ?? '—'}</span>
        </div>
      </header>

      {loading && !stats ? <LoadingRows label="正在读取 stats…" lines={6} /> : null}

      {error && !stats ? (
        <WorkbenchState
          tone="danger"
          title="无法读取 stats"
          body="统计端点不可用；此页不会回退到第二数据源，也不会把未知时延补成 0。"
          detail={error.message}
          retry={onRetry}
          testId="stats-error"
        />
      ) : null}

      {stats ? (
        <>
          {error ? (
            <div className="deck-banner" role="alert">
              <span>刷新失败，显示最后一次成功读取的统计。</span>
              <span className="deck-banner-detail">{error.message}</span>
              <button type="button" className="deck-btn" onClick={onRetry}>
                重试
              </button>
            </div>
          ) : null}

          <div className="deck-stat-grid" aria-label="统计摘要">
            <div className="deck-stat">
              <span className="deck-kpi-label">REQUESTS</span>
              <b>{formatInteger(stats.requests)}</b>
              <em>
                paired {formatInteger(stats.paired_requests)} · ambiguous{' '}
                {formatInteger(stats.ambiguous_requests)}
              </em>
            </div>
            <div className="deck-stat">
              <span className="deck-kpi-label">LLM</span>
              <b>{formatDurationMs(stats.llm_ms)}</b>
              <em>paired request wall time</em>
            </div>
            <div className="deck-stat">
              <span className="deck-kpi-label">TTFT AVG</span>
              <b>{formatDurationMs(ttftAvg)}</b>
              <em>n = {formatInteger(stats.ttft_requests)}</em>
            </div>
            <div className="deck-stat">
              <span className="deck-kpi-label">TOOL</span>
              <b>{formatDurationMs(stats.tool_sum_ms)}</b>
              <em>union {formatDurationMs(stats.tool_union_ms)}</em>
            </div>
            <div className="deck-stat">
              <span className="deck-kpi-label">TOKENS</span>
              <b>{formatTokens(stats.input_tokens)}</b>
              <em>out {formatTokens(stats.output_tokens)}</em>
            </div>
            <div className="deck-stat">
              <span className="deck-kpi-label">CACHE HIT</span>
              <b>{formatCacheHitRate(stats.cache_hit_rate)}</b>
              <em>prompt {formatTokens(stats.prompt_total_tokens)}</em>
            </div>
          </div>

          <div className="deck-table-wrap">
            <table className="deck-table deck-table--metrics">
              <caption className="deck-sr-only">
                会话 request 口径统计；未知值显示为 —，实测 0 保留为 0
              </caption>
              <thead>
                <tr>
                  <th scope="col">指标</th>
                  <th scope="col" data-align="right">
                    值
                  </th>
                  <th scope="col">口径</th>
                </tr>
              </thead>
              <tbody>
                {metrics.map((row) => (
                  <tr key={row.key} data-emphasis={row.emphasis ? 'true' : undefined}>
                    <th scope="row">{row.label}</th>
                    <td data-align="right" data-mono="true">
                      {row.value}
                    </td>
                    <td>{row.note}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>

          <p className="deck-note">
            统计单位是 <code>request</code>，不是 DSH 的 turn/step。MVP 不计算未闭合配对的 TTFT /
            tool 时延，因此缺失时显示 <code>—</code>，实测的 0 保持 <code>0</code>。
          </p>

          <section className="deck-sec" aria-labelledby="stats-requests-title">
            <header className="deck-sec-head">
              <span className="deck-sec-index">02</span>
              <h2 className="deck-sec-title" id="stats-requests-title">
                Per-request ledger
              </h2>
              <div className="deck-sec-meta">
                <span>{formatInteger(requests.length)} rows</span>
                <span>start · llm · ttft · tokens · pairing</span>
              </div>
            </header>
            <div className="deck-sec-body">
              {rowsLoading && requests.length === 0 ? (
                <p className="deck-list-empty">正在读取 request 行…</p>
              ) : requests.length === 0 ? (
                <p className="deck-list-empty">
                  此会话没有 request 行；request-only 窗口内也可能为空。
                </p>
              ) : (
                <div className="deck-table-wrap">
                  <table className="deck-table">
                    <caption className="deck-sr-only">逐 request 统计与配对状态</caption>
                    <thead>
                      <tr>
                        <th scope="col" data-col="index">
                          #
                        </th>
                        <th scope="col" data-col="time">
                          start
                        </th>
                        <th scope="col" data-col="main">
                          request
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
                      {requests.map((row, index) => {
                        const rowPairing = row.pairing ?? (requestOnly ? 'request_only' : null);
                        return (
                          <tr key={row.row_id}>
                            <td data-col="index">{String(index + 1).padStart(2, '0')}</td>
                            <td data-col="time">{formatClockNs(row.timestamp_ns)}</td>
                            <td data-col="main">{row.title}</td>
                            <td
                              data-col="num"
                              data-unknown={row.duration_ms == null ? 'true' : undefined}
                            >
                              {formatDurationMs(row.duration_ms)}
                            </td>
                            <td
                              data-col="num"
                              data-unknown={row.ttft_ms == null ? 'true' : undefined}
                            >
                              {formatDurationMs(row.ttft_ms)}
                            </td>
                            <td data-col="num">{formatTokens(row.input_tokens)}</td>
                            <td data-col="num">{formatTokens(row.output_tokens)}</td>
                            <td data-col="num" className="deck-cost">
                              <span title={costEstimateTitle(row)}>
                                {formatCostEstimate(row)}
                              </span>
                            </td>
                            <td data-col="status">
                              <span
                                className="deck-table-status"
                                data-tone={toneForStatus(row.status)}
                              >
                                <StatusDot tone={toneForStatus(row.status)} />
                                {formatSessionStatus(row.status)}
                              </span>
                            </td>
                            <td data-col="pairing">
                              <span
                                className="deck-table-status"
                                data-tone={
                                  rowPairing === 'request_only'
                                    ? 'warning'
                                    : pairingTone(rowPairing)
                                }
                              >
                                {formatPairing(rowPairing)}
                              </span>
                            </td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>
              )}
            </div>
          </section>
        </>
      ) : null}
    </div>
  );
}
