'use client';

import { useEffect, useState } from 'react';
import { fetchAlertMemory, type AlertMemoryTarget } from '@/lib/api';

export function AlertMemoryContext({
  runId,
  alertId,
  loader = fetchAlertMemory,
}: {
  runId: string | null;
  alertId: string;
  loader?: (run: string, alertId: string) => Promise<{ data: AlertMemoryTarget[] }>;
}) {
  const [targets, setTargets] = useState<AlertMemoryTarget[] | null>(null);

  useEffect(() => {
    if (!runId) return;
    let cancelled = false;
    setTargets(null);
    loader(runId, alertId)
      .then((response) => {
        if (!cancelled) setTargets(response.data);
      })
      .catch(() => {
        if (!cancelled) setTargets([]);
      });
    return () => {
      cancelled = true;
    };
  }, [alertId, loader, runId]);

  if (!targets || targets.length === 0) return null;

  return (
    <div data-testid="alert-memory-context" className="flex flex-col gap-2">
      <span className="text-[10px] font-medium tracking-[0.2em] text-white/40 uppercase">
        Memory before alert · digest only
      </span>
      <div className="flex flex-col gap-1">
        {targets.map((target) => (
          <div
            key={target.target_digest}
            data-testid="alert-memory-row"
            className="flex items-center justify-between gap-3 rounded-md bg-white/[0.03] px-3 py-2 text-xs text-white/60"
          >
            <code title={target.target_digest}>
              {target.agent_id ? `${target.agent_id} · ` : ''}
              {target.target_digest.slice(0, 12)}…
            </code>
            <span>
              {target.writes}W/{target.reads}R
            </span>
            <span className="text-white/35">
              {target.last_write_ns == null ? '—' : `${target.last_write_ns} ns`}
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}
