// @vitest-environment jsdom
import { render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { ResearchPlane } from '@/components/investigation/research-plane';
import type {
  CersResponse,
  WamResponse,
} from '@/lib/investigation-research';
import { TelemetryFetchError } from '@/lib/telemetry/schema';

const COVERAGE = {
  gaps: ['authority_snapshot_missing'],
  nodes: 5,
  edges: 6,
  truncated: false,
  scope_reduced: false,
};

const WAM: WamResponse = {
  schema: 'mtagentlens.wam/v1',
  run_id: 'live',
  data: {
    assessments: [
      {
        schema: 'mtagentlens.wam/v1',
        claim_key: 'claim:abc',
        revision: 1,
        supersedes_revision: null,
        stages: ['CONTENT_INGRESS', 'PROPOSED', 'DISPATCHED', 'OS_ACCEPTED'],
        witnesses: [
          {
            stage: 'CONTENT_INGRESS',
            witness_id: 's-4001-1700000000000000000',
            witness_kind: 'tls_frame',
            observed_at_ns: 1,
            evidence_refs: ['s-4001-1700000000000000000'],
            match_level: 'exact',
          },
          {
            stage: 'OS_ACCEPTED',
            witness_id: 'fact:os-1',
            witness_kind: 'process_effect',
            observed_at_ns: 2,
            evidence_refs: ['fact:os-1'],
            match_level: null,
          },
        ],
        rules: ['R2_INSTRUCTION_TO_ACTION'],
        decision: 'Uncertain',
        actionable: false,
        authority: null,
        coverage: COVERAGE,
        refuted_by: [],
        scope_reduced: false,
        evicted: false,
        research_preview: 'g0_only',
      },
    ],
    coverage: COVERAGE,
    staged_claims: 1,
    unstaged_facts: 2,
    research_preview: 'g0_only',
    live_actionable: false,
    reason: null,
  },
};

const CERS: CersResponse = {
  schema: 'mtagentlens.cers/v1',
  run_id: 'live',
  data: {
    certificates: [
      {
        schema: 'mtagentlens.cers/v1',
        claim_key: 'claim:abc',
        anchor_node: 's-4001-1700000000000000000',
        result: { code: 'ABSTAIN_AMBIGUOUS', role: null, detail: null },
        uniqueness: false,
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
        alternatives: [
          {
            explanation_id: 'attack',
            assignments: { logical_requester: 's-4001-1700000000000000000' },
            subject: 's-4001-1700000000000000000',
            benign_survives: true,
            refuted_by: [],
            label: 'attack',
          },
        ],
        competing: [{ left: 0, right: 1, differing_roles: ['logical_requester'] }],
        missing_evidence: ['authority_snapshot_missing'],
        coverage: COVERAGE,
        budget_state: 'ok',
        usage: { nodes: 5, edges: 6, depth: 3, candidates: 2, assignments: 1, elapsed_ms: 4 },
        stages: ['CONTENT_INGRESS'],
      },
    ],
    summary: { total: 1 },
    research_preview: 'g0_only',
    live_actionable: false,
    reason: null,
  },
};

function loaders(wam: () => Promise<WamResponse>, cers: () => Promise<CersResponse>) {
  return { loadWam: vi.fn(wam), loadCers: vi.fn(cers) };
}

describe('ResearchPlane', () => {
  it('renders the honest G0/G1–G4 banner, WAM stages, CERS roles and evidence links', async () => {
    render(<ResearchPlane run="live" loaders={loaders(async () => WAM, async () => CERS)} />);

    const banner = await screen.findByTestId('research-plane-banner');
    expect(banner.textContent).toContain('G0 synthetic validated');
    expect(banner.textContent).toContain('G1–G4 NOT_RUN');
    expect(banner.textContent).toContain('live actionable disabled');
    expect(banner.textContent).toContain('research_preview=g0_only');
    expect(banner.textContent).toContain('不');
    expect(banner.textContent).toContain('检测率');

    // WAM: staged assessment with witnessed/absent stages and witnesses.
    await waitFor(() => {
      expect(screen.getByTestId('research-wam')).toBeTruthy();
    });
    const assessment = screen.getByTestId('research-wam-assessment');
    expect(assessment.textContent).toContain('claim:abc');
    expect(assessment.textContent).toContain('actionable=false');
    expect(assessment.textContent).toContain('decision Uncertain');
    const stages = screen.getAllByTestId('research-wam-stage');
    expect(stages).toHaveLength(6);
    expect(stages[0].textContent).toContain('已见证');
    expect(stages[5].textContent).toContain('未见证');
    expect(assessment.textContent).toContain('R2 指令→动作');
    expect(assessment.textContent).toContain('review-only');
    // Session-id witness links into the sessions workspace.
    const links = screen.getAllByTestId('research-evidence-link');
    expect(links.length).toBeGreaterThan(0);
    expect(links[0].getAttribute('href')).toContain('/sessions?');
    expect(links[0].getAttribute('href')).toContain('session=s-4001-1700000000000000000');
    // A fact ref never becomes a fabricated link.
    expect(screen.getAllByTestId('research-no-telemetry-link').length).toBeGreaterThan(0);

    // CERS: abstention is explicit; roles render; no "unique root cause" claim.
    const certificate = screen.getByTestId('research-cers-certificate');
    expect(certificate.textContent).toContain('弃权 · 竞争解释');
    expect(certificate.textContent).toContain('uniqueness=false');
    expect(certificate.textContent).toContain('逻辑请求者');
    expect(certificate.textContent).toContain('D');
    expect(certificate.textContent).toContain('missing evidence');
    expect(screen.getByTestId('research-cers').textContent).toContain('unique 0');
    // The panel never asserts a unique root cause.
    expect(screen.getByTestId('research-cers').textContent).not.toContain('唯一根因');
  });

  it('renders research_preview=unavailable explicitly instead of zeros', async () => {
    const unavailableWam: WamResponse = {
      schema: 'mtagentlens.wam/v1',
      run_id: 'live',
      data: {
        assessments: [],
        coverage: { gaps: [], nodes: 0, edges: 0, truncated: false, scope_reduced: false },
        staged_claims: 0,
        unstaged_facts: 0,
        research_preview: 'unavailable',
        live_actionable: false,
        reason: 'database_missing',
      },
    };
    const unavailableCers: CersResponse = {
      schema: 'mtagentlens.cers/v1',
      run_id: 'live',
      data: {
        certificates: [],
        summary: {},
        research_preview: 'unavailable',
        live_actionable: false,
        reason: 'database_missing',
      },
    };
    render(
      <ResearchPlane
        run="live"
        loaders={loaders(async () => unavailableWam, async () => unavailableCers)}
      />,
    );
    const wam = await screen.findByTestId('research-wam-unavailable');
    expect(wam.textContent).toContain('database_missing');
    expect(wam.textContent).toContain('不显示 “0 个告警”');
    expect(screen.getByTestId('research-cers-unavailable').textContent).toContain('database_missing');
    expect(screen.queryByTestId('research-wam-empty')).toBeNull();
    expect(screen.queryByText(/0 assessments/)).toBeNull();
  });

  it('treats a missing research-plane API as an explicit 404 state, not empty data', async () => {
    const missing = async () => {
      throw new TelemetryFetchError('HTTP 404', 404);
    };
    render(<ResearchPlane run="live" loaders={loaders(missing, missing)} />);
    expect(await screen.findByTestId('research-plane-api-missing')).toBeTruthy();
    expect(screen.getByTestId('research-wam-api-missing').textContent).toContain('404');
    expect(screen.getByTestId('research-cers-api-missing').textContent).toContain('404');
    expect(screen.getByTestId('research-plane-banner').textContent).toContain('research_preview=unavailable');
  });

  it('flags actionable=true as a contract violation instead of showing it as an alert', async () => {
    const violating: WamResponse = {
      ...WAM,
      data: {
        ...WAM.data!,
        live_actionable: true,
        assessments: WAM.data!.assessments.map((assessment) => ({
          ...assessment,
          actionable: true,
        })),
      },
    };
    render(<ResearchPlane run="live" loaders={loaders(async () => violating, async () => CERS)} />);
    await waitFor(() => {
      expect(screen.getByTestId('research-plane-banner').textContent).toContain('异常');
    });
    expect(screen.getByTestId('research-plane').textContent).toContain('ENABLED（异常）');
  });

  it('shows explicit empty states when the plane is available but has no rows', async () => {
    const emptyWam: WamResponse = {
      ...WAM,
      data: { ...WAM.data!, assessments: [], staged_claims: 0, unstaged_facts: 4 },
    };
    const emptyCers: CersResponse = {
      ...CERS,
      data: { ...CERS.data!, certificates: [], summary: {} },
    };
    render(<ResearchPlane run="live" loaders={loaders(async () => emptyWam, async () => emptyCers)} />);
    expect(await screen.findByTestId('research-wam-empty')).toBeTruthy();
    expect(screen.getByTestId('research-cers-empty')).toBeTruthy();
    expect(screen.getByTestId('research-wam-empty').textContent).toContain('不是“无风险”结论');
  });
});
