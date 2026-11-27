'use client';

import { Fragment, useEffect, useState } from 'react';
import {
  fetchMemoryGraph,
  formatInteger,
  type MemoryGraphResponse,
} from '@/lib/telemetry/schema';

export function MemoryGraphPanel({
  loader = fetchMemoryGraph,
}: {
  loader?: typeof fetchMemoryGraph;
}) {
  const [open, setOpen] = useState(false);
  const [data, setData] = useState<MemoryGraphResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [sort, setSort] = useState<'writes' | 'sessions' | 'recent'>('writes');
  const [sharedOnly, setSharedOnly] = useState(false);
  const [limit, setLimit] = useState(50);
  const [expanded, setExpanded] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    const controller = new AbortController();
    setData(null);
    setError(null);
    loader(
      { sort, minSessions: sharedOnly ? 2 : undefined, limit },
      controller.signal,
    )
      .then((response) => {
        if (!controller.signal.aborted) setData(response);
      })
      .catch((cause: unknown) => {
        if (controller.signal.aborted) return;
        setError(cause instanceof Error ? cause.message : 'memory graph unavailable');
      });
    return () => controller.abort();
  }, [limit, loader, open, sharedOnly, sort]);

  return (
    <section className="deck-sec" data-testid="memory-graph-panel">
      <details
        open={open}
        onToggle={(event) => setOpen(event.currentTarget.open)}
      >
        <summary className="deck-sec-head">
          <span className="deck-sec-index">MEM</span>
          <h2 className="deck-sec-title">Memory graph · cross-session</h2>
          <span className="deck-sec-meta">
            GET /api/memory · digest only · top 500
          </span>
        </summary>
        <div className="deck-memory-filters" role="group" aria-label="memory graph filters">
          <label>
            sort
            <select
              value={sort}
              onChange={(event) => setSort(event.target.value as typeof sort)}
            >
              <option value="writes">writes</option>
              <option value="sessions">sessions</option>
              <option value="recent">recent</option>
            </select>
          </label>
          <label>
            <input
              type="checkbox"
              checked={sharedOnly}
              onChange={(event) => setSharedOnly(event.target.checked)}
            />
            shared only (&ge;2 sessions)
          </label>
          <label>
            limit
            <select
              value={limit}
              onChange={(event) => setLimit(Number(event.target.value))}
            >
              <option value={20}>20</option>
              <option value={50}>50</option>
              <option value={100}>100</option>
              <option value={500}>500</option>
            </select>
          </label>
        </div>
        {error ? (
          <p className="deck-note" role="status">
            memory graph 不可用：{error}
          </p>
        ) : data == null ? (
          <p className="deck-note">加载跨会话 memory targets…</p>
        ) : data.data.length === 0 ? (
          <p className="deck-note">当前没有见证到 Agent memory 目标。</p>
        ) : (
          <div className="deck-memory-table">
            <table>
              <thead>
                <tr>
                  <th>target digest</th>
                  <th>reads</th>
                  <th>writes</th>
                  <th>sessions</th>
                </tr>
              </thead>
              <tbody>
                {data.data.slice(0, 8).map((target) => {
                  const isOpen = expanded === target.target_digest;
                  return (
                    <Fragment key={target.target_digest}>
                      <tr data-testid="memory-graph-row">
                        <td title={target.target_digest}>
                          <button
                            type="button"
                            className="deck-memory-digest"
                            aria-expanded={isOpen}
                            onClick={() =>
                              setExpanded(isOpen ? null : target.target_digest)
                            }
                          >
                            <code>{target.target_digest.slice(0, 12)}…</code>
                          </button>
                        </td>
                        <td>{formatInteger(target.reads)}</td>
                        <td>{formatInteger(target.writes)}</td>
                        <td>{formatInteger(target.sessions)}</td>
                      </tr>
                      {isOpen ? (
                        <tr data-testid="memory-graph-detail">
                          <td colSpan={4}>
                            <div className="deck-memory-detail">
                              <div>
                                digest <code>{target.target_digest}</code>
                              </div>
                              <div>
                                first <code>{target.first_ns}</code> · last{' '}
                                <code>{target.last_ns}</code>
                              </div>
                              <div>
                                sessions <code>{target.session_keys.join(', ')}</code>
                              </div>
                              {target.write_then_read ? (
                                <div data-testid="memory-write-read">
                                  write→read{' '}
                                  <code>
                                    {target.first_write_session} → {target.first_read_session}
                                  </code>
                                </div>
                              ) : null}
                              {target.session_timeline?.length ? (
                                <div>
                                  order{' '}
                                  {target.session_timeline.map((entry) => (
                                    <code key={entry.session_key}>
                                      {entry.session_key} {entry.reads}R/{entry.writes}W{' '}
                                    </code>
                                  ))}
                                </div>
                              ) : null}
                            </div>
                          </td>
                        </tr>
                      ) : null}
                    </Fragment>
                  );
                })}
              </tbody>
            </table>
            <p className="deck-note">
              scanned {formatInteger(data.diagnostics.scanned)} runs · warming{' '}
              {formatInteger(data.diagnostics.warming)} · truncated{' '}
              {data.diagnostics.truncated ? 'true' : 'false'}
            </p>
          </div>
        )}
      </details>
    </section>
  );
}
