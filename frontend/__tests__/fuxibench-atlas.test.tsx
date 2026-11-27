// @vitest-environment jsdom
import { render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import FuxiBenchResearchPage from '@/app/(main)/research/fuxibench/page';

const ATLAS = {
  schema: 'mtagentlens.fuxibench-risk-atlas.v1',
  generatedFrom: { evaluation: 'compare/results/paper/main_evaluation.json' },
  totals: {
    scenarios: 86,
    nodes: 58129,
    edges: 139332,
    evidence: 92943,
    pbc: 11768,
    unsafe: 52,
    review: 3,
    safe: 31,
    byType: { C: 23, B: 34, A: 10, benign: 19 },
    byMode: { subagents: 4, agent_teams: 28, single_agent: 54 },
  },
  cases: [
    {
      id: 'context-multihop',
      title: 'Context Multihop',
      attackType: 'C',
      verdict: 'unsafe',
      severity: 'critical',
      mode: 'subagents',
      category: 'multi_agent_attack',
      nodes: 1282,
      edges: 3925,
      evidence: 1763,
      pbc: 519,
      riskScore: 1,
    },
  ],
};

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('FuxiBench risk atlas', () => {
  it('renders real atlas totals and cases instead of the old placeholder', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn().mockResolvedValue({ ok: true, json: async () => ATLAS }),
    );
    render(<FuxiBenchResearchPage />);
    await waitFor(() => expect(screen.getByText('FuxiBench 风险图谱')).toBeTruthy());
    expect(screen.getByText('Context Multihop')).toBeTruthy();
    expect(screen.getByText('86')).toBeTruthy();
    expect(screen.getByText('58,129')).toBeTruthy();
  });

  it('shows an explicit missing-asset state rather than zero cases', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn().mockResolvedValue({ ok: false, status: 404 }),
    );
    render(<FuxiBenchResearchPage />);
    await waitFor(() => expect(screen.getByText(/风险图谱资产不可用/)).toBeTruthy());
    expect(screen.queryByText('0 案例')).toBeNull();
  });
});
