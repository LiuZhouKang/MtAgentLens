'use client';

import {
  formatInteger,
  formatUtcDateNs,
  type RunIndexEntry,
  type SessionSummary,
  type StatusSnapshot,
} from '@/lib/telemetry/schema';
import { Chip, Kicker } from './session-primitives';
import { RunSelector } from './session-run-selector';
import type { WorkspaceSource } from './session-workspace';

const PROFILES = ['S0', 'S1', 'S2'] as const;

function clockFromMs(ms: number | null): string {
  if (ms == null) return '—';
  return `${new Date(ms).toISOString().slice(11, 19)} UTC`;
}

export function SessionsMasthead({
  run,
  crossRun,
  runs,
  workspaceSource,
  onRunChange,
  authRequired = false,
  status,
  sessionCount,
  session,
  error,
  isFetching,
  lastSyncMs,
  onRetry,
}: {
  run: string;
  crossRun: boolean;
  runs: RunIndexEntry[];
  workspaceSource: WorkspaceSource;
  onRunChange: (run: string) => void;
  authRequired?: boolean;
  status: StatusSnapshot | null;
  sessionCount: number;
  session: SessionSummary | null;
  error: Error | null;
  isFetching: boolean;
  lastSyncMs: number | null;
  onRetry: () => void;
}) {
  const health = status?.runtime.health ?? 'unknown';
  const stale = error != null && sessionCount > 0;
  const liveState = stale ? 'stale' : health;
  const tls = status?.capture.tls ?? [];
  const tlsVerified = tls.filter((entry) => entry.status === 'verified').length;
  const profile = session?.profile ?? null;

  const syncText = (() => {
    if (error && sessionCount === 0) return '连接失败 · 尚无可用 session 数据';
    if (error) return '刷新失败 · 保留最后一次成功数据';
    if (!status && sessionCount === 0) return '正在读取 run-scoped 会话…';
    if (isFetching) return '正在同步…';
    const scope = crossRun
      ? `cross-run · ${formatInteger(runs.length)} runs · ${formatInteger(sessionCount)} sessions`
      : `run-scoped · ${formatInteger(sessionCount)} sessions`;
    return lastSyncMs
      ? `${scope} · 同步 ${formatUtcDateNs(lastSyncMs * 1_000_000)} ${clockFromMs(lastSyncMs)}`
      : scope;
  })();

  return (
    <header className="deck-command" data-testid="sessions-masthead">
      <div className="deck-command-brand">
        <Kicker>MTAGENTLENS TELEMETRY · SESSION FLIGHT DECK</Kicker>
        <div className="deck-command-line">
          <h1 className="deck-title">会话工作台</h1>
          {authRequired ? (
            <span className="deck-auth-scope" title="API 返回 401/403：scope 与指标在取得令牌前未知">
              AUTH REQUIRED · scope unknown
            </span>
          ) : (
            <RunSelector
              runs={runs}
              value={run}
              crossRun={crossRun}
              source={workspaceSource}
              onChange={onRunChange}
            />
          )}
        </div>
      </div>

      <div className="deck-command-right">
        <div
          className="deck-live"
          data-state={liveState}
          data-testid="sessions-live"
          role="status"
          aria-live="polite"
          aria-atomic="true"
        >
          <span className="deck-live-dot" aria-hidden="true" />
          <span className="deck-live-label">
            {stale ? 'STALE' : liveState === 'ok' ? 'LIVE' : liveState.toUpperCase()}
          </span>
          <span className="deck-live-health">
            {health === 'ok' ? '采集健康' : health === 'unknown' ? '健康未知' : health}
          </span>
        </div>

        <p
          className="deck-sync"
          data-state={error ? 'stale' : 'ok'}
          data-testid="sessions-sync"
          role="status"
          aria-live="polite"
        >
          {syncText}
        </p>

        <div className="deck-profile-chips" role="group" aria-label="run 观测剖面">
          {PROFILES.map((entry) => (
            <span
              key={entry}
              className="deck-profile"
              data-active={profile === entry ? 'true' : undefined}
              title={
                profile === entry ? `当前 run 观测剖面 ${entry}` : `run 观测剖面 ${entry}（未激活）`
              }
            >
              {entry}
            </span>
          ))}
        </div>

        <div className="deck-command-chips">
          <Chip
            tone={status == null ? 'muted' : status.artifacts.events ? 'success' : 'warning'}
            plain
          >
            artifact · {status ? (status.artifacts.events ? status.artifacts.source : 'none') : '—'}
          </Chip>
          <Chip tone={tlsVerified > 0 ? 'success' : 'muted'} plain>
            TLS {status ? `${tlsVerified}/${tls.length}` : '—'}
          </Chip>
          <Chip tone="muted" plain>
            {status ? status.capture.protocols.join('·') || '协议 —' : '协议 —'}
          </Chip>
        </div>

        {error ? (
          <button type="button" className="deck-btn" data-tone="accent" onClick={onRetry}>
            重试同步
          </button>
        ) : null}
      </div>

      {stale ? (
        <div className="deck-banner" role="alert" data-testid="sessions-stale">
          <span>刷新失败，下方仍是最后一次成功数据，可能已过期。</span>
          <span className="deck-banner-detail">{error?.message}</span>
          <button type="button" className="deck-btn" onClick={onRetry}>
            立即重试
          </button>
        </div>
      ) : null}
    </header>
  );
}
