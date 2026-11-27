// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import { MemoryLedger } from '@/components/sessions/session-memory-ledger';
import type { MemoryResponse } from '@/lib/telemetry/schema';

afterEach(() => cleanup());

const response = {
  schema: 'mtagentlens.memory/v1',
  run_id: 'run-1',
  session_id: 's-1',
  data: [
    {
      target_digest: 'a'.repeat(64),
      reads: 2,
      writes: 1,
      first_ns: 1_000_000_000,
      last_ns: 1_005_000_000,
      span_ids: ['span-1', 'span-2', 'span-3'],
    },
  ],
  diagnostics: {},
} as unknown as MemoryResponse;

describe('MemoryLedger', () => {
  it('renders digest prefixes and read/write counts without paths', async () => {
    render(<MemoryLedger run="run-1" sessionId="s-1" loader={async () => response} />);
    const row = await screen.findByTestId('memory-row');
    expect(row.textContent).toContain('aaaaaaaaaaaa');
    expect(row.textContent).toContain('2');
    expect(row.textContent).toContain('1');
    expect(row.textContent).toContain('5.0 ms');
    expect(row.textContent).toContain('3');
  });

  it('expands a target to show digest and span backlinks', async () => {
    render(<MemoryLedger run="run-1" sessionId="s-1" loader={async () => response} />);
    const row = await screen.findByTestId('memory-row');
    row.querySelector('button')?.click();
    const detail = await screen.findByTestId('memory-detail');
    expect(detail.textContent).toContain('a'.repeat(64));
    expect(detail.textContent).toContain('span-1');
  });

  it('shows an explicit unavailable state on failure', async () => {
    render(
      <MemoryLedger
        run="run-1"
        sessionId="s-1"
        loader={async () => {
          throw new Error('memory boom');
        }}
      />,
    );
    await waitFor(() => {
      expect(screen.getByTestId('memory-ledger').textContent).toContain('memory boom');
    });
  });
});
