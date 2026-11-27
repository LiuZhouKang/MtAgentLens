// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';

const setAlertSort = vi.fn().mockResolvedValue(undefined);

vi.mock('@/lib/store', () => {
  const state = {
    activeRunId: 'run-1',
    alerts: [],
    graph: { nodes: [], edges: [] },
    evidence: [],
    intents: [],
    dbAssets: null,
    dataSource: null,
    alertSort: 'time',
    setAlertSort: (...args: unknown[]) => setAlertSort(...args),
    setPageReady: vi.fn(),
    focusAlert: vi.fn(),
  };
  const hook = (selector?: (s: typeof state) => unknown) =>
    selector ? selector(state) : state;
  hook.getState = () => state;
  hook.setState = (patch: Partial<typeof state>) => Object.assign(state, patch);
  return { useAppStore: hook };
});

vi.mock('next/navigation', () => ({
  useSearchParams: () => new URLSearchParams(),
  useRouter: () => ({ replace: vi.fn() }),
}));
vi.mock('@/lib/use-run-evidence', () => ({
  useRunEvidence: () => ({ evidenceItems: [], evidenceLoading: false, evidenceError: null }),
}));
vi.mock('@/lib/use-alert-models', () => ({ useAlertModels: () => [] }));

import { AlertSortToggle } from '@/components/investigation/alert-sort-toggle';

describe('AlertSortToggle（ADR-0081）', () => {
  beforeEach(() => setAlertSort.mockClear());
  afterEach(() => cleanup());

  it('默认选中「时间」', () => {
    render(<AlertSortToggle sort="time" onChange={setAlertSort} />);
    expect(screen.getByTestId('alert-sort-time').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('alert-sort-weight').getAttribute('aria-pressed')).toBe('false');
  });

  it('点击「证据」触发切换', () => {
    render(<AlertSortToggle sort="time" onChange={setAlertSort} />);
    fireEvent.click(screen.getByTestId('alert-sort-weight'));
    expect(setAlertSort).toHaveBeenCalledWith('weight');
  });

  it('已选中时再次点击不重复触发', () => {
    render(<AlertSortToggle sort="weight" onChange={setAlertSort} />);
    fireEvent.click(screen.getByTestId('alert-sort-weight'));
    expect(setAlertSort).not.toHaveBeenCalled();
  });
});
