'use client';

import {
  formatAgent,
  formatCostCoverage,
  formatCostEstimate,
  formatAgentBasis,
  formatClockNs,
  formatDerivation,
  formatDurationMs,
  formatInteger,
  formatPairing,
  formatSessionStatus,
  formatTokens,
  pairingTone,
  sessionIdShort,
  sessionWallValue,
  type SessionStats,
  type SessionSummary,
} from '@/lib/telemetry/schema';
import { Chip, StatusDot, toneForStatus } from './session-primitives';

function agentInitial(name: string): string {
  const latin = name.replace(/[^A-Za-z0-9]/g, '');
  if (latin.length > 0) return latin.slice(0, 2).toUpperCase();
  return name.slice(0, 1);
}

export function SessionIdentity({
  session,
  stats,
  pairing,
  spanCount,
}: {
  session: SessionSummary;
  stats: SessionStats | null;
  pairing: string | null;
  spanCount: number | null;
}) {
  const wall = sessionWallValue(session, stats);
  const live = session.status === 'running' || session.status === 'active';
  const pairingState = pairing ?? session.pairing ?? null;

  return (
    <section className="deck-identity" data-testid="session-identity">
      <div className="deck-avatar" aria-hidden="true">
        <span>{agentInitial(formatAgent(session.agent))}</span>
      </div>

      <div className="deck-identity-main">
        <div className="deck-identity-title">
          <h2 className="deck-identity-name">{formatAgent(session.agent)}</h2>
          <Chip tone={toneForStatus(session.status)}>
            <StatusDot tone={toneForStatus(session.status)} pulse={live} />
            {formatSessionStatus(session.status)}
          </Chip>
          <Chip tone="muted" plain>
            {session.profile}
          </Chip>
          <Chip tone="muted" plain>
            {formatDerivation(session.derivation)}
          </Chip>
          <Chip tone={pairingTone(pairingState)} plain>
            pairing · {formatPairing(pairingState)}
          </Chip>
        </div>
        <div className="deck-identity-meta">
          <span className="deck-identity-model">{session.model ?? '模型未知'}</span>
          <span className="deck-meta-sep" aria-hidden="true">
            /
          </span>
          <span title="session root pid">
            root pid <b>{formatInteger(session.root_pid)}</b>
          </span>
          <span className="deck-meta-sep" aria-hidden="true">
            /
          </span>
          <span title="session 墙钟">
            wall <b>{formatDurationMs(wall)}</b>
          </span>
          <span className="deck-meta-sep" aria-hidden="true">
            /
          </span>
          <span>
            spans <b>{formatInteger(spanCount ?? session.spans)}</b>
          </span>
          <span className="deck-meta-sep" aria-hidden="true">
            /
          </span>
          <span title={session.agent ? `本地推断依据：${session.agent.basis}` : undefined}>
            basis <b>{session.agent ? formatAgentBasis(session.agent.basis) : '—'}</b>
          </span>
        </div>
      </div>

      <dl className="deck-identity-facts">
        <div>
          <dt>start</dt>
          <dd>{formatClockNs(session.started_at_ns)}</dd>
        </div>
        <div>
          <dt>end</dt>
          <dd>{formatClockNs(session.ended_at_ns)}</dd>
        </div>
        <div>
          <dt>session</dt>
          <dd title={session.session_id}>{sessionIdShort(session.session_id)}</dd>
        </div>
      </dl>
    </section>
  );
}

