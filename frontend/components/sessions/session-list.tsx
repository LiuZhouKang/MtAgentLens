'use client';

import { useEffect, useMemo, useRef } from 'react';
import type { KeyboardEvent } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import {
  formatAgent,
  formatCompactInteger,
  formatInteger,
  formatSessionStatus,
} from '@/lib/telemetry/schema';
import { StatusDot, toneForStatus } from './session-primitives';
import {
  SESSION_SORTS,
  SESSION_SORT_LABELS,
  workspaceErrors,
  workspaceProfile,
  workspaceTokens,
  type SessionSort,
  type WorkspaceSession,
  type WorkspaceSource,
} from './session-workspace';

const VIRTUALIZE_ABOVE = 120;
const ROW_ESTIMATE_PX = 92;

function TokenBar({ item, maxTokens }: { item: WorkspaceSession; maxTokens: number }) {
  const input = item.input_tokens;
  const output = item.output_tokens;
  const total = workspaceTokens(item);
  if (total == null) {
    return <span className="deck-tokenbar deck-tokenbar--unknown" aria-hidden="true" />;
  }
  const inputShare = maxTokens > 0 ? ((input ?? 0) / maxTokens) * 100 : 0;
  const outputShare = maxTokens > 0 ? ((output ?? 0) / maxTokens) * 100 : 0;
  return (
    <span
      className="deck-tokenbar"
      aria-hidden="true"
      title={`input ${formatInteger(input)} · output ${formatInteger(output)}`}
    >
      <span className="deck-tokenbar-seg" data-seg="input" style={{ width: `${inputShare}%` }} />
      <span className="deck-tokenbar-seg" data-seg="output" style={{ width: `${outputShare}%` }} />
    </span>
  );
}

function SessionRow({
  item,
  index,
  selected,
  tabIndex,
  crossRun,
  maxTokens,
  onSelect,
  onKeyNav,
  total,
  rowRef,
}: {
  item: WorkspaceSession;
  index: number;
  selected: boolean;
  tabIndex: number;
  crossRun: boolean;
  maxTokens: number;
  total: number;
  onSelect: () => void;
  onKeyNav: (event: KeyboardEvent<HTMLButtonElement>, index: number) => void;
  rowRef: (node: HTMLButtonElement | null) => void;
}) {
  const tone = toneForStatus(item.status);
  const errors = workspaceErrors(item);
  const profile = workspaceProfile(item);
  return (
    <button
      ref={rowRef}
      type="button"
      data-session-item="true"
      className={`deck-session${selected ? ' is-selected' : ''}`}
      aria-current={selected ? 'true' : undefined}
      tabIndex={tabIndex}
      title={`${item.run_id} / ${item.session_id}`}
      data-testid={`session-item-${index}`}
      onKeyDown={(event) => onKeyNav(event, index)}
      onClick={onSelect}
    >
      <span className="deck-session-top">
        <span className="deck-session-rank">{String(index + 1).padStart(2, '0')}</span>
        <span className="deck-session-agent">{formatAgent(item.agent)}</span>
        <span className="deck-session-state" data-tone={tone}>
          <StatusDot tone={tone} />
          {formatSessionStatus(item.status)}
        </span>
      </span>
      <span className="deck-session-model">
        {item.model ?? '模型未知'}
        {profile ? ` · ${profile}` : ''}
      </span>
      {crossRun ? (
        <span className="deck-session-run" title={item.run_id}>
          {item.run_id === 'live' ? 'live' : item.run_id}
        </span>
      ) : null}
      <span className="deck-session-metrics">
        <span className="deck-session-metric">
          <em>REQ</em> {formatInteger(item.requests)}
        </span>
        <span className="deck-session-metric">
          <em>TOK</em> {formatCompactInteger(workspaceTokens(item))}
        </span>
        <span
          className="deck-session-metric"
          data-tone={errors != null && errors > 0 ? 'danger' : undefined}
        >
          <em>ERR</em> {formatInteger(errors)}
        </span>
        {item.reasoning_chars > 0 ? (
          <span className="deck-session-metric" title="witnessed reasoning bytes">
            <em>RSN</em> {formatCompactInteger(item.reasoning_chars)}
          </span>
        ) : null}
        {item.memory_reads + item.memory_writes > 0 ? (
          <span
            className="deck-session-metric"
            title="Agent memory span 计数（路径不导出）"
          >
            <em>MEM</em> {item.memory_reads}R/{item.memory_writes}W
          </span>
        ) : null}
      </span>
      <TokenBar item={item} maxTokens={maxTokens} />
      <span className="deck-sr-only">第 {index + 1} 个，共 {total} 个会话</span>
    </button>
  );
}

