'use client';

import { Fragment, useEffect, useState } from 'react';
import {
  fetchSessionMemory,
  formatInteger,
  type MemoryResponse,
  type MemoryTarget,
} from '@/lib/telemetry/schema';

export function MemoryLedger({
  run,
  sessionId,
  loader = fetchSessionMemory,
}: {
  run: string;
  sessionId: string;
  loader?: (run: string, sessionId: string, signal?: AbortSignal) => Promise<MemoryResponse>;
}) {
  const [data, setData] = useState<MemoryTarget[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    setData(null);
    setError(null);
    loader(run, sessionId, controller.signal)
      .then((response) => {
        if (!controller.signal.aborted) setData(response.data);
      })
      .catch((cause: unknown) => {
        if (controller.signal.aborted) return;
        setError(cause instanceof Error ? cause.message : 'memory unavailable');
      });
    return () => controller.abort();
  }, [loader, run, sessionId]);

  return (
    <section className="deck-sec" data-testid="memory-ledger">
      <header className="deck-sec-head">
        <span className="deck-sec-index">MEM</span>
        <h2 className="deck-sec-title">Memory · target digests</h2>
        <div className="deck-sec-meta">
          <span>GET /memory · paths never exported</span>
        </div>
      </header>
      {error ? (
        <p className="deck-note" role="status">
          memory 视图不可用：{error}
        </p>
      ) : data == null ? (
        <p className="deck-note">加载 memory targets…</p>
      ) : data.length === 0 ? (
        <p className="deck-note">本会话没有见证到 Agent memory 读写。</p>
      ) : (
        <div className="deck-memory-table">
          <table>
            <thead>
              <tr>
                <th>target digest</th>
                <th>reads</th>
                <th>writes</th>
                <th>window</th>
                <th>spans</th>
              </tr>
            </thead>
            <tbody>
              {data.map((target) => {
                const isOpen = expanded === target.target_digest;
                return (
                  <Fragment key={target.target_digest}>
                    <tr data-testid="memory-row">
                      <td title={target.target_digest}>
                        <button
                          type="button"
                          className="deck-memory-digest"
                          aria-expanded={isOpen}
                          onClick={() => setExpanded(isOpen ? null : target.target_digest)}
                        >
                          <code>{target.target_digest.slice(0, 12)}…</code>
                        </button>
                      </td>
                      <td>{formatInteger(target.reads)}</td>
                      <td>{formatInteger(target.writes)}</td>
                      <td>
                        {target.last_ns >= target.first_ns
                          ? `${((target.last_ns - target.first_ns) / 1_000_000).toFixed(1)} ms`
                          : '—'}
                      </td>
                      <td>{formatInteger(target.span_ids.length)}</td>
                    </tr>
                    {isOpen ? (
                      <tr data-testid="memory-detail">
                        <td colSpan={5}>
                          <div className="deck-memory-detail">
                            <div>
                              digest <code>{target.target_digest}</code>
                            </div>
                            <div>
                              first <code>{target.first_ns}</code> · last{' '}
                              <code>{target.last_ns}</code>
                            </div>
                            <div>
                              spans {target.span_ids.length}:{' '}
                              <code>{target.span_ids.join(', ')}</code>
                            </div>
                          </div>
                        </td>
                      </tr>
                    ) : null}
                  </Fragment>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      <p className="deck-note">
        目标只以 sha256 标识；同一 digest 表示同一记忆文件，路径与内容不进入 API。
      </p>
    </section>
  );
}
