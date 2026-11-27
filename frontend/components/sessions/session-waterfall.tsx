'use client';

import { AnimatePresence, motion, useReducedMotion } from 'framer-motion';
import { useVirtualizer } from '@tanstack/react-virtual';
import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent, PointerEvent as ReactPointerEvent } from 'react';
import {
  formatDurationMs,
  formatInteger,
  formatSpanCode,
  SPAN_LANE_LABELS,
  type SessionSummary,
  type Span,
  type SpanLane,
  type TrajectoryRow,
} from '@/lib/telemetry/schema';
import { buildDeckTimeline, type DeckEntry, type DeckTimeline } from './session-deck-data';
import { LoadingRows, WorkbenchState } from './session-primitives';
import { SessionStateRibbon } from './session-state-ribbon';

const LANE_ORDER: SpanLane[] = [
  'agent',
  'request',
  'tool_proposed',
  'tool_dispatched',
  'process',
  'file',
  'memory',
  'network',
  'effect',
  'reasoning',
  'error',
  'unknown',
];

function laneLabel(lane: SpanLane): string {
  return SPAN_LANE_LABELS[lane];
}

function formatRelative(valueNs: number, baseNs: number): string {
  const ms = (valueNs - baseNs) / 1_000_000;
  if (Math.abs(ms) >= 1000) return `+${(ms / 1000).toFixed(2)}s`;
  return `+${ms.toFixed(1)}ms`;
}

/** One shared-axis overview strip: the hero's visual anchor above the lanes. */
function CoverageRail({ timeline }: { timeline: DeckTimeline }) {
  const range = Math.max(1, timeline.windowEndNs - timeline.windowStartNs);
  return (
    <div className="deck-coverage" aria-hidden="true">
      <span className="deck-coverage-label">ALL SPANS</span>
      <span className="deck-coverage-track">
        {timeline.entries.map((entry) => {
          const left = ((entry.startNs - timeline.windowStartNs) / range) * 100;
          const width =
            entry.endNs != null
              ? Math.max(0.25, ((entry.endNs - entry.startNs) / range) * 100)
              : 0.25;
          return (
            <span
              key={entry.id}
              className="deck-coverage-seg"
              data-lane={entry.lane}
              data-known={entry.durationMs != null ? 'true' : undefined}
              style={{ left: `${left}%`, width: `${width}%` }}
            />
          );
        })}
      </span>
    </div>
  );
}

type ZoomRange = { start: number; end: number };

const MIN_ZOOM_SPAN = 0.04;

function formatTickLabel(valueNs: number, baseNs: number): string {
  const ms = (valueNs - baseNs) / 1_000_000;
  if (ms === 0) return '0';
  if (Math.abs(ms) >= 1000) return `+${(ms / 1000).toFixed(2)}s`;
  return `+${ms.toFixed(0)}ms`;
}

/**
 * Interactive time ruler: drag to select a time window (time zoom), double
 * click resets. The same range drives the row track positions. Keyboard users
 * get explicit zoom buttons in the section header instead of a pointer drag.
 */
