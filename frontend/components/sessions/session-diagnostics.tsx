'use client';

import Link from 'next/link';
import type {
  Diagnostics,
  SessionStats,
  SessionSummary,
  SessionView,
  StatusSnapshot,
} from '@/lib/telemetry/schema';
import { formatClockNs, formatInteger, formatPairing, pairingTone } from '@/lib/telemetry/schema';
import { Chip, DefinitionRow } from './session-primitives';

function countOrDash(value: number | null | undefined): string {
  return value == null ? '—' : formatInteger(value);
}

function TlsLedger({ status }: { status: StatusSnapshot | null }) {
  if (!status) {
    return <p className="deck-list-empty">等待 /api/status…</p>;
  }
  return (
    <dl className="deck-facts deck-facts--stack" aria-label="TLS 策略">
      {status.capture.tls.map((entry) => (
        <DefinitionRow
          key={entry.id}
          label={entry.id}
          value={entry.status}
          tone={entry.status === 'verified' || entry.status === 'available' ? 'success' : 'warning'}
        />
      ))}
      <DefinitionRow label="stdio" value={status.capture.stdio.status} />
    </dl>
  );
}

export function SessionDiagnostics({
  status,
  session,
  stats,
  diagnostics,
  onViewChange,
}: {
  status: StatusSnapshot | null;
  session: SessionSummary;
  stats: SessionStats | null;
  diagnostics: Diagnostics | null;
  onViewChange: (view: SessionView) => void;
}) {
  const pairing = diagnostics?.pairing ?? stats?.derivation ?? session.pairing ?? null;
  const unknownFields = diagnostics?.unknown_fields ?? [];
  const pairingCountsKnown =
    diagnostics != null &&
    (diagnostics.requests_total != null ||
      diagnostics.requests_paired != null ||
      diagnostics.requests_unpaired != null ||
      diagnostics.requests_ambiguous != null);
  const toolsCountsKnown =
    diagnostics != null &&
    (diagnostics.tools_proposed != null ||
      diagnostics.tools_dispatched != null ||
      diagnostics.tools_paired != null);

  return (
    <aside
      className="deck-rail-right"
      aria-label="Session Diagnostics"
      data-testid="session-diagnostics"
      tabIndex={0}
    >
      <section className="deck-block">
        <header className="deck-block-head">
          <h2 className="deck-block-title">Pairing &amp; integrity</h2>
          <Chip tone={pairingTone(pairing as string | null)} plain>
            {formatPairing(pairing as string | null)}
          </Chip>
        </header>

        <div className="deck-meter" data-known={pairingCountsKnown ? 'true' : undefined}>
          {pairingCountsKnown ? (
            <>
              <div className="deck-meter-row">
                <span>requests</span>
                <b>{countOrDash(diagnostics?.requests_total)}</b>
              </div>
              <div className="deck-meter-bar">
                <span
                  className="deck-meter-seg"
                  data-tone="success"
                  style={{
                    width: `${
                      diagnostics?.requests_total && diagnostics.requests_total > 0
                        ? ((diagnostics.requests_paired ?? 0) / diagnostics.requests_total) * 100
                        : 0
                    }%`,
                  }}
                />
                <span
                  className="deck-meter-seg"
                  data-tone="danger"
                  style={{
                    width: `${
                      diagnostics?.requests_total && diagnostics.requests_total > 0
                        ? ((diagnostics.requests_ambiguous ?? 0) / diagnostics.requests_total) * 100
                        : 0
                    }%`,
                  }}
                />
              </div>
              <div className="deck-meter-legend">
                <span data-tone="success">paired {countOrDash(diagnostics?.requests_paired)}</span>
                <span data-tone="danger">
                  ambiguous {countOrDash(diagnostics?.requests_ambiguous)}
                </span>
                <span>unpaired {countOrDash(diagnostics?.requests_unpaired)}</span>
              </div>
            </>
          ) : (
            <p className="deck-list-empty">
              投影尚未提供配对计数（<code>pairing={pairing ?? '—'}</code>）；不以 0 代替未知。
            </p>
          )}
        </div>

        <dl className="deck-facts deck-facts--stack" aria-label="配对与完整性">
          <DefinitionRow label="derivation" value={stats ? stats.derivation : '—'} />
          <DefinitionRow label="source" value={diagnostics?.source ?? '—'} />
          <DefinitionRow
            label="synthetic ids"
            value={diagnostics ? String(diagnostics.synthetic_ids) : '—'}
          />
          <DefinitionRow
            label="truncated"
            value={diagnostics ? String(diagnostics.truncated) : '—'}
            tone={diagnostics?.truncated ? 'warning' : undefined}
          />
          <DefinitionRow
            label="drops / errs"
            value={`${countOrDash(diagnostics?.drops)} / ${countOrDash(diagnostics?.line_errors)}`}
            tone={
              diagnostics && (diagnostics.drops > 0 || diagnostics.line_errors > 0)
                ? 'warning'
                : undefined
            }
          />
          <DefinitionRow
            label="unknown fields"
            value={diagnostics ? formatInteger(unknownFields.length) : '—'}
            tone={unknownFields.length > 0 ? 'warning' : undefined}
          />
          <DefinitionRow label="open spans" value={countOrDash(diagnostics?.open_spans)} />
          <DefinitionRow
            label="unattributed"
            value={countOrDash(diagnostics?.unattributed_effects)}
          />
          <DefinitionRow label="ttft n" value={countOrDash(diagnostics?.ttft_requests)} />
          <DefinitionRow
            label="window"
            value={
              diagnostics
                ? `${formatClockNs(diagnostics.window_start_ns)}→${formatClockNs(diagnostics.window_end_ns)}`
                : '—'
            }
          />
        </dl>
        {unknownFields.length > 0 ? (
          <p className="deck-state-detail">{unknownFields.join(', ')}</p>
        ) : null}
      </section>

      <section className="deck-block">
        <header className="deck-block-head">
          <h2 className="deck-block-title">Tools</h2>
          <span className="deck-block-meta">{toolsCountsKnown ? 'witnessed' : '—'}</span>
        </header>
        {toolsCountsKnown ? (
          <dl className="deck-facts deck-facts--stack" aria-label="工具配对">
            <DefinitionRow label="proposed" value={countOrDash(diagnostics?.tools_proposed)} />
            <DefinitionRow label="dispatched" value={countOrDash(diagnostics?.tools_dispatched)} />
            <DefinitionRow label="paired" value={countOrDash(diagnostics?.tools_paired)} />
            <DefinitionRow label="provider tool_calls" value={formatInteger(session.tool_calls)} />
          </dl>
        ) : (
          <p className="deck-list-empty">
            tool 配对计数尚未投影；provider 提议 <b>{formatInteger(session.tool_calls)}</b>{' '}
            不冒充派发数。
          </p>
        )}
      </section>

      <section className="deck-block">
        <header className="deck-block-head">
          <h2 className="deck-block-title">Capture &amp; health</h2>
          <span className="deck-block-meta">{status ? status.runtime.health : '—'}</span>
        </header>
        <dl className="deck-facts deck-facts--stack" aria-label="采集健康">
          <DefinitionRow
            label="runtime"
            value={status?.runtime.health ?? '—'}
            tone={status && status.runtime.health !== 'ok' ? 'warning' : undefined}
          />
          <DefinitionRow
            label="events artifact"
            value={
              status ? (status.artifacts.events ? status.artifacts.source : 'unavailable') : '—'
            }
          />
          <DefinitionRow
            label="protocols"
            value={status ? status.capture.protocols.join(', ') || '—' : '—'}
          />
        </dl>
        <h3 className="deck-kv-title">TLS strategies</h3>
        <TlsLedger status={status} />
      </section>

      <div className="deck-jump">
        <p className="deck-block-title">Jump</p>
        <div className="deck-jump-grid">
          <button
            type="button"
            className="deck-btn"
            data-tone="accent"
            onClick={() => onViewChange('inspector')}
          >
            检查器
          </button>
          <button type="button" className="deck-btn" onClick={() => onViewChange('stats')}>
            统计
          </button>
          <button type="button" className="deck-btn" onClick={() => onViewChange('trace')}>
            Trace
          </button>
          <Link className="deck-btn" href="/traces">
            追踪工作台 →
          </Link>
        </div>
      </div>
    </aside>
  );
}
