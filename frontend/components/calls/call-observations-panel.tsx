'use client';

import { useEffect, useMemo, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Download, RefreshCw } from 'lucide-react';
import { SectionPanel } from '@/components/ui/linear/section-panel';
import { StatusBadge, type StatusTone } from '@/components/ui/linear/status-badge';
import { ApiError, api } from '@/lib/api';
import { useAppStore } from '@/lib/store';
import {
  CALL_PROTOCOLS,
  CallObservationSchemaError,
  MAX_DISPLAYED_OBSERVATIONS,
  USAGE_FIELDS,
  agentBasisLabel,
  buildCallsMetadataExport,
  filterObservations,
  formatCount,
  formatDurationNs,
  formatTimestampNs,
  isCallArtifactSource,
  kindLabel,
  parseCallsSnapshot,
  protocolLabel,
  statusLabel,
  summarizeUsage,
  type CallFilters,
  type CallProtocol,
  type CallStatus,
  type CallsSnapshot,
} from '@/lib/call-observations';

const T = { xs: 9.5, sm: 10.5, md: 12 };
const S = { xs: 4, sm: 6, md: 10, lg: 14 };

const USAGE_LABELS: Record<(typeof USAGE_FIELDS)[number], string> = {
  input_tokens: '输入 Tokens',
  output_tokens: '输出 Tokens',
  cache_creation_input_tokens: '缓存写入',
  cache_read_input_tokens: '缓存读取',
};

function statusTone(status: CallStatus): StatusTone {
  if (status === 'completed') return 'success';
  if (status === 'error') return 'danger';
  if (status === 'incomplete') return 'warning';
  return 'info';
}

function StateBlock({
  testId,
  title,
  body,
  tone = 'muted',
  onRetry,
  children,
}: {
  testId: string;
  title: string;
  body: string;
  tone?: StatusTone;
  onRetry?: () => void;
  children?: React.ReactNode;
}) {
  return (
    <div
      data-testid={testId}
      style={{
        display: 'flex',
        flexDirection: 'column',
        alignItems: 'flex-start',
        gap: S.sm,
        padding: `${S.md}px 0`,
        color: 'var(--ln-text-secondary)',
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: S.sm }}>
        <StatusBadge tone={tone}>{title}</StatusBadge>
      </div>
      <p style={{ margin: 0, fontSize: T.md, lineHeight: 1.7, maxWidth: 720 }}>{body}</p>
      {children}
      {onRetry && (
        <button
          type="button"
          onClick={onRetry}
          style={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: 5,
            padding: '4px 10px',
            borderRadius: 6,
            border: '1px solid var(--ln-border-strong)',
            background: 'transparent',
            color: 'var(--ln-text)',
            fontSize: T.sm,
            cursor: 'pointer',
          }}
        >
          <RefreshCw size={11} /> 重试
        </button>
      )}
    </div>
  );
}

function CoverageChips({ snapshot }: { snapshot: CallsSnapshot }) {
  const omitted = snapshot.omitted_observations;
  const omittedWarning = omitted.state !== 'known' || omitted.value > 0;
  return (
    <div
      data-testid="calls-coverage"
      style={{ display: 'flex', flexWrap: 'wrap', gap: S.sm, alignItems: 'center' }}
    >
      <span className="ln-chip" data-tone="info">
        当前日志窗口
      </span>
      <span className="ln-chip" data-tone="muted">
        总记录 {formatCount(snapshot.total_observations)}
      </span>
      <span className="ln-chip" data-tone={omittedWarning ? 'warning' : 'muted'}>
        省略 {formatCount(omitted)}
      </span>
      <span className="ln-chip" data-tone={snapshot.incomplete_tail ? 'warning' : 'success'}>
        {snapshot.incomplete_tail ? '尾部不完整' : '尾部完整'}
      </span>
      <span className="ln-chip" data-tone={snapshot.rotated_logs_included ? 'warning' : 'muted'}>
        {snapshot.rotated_logs_included ? '含轮转日志' : '不含轮转日志'}
      </span>
    </div>
  );
}