function Ruler({
  fullStartNs,
  fullEndNs,
  viewStartNs,
  viewEndNs,
  zoom,
  onZoom,
}: {
  fullStartNs: number;
  fullEndNs: number;
  viewStartNs: number;
  viewEndNs: number;
  zoom: ZoomRange | null;
  onZoom: (zoom: ZoomRange | null) => void;
}) {
  const trackRef = useRef<HTMLSpanElement>(null);
  const [anchor, setAnchor] = useState<number | null>(null);
  const [cursor, setCursor] = useState<number | null>(null);
  const span = Math.max(1, fullEndNs - fullStartNs);
  const viewSpan = Math.max(1, viewEndNs - viewStartNs);

  const ratioAt = (clientX: number): number => {
    const rect = trackRef.current?.getBoundingClientRect();
    if (!rect || rect.width === 0) return 0;
    return Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
  };

  const ticks = useMemo(
    () =>
      Array.from({ length: 5 }, (_, index) => {
        const ratio = index / 4;
        return { ratio, ns: viewStartNs + viewSpan * ratio };
      }),
    [viewStartNs, viewSpan],
  );

  const selection =
    anchor != null && cursor != null
      ? { start: Math.min(anchor, cursor), end: Math.max(anchor, cursor) }
      : null;

  const pointerDown = (event: ReactPointerEvent<HTMLSpanElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    const ratio = ratioAt(event.clientX);
    setAnchor(ratio);
    setCursor(ratio);
    event.currentTarget.setPointerCapture(event.pointerId);
  };
  const pointerMove = (event: ReactPointerEvent<HTMLSpanElement>) => {
    if (anchor == null) return;
    setCursor(ratioAt(event.clientX));
  };
  const pointerUp = (event: ReactPointerEvent<HTMLSpanElement>) => {
    if (anchor == null) return;
    const end = ratioAt(event.clientX);
    setAnchor(null);
    setCursor(null);
    const startRatio = Math.min(anchor, end);
    const endRatio = Math.max(anchor, end);
    if (endRatio - startRatio < MIN_ZOOM_SPAN) return;
    // Convert view-relative fractions back to full-timeline fractions.
    const viewStartFraction = (viewStartNs - fullStartNs) / span;
    const viewSpanFraction = viewSpan / span;
    onZoom({
      start: viewStartFraction + startRatio * viewSpanFraction,
      end: viewStartFraction + endRatio * viewSpanFraction,
    });
  };

  return (
    <span
      ref={trackRef}
      className="deck-ruler"
      role="group"
      aria-label="时间轴：拖动选择缩放窗口，双击重置"
      onPointerDown={pointerDown}
      onPointerMove={pointerMove}
      onPointerUp={pointerUp}
      onPointerCancel={() => {
        setAnchor(null);
        setCursor(null);
      }}
      onDoubleClick={() => onZoom(null)}
    >
      {ticks.map((tick, index) => (
        <span
          key={index}
          className="deck-ruler-tick"
          style={{ left: `${tick.ratio * 100}%` }}
        >
          <span className="deck-ruler-label">{formatTickLabel(tick.ns, fullStartNs)}</span>
        </span>
      ))}
      {zoom ? (
        <span
          className="deck-ruler-zoom"
          aria-hidden="true"
          style={{
            left: `${((viewStartNs - fullStartNs) / span) * 100}%`,
            width: `${(viewSpan / span) * 100}%`,
          }}
        />
      ) : null}
      {selection ? (
        <span
          className="deck-ruler-selection"
          aria-hidden="true"
          style={{
            left: `${Math.min(selection.start, selection.end) * 100}%`,
            width: `${Math.abs(selection.end - selection.start) * 100}%`,
          }}
        />
      ) : null}
    </span>
  );
}