export function KpiStrip({
  session,
  stats,
  requests,
}: {
  session: SessionSummary;
  stats: SessionStats | null;
  requests: number;
}) {
  const wall = sessionWallValue(session, stats);
  const llm = stats?.llm_ms ?? session.llm_ms ?? null;
  const ttft =
    stats?.ttft_sum_ms != null && (stats.ttft_requests ?? 0) > 0
      ? stats.ttft_sum_ms / (stats.ttft_requests as number)
      : (session.ttft_avg_ms ?? null);
  const ttftRequests = stats?.ttft_requests ?? session.ttft_requests ?? null;
  const paired = stats?.paired_requests ?? null;
  const promptTotal = stats?.prompt_total_tokens ?? null;
  const totalTokens =
    (stats?.input_tokens ?? session.input_tokens ?? null) != null ||
    (stats?.output_tokens ?? session.output_tokens ?? null) != null
      ? (stats?.input_tokens ?? session.input_tokens ?? 0) +
        (stats?.output_tokens ?? session.output_tokens ?? 0)
      : null;
  const memoryReads = session.memory_reads ?? 0;
  const memoryWrites = session.memory_writes ?? 0;
  const memoryTargets = session.memory_targets ?? 0;
  const reasoningChars = session.reasoning_chars ?? 0;
  const reasoningRequests = session.reasoning_requests ?? 0;
  const reasoningTokens = session.reasoning_tokens ?? 0;
  const hasMemoryOrReasoning = memoryReads + memoryWrites > 0 || reasoningChars > 0;

  return (
    <section className="deck-kpis" aria-label="会话关键指标">
      <div className="deck-kpi">
        <span className="deck-kpi-label">REQUESTS</span>
        <span className="deck-kpi-value" data-testid="overview-requests">
          {formatInteger(session.requests)}
        </span>
        <span className="deck-kpi-foot">
          tools <b>{formatInteger(session.tool_calls)}</b> · errors{' '}
          <b data-tone={session.errors > 0 ? 'danger' : undefined}>
            {formatInteger(session.errors)}
          </b>
        </span>
      </div>
      <div className="deck-kpi">
        <span className="deck-kpi-label">TOKENS</span>
        <span className="deck-kpi-value" data-testid="overview-tokens">
          {formatTokens(totalTokens)}
        </span>
        <span className="deck-kpi-foot">
          in <b data-testid="overview-input">{formatTokens(session.input_tokens)}</b> · out{' '}
          <b data-testid="overview-output">{formatTokens(session.output_tokens)}</b>
        </span>
      </div>
      <div className="deck-kpi">
        <span className="deck-kpi-label">WALL</span>
        <span className="deck-kpi-value">{formatDurationMs(wall)}</span>
        <span className="deck-kpi-foot">
          <span data-testid="overview-wall-source">
            {stats?.wall_ms != null ? 'wall_ms' : 'bounds'}
          </span>
        </span>
      </div>
      <div className="deck-kpi">
        <span className="deck-kpi-label">LLM TIME</span>
        <span className="deck-kpi-value" data-tone={llm == null ? 'dim' : undefined}>
          {formatDurationMs(llm)}
        </span>
        <span className="deck-kpi-foot">
          paired <b>{formatInteger(paired)}</b> / {formatInteger(requests)} req
        </span>
      </div>
      <div className="deck-kpi">
        <span className="deck-kpi-label">TTFT AVG</span>
        <span className="deck-kpi-value" data-tone={ttft == null ? 'dim' : undefined}>
          {formatDurationMs(ttft)}
        </span>
        <span className="deck-kpi-foot">
          n <b>{formatInteger(ttftRequests)}</b> · content tokens
        </span>
      </div>
      <div className="deck-kpi">
        <span className="deck-kpi-label">LIST PRICE EST.</span>
        <span
          className="deck-kpi-value"
          data-tone={(stats?.cost_micros ?? session.cost_micros) == null ? 'dim' : undefined}
          data-testid="overview-cost"
          title="list-price estimate（来自版本化 price book，不是账单）"
        >
          {formatCostEstimate(stats ?? session).replace(/ est\.$/, '')}
        </span>
        <span className="deck-kpi-foot">
          {stats
            ? `${formatCostCoverage(stats.cost_priced_requests, stats.requests)} · not billed`
            : 'est · not billed'}
        </span>
      </div>
      <div className="deck-kpi">
        <span className="deck-kpi-label">PROMPT TOTAL</span>
        <span className="deck-kpi-value" data-tone={promptTotal == null ? 'dim' : undefined}>
          {formatTokens(promptTotal)}
        </span>
        <span className="deck-kpi-foot">provider reported</span>
      </div>
      {hasMemoryOrReasoning ? (
        <div className="deck-kpi" data-testid="overview-memory">
          <span className="deck-kpi-label">MEMORY</span>
          <span className="deck-kpi-value">
            {formatInteger(memoryReads)}R/{formatInteger(memoryWrites)}W
          </span>
          <span className="deck-kpi-foot">
            {formatInteger(memoryTargets)} targets · reasoning{' '}
            <b>{formatInteger(reasoningChars)}</b> chars
            {reasoningRequests > 0
              ? ` · ${formatInteger(Math.round(reasoningChars / reasoningRequests))}/req`
              : ''}
            {reasoningTokens > 0
              ? ` · ${(reasoningChars / reasoningTokens).toFixed(1)} chars/token`
              : ''}
          </span>
        </div>
      ) : null}
    </section>
  );
}
