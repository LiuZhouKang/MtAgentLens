'use client';

import { useEffect, useState } from 'react';
import { fetchRunSummary, type RunSummary } from '@/lib/api';

type Delegation = NonNullable<RunSummary['logical_delegations']>[number];

export function LogicalDelegationsPanel({
  run,
  loader = fetchRunSummary,
}: {
  run: string;
  loader?: (run: string) => Promise<RunSummary>;
}) {
  const [rows, setRows] = useState<Delegation[] | null>(null);

  useEffect(() => {
    let cancelled = false;
    setRows(null);
    loader(run)
      .then((summary) => {
        if (!cancelled) setRows(summary.logical_delegations ?? []);
      })
      .catch(() => {
        if (!cancelled) setRows([]);
      });
    return () => {
      cancelled = true;
    };
  }, [loader, run]);

  if (!rows || rows.length === 0) return null;

  return (
    <section className="deck-sec" data-testid="logical-delegations">
      <header className="deck-sec-head">
        <span className="deck-sec-index">DEL</span>
        <h2 className="deck-sec-title">Delegation candidates · advisory</h2>
        <div className="deck-sec-meta">
          orchestration intents · not a verdict input
        </div>
      </header>
      <div className="deck-memory-table">
        <table>
          <thead>
            <tr>
              <th>tool</th>
              <th>conversation</th>
              <th>at (ns)</th>
              <th>following tools</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => (
              <tr key={row.intent_id} data-testid="logical-delegation-row">
                <td>{row.tool}</td>
                <td><code>{row.conversation_id ?? '—'}</code></td>
                <td>{row.timestamp_ns}</td>
                <td>
                  {row.following_tools?.length
                    ? row.following_tools.join(' → ')
                    : '—'}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}
