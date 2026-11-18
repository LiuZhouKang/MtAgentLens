'use client';

import { useId } from 'react';
import type { RunIndexEntry } from '@/lib/telemetry/schema';
import { CROSS_RUN, composableRuns, runLabel, runStatusLabel, unavailableRuns } from './session-workspace';

/**
 * Run scope selector. `all` = cross-run workspace; explicit runs keep the
 * per-run deck. Archived runs without an events artifact stay selectable but
 * are labelled `no events` (the deck then shows an explicit empty state rather
 * than composing a fake zero).
 */
export function RunSelector({
  runs,
  value,
  crossRun,
  source,
  onChange,
}: {
  runs: RunIndexEntry[];
  value: string;
  crossRun: boolean;
  source: 'run' | 'index' | 'composed';
  onChange: (run: string) => void;
}) {
  const id = useId();
  const usable = composableRuns(runs);
  const unavailable = unavailableRuns(runs).filter(
    (run) => !usable.some((entry) => entry.run_id === run.run_id),
  );
  return (
    <div className="deck-run-select">
      <label htmlFor={id} className="deck-run-select-label">
        scope
      </label>
      <select
        id={id}
        className="deck-select deck-run-select-input"
        value={crossRun ? CROSS_RUN : value}
        onChange={(event) => {
          const next = event.target.value;
          onChange(next === CROSS_RUN ? '' : next);
        }}
      >
        <option value={CROSS_RUN}>ALL RUNS · {usable.length}</option>
        {usable.map((run) => (
          <option key={run.run_id} value={run.run_id}>
            {runLabel(run)} · {runStatusLabel(run)}
            {run.run_id === 'live' ? '' : ` · ${run.artifact_availability.events ? 'events' : 'no events'}`}
          </option>
        ))}
        {unavailable.map((run) => (
          <option key={run.run_id} value={run.run_id}>
            {runLabel(run)} · {runStatusLabel(run)} · no events artifact
          </option>
        ))}
      </select>
      <span className="deck-run-source" data-source={source} title={
        source === 'index'
          ? '跨 run 会话来自 GET /api/sessions 索引'
          : source === 'composed'
            ? 'GET /api/sessions 尚未提供：由 /api/runs + 每 run /sessions 组合'
            : '单一 run 模式'
      }>
        {source === 'index' ? 'INDEX' : source === 'composed' ? 'COMPOSED' : 'RUN'}
      </span>
    </div>
  );
}