function UsageSummaryBlock({
  snapshot,
  filters,
}: {
  snapshot: CallsSnapshot;
  filters: CallFilters;
}) {
  const filtered = useMemo(
    () => filterObservations(snapshot.observations, filters),
    [snapshot.observations, filters],
  );
  const usage = useMemo(() => summarizeUsage(filtered), [filtered]);
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: S.sm }}>
      <div
        style={{
          display: 'grid',
          gridTemplateColumns: 'repeat(auto-fit, minmax(150px, 1fr))',
          gap: S.sm,
        }}
      >
        {USAGE_FIELDS.map((field) => {
          const summary = usage.fields[field];
          const coverage = summary.known + summary.unknown + summary.unrepresentable;
          return (
            <div
              key={field}
              data-testid={`usage-${field}`}
              style={{
                border: '1px solid var(--ln-border)',
                borderRadius: 'var(--ln-radius-sm)',
                padding: `${S.sm}px ${S.md}px`,
                display: 'flex',
                flexDirection: 'column',
                gap: 3,
                background: 'var(--ln-surface-1)',
              }}
            >
              <span className="ln-eyebrow" style={{ fontSize: T.xs }}>
                {USAGE_LABELS[field]}
              </span>
              <span
                style={{
                  fontFamily: 'var(--ln-mono)',
                  fontSize: T.md,
                  color: 'var(--ln-text)',
                }}
              >
                {summary.known > 0 ? summary.sum.toString() : '未知'}
              </span>
              <span className="ln-panel__meta" style={{ fontSize: T.xs }}>
                覆盖 {summary.known}/{coverage}
                {summary.unknown > 0 ? ` · ${summary.unknown} 条未知` : ''}
                {summary.unrepresentable > 0 ? ` · ${summary.unrepresentable} 条无法精确表示` : ''}
              </span>
            </div>
          );
        })}
      </div>
      <span className="ln-panel__meta" style={{ fontSize: T.xs }}>
        仅汇总当前筛选命中样本，不代表全程总量。
      </span>
    </div>
  );
}