export function SessionList({
  sessions,
  selectedId,
  onSelect,
  loading,
  crossRun,
  source,
  query,
  sort,
  onQueryChange,
  onSortChange,
  unavailableCount,
  hasMore,
  loadingMore,
  onLoadMore,
  warming = false,
}: {
  sessions: WorkspaceSession[];
  selectedId: string | null;
  onSelect: (sessionId: string) => void;
  loading: boolean;
  crossRun: boolean;
  source: WorkspaceSource;
  query: string;
  sort: SessionSort;
  onQueryChange: (query: string) => void;
  onSortChange: (sort: SessionSort) => void;
  unavailableCount: number;
  hasMore: boolean;
  loadingMore: boolean;
  onLoadMore: () => void;
  warming?: boolean;
}) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const rowRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const maxTokens = useMemo(
    () => sessions.reduce((max, item) => Math.max(max, workspaceTokens(item) ?? 0), 0),
    [sessions],
  );
  const totals = useMemo(() => {
    const total = { requests: 0, tokens: 0, errors: 0, known: false, errorsKnown: false };
    for (const item of sessions) {
      total.requests += item.requests;
      const errors = workspaceErrors(item);
      if (errors != null) {
        total.errors += errors;
        total.errorsKnown = true;
      }
      const tokens = workspaceTokens(item);
      if (tokens != null) {
        total.tokens += tokens;
        total.known = true;
      }
    }
    return total;
  }, [sessions]);

  const virtualize = sessions.length > VIRTUALIZE_ABOVE;
  // eslint-disable-next-line react-hooks/incompatible-library -- @tanstack/react-virtual is a stable external store
  const virtualizer = useVirtualizer({
    count: sessions.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_ESTIMATE_PX,
    overscan: 6,
    enabled: virtualize,
  });

  // Keep the selection visible when the URL selects a session outside the
  // current scroll window (cross-run workspaces can be long).
  useEffect(() => {
    if (!selectedId) return;
    const index = sessions.findIndex((item) => item.session_id === selectedId);
    if (index < 0) return;
    if (virtualize) {
      virtualizer.scrollToIndex(index, { align: 'auto' });
    } else if (typeof rowRefs.current[index]?.scrollIntoView === 'function') {
      rowRefs.current[index]?.scrollIntoView({ block: 'nearest' });
    }
  }, [selectedId, sessions, virtualize, virtualizer]);

  const move = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    let next = index;
    if (event.key === 'ArrowDown') next = Math.min(index + 1, sessions.length - 1);
    else if (event.key === 'ArrowUp') next = Math.max(index - 1, 0);
    else if (event.key === 'Home') next = 0;
    else if (event.key === 'End') next = sessions.length - 1;
    else return;
    event.preventDefault();
    if (virtualize) virtualizer.scrollToIndex(next, { align: 'auto' });
    const session = sessions[next];
    if (session) onSelect(session.session_id);
    requestAnimationFrame(() => {
      rowRefs.current[next]?.focus();
    });
  };

  const renderRow = (item: WorkspaceSession, index: number) => (
    <SessionRow
      key={`${item.run_id}:${item.session_id}`}
      item={item}
      index={index}
      total={sessions.length}
      selected={item.session_id === selectedId}
      tabIndex={item.session_id === selectedId || (selectedId == null && index === 0) ? 0 : -1}
      crossRun={crossRun}
      maxTokens={maxTokens}
      onSelect={() => onSelect(item.session_id)}
      onKeyNav={move}
      rowRef={(node) => {
        rowRefs.current[index] = node;
      }}
    />
  );

  return (
    <nav className="deck-rail" aria-label="会话列表" data-testid="session-list">
      <header className="deck-rail-head">
        <span className="deck-sec-index">01</span>
        <h2 className="deck-rail-title">Sessions</h2>
        <span
          className="deck-rail-source"
          data-source={source}
          title={
            source === 'index'
              ? '会话来自跨 run 索引 GET /api/sessions（有界 keyset；省略字段显示 —）'
              : source === 'composed'
                ? 'GET /api/sessions 不可用，已由 /api/runs + 每 run /sessions 组合'
                : '单一 run 投影'
          }
        >
          {source === 'index' ? 'INDEX' : source === 'composed' ? 'COMPOSED' : 'RUN'}
        </span>
        {warming ? (
          <span className="deck-warming" title="冷 run 仍在预热：索引暂不包含其行，稍后自动重试">
            WARMING
          </span>
        ) : null}
        <span className="deck-rail-count">{formatInteger(sessions.length)}</span>
      </header>

      <div className="deck-rail-controls">
        <input
          type="search"
          className="deck-input deck-rail-search"
          aria-label="搜索会话（agent / model / session id）"
          placeholder="search agent · model · session id"
          value={query}
          onChange={(event) => onQueryChange(event.target.value)}
        />
        <div className="deck-sort-row" role="group" aria-label="会话排序">
          {SESSION_SORTS.map((entry) => (
            <button
              key={entry}
              type="button"
              className="deck-sort"
              aria-pressed={sort === entry}
              onClick={() => onSortChange(entry)}
            >
              {SESSION_SORT_LABELS[entry]}
            </button>
          ))}
        </div>
      </div>

      <div
        className="deck-rail-scroll"
        ref={scrollRef}
        role="list"
        tabIndex={0}
        aria-label="按当前排序的会话"
      >
        {sessions.length === 0 ? (
          <p className="deck-rail-empty" data-testid="session-list-empty">
            {loading
              ? '正在读取 session…'
              : query
                ? `没有匹配 “${query}” 的会话。`
                : crossRun
                  ? '当前 run 集合没有可展示的会话。'
                  : '此 run 未产生可识别的 agent root 会话。'}
          </p>
        ) : virtualize ? (
          <div style={{ height: virtualizer.getTotalSize(), position: 'relative' }}>
            {virtualizer.getVirtualItems().map((item) => (
              <div
                key={item.key}
                role="listitem"
                data-index={item.index}
                ref={virtualizer.measureElement}
                style={{
                  position: 'absolute',
                  top: 0,
                  left: 0,
                  width: '100%',
                  transform: `translateY(${item.start}px)`,
                }}
              >
                {renderRow(sessions[item.index], item.index)}
              </div>
            ))}
          </div>
        ) : (
          sessions.map((item, index) => (
            <div role="listitem" key={`${item.run_id}:${item.session_id}`}>
              {renderRow(item, index)}
            </div>
          ))
        )}
      </div>

      <footer className="deck-rail-foot">
        <div className="deck-rail-totals">
          <span>
            REQ <b>{formatInteger(totals.requests)}</b>
          </span>
          <span>
            TOK <b>{totals.known ? formatCompactInteger(totals.tokens) : '—'}</b>
          </span>
          <span data-tone={totals.errors > 0 ? 'danger' : undefined}>
            ERR <b>{totals.errorsKnown ? formatInteger(totals.errors) : '—'}</b>
          </span>
        </div>
        {hasMore ? (
          <button
            type="button"
            className="deck-btn deck-rail-more"
            onClick={onLoadMore}
            disabled={loadingMore}
          >
            {loadingMore ? '加载中…' : '加载更多会话'}
          </button>
        ) : null}
        {unavailableCount > 0 ? (
          <p className="deck-rail-warn" role="status">
            {formatInteger(unavailableCount)} 个 run 不可读或无 events artifact，已从组合中排除。
          </p>
        ) : null}
        <p className="deck-rail-hint">
          <kbd>↑</kbd>
          <kbd>↓</kbd> 选会话 · <kbd>/</kbd> 搜索 · <kbd>esc</kbd> 关详情
        </p>
      </footer>
    </nav>
  );
}
