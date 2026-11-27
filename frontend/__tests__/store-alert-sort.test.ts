import { beforeEach, describe, expect, it, vi } from 'vitest';

// The store module loads data on import; block the network.
const getAlerts = vi.fn().mockResolvedValue([]);
vi.mock('@/lib/api', () => ({
  api: {
    getRuns: vi.fn().mockResolvedValue([]),
    getActiveRun: vi.fn().mockResolvedValue(null),
    getRunDb: vi.fn().mockRejectedValue(new Error('no db')),
    getGraph: vi.fn().mockResolvedValue({ nodes: [], edges: [] }),
    getAlerts: (...args: unknown[]) => getAlerts(...args),
  },
}));

type StoreModule = typeof import('@/lib/store');

describe('AppStore 告警排序（ADR-0079/0080）', () => {
  let useAppStore: StoreModule['useAppStore'];

  beforeEach(async () => {
    vi.clearAllMocks();
    vi.resetModules();
    ({ useAppStore } = await import('@/lib/store'));
    useAppStore.setState({ activeRunId: null, alerts: [] });
  });

  it('默认排序是 time', () => {
    expect(useAppStore.getState().alertSort).toBe('time');
  });

  it('切换到证据序会重新加载并传递 sort=weight', async () => {
    await useAppStore.getState().setActiveRunId('run-1');
    getAlerts.mockClear();

    await useAppStore.getState().setAlertSort('weight');

    expect(useAppStore.getState().alertSort).toBe('weight');
    expect(getAlerts).toHaveBeenCalledWith('run-1', 'weight');
  });

  it('无活动 run 时切换排序只记录状态，不发请求', async () => {
    getAlerts.mockClear();
    await useAppStore.getState().setAlertSort('weight');
    expect(useAppStore.getState().alertSort).toBe('weight');
    expect(getAlerts).not.toHaveBeenCalled();
  });
});