function ObservationTable({
  snapshot,
  filters,
}: {
  snapshot: CallsSnapshot;
  filters: CallFilters;
}) {
  const filtered = useMemo(
    () => filterObservations(snapshot.observations, filters),
    [snapshot.observations, filters],
  );
  const rows = filtered.slice(0, MAX_DISPLAYED_OBSERVATIONS);
  const hasMcp = snapshot.observations.some((entry) => entry.observation.protocol === 'mcp');
  const hasAgent = snapshot.observations.some((entry) => entry.agent !== null);

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: S.md }}>
      <div
        data-testid="calls-window-count"
        className="ln-panel__meta"
        aria-live="polite"
        style={{ fontSize: T.sm }}
      >
        筛选 {filtered.length} / {snapshot.observations.length} 条 · 显示 {rows.length}
        {filtered.length > rows.length ? `（上限 ${MAX_DISPLAYED_OBSERVATIONS}）` : ''}
      </div>

      {filtered.length === 0 ? (
        <div data-testid="calls-filtered-empty" style={{ padding: `${S.md}px 0` }}>
          <p style={{ margin: 0, fontSize: T.md, color: 'var(--ln-text-secondary)' }}>
            当前筛选没有匹配的调用记录；artifact 本身仍有 {snapshot.observations.length} 条记录。
          </p>
        </div>
      ) : (
        <div
          data-testid="calls-table-scroll"
          role="region"
          aria-label="调用观测表格，可横向滚动"
          tabIndex={0}
          onKeyDown={(event) => {
            const el = event.currentTarget;
            const step = Math.max(80, Math.round(el.clientWidth * 0.5));
            let handled = true;
            switch (event.key) {
              case 'ArrowRight':
                el.scrollLeft += step;
                break;
              case 'ArrowLeft':
                el.scrollLeft -= step;
                break;
              case 'Home':
                el.scrollLeft = 0;
                break;
              case 'End':
                el.scrollLeft = el.scrollWidth;
                break;
              default:
                handled = false;
            }
            if (handled) event.preventDefault();
          }}
          style={{ overflowX: 'auto', border: '1px solid var(--ln-border)', borderRadius: 8 }}
        >
          <table
            data-testid="calls-table"
            style={{
              width: '100%',
              minWidth: 1160,
              borderCollapse: 'collapse',
              fontSize: T.sm,
            }}
          >
            <caption className="sr-only">
              调用观测：协议、进程、Agent 推断、模型、工具、token 计数、状态与时延
            </caption>
            <thead>
              <tr style={{ background: 'var(--ln-surface-2)', textAlign: 'left' }}>
                {[
                  '时间',
                  '进程 / 来源',
                  'Agent',
                  '协议 / 类型',
                  '模型',
                  '工具',
                  'Tokens',
                  '状态',
                  '时延',
                ].map((label) => (
                  <th
                    key={label}
                    scope="col"
                    style={{
                      padding: `${S.sm}px ${S.md}px`,
                      fontWeight: 600,
                      color: 'var(--ln-text-muted)',
                      whiteSpace: 'nowrap',
                      borderBottom: '1px solid var(--ln-border)',
                    }}
                  >
                    {label}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((entry) => {
                const observation = entry.observation;
                return (
                  <tr
                    key={entry.id}
                    data-testid="call-observation-row"
                    data-observation-id={entry.id}
                    data-protocol={observation.protocol}
                    data-process={entry.comm}
                    data-agent-id={entry.agent?.id ?? ''}
                    data-status={observation.status}
                    style={{ borderBottom: '1px solid var(--ln-border)' }}
                  >
                    <td
                      style={{ padding: `${S.sm}px ${S.md}px`, whiteSpace: 'nowrap' }}
                      title={`${entry.timestamp_ns} ns`}
                    >
                      <span style={{ fontFamily: 'var(--ln-mono)', fontSize: T.xs }}>
                        {formatTimestampNs(entry.timestamp_ns)}
                      </span>
                    </td>
                    <td style={{ padding: `${S.sm}px ${S.md}px`, minWidth: 150 }}>
                      <div style={{ display: 'flex', flexDirection: 'column', gap: 1 }}>
                        <span style={{ color: 'var(--ln-text)' }}>{entry.comm}</span>
                        <span className="ln-panel__meta" style={{ fontSize: T.xs }}>
                          {entry.pid === null ? 'pid 未知' : `pid ${entry.pid}`} · {entry.source}
                        </span>
                      </div>
                    </td>
                    <td style={{ padding: `${S.sm}px ${S.md}px`, minWidth: 130 }}>
                      {entry.agent ? (
                        <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
                          <span className="ln-badge" data-tone="info">
                            {entry.agent.display_name}
                          </span>
                          <span className="ln-panel__meta" style={{ fontSize: T.xs }}>
                            {agentBasisLabel(entry.agent.basis)} · 推断
                          </span>
                        </div>
                      ) : (
                        <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
                          <span className="ln-badge" data-tone="muted">
                            未知 Agent
                          </span>
                          <span className="ln-panel__meta" style={{ fontSize: T.xs }}>
                            未推断
                          </span>
                        </div>
                      )}
                    </td>
                    <td style={{ padding: `${S.sm}px ${S.md}px`, whiteSpace: 'nowrap' }}>
                      <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
                        <span>{protocolLabel(observation.protocol)}</span>
                        <span className="ln-chip" data-tone="muted">
                          {kindLabel(observation.kind)}
                        </span>
                      </div>
                    </td>
                    <td style={{ padding: `${S.sm}px ${S.md}px`, minWidth: 120 }}>
                      <span title={observation.model ?? undefined}>
                        {observation.model ?? '未知'}
                      </span>
                      {observation.operation ? (
                        <span
                          className="ln-panel__meta"
                          style={{ display: 'block', fontSize: T.xs }}
                        >
                          {observation.operation}
                        </span>
                      ) : null}
                    </td>
                    <td style={{ padding: `${S.sm}px ${S.md}px`, minWidth: 110 }}>
                      {observation.tool_names.length > 0 ? observation.tool_names.join(', ') : '—'}
                    </td>
                    <td style={{ padding: `${S.sm}px ${S.md}px`, minWidth: 190 }}>
                      <div
                        style={{
                          display: 'grid',
                          gridTemplateColumns: 'max-content max-content',
                          columnGap: S.sm,
                          rowGap: 1,
                          fontSize: T.xs,
                        }}
                      >
                        <span className="ln-panel__meta">入</span>
                        <span>{formatCount(observation.input_tokens)}</span>
                        <span className="ln-panel__meta">出</span>
                        <span>{formatCount(observation.output_tokens)}</span>
                        <span className="ln-panel__meta">缓存写</span>
                        <span>{formatCount(observation.cache_creation_input_tokens)}</span>
                        <span className="ln-panel__meta">缓存读</span>
                        <span>{formatCount(observation.cache_read_input_tokens)}</span>
                      </div>
                    </td>
                    <td style={{ padding: `${S.sm}px ${S.md}px`, whiteSpace: 'nowrap' }}>
                      <StatusBadge tone={statusTone(observation.status)}>
                        {statusLabel(observation.kind, observation.status)}
                      </StatusBadge>
                    </td>
                    <td style={{ padding: `${S.sm}px ${S.md}px`, minWidth: 130 }}>
                      <div
                        className="ln-panel__meta"
                        style={{ display: 'flex', flexDirection: 'column', gap: 1, fontSize: T.xs }}
                      >
                        <span>延迟 {formatDurationNs(observation.latency_ns)}</span>
                        <span>首字 {formatDurationNs(observation.ttft_ns)}</span>
                      </div>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}

      {hasMcp && (
        <p
          data-testid="calls-mcp-note"
          className="ln-panel__meta"
          style={{ margin: 0, fontSize: T.xs }}
        >
          MCP 的“协议响应完成”仅表示协议层返回，不代表工具已执行。
        </p>
      )}

      {(hasAgent || snapshot.process_facts_truncated) && (
        <p
          data-testid="calls-agent-note"
          className="ln-panel__meta"
          style={{ margin: 0, fontSize: T.xs }}
        >
          Agent 名称来自已捕获进程事实（EXEC / comm 及其祖先关系）的推断，仅作提示，不代表认证身份。
          {snapshot.process_facts_truncated
            ? ' 进程事实超出上限已被截断，部分 Agent 提示可能缺失。'
            : ''}
        </p>
      )}
    </div>
  );
}

export default function CallObservationsPanel() {
  const activeRunId = useAppStore((s) => s.activeRunId);
  const dataSource = useAppStore((s) => s.dataSource);
  const appState = useAppStore((s) => s.appState);
  const isApiRun = isCallArtifactSource(dataSource, activeRunId);

  const [protocol, setProtocol] = useState<CallProtocol | 'all'>('all');
  const [process, setProcess] = useState('all');
  const [agent, setAgent] = useState('all');
  const [text, setText] = useState('');

  useEffect(() => {
    setProtocol('all');
    setProcess('all');
    setAgent('all');
    setText('');
  }, [activeRunId]);

  const callsQuery = useQuery({
    queryKey: ['run-calls', activeRunId],
    enabled: isApiRun,
    retry: false,
    refetchInterval: isApiRun && appState === 'live' ? 5000 : false,
    queryFn: async () => {
      if (!activeRunId) throw new Error('missing run id');
      const snapshot = parseCallsSnapshot(await api.getCalls(activeRunId));
      return { runId: activeRunId, snapshot };
    },
  });

  const loaded = callsQuery.data?.runId === activeRunId ? callsQuery.data.snapshot : null;
  const error = callsQuery.error;
  const schemaError = error instanceof CallObservationSchemaError;
  const missingArtifact = error instanceof ApiError && error.status === 404;
  const processes = useMemo(
    () => [...new Set(loaded?.observations.map((entry) => entry.comm) ?? [])].sort(),
    [loaded],
  );
  const agents = useMemo(() => {
    const byId = new Map<string, string>();
    for (const entry of loaded?.observations ?? []) {
      if (entry.agent) byId.set(entry.agent.id, entry.agent.display_name);
    }
    return [...byId.entries()].sort(([left], [right]) => left.localeCompare(right));
  }, [loaded]);
  const filters = useMemo<CallFilters>(
    () => ({ protocol, process, agent, text }),
    [protocol, process, agent, text],
  );
  const filterActive = protocol !== 'all' || process !== 'all' || agent !== 'all' || text !== '';
  const filtered = useMemo(
    () => (loaded ? filterObservations(loaded.observations, filters) : []),
    [loaded, filters],
  );

  const download = () => {
    if (!loaded || !activeRunId) return;
    const blob = new Blob([buildCallsMetadataExport(loaded, activeRunId)], {
      type: 'application/json',
    });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = `call-observations-${activeRunId.replace(/[^A-Za-z0-9._-]/g, '_')}.json`;
    anchor.rel = 'noopener';
    document.body.appendChild(anchor);
    anchor.click();
    anchor.remove();
    setTimeout(() => URL.revokeObjectURL(url), 0);
  };

  let meta: string = 'events artifact';
  if (loaded) {
    meta = `${filtered.length} / ${loaded.observations.length} 条`;
    if (error) meta += ' · 历史快照（刷新失败）';
    else if (callsQuery.isFetching) meta += ' · 刷新中';
  }

  return (
    <div data-testid="call-observations-panel">
      <SectionPanel eyebrow="CALL OBSERVATIONS" title="调用观测" meta={meta}>
        {!isApiRun ? (
          <StateBlock
            testId="calls-source-unavailable"
            title="当前数据源不可用"
            body={
              dataSource?.kind === 'db'
                ? '当前显示的是导入 / 下载的数据库视图；调用观测只随 API run 的 events artifact 提供。切换到后端 run 后读取，本页不会用本地数据库伪造调用记录。'
                : '当前数据源是本地样例 / 文件，不包含 events artifact，因此没有可验证的调用观测。切换到后端 run 后读取。'
            }
          />
        ) : !loaded && callsQuery.isPending ? (
          <StateBlock
            testId="calls-loading"
            title="正在读取"
            body="正在读取该 run 的 events artifact 并校验调用元数据…"
          />
        ) : !loaded && error ? (
          schemaError ? (
            <StateBlock
              testId="calls-invalid"
              title="artifact 格式不可用"
              body={`调用 artifact 未通过运行时形状校验：${error.message}。未按 0 条成功处理，也不会展示伪造记录。`}
              tone="danger"
              onRetry={() => void callsQuery.refetch()}
            />
          ) : missingArtifact ? (
            <StateBlock
              testId="calls-missing-artifact"
              title="无调用 artifact"
              body="该 run 没有可读取的 events artifact（或后端返回 404）。这不等于“0 条调用”，也无法从责任数据库推断调用记录。"
              tone="warning"
              onRetry={() => void callsQuery.refetch()}
            />
          ) : (
            <StateBlock
              testId="calls-error"
              title="调用观测加载失败"
              body={error instanceof Error ? error.message : String(error)}
              tone="danger"
              onRetry={() => void callsQuery.refetch()}
            />
          )
        ) : loaded ? (
          <div style={{ display: 'flex', flexDirection: 'column', gap: S.md }}>
            <div
              style={{
                display: 'flex',
                flexWrap: 'wrap',
                alignItems: 'center',
                justifyContent: 'space-between',
                gap: S.sm,
              }}
            >
              <CoverageChips snapshot={loaded} />
              <button
                type="button"
                onClick={download}
                aria-label="下载元数据 JSON"
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: 5,
                  padding: '4px 10px',
                  borderRadius: 6,
                  border: '1px solid var(--ln-border-strong)',
                  background: 'transparent',
                  color: 'var(--ln-text)',
                  fontSize: T.sm,
                  cursor: 'pointer',
                  whiteSpace: 'nowrap',
                }}
              >
                <Download size={11} /> 下载元数据 JSON
              </button>
            </div>

            {!error && callsQuery.isFetching && (
              <span
                data-testid="calls-refreshing"
                role="status"
                className="ln-panel__meta"
                style={{ display: 'inline-flex', alignItems: 'center', gap: 5, fontSize: T.xs }}
              >
                <RefreshCw size={11} /> 正在刷新，仍显示上一次有效快照…
              </span>
            )}

            {error && (
              <div
                data-testid="calls-stale"
                role="alert"
                style={{
                  display: 'flex',
                  flexDirection: 'column',
                  alignItems: 'flex-start',
                  gap: S.sm,
                  padding: `${S.sm}px ${S.md}px`,
                  border: '1px solid var(--ln-warning)',
                  borderRadius: 6,
                  background: 'var(--ln-surface-1)',
                  fontSize: T.sm,
                }}
              >
                <div style={{ display: 'flex', alignItems: 'center', gap: S.sm, flexWrap: 'wrap' }}>
                  <StatusBadge tone="warning">历史快照</StatusBadge>
                  <span style={{ color: 'var(--ln-text)' }}>
                    刷新失败，当前显示上一次有效快照；下方数据可能已过期，不是最新成功结果。
                  </span>
                </div>
                <span className="ln-panel__meta" style={{ fontSize: T.xs }}>
                  {error instanceof Error ? error.message : String(error)}
                </span>
                <button
                  type="button"
                  onClick={() => void callsQuery.refetch()}
                  style={{
                    display: 'inline-flex',
                    alignItems: 'center',
                    gap: 5,
                    padding: '4px 10px',
                    borderRadius: 6,
                    border: '1px solid var(--ln-border-strong)',
                    background: 'transparent',
                    color: 'var(--ln-text)',
                    fontSize: T.sm,
                    cursor: 'pointer',
                  }}
                >
                  <RefreshCw size={11} /> 重试
                </button>
              </div>
            )}

            <span
              data-testid="calls-export-note"
              className="ln-panel__meta"
              style={{ fontSize: T.xs, lineHeight: 1.6 }}
            >
              下载的是当前页面同一份派生元数据视图：计数值以 已知 / 未知 / 无法精确表示
              的状态呈现，不含请求体、参数或请求头。
            </span>

            {loaded.observations.length === 0 ? (
              <StateBlock
                testId="calls-empty"
                title="没有调用记录"
                body="artifact 格式有效，但其中没有捕获到调用观测。这是空结果，不是 artifact 缺失、加载失败或不可用。"
              />
            ) : (
              <>
                <div
                  role="group"
                  aria-label="调用观测筛选"
                  style={{
                    display: 'flex',
                    flexWrap: 'wrap',
                    alignItems: 'flex-end',
                    gap: S.sm,
                  }}
                >
                  <label
                    style={{
                      display: 'flex',
                      flexDirection: 'column',
                      gap: 2,
                      fontSize: T.xs,
                      color: 'var(--ln-text-muted)',
                    }}
                  >
                    协议
                    <select
                      aria-label="协议筛选"
                      value={protocol}
                      onChange={(event) => setProtocol(event.target.value as CallProtocol | 'all')}
                      style={{
                        background: 'var(--ln-surface-1)',
                        color: 'var(--ln-text)',
                        border: '1px solid var(--ln-border)',
                        borderRadius: 6,
                        padding: '3px 6px',
                        fontSize: T.sm,
                      }}
                    >
                      <option value="all">全部协议</option>
                      {CALL_PROTOCOLS.map((value) => (
                        <option key={value} value={value}>
                          {protocolLabel(value)}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label
                    style={{
                      display: 'flex',
                      flexDirection: 'column',
                      gap: 2,
                      fontSize: T.xs,
                      color: 'var(--ln-text-muted)',
                    }}
                  >
                    进程
                    <select
                      aria-label="进程筛选"
                      value={process}
                      onChange={(event) => setProcess(event.target.value)}
                      style={{
                        background: 'var(--ln-surface-1)',
                        color: 'var(--ln-text)',
                        border: '1px solid var(--ln-border)',
                        borderRadius: 6,
                        padding: '3px 6px',
                        fontSize: T.sm,
                      }}
                    >
                      <option value="all">全部进程</option>
                      {processes.map((value) => (
                        <option key={value} value={value}>
                          {value}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label
                    style={{
                      display: 'flex',
                      flexDirection: 'column',
                      gap: 2,
                      fontSize: T.xs,
                      color: 'var(--ln-text-muted)',
                    }}
                  >
                    Agent
                    <select
                      aria-label="Agent 筛选"
                      value={agent}
                      onChange={(event) => setAgent(event.target.value)}
                      style={{
                        background: 'var(--ln-surface-1)',
                        color: 'var(--ln-text)',
                        border: '1px solid var(--ln-border)',
                        borderRadius: 6,
                        padding: '3px 6px',
                        fontSize: T.sm,
                      }}
                    >
                      <option value="all">全部 Agent</option>
                      {agents.map(([id, displayName]) => (
                        <option key={id} value={id}>
                          {displayName}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label
                    style={{
                      display: 'flex',
                      flexDirection: 'column',
                      gap: 2,
                      fontSize: T.xs,
                      color: 'var(--ln-text-muted)',
                      flex: '1 1 200px',
                      maxWidth: 320,
                    }}
                  >
                    文本
                    <input
                      type="search"
                      aria-label="文本筛选"
                      value={text}
                      onChange={(event) => setText(event.target.value)}
                      placeholder="模型 / 工具 / Agent / 响应 ID"
                      style={{
                        background: 'var(--ln-surface-1)',
                        color: 'var(--ln-text)',
                        border: '1px solid var(--ln-border)',
                        borderRadius: 6,
                        padding: '4px 7px',
                        fontSize: T.sm,
                      }}
                    />
                  </label>
                  {filterActive && (
                    <button
                      type="button"
                      onClick={() => {
                        setProtocol('all');
                        setProcess('all');
                        setAgent('all');
                        setText('');
                      }}
                      style={{
                        padding: '4px 9px',
                        borderRadius: 6,
                        border: '1px solid var(--ln-border)',
                        background: 'transparent',
                        color: 'var(--ln-text-muted)',
                        fontSize: T.sm,
                        cursor: 'pointer',
                      }}
                    >
                      清除筛选
                    </button>
                  )}
                </div>

                <UsageSummaryBlock snapshot={loaded} filters={filters} />
                <ObservationTable snapshot={loaded} filters={filters} />
              </>
            )}
          </div>
        ) : (
          <StateBlock
            testId="calls-loading"
            title="正在读取"
            body="正在等待该 run 的调用观测结果…"
          />
        )}
      </SectionPanel>
    </div>
  );
}