function WaterfallRow({
  entry,
  timeline,
  selected,
  tabIndex,
  onSelect,
  onKeyNav,
  index,
  count,
  rowRef,
}: {
  entry: DeckEntry;
  timeline: DeckTimeline;
  selected: boolean;
  tabIndex: number;
  onSelect: () => void;
  onKeyNav: (event: KeyboardEvent<HTMLButtonElement>, index: number, count: number) => void;
  index: number;
  count: number;
  rowRef: (node: HTMLButtonElement | null) => void;
}) {
  const range = Math.max(1, timeline.windowEndNs - timeline.windowStartNs);
  const left = ((entry.startNs - timeline.windowStartNs) / range) * 100;
  const width =
    entry.durationMs != null && entry.endNs != null
      ? Math.max(0.35, ((entry.endNs - entry.startNs) / range) * 100)
      : 0;
  const unknown = entry.durationMs == null;

  return (
    <button
      ref={rowRef}
      type="button"
      className={`deck-wf-row${selected ? 'is-selected' : ''}`}
      aria-expanded={selected}
      tabIndex={tabIndex}
      data-lane={entry.lane}
      data-testid={`waterfall-row-${index}`}
      onKeyDown={(event) => onKeyNav(event, index, count)}
      onClick={onSelect}
    >
      <span className="deck-wf-label">
        <span
          className="deck-wf-indent"
          style={{ width: `${Math.min(entry.depth, 6) * 11}px` }}
          aria-hidden="true"
        />
        <span className="deck-lane-glyph" data-lane={entry.lane} aria-hidden="true" />
        <span className="deck-wf-text">
          <span className="deck-wf-title" title={entry.label}>
            {entry.label}
          </span>
          <span className="deck-wf-sub">
            <span className="deck-wf-lane">{laneLabel(entry.lane)}</span>
            {entry.detail ? <span className="deck-wf-detail">{entry.detail}</span> : null}
          </span>
        </span>
      </span>
      <span className="deck-wf-track">
        {unknown ? (
          <span
            className="deck-wf-marker"
            data-lane={entry.lane}
            data-open={entry.open ? 'true' : undefined}
            style={{ left: `${Math.min(99.6, Math.max(0, left))}%` }}
            title={entry.open ? 'open span · duration unknown (—)' : 'duration unknown (—)'}
          />
        ) : (
          <span
            className="deck-wf-bar"
            data-lane={entry.lane}
            style={{ left: `${left}%`, width: `${width}%` }}
          />
        )}
      </span>
      <span className="deck-wf-duration" data-unknown={unknown ? 'true' : undefined}>
        {formatDurationMs(entry.durationMs)}
      </span>
      <span className="deck-wf-status" data-tone={entry.status === 'ERROR' ? 'danger' : undefined}>
        {entry.status === 'OK'
          ? 'ok'
          : entry.status === 'ERROR'
            ? 'error'
            : entry.status === 'observed' || entry.status === 'completed'
              ? 'ok'
              : formatSpanCode(entry.status)}
      </span>
    </button>
  );
}

function SpanDetail({
  entry,
  timeline,
  onClose,
}: {
  entry: DeckEntry;
  timeline: DeckTimeline;
  onClose: () => void;
}) {
  const titleId = useId();
  const closeRef = useRef<HTMLButtonElement>(null);
  const reduce = useReducedMotion();

  useEffect(() => {
    closeRef.current?.focus();
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        onClose();
      }
    };
    document.addEventListener('keydown', onKeyDown);
    return () => document.removeEventListener('keydown', onKeyDown);
  }, [onClose]);

  return (
    <motion.div
      className="deck-wf-inspector"
      role="region"
      aria-labelledby={titleId}
      data-testid="waterfall-detail"
      initial={reduce ? false : { opacity: 0, y: -6 }}
      animate={{ opacity: 1, y: 0 }}
      exit={reduce ? undefined : { opacity: 0, y: -6 }}
      transition={{ duration: reduce ? 0 : 0.16, ease: 'easeOut' }}
    >
      <header className="deck-wf-inspector-head">
        <div>
          <p className="deck-wf-inspector-kicker">
            SPAN · {laneLabel(entry.lane)} · {entry.kindLabel.toUpperCase().replaceAll('_', ' ')}
          </p>
          <h3 className="deck-wf-inspector-title" id={titleId}>
            {entry.label}
          </h3>
        </div>
        <button
          ref={closeRef}
          type="button"
          className="deck-drawer-close"
          aria-label="关闭 span 详情"
          onClick={onClose}
        >
          ×
        </button>
      </header>

      <dl className="deck-facts deck-facts--2col">
        <div className="deck-fact">
          <dt>span_id</dt>
          <dd>{entry.spanId}</dd>
        </div>
        <div className="deck-fact">
          <dt>parent</dt>
          <dd>{entry.parentSpanId ?? '—'}</dd>
        </div>
        <div className="deck-fact">
          <dt>observation_id</dt>
          <dd>{entry.observationId ?? '—'}</dd>
        </div>
        <div className="deck-fact">
          <dt>duration</dt>
          <dd data-tone={entry.durationMs == null ? 'warning' : undefined}>
            {formatDurationMs(entry.durationMs)}
          </dd>
        </div>
        <div className="deck-fact">
          <dt>start</dt>
          <dd>{formatRelative(entry.startNs, timeline.windowStartNs)}</dd>
        </div>
        <div className="deck-fact">
          <dt>open</dt>
          <dd>{entry.open ? 'true' : 'false'}</dd>
        </div>
        <div className="deck-fact">
          <dt>provenance</dt>
          <dd>{entry.provenance ?? '—'}</dd>
        </div>
        <div className="deck-fact">
          <dt>pairing</dt>
          <dd>{entry.pairing ?? '—'}</dd>
        </div>
      </dl>

      {timeline.basis === 'trajectory' ? (
        <p className="deck-wf-note">
          spans 投影尚未由后端提供；当前层级来自 trajectory 行，不含后端见证的 parent 关系。
        </p>
      ) : null}

      <h4 className="deck-kv-title">ATTRIBUTES</h4>
      {entry.attributes.length === 0 ? (
        <p className="deck-list-empty">此 span 没有 attributes。</p>
      ) : (
        <dl className="deck-attrs">
          {entry.attributes.map((attribute) => (
            <div className="deck-attr" key={attribute.key}>
              <dt>{attribute.key}</dt>
              <dd>{attribute.value}</dd>
            </div>
          ))}
        </dl>
      )}

      {entry.events.length > 0 ? (
        <>
          <h4 className="deck-kv-title">EVENTS · {entry.events.length}</h4>
          <ol className="deck-events">
            {entry.events.map((event, index) => (
              <li key={`${event.name}-${index}`}>
                <span className="deck-event-name">{event.name}</span>
                <span className="deck-event-time">
                  {formatRelative(event.timeNs, timeline.windowStartNs)}
                </span>
                <span className="deck-event-attrs">
                  {event.attributes
                    .map((attribute) => `${attribute.key}=${attribute.value}`)
                    .join(' · ') || '—'}
                </span>
              </li>
            ))}
          </ol>
        </>
      ) : null}
    </motion.div>
  );
}

