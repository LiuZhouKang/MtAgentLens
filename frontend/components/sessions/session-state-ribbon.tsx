'use client';

import { useEffect, useMemo, useState } from 'react';
import {
  fetchStates,
  formatDurationMs,
  type StateInterval,
  type StatesResponse,
} from '@/lib/telemetry/schema';

const STATE_LABELS: Record<string, string> = {
  agent: 'Agent',
  llm: 'LLM',
  tool: '工具',
  memory_read: '记忆读',
  memory_write: '记忆写',
  memory: '记忆',
  process: '进程',
  effect: '效果',
  unknown: '未知',
};

const STATE_COLORS: Record<string, string> = {
  agent: '#a1a1aa',
  llm: '#8b9cff',
  tool: '#d4a24a',
  memory_read: '#67b7a4',
  memory_write: '#4f9d8a',
  memory: '#67b7a4',
  process: '#71717a',
  effect: '#52525b',
  unknown: '#3f3f46',
};

export function SessionStateRibbon({
  run,
  sessionId,
  loader = fetchStates,
  selectedState = null,
  onSelectState,
}: {
  run: string;
  sessionId: string;
  loader?: (run: string, sessionId: string, signal?: AbortSignal) => Promise<StatesResponse>;
  selectedState?: string | null;
  onSelectState?: (state: string | null) => void;
}) {
  const [states, setStates] = useState<StatesResponse | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    setStates(null);
    setError(null);
    loader(run, sessionId, controller.signal)
      .then((response) => {
        if (!controller.signal.aborted) setStates(response);
      })
      .catch((cause: unknown) => {
        if (controller.signal.aborted) return;
        setError(cause instanceof Error ? cause.message : 'states unavailable');
      });
    return () => controller.abort();
  }, [loader, run, sessionId]);

  const segments = useMemo(() => {
    if (!states) return [];
    const total = states.summary.reduce((sum, row) => sum + row.duration_ns, 0);
    return states.summary
      .filter((row) => row.duration_ns > 0)
      .map((row) => ({
        ...row,
        width: total > 0 ? Math.max(0.5, (row.duration_ns / total) * 100) : 0,
      }));
  }, [states]);

  if (error) {
    return (
      <div className="deck-state-ribbon" data-testid="state-ribbon" data-state="error">
        <span className="deck-state-ribbon-label">STATE</span>
        <span className="deck-state-ribbon-note">状态视图不可用：{error}</span>
      </div>
    );
  }
  if (!states) {
    return (
      <div className="deck-state-ribbon" data-testid="state-ribbon" data-state="loading">
        <span className="deck-state-ribbon-label">STATE</span>
        <span className="deck-state-ribbon-note">加载状态区间…</span>
      </div>
    );
  }
  if (segments.length === 0) {
    return (
      <div className="deck-state-ribbon" data-testid="state-ribbon" data-state="empty">
        <span className="deck-state-ribbon-label">STATE</span>
        <span className="deck-state-ribbon-note">没有可聚合的状态区间</span>
      </div>
    );
  }

  return (
    <div className="deck-state-ribbon" data-testid="state-ribbon" data-state="ready">
      <span className="deck-state-ribbon-label">STATE</span>
      {states.dominant_state ? (
        <span className="deck-state-ribbon-note" data-testid="state-dominant">
          DOMINANT {STATE_LABELS[states.dominant_state] ?? states.dominant_state}
        </span>
      ) : null}
      <div
        className="deck-state-ribbon-bar"
        role="group"
        aria-label={`状态区间：${segments
          .map((row) => `${STATE_LABELS[row.state] ?? row.state} ${formatDurationMs(row.duration_ns / 1_000_000)}`)
          .join('，')}`}
      >
        {segments.map((row) => {
          const label = STATE_LABELS[row.state] ?? row.state;
          const selected = selectedState === row.state;
          return (
            <button
              key={row.state}
              type="button"
              className="deck-state-ribbon-seg"
              data-state={row.state}
              data-selected={selected}
              aria-pressed={selected}
              aria-label={`${label} ${formatDurationMs(row.duration_ns / 1_000_000)}`}
              style={{ width: `${row.width}%`, background: STATE_COLORS[row.state] ?? '#3f3f46' }}
              title={`${label} · ${row.intervals} 段 · ${formatDurationMs(row.duration_ns / 1_000_000)}`}
              onClick={() => onSelectState?.(selected ? null : row.state)}
            />
          );
        })}
      </div>
      <div className="deck-state-ribbon-legend">
        {segments.map((row) => (
          <span key={row.state} className="deck-state-ribbon-legend-item">
            <i style={{ background: STATE_COLORS[row.state] ?? '#3f3f46' }} />
            {STATE_LABELS[row.state] ?? row.state} {formatDurationMs(row.duration_ns / 1_000_000)}
          </span>
        ))}
      </div>
    </div>
  );
}

export type { StateInterval };
