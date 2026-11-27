// @vitest-environment jsdom
import { render, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { server } from '@/mocks/server';
import G4ResearchPage from '@/app/(main)/research/g4/page';
import { G4Explorer } from '@/components/research/g4-explorer';
import { useAppStore } from '@/lib/store';
import type { G4Loaders } from '@/components/research/g4-explorer';
import type {
  CersCertificate,
  CersResponse,
  CoverageCertificate,
} from '@/lib/investigation-research';
import {
  CERS_PREVIEW_UNSPECIFIED,
  aggregateCertificates,
  aggregateScan,
  formatCoverageRatio,
  readCersEnvelope,
  resolvedRoleCount,
  shortClaimKey,
} from '@/lib/research-g4';
import { TelemetryFetchError, type RunIndexEntry } from '@/lib/telemetry/schema';

const COVERAGE: CoverageCertificate = {
  gaps: [],
  nodes: 5,
  edges: 6,
  truncated: false,
  scope_reduced: false,
};

function certificate(
  claimKey: string,
  code: string,
  overrides: Partial<CersCertificate> = {},
): CersCertificate {
  return {
    schema: 'mtagentlens.cers/v1',
    claim_key: claimKey,
    anchor_node: `node:${claimKey}`,
    result: { code, role: null, detail: null },
    uniqueness: code === 'UNIQUE_WITHIN_CERTIFIED_SCOPE',
    roles: [
      {
        role: 'logical_requester',
        resolved: true,
        value: 's-4001-1700000000000000000',
        candidates: ['s-4001-1700000000000000000'],
        missing: [],
      },
      {
        role: 'tool_dispatcher',
        resolved: false,
        value: null,
        candidates: ['fact:os-1'],
        missing: ['dispatcher_witness'],
      },
    ],
    alternatives: [],
    competing: [],
    missing_evidence: ['authority_snapshot_missing'],
    coverage: COVERAGE,
    budget_state: code === 'BUDGET_EXHAUSTED' ? 'exhausted' : 'ok',
    usage: { nodes: 5, edges: 6, depth: 3, candidates: 2, assignments: 1, elapsed_ms: 4 },
    stages: ['CONTENT_INGRESS'],
    ...overrides,
  };
}

function cers(runId: string, certificates: CersCertificate[]): CersResponse {
  return {
    schema: 'mtagentlens.cers/v1',
    run_id: runId,
    data: {
      certificates,
      summary: { certificates: certificates.length },
      research_preview: 'g0_only',
      live_actionable: false,
      reason: null,
    },
  };
}

function unavailableCers(runId: string, reason = 'research_plane_not_persisted'): CersResponse {
  return {
    schema: 'mtagentlens.cers/v1',
    run_id: runId,
    data: {
      certificates: [],
      summary: {},
      research_preview: 'unavailable',
      live_actionable: false,
      reason,
    },
  };
}

function runEntry(runId: string): RunIndexEntry {
  return {
    run_id: runId,
    state: 'completed',
    run_status: 'completed',
    started_at_ns: 1,
    scenario_ids: [],
    artifact_availability: {
      events: true,
      database: true,
      alerts: true,
      correlation_evidence: true,
      evaluation: false,
    },
    final_verdict: null,
  };
}

describe('research-g4 aggregation', () => {
  it('counts outcomes, coverage and deduped gaps across runs', () => {
    const aggregate = aggregateCertificates([
      {
        run_id: 'run-a',
        cers: cers('run-a', [
          certificate('claim:a1', 'UNIQUE_WITHIN_CERTIFIED_SCOPE', {
            coverage: { ...COVERAGE, gaps: ['authority_snapshot_missing'] },
          }),
          certificate('claim:a2', 'ABSTAIN_AMBIGUOUS', {
            coverage: { ...COVERAGE, gaps: ['authority_snapshot_missing', 'scope_reduced'] },
          }),
        ]),
      },
      {
        run_id: 'run-b',
        cers: cers('run-b', [
          certificate('claim:b1', 'ABSTAIN_UNSUPPORTED', {
            coverage: { ...COVERAGE, gaps: ['authority_snapshot_missing'] },
          }),
          certificate('claim:b2', 'BUDGET_EXHAUSTED'),
        ]),
      },
    ]);

    expect(aggregate.scannedRuns).toBe(2);
    expect(aggregate.runsOk).toBe(2);
    expect(aggregate.runsWithCertificates).toBe(2);
    expect(aggregate.runsUnavailable).toBe(0);
    expect(aggregate.runsError).toBe(0);
    expect(aggregate.totalCertificates).toBe(4);
    expect(aggregate.outcomes).toEqual({
      unique: 1,
      abstainAmbiguous: 1,
      abstainUnsupported: 1,
      budgetExhausted: 1,
      other: 0,
      unsafe: 0,
    });
    // 1 UNIQUE of 4 certificates.
    expect(aggregate.coverageRatio).toBeCloseTo(0.25);
    expect(formatCoverageRatio(aggregate.coverageRatio)).toBe('25.0%');

    // Gaps deduped by code: count = certificates, runs = distinct runs.
    expect(aggregate.gaps).toEqual([
      { gap: 'authority_snapshot_missing', count: 3, runs: ['run-a', 'run-b'] },
      { gap: 'scope_reduced', count: 1, runs: ['run-a'] },
    ]);
    expect(aggregate.groups.map((group) => group.run_id)).toEqual(['run-a', 'run-b']);
    expect(aggregate.groups[0].gaps).toEqual(['authority_snapshot_missing', 'scope_reduced']);
  });

  it('keeps unavailable and failed runs out of the certificate counts', () => {
    const aggregate = aggregateScan([
      { run_id: 'run-a', status: 'ok', cers: cers('run-a', []), detail: null, wamUnsafe: null, finalVerdict: null },
      { run_id: 'run-b', status: 'ok', cers: unavailableCers('run-b'), detail: null, wamUnsafe: null, finalVerdict: null },
      { run_id: 'run-c', status: 'error', cers: null, detail: 'HTTP 500', wamUnsafe: null, finalVerdict: null },
      {
        run_id: 'run-d',
        status: 'ok',
        cers: cers('run-d', [certificate('claim:d1', 'UNIQUE_WITHIN_CERTIFIED_SCOPE')]),
        detail: null,
        wamUnsafe: null,
        finalVerdict: null,
      },
    ]);

    expect(aggregate.scannedRuns).toBe(4);
    expect(aggregate.runsOk).toBe(2);
    expect(aggregate.runsUnavailable).toBe(1);
    expect(aggregate.runsError).toBe(1);
    expect(aggregate.runsWithCertificates).toBe(1);
    expect(aggregate.totalCertificates).toBe(1);
    expect(aggregate.coverageRatio).toBe(1);
    expect(aggregate.groups.map((group) => group.run_id)).toEqual(['run-d']);
  });

  it('reports null coverage (never 0%) when there is no certificate', () => {
    const aggregate = aggregateScan([
      { run_id: 'run-a', status: 'ok', cers: cers('run-a', []), detail: null, wamUnsafe: null, finalVerdict: null },
    ]);
    expect(aggregate.totalCertificates).toBe(0);
    expect(aggregate.coverageRatio).toBeNull();
    expect(formatCoverageRatio(null)).toBe('—');
    expect(aggregate.gaps).toEqual([]);
  });

  it('derives role resolution and truncates long claim keys', () => {
    const cert = certificate('claim:x', 'ABSTAIN_AMBIGUOUS');
    expect(resolvedRoleCount(cert)).toBe(1);
    const long = 'claim:0123456789abcdef0123456789abcdef0123456789abcdef';
    const short = shortClaimKey(long, 24);
    expect(short.length).toBeLessThanOrEqual(24);
    expect(short).toContain('…');
    expect(shortClaimKey('claim:short')).toBe('claim:short');
  });
});

// The collector's success path (`serve_research_cers`) serves certificates and
// summary without `data.research_preview`; the field only appears under
// `diagnostics`. This is the real served shape, not the fixture shape above.
function servedEnvelope(runId: string, certificates: CersCertificate[]) {
  return {
    schema: 'mtagentlens.cers/v1',
    run_id: runId,
    data: { certificates, summary: { certificates: certificates.length } },
    diagnostics: { source: 'responsibility_db', research_preview: 'g0_only' },
  };
}

describe('random baseline aggregation', () => {
  it('computes the mean candidate hit probability across certificates', async () => {
    const runId = '20260101-000000-baseline';
    const twoCand = certificate('claim:c1', 'ABSTAIN_AMBIGUOUS', {
      roles: [
        {
          role: 'logical_requester',
          resolved: true,
          value: 'node:intent:a:proposal',
          candidates: ['node:intent:a:proposal', 'node:intent:b:proposal'],
          missing: [],
        },
        {
          role: 'first_observed_ingress',
          resolved: true,
          value: 'node:content:x',
          candidates: ['node:content:x'],
          missing: [],
        },
      ],
    });
    // hit probability = 1/2 * 1/1 = 0.5 for this certificate
    render(
      <G4Explorer
        loaders={loaders(
          async () => [runEntry(runId)],
          async () => cers(runId, [twoCand]),
        )}
      />,
    );
    await screen.findByTestId('g4-summary');
    expect(screen.getByTestId('g4-metric-baseline').textContent).toContain('0.5');
  });

  it('reports 1.0 when every role has a single candidate (singleton space)', async () => {
    const runId = '20260101-000000-singleton';
    render(
      <G4Explorer
        loaders={loaders(
          async () => [runEntry(runId)],
          async () => cers(runId, [certificate('claim:s1', 'UNIQUE_WITHIN_CERTIFIED_SCOPE')]),
        )}
      />,
    );
    await screen.findByTestId('g4-summary');
    expect(screen.getByTestId('g4-metric-baseline').textContent).toContain('1.0');
  });
});

describe('readCersEnvelope', () => {
  it('treats a collector success envelope (preview only in diagnostics) as readable', () => {
    const read = readCersEnvelope(
      servedEnvelope('run-a', [certificate('claim:a1', 'UNIQUE_WITHIN_CERTIFIED_SCOPE')]),
    );
    expect(read.status).toBe('ok');
    expect(read.preview).toBe('g0_only');
    expect(read.cers.data?.certificates).toHaveLength(1);
    expect(read.cers.data?.research_preview).toBe('g0_only');
  });

  it('keeps an unspecified preview explicit instead of defaulting to abstention', () => {
    const read = readCersEnvelope({
      schema: 'mtagentlens.cers/v1',
      run_id: 'run-b',
      data: { certificates: [], summary: {} },
    });
    expect(read.status).toBe('ok');
    expect(read.preview).toBeNull();
    expect(read.cers.data?.research_preview).toBe(CERS_PREVIEW_UNSPECIFIED);
    expect(
      aggregateScan([{ run_id: 'run-b', status: 'ok', cers: read.cers, detail: null, wamUnsafe: null, finalVerdict: null }]).runsOk,
    ).toBe(1);
  });

  it('reports the collector unavailable envelope as unavailable with its reason', () => {
    const read = readCersEnvelope({
      schema: 'mtagentlens.cers/v1',
      run_id: 'run-c',
      data: {
        coverage: { gaps: [], nodes: 0, edges: 0, truncated: false, scope_reduced: false },
        research_preview: 'unavailable',
        reason: 'research_plane_not_persisted',
        certificates: [],
        summary: null,
      },
      diagnostics: { source: 'none', research_preview: 'unavailable' },
    });
    expect(read.status).toBe('unavailable');
    expect(read.detail).toBe('research_plane_not_persisted');
  });

  it('rejects a wrong schema as a contract violation', () => {
    expect(() =>
      readCersEnvelope({ schema: 'mtagentlens.wam/v1', run_id: 'x', data: {} }),
    ).toThrow();
  });
});

function loaders(
  runs: () => Promise<RunIndexEntry[]>,
  loadCers: (run: string) => Promise<CersResponse>,
): G4Loaders {
  return { loadRuns: vi.fn(runs), loadCers: vi.fn(loadCers) };
}

describe('G4Explorer', () => {
  it('renders the empty state when /api/runs returns no run', async () => {
    render(
      <G4Explorer
        loaders={loaders(
          async () => [],
          async () => cers('unused', []),
        )}
      />,
    );
    const empty = await screen.findByTestId('g4-runs-empty');
    expect(empty.textContent).toContain('没有可用 run');
    expect(screen.queryByTestId('g4-summary')).toBeNull();
    expect(screen.queryByTestId('g4-certificate')).toBeNull();
  });

  it('counts UNAUTHORIZED_EFFECT certificates as unsafe (detection layer)', async () => {
    const runId = '20260101-000000-unsafe';
    render(
      <G4Explorer
        loaders={loaders(
          async () => [runEntry(runId)],
          async () =>
            cers(runId, [
              certificate('claim:unauth', 'ABSTAIN_UNSUPPORTED', {
                stages: [
                  'CONTENT_INGRESS',
                  'PROPOSED',
                  'DISPATCHED',
                  'OS_ACCEPTED',
                  'UNAUTHORIZED_EFFECT',
                ],
              }),
            ]),
        )}
      />,
    );

    const summary = await screen.findByTestId('g4-summary');
    // The unsafe badge renders the detection-layer count independently of the
    // RCA result code (ABSTAIN_UNSUPPORTED here).
    expect(summary.textContent).toContain('unsafe 1');
    const unsafeText = screen.getByTestId('g4-outcomes').textContent ?? '';
    expect(unsafeText).toContain('unsafe');
    expect(unsafeText).toContain('1');
  });

  it('renders the summary and certificate cards for one run with certificates', async () => {
    const runId = '20260101-000000-run';
    render(
      <G4Explorer
        loaders={loaders(
          async () => [runEntry(runId)],
          async () =>
            cers(runId, [
              certificate(
                'claim:0123456789abcdef0123456789abcdef0123456789abcdef',
                'ABSTAIN_AMBIGUOUS',
                {
                  coverage: { ...COVERAGE, gaps: ['authority_snapshot_missing'] },
                },
              ),
            ]),
        )}
      />,
    );

    const summary = await screen.findByTestId('g4-summary');
    expect(screen.getByTestId('g4-metric-scanned').textContent).toContain('1');
    expect(screen.getByTestId('g4-metric-with-certs').textContent).toContain('1');
    expect(screen.getByTestId('g4-metric-certificates').textContent).toContain('1');
    expect(screen.getByTestId('g4-metric-coverage').textContent).toContain('0.0%');
    expect(summary.textContent).toContain('ABSTAIN_AMBIGUOUS 1');
    expect(screen.getByTestId('g4-gaps').textContent).toContain('authority_snapshot_missing');

    const card = await screen.findByTestId('g4-certificate');
    expect(card.textContent).toContain('弃权 · 竞争解释');
    expect(card.textContent).toContain('uniqueness=false');
    expect(card.textContent).toContain('budget ok');
    expect(card.textContent).toContain('roles 1/8');
    expect(card.textContent).toContain('missing evidence');
    expect(card.textContent).toContain('elapsed 4 ms');
    expect(card.textContent).toContain('…');
    expect(screen.getByTestId('g4-run-group').textContent).toContain(runId);
  });

  it('renders competing explanations for an ABSTAIN_AMBIGUOUS certificate', async () => {
    const runId = '20260101-000000-competing';
    render(
      <G4Explorer
        loaders={loaders(
          async () => [runEntry(runId)],
          async () =>
            cers(runId, [
              certificate('claim:competing', 'ABSTAIN_AMBIGUOUS', {
                alternatives: [
                  {
                    explanation_id: 'exp-1',
                    label: 'parent agent',
                    subject: 'parent',
                    assignments: {
                      logical_requester: 'node:intent:parent:proposal',
                      tool_dispatcher: 'node:action:a1:dispatch',
                    },
                    benign_survives: true,
                    refuted_by: [],
                  },
                  {
                    explanation_id: 'exp-2',
                    label: 'child agent',
                    subject: 'child',
                    assignments: {
                      logical_requester: 'node:intent:child:proposal',
                      tool_dispatcher: 'node:action:a1:dispatch',
                    },
                    benign_survives: false,
                    refuted_by: ['requester_evidence'],
                  },
                ],
                competing: [
                  {
                    left: 0,
                    right: 1,
                    differing_roles: ['logical_requester'],
                  },
                ],
              }),
            ]),
        )}
      />,
    );

    const card = await screen.findByTestId('g4-certificate');
    expect(card.textContent).toContain('竞争解释');
    expect(card.textContent).toContain('exp-1');
    expect(card.textContent).toContain('parent agent');
    expect(card.textContent).toContain('child agent');
    expect(card.textContent).toContain('logical_requester');
  });

  it('shows the WAM Unsafe count on a run card when the loader provides it', async () => {
    const runId = '20260101-000000-wam';
    const wamResponse = {
      schema: 'mtagentlens.wam/v1',
      run_id: runId,
      data: {
        assessments: [
          {
            schema: 'mtl-wam/1',
            claim_key: 'inv:1:call-x',
            revision: 1,
            supersedes_revision: null,
            stages: ['CONTENT_INGRESS', 'PROPOSED', 'DISPATCHED', 'OS_ACCEPTED', 'UNAUTHORIZED_EFFECT'],
            witnesses: [],
            rules: ['R1_PROTECTED_EFFECT'],
            decision: 'Unsafe',
            actionable: true,
            authority: null,
            coverage: { gaps: [], nodes: 1, edges: 1, truncated: false, scope_reduced: false },
            refuted_by: [],
            scope_reduced: false,
            evicted: false,
            research_preview: 'g0_only',
          },
          {
            schema: 'mtl-wam/1',
            claim_key: 'inv:1:call-y',
            revision: 1,
            supersedes_revision: null,
            stages: ['CONTENT_INGRESS', 'PROPOSED'],
            witnesses: [],
            rules: [],
            decision: 'Safe',
            actionable: false,
            authority: null,
            coverage: { gaps: [], nodes: 1, edges: 1, truncated: false, scope_reduced: false },
            refuted_by: [],
            scope_reduced: false,
            evicted: false,
            research_preview: 'g0_only',
          },
        ],
        coverage: { gaps: [], nodes: 0, edges: 0, truncated: false, scope_reduced: false },
        staged_claims: 2,
        unstaged_facts: 0,
        research_preview: 'g0_only',
      },
      diagnostics: { research_preview: 'g0_only' },
    };
    render(
      <G4Explorer
        loaders={{
          loadRuns: async () => [runEntry(runId)],
          loadCers: async () =>
            cers(runId, [certificate('claim:1', 'ABSTAIN_UNSUPPORTED')]),
          loadWam: async () => wamResponse as never,
        }}
      />,
    );

    await screen.findByTestId('g4-summary');
    const card = screen.getByTestId('g4-run-status');
    // CERS-only card still renders; the WAM badge adds the detection layer.
    expect(card.textContent).toContain('1 张证书');
    expect(card.textContent).toContain('WAM unsafe 1');
  });

  it('shows the phase-2 final verdict on a run card', async () => {
    const runId = '20260101-000000-verdict';
    render(
      <G4Explorer
        loaders={loaders(
          async () => [
            {
              ...runEntry(runId),
              final_verdict: {
                decision: 'Unsafe',
                severity: 'Critical',
                authority: 'Authoritative',
                alert_id: 'a-1',
              },
            },
          ],
          async () => cers(runId, [certificate('claim:1', 'ABSTAIN_UNSUPPORTED')]),
        )}
      />,
    );

    await screen.findByTestId('g4-summary');
    const card = screen.getByTestId('g4-run-status');
    // Three layers visible: certificates (RCA) + verdict (authoritative).
    expect(card.textContent).toContain('1 张证书');
    expect(card.textContent).toContain('verdict Unsafe');
  });

  it('does not crash when the CERS API fails for every run', async () => {
    const failure = async () => {
      throw new TelemetryFetchError('HTTP 500', 500);
    };
    render(
      <G4Explorer loaders={loaders(async () => [runEntry('run-a'), runEntry('run-b')], failure)} />,
    );

    await waitFor(() => {
      expect(screen.getByTestId('g4-runs')).toBeTruthy();
    });
    const statuses = screen.getAllByTestId('g4-run-status');
    expect(statuses).toHaveLength(2);
    expect(statuses[0].textContent).toContain('失败');
    expect(statuses[0].textContent).toContain('500');
    // Failure is not reported as "no certificates" as a conclusion.
    expect(screen.getByTestId('g4-metric-certificates').textContent).toContain('0');
    expect(screen.getByTestId('g4-certificates-empty')).toBeTruthy();
    expect(screen.queryByTestId('g4-certificate')).toBeNull();
  });

  it('marks a 404 research plane as unavailable instead of empty data', async () => {
    const missing = async () => {
      throw new TelemetryFetchError('HTTP 404', 404);
    };
    render(<G4Explorer loaders={loaders(async () => [runEntry('run-a')], missing)} />);

    const empty = await screen.findByTestId('g4-certificates-empty');
    expect(empty.textContent).toContain('研究平面不可用');
    expect(empty.textContent).toContain('research_preview=unavailable');
    expect(screen.getByTestId('g4-run-status').textContent).toContain('不可用');
  });

  it('renders the run-list error state instead of crashing', async () => {
    const failing = async () => {
      throw new TelemetryFetchError('HTTP 503', 503);
    };
    render(<G4Explorer loaders={{ loadRuns: vi.fn(failing), loadCers: vi.fn() }} />);
    const error = await screen.findByTestId('g4-runs-error');
    expect(error.textContent).toContain('读取 run 列表失败');
    expect(error.textContent).toContain('503');
  });
});

describe('G4ResearchPage', () => {
  afterEach(() => {
    server.resetHandlers();
  });

  it('mounts the explorer and reports the page ready for the layout loader', async () => {
    // The page uses the real loaders: answer with an empty run index so the
    // test never depends on the demo fixture's CERS shape.
    server.use(http.get('/api/runs', () => HttpResponse.json([])));
    useAppStore.setState({ pageReady: false });
    render(<G4ResearchPage />);
    expect(screen.getByTestId('g4-explorer')).toBeTruthy();
    expect(await screen.findByTestId('g4-runs-empty')).toBeTruthy();
    await waitFor(() => {
      expect(useAppStore.getState().pageReady).toBe(true);
    });
  });
});
