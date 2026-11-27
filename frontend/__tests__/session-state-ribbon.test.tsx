// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import { SessionStateRibbon } from '@/components/sessions/session-state-ribbon';
import type { StatesResponse } from '@/lib/telemetry/schema';

afterEach(() => cleanup());

const states = {
  schema: 'mtagentlens.states/v1',
  run_id: 'run-1',
  session_id: 's-1',
  data: [],
  summary: [
    { state: 'llm', intervals: 2, duration_ns: 30_000_000, open: 0 },
    { state: 'tool', intervals: 1, duration_ns: 10_000_000, open: 0 },
    { state: 'memory_read', intervals: 1, duration_ns: 5_000_000, open: 0 },
  ],
  diagnostics: {},
} as unknown as StatesResponse;

describe('SessionStateRibbon', () => {
  it('renders state segments and an accessible summary', async () => {
    render(
      <SessionStateRibbon run="run-1" sessionId="s-1" loader={async () => states} />,
    );
    const ribbon = await screen.findByTestId('state-ribbon');
    expect(ribbon).toHaveAttribute('data-state', 'ready');
    expect(screen.getByRole('group')).toHaveAccessibleName(/LLM 30 ms/);
    expect(ribbon.textContent).toContain('LLM');
    expect(ribbon.textContent).toContain('工具');
    expect(ribbon.textContent).toContain('记忆读');
  });

  it('emits the clicked state and toggles it off again', async () => {
    const onSelectState = vi.fn();
    render(
      <SessionStateRibbon
        run="run-1"
        sessionId="s-1"
        loader={async () => states}
        onSelectState={onSelectState}
      />,
    );
    const button = await screen.findByRole('button', { name: /LLM/ });
    button.click();
    expect(onSelectState).toHaveBeenLastCalledWith('llm');
    cleanup();
    render(
      <SessionStateRibbon
        run="run-1"
        sessionId="s-1"
        loader={async () => states}
        selectedState="llm"
        onSelectState={onSelectState}
      />,
    );
    const selected = await screen.findByRole('button', { name: /LLM/ });
    expect(selected).toHaveAttribute('aria-pressed', 'true');
    selected.click();
    expect(onSelectState).toHaveBeenLastCalledWith(null);
  });

  it('shows an explicit unavailable state instead of inventing intervals', async () => {
    render(
      <SessionStateRibbon
        run="run-1"
        sessionId="s-1"
        loader={async () => {
          throw new Error('boom');
        }}
      />,
    );
    await waitFor(() => {
      expect(screen.getByTestId('state-ribbon')).toHaveAttribute('data-state', 'error');
    });
    expect(screen.getByTestId('state-ribbon').textContent).toContain('boom');
  });
});
