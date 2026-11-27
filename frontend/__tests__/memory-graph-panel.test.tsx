// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryGraphPanel } from '@/components/sessions/memory-graph-panel';
import type { MemoryGraphResponse } from '@/lib/telemetry/schema';

afterEach(() => cleanup());

const response = {
  schema: 'mtagentlens.memory-graph/v1',
  data: [
    {
      target_digest: 'b'.repeat(64),
      reads: 4,
      writes: 2,
      sessions: 3,
      first_ns: 1,
      last_ns: 2,
      session_keys: ['run:s1', 'run:s2', 'run:s3'],
      write_then_read: true,
      first_write_session: 'run:s1',
      first_read_session: 'run:s2',
      session_timeline: [
        { session_key: 'run:s1', reads: 1, writes: 2, first_ns: 1, last_ns: 2 },
      ],
    },
  ],
  diagnostics: { scanned: 2, warming: 0, truncated: false },
} as unknown as MemoryGraphResponse;

describe('MemoryGraphPanel', () => {
  it('loads only after expanding and renders digest counts', async () => {
    render(<MemoryGraphPanel loader={async () => response} />);
    expect(screen.queryByTestId('memory-graph-row')).toBeNull();
    fireEvent.click(screen.getByText('Memory graph · cross-session'));
    const row = await screen.findByTestId('memory-graph-row');
    expect(row.textContent).toContain('bbbbbbbbbbbb');
    expect(row.textContent).toContain('4');
    expect(row.textContent).toContain('2');
    expect(row.textContent).toContain('3');
  });

  it('passes sort/shared filters to the loader', async () => {
    const loader = vi.fn(async () => response);
    render(<MemoryGraphPanel loader={loader} />);
    fireEvent.click(screen.getByText('Memory graph · cross-session'));
    await screen.findByTestId('memory-graph-row');
    fireEvent.change(screen.getByLabelText('sort'), { target: { value: 'sessions' } });
    await waitFor(() => {
      expect(loader).toHaveBeenLastCalledWith(
        expect.objectContaining({ sort: 'sessions', minSessions: undefined, limit: 50 }),
        expect.anything(),
      );
    });
    fireEvent.click(screen.getByLabelText(/shared only/));
    await waitFor(() => {
      expect(loader).toHaveBeenLastCalledWith(
        expect.objectContaining({ minSessions: 2 }),
        expect.anything(),
      );
    });
  });

  it('expands a target to show digest and session keys', async () => {
    render(<MemoryGraphPanel loader={async () => response} />);
    fireEvent.click(screen.getByText('Memory graph · cross-session'));
    const row = await screen.findByTestId('memory-graph-row');
    row.querySelector('button')?.click();
    const detail = await screen.findByTestId('memory-graph-detail');
    expect(detail.textContent).toContain('b'.repeat(64));
    expect(detail.textContent).toContain('run:s1');
    expect(detail.textContent).toContain('1R/2W');
    expect(detail.textContent).toContain('write→read');
  });

  it('shows an explicit error state', async () => {
    render(
      <MemoryGraphPanel
        loader={async () => {
          throw new Error('graph boom');
        }}
      />,
    );
    fireEvent.click(screen.getByText('Memory graph · cross-session'));
    await waitFor(() => {
      expect(screen.getByTestId('memory-graph-panel').textContent).toContain('graph boom');
    });
  });
});
