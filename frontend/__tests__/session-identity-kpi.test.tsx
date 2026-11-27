// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { KpiStrip } from '@/components/sessions/session-identity';
import type { SessionSummary } from '@/lib/telemetry/schema';

afterEach(() => cleanup());

const session = {
  session_id: 's-1',
  run_id: 'run-1',
  derivation: 'agent_root',
  profile: 'S0',
  agent: null,
  started_at_ns: 1,
  ended_at_ns: 2,
  status: 'observed',
  requests: 1,
  input_tokens: 10,
  output_tokens: 5,
  cache_read_tokens: null,
  cache_write_tokens: null,
  model: null,
  tool_calls: 0,
  errors: 0,
  processes: 0,
  files: 0,
  network: 0,
  root_pid: null,
  root_start_ns: null,
  wall_ms: 1,
  llm_ms: null,
  tool_sum_ms: null,
  ttft_avg_ms: null,
  ttft_requests: null,
  pairing: null,
  spans: null,
  memory_reads: 2,
  memory_writes: 1,
  memory_targets: 3,
  reasoning_chars: 42,
  reasoning_requests: 2,
  reasoning_tokens: 7,
  cost_micros: null,
  cost_currency: null,
  cost_kind: null,
  cost_price_version: null,
} as SessionSummary;

describe('KpiStrip memory/reasoning', () => {
  it('shows memory read/write counts and reasoning chars when witnessed', () => {
    render(<KpiStrip session={session} stats={null} requests={1} />);
    const kpi = screen.getByTestId('overview-memory');
    expect(kpi.textContent).toContain('2R/1W');
    expect(kpi.textContent).toContain('3 targets');
    expect(kpi.textContent).toContain('42');
    expect(kpi.textContent).toContain('21/req');
    expect(kpi.textContent).toContain('6.0 chars/token');
  });
});