export function SessionWaterfall({
  session,
  spans,
  spansLoading,
  spansTruncated,
  spansHasMore = false,
  spansLoadingMore = false,
  onLoadMoreSpans,
  traceId,
  rows,
  rowsLoading,
  rowsError,
  onRetry,
}: {
  session: SessionSummary;
  spans: Span[] | null;
  spansLoading: boolean;
  spansTruncated: boolean | null;
  spansHasMore?: boolean;
  spansLoadingMore?: boolean;
  onLoadMoreSpans?: () => void;
  traceId: string | null;
  rows: TrajectoryRow[];
  rowsLoading: boolean;
  rowsError: Error | null;
  onRetry: () => void;
}) {
  const [stateFilter, setStateFilter] = useState<string | null>(null);
  const timeline = useMemo(
    () => buildDeckTimeline(session, spans, rows, traceId, stateFilter),
    [session, spans, rows, traceId, stateFilter],
  );
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [zoom, setZoom] = useState<ZoomRange | null>(null);
  const selected = timeline.entries.find((entry) => entry.id === selectedId) ?? null;
  const rowRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const rowsScrollRef = useRef<HTMLDivElement>(null);
  const loading = (spansLoading || rowsLoading) && timeline.entries.length === 0;

  const fullSpan = Math.max(1, timeline.windowEndNs - timeline.windowStartNs);
  const viewStartNs = timeline.windowStartNs + fullSpan * (zoom?.start ?? 0);
  const viewEndNs = timeline.windowStartNs + fullSpan * (zoom?.end ?? 1);
  const viewTimeline = useMemo<DeckTimeline>(
    () => ({ ...timeline, windowStartNs: viewStartNs, windowEndNs: viewEndNs }),
    [timeline, viewStartNs, viewEndNs],
  );

  const virtualize = timeline.entries.length > 200;
  // eslint-disable-next-line react-hooks/incompatible-library -- @tanstack/react-virtual is a stable external store
  const virtualizer = useVirtualizer({
    count: timeline.entries.length,
    getScrollElement: () => rowsScrollRef.current,
    estimateSize: () => 34,
    overscan: 10,
    enabled: virtualize,
  });

  const handleNav = useCallback(
    (event: KeyboardEvent<HTMLButtonElement>, index: number, count: number) => {
      let next = index;
      if (event.key === 'ArrowDown') next = Math.min(index + 1, count - 1);
      else if (event.key === 'ArrowUp') next = Math.max(index - 1, 0);
      else if (event.key === 'Home') next = 0;
      else if (event.key === 'End') next = count - 1;
      else return;
      event.preventDefault();
      rowRefs.current[next]?.focus();
    },
    [],
  );

  const laneCounts = useMemo(() => {
    const counts = new Map<SpanLane, number>();
    for (const entry of timeline.entries) {
      counts.set(entry.lane, (counts.get(entry.lane) ?? 0) + 1);
    }
    return counts;
  }, [timeline.entries]);

  const selectedTabIndex = selectedId
    ? timeline.entries.findIndex((entry) => entry.id === selectedId)
    : 0;

  return (
    <section className="deck-sec deck-hero" data-testid="session-waterfall">
      <header className="deck-sec-head deck-hero-head">
        <span className="deck-sec-index">04</span>
        <h2 className="deck-sec-title">Trace · Time-ordered spans</h2>
        <div className="deck-sec-meta">
          <span
            className="deck-basis"
            data-basis={timeline.basis}
            title={
              timeline.basis === 'spans'
                ? '层级来自 GET /spans 的后端见证 parent_span_id'
                : 'GET /spans 尚未提供；层级来自 trajectory 行，无配对见证'
            }
          >
            {timeline.basis === 'spans' ? 'SPAN PROJECTION' : 'TRAJECTORY DERIVED'}
          </span>
          {timeline.traceId ? (
            <span className="deck-trace-id" title={timeline.traceId}>
              trace {timeline.traceId.slice(0, 10)}…
            </span>
          ) : null}
          <span>
            {formatInteger(timeline.entries.length)} spans ·{' '}
            {formatDurationMs((timeline.windowEndNs - timeline.windowStartNs) / 1_000_000)}
          </span>
          {spansTruncated ? (
            <span
              className="deck-truncated"
              title="每 session spans 上限 5 000（ADR-0023）；投影保留祖先，显示被截断"
              data-testid="waterfall-truncated"
            >
              TRUNCATED · 5k cap
            </span>
          ) : null}
        </div>
      </header>

      <SessionStateRibbon
        run={session.run_id}
        sessionId={session.session_id}
        selectedState={stateFilter}
        onSelectState={setStateFilter}
      />

      <div className="deck-zoom-controls" role="group" aria-label="时间轴缩放">
        <button
          type="button"
          className="deck-btn"
          onClick={() => {
            const center = ((zoom?.start ?? 0) + (zoom?.end ?? 1)) / 2;
            const width = Math.max(MIN_ZOOM_SPAN, (zoom?.end ?? 1) - (zoom?.start ?? 0)) / 2;
            const start = Math.max(0, Math.min(1 - width, center - width / 2));
            setZoom({ start, end: Math.min(1, start + width) });
          }}
          aria-label="放大时间轴"
        >
          zoom +
        </button>
        <button
          type="button"
          className="deck-btn"
          onClick={() => setZoom(null)}
          disabled={zoom == null}
          aria-label="重置时间轴缩放"
        >
          reset
        </button>
        {spansHasMore && onLoadMoreSpans ? (
          <button
            type="button"
            className="deck-btn"
            data-testid="waterfall-load-more-spans"
            onClick={onLoadMoreSpans}
            disabled={spansLoadingMore}
          >
            {spansLoadingMore ? 'loading spans…' : 'load more spans'}
          </button>
        ) : null}
        {zoom ? (
          <span className="deck-zoom-label" data-testid="waterfall-zoom-label">
            窗口 {formatDurationMs((viewEndNs - viewStartNs) / 1_000_000)} /{' '}
            {formatDurationMs((timeline.windowEndNs - timeline.windowStartNs) / 1_000_000)}
          </span>
        ) : null}
      </div>

      <CoverageRail timeline={timeline} />

      <div className="deck-legend" role="list" aria-label="span 类型分布">
        {LANE_ORDER.filter((lane) => (laneCounts.get(lane) ?? 0) > 0).map((lane) => (
          <span className="deck-legend-item" role="listitem" key={lane}>
            <span className="deck-lane-glyph" data-lane={lane} aria-hidden="true" />
            {laneLabel(lane)}
            <b>{laneCounts.get(lane)}</b>
          </span>
        ))}
        <span className="deck-legend-hint">点击 span 查看 attributes / provenance</span>
      </div>

      {loading ? <LoadingRows label="正在读取 span 时间线…" lines={7} /> : null}

      {!loading && rowsError && timeline.entries.length === 0 ? (
        <WorkbenchState
          tone="danger"
          title="无法读取事件时间线"
          body="trajectory 与 spans 都不可用；本页不会回落样例数据，也不会把未知时延补成 0。"
          detail={rowsError.message}
          retry={onRetry}
          testId="waterfall-error"
        />
      ) : null}

      {!loading && !rowsError && timeline.entries.length === 0 ? (
        <WorkbenchState
          tone="muted"
          title="此会话没有 span 事实"
          body="投影已成功返回，但当前 session 窗口内没有 request / tool / effect 事件。"
          testId="waterfall-empty"
        />
      ) : null}

      {timeline.entries.length > 0 ? (
        <>
          <div className="deck-wf-scroll">
            <div className="deck-wf-head">
              <span>span / lane</span>
              <span className="deck-wf-ruler-cell">
                <Ruler
                  fullStartNs={timeline.windowStartNs}
                  fullEndNs={timeline.windowEndNs}
                  viewStartNs={viewStartNs}
                  viewEndNs={viewEndNs}
                  zoom={zoom}
                  onZoom={setZoom}
                />
              </span>
              <span className="deck-wf-head-duration">duration</span>
              <span className="deck-wf-head-status">status</span>
            </div>
            <div
              className="deck-wf-rows"
              ref={rowsScrollRef}
              tabIndex={0}
              aria-label="span 时间线（可滚动）"
              data-testid="waterfall-rows"
              data-virtualized={virtualize ? 'true' : undefined}
            >
              {virtualize ? (
                <div style={{ height: virtualizer.getTotalSize(), position: 'relative' }}>
                  {virtualizer.getVirtualItems().map((item) => {
                    const entry = timeline.entries[item.index];
                    return (
                      <div
                        key={item.key}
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
                        <WaterfallRow
                          entry={entry}
                          timeline={viewTimeline}
                          selected={entry.id === selectedId}
                          tabIndex={selectedId ? 0 : 0}
                          index={item.index}
                          count={timeline.entries.length}
                          rowRef={(node) => {
                            rowRefs.current[item.index] = node;
                          }}
                          onSelect={() => setSelectedId(entry.id === selectedId ? null : entry.id)}
                          onKeyNav={handleNav}
                        />
                      </div>
                    );
                  })}
                </div>
              ) : (
                timeline.entries.map((entry, index) => (
                  <WaterfallRow
                    key={entry.id}
                    entry={entry}
                    timeline={viewTimeline}
                    selected={entry.id === selectedId}
                    tabIndex={selectedTabIndex === index ? 0 : -1}
                    index={index}
                    count={timeline.entries.length}
                    rowRef={(node) => {
                      rowRefs.current[index] = node;
                    }}
                    onSelect={() => setSelectedId(entry.id === selectedId ? null : entry.id)}
                    onKeyNav={handleNav}
                  />
                ))
              )}
            </div>
          </div>

          <AnimatePresence initial={false}>
            {selected ? (
              <SpanDetail
                key={selected.id}
                entry={selected}
                timeline={timeline}
                onClose={() => setSelectedId(null)}
              />
            ) : null}
          </AnimatePresence>
        </>
      ) : null}
    </section>
  );
}

export { laneLabel };
