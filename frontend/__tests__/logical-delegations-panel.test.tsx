// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { LogicalDelegationsPanel } from '@/components/sessions/logical-delegations-panel';
import type { RunSummary } from '@/lib/api';

afterEach(() => cleanup());

const summary = {
  run_id: 'run-1',
  logical_delegations: [
    {
      intent_id: 'i1',
      tool: 'Agent',
      conversation_id: 'conv-1',
      timestamp_ns: 7,
      following_tools: ['Write', 'Bash'],
    },
  ],
} as unknown as RunSummary;

describe('LogicalDelegationsPanel', () => {
  it('renders advisory delegation candidates', async () => {
    render(<LogicalDelegationsPanel run="run-1" loader={async () => summary} />);
    const row = await screen.findByTestId('logical-delegation-row');
    expect(row.textContent).toContain('Agent');
    expect(row.textContent).toContain('conv-1');
    expect(row.textContent).toContain('Write → Bash');
  });

  it('renders nothing when there are no candidates', async () => {
    render(
      <LogicalDelegationsPanel
        run="run-1"
        loader={async () => ({ run_id: 'run-1' } as unknown as RunSummary)}
      />,
    );
    await Promise.resolve();
    expect(screen.queryByTestId('logical-delegations')).toBeNull();
  });
});
