// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { AlertMemoryContext } from '@/components/command-center/alert-memory-context';

afterEach(() => cleanup());

const response = {
  data: [
    {
      agent_id: 'agent-1',
      target_digest: 'c'.repeat(64),
      writes: 2,
      reads: 1,
      last_write_ns: 123,
    },
  ],
};

describe('AlertMemoryContext', () => {
  it('renders digest-only memory targets before the alert', async () => {
    render(
      <AlertMemoryContext
        runId="run-1"
        alertId="alert-1"
        loader={async () => response}
      />,
    );
    const row = await screen.findByTestId('alert-memory-row');
    expect(row.textContent).toContain('agent-1');
    expect(row.textContent).toContain('cccccccccccc');
    expect(row.textContent).toContain('2W/1R');
    expect(row.textContent).toContain('123 ns');
  });

  it('renders nothing without a run id', () => {
    render(
      <AlertMemoryContext runId={null} alertId="alert-1" loader={async () => response} />,
    );
    expect(screen.queryByTestId('alert-memory-context')).toBeNull();
  });
});
