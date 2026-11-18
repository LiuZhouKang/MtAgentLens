import { describe, expect, it } from 'vitest';
import {
  CERS_ROLES,
  RESEARCH_BANNER,
  WAM_STAGES,
  cersOutcomeMeta,
  cersRoleMeta,
  coverageGapMeta,
  deriveCersSummary,
  evidenceLink,
  isCersUnavailable,
  isWamUnavailable,
  parseCersResponse,
  parseWamResponse,
  ruleMeta,
  stageMeta,
} from '@/lib/investigation-research';
import { TelemetrySchemaError } from '@/lib/telemetry/schema';

const COVERAGE = {
  gaps: ['authority_snapshot_missing', 'receiver_confirmation_missing'],
  nodes: 12,
  edges: 15,
  truncated: false,
  scope_reduced: false,
};

const WAM_RESPONSE = {
  schema: 'mtagentlens.wam/v1',
  run_id: 'live',
  data: {
    assessments: [
      {
        schema: 'mtagentlens.wam/v1',
        claim_key: 'claim:abc',
        revision: 2,
        supersedes_revision: 1,
        stages: ['CONTENT_INGRESS', 'PROPOSED', 'DISPATCHED', 'OS_ACCEPTED'],
        witnesses: [
          {
            stage: 'CONTENT_INGRESS',
            witness_id: 's-4001-1700000000000000000',
            witness_kind: 'tls_frame',
            observed_at_ns: 1_700_000_000_000_000_000,
            evidence_refs: ['s-4001-1700000000000000000'],
            match_level: 'exact',
          },
          {
            stage: 'OS_ACCEPTED',
            witness_id: 'fact:os-1',
            witness_kind: 'process_effect',
            observed_at_ns: 1_700_000_001_000_000_000,
            evidence_refs: ['fact:os-1', 'span:sp-1234'],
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
    unstaged_facts: 3,
    research_preview: 'g0_only',
    live_actionable: false,
  },
  diagnostics: { warming: false },
};

function wamWithData(data: Record<string, unknown>) {
  return { ...WAM_RESPONSE, data: { ...WAM_RESPONSE.data, ...data } };
}

function cersCertificate(overrides: Record<string, unknown> = {}) {
  return {
    schema: 'mtagentlens.cers/v1',
    claim_key: 'claim:abc',
    anchor_node: 's-4001-1700000000000000000',
    result: { code: 'ABSTAIN_AMBIGUOUS' },
    uniqueness: false,
    roles: [
      {
        role: 'first_observed_ingress',
        resolved: false,
        candidates: ['s-4001-1700000000000000000', 's-4002-1700000000000000000'],
        missing: ['requester_witness'],
      },
      {
        role: 'logical_requester',
        resolved: true,
        value: 's-4001-1700000000000000000',
        candidates: ['s-4001-1700000000000000000'],
        missing: [],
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
      {
        explanation_id: 'benign',
        assignments: {},
        subject: null,
        benign_survives: true,
        refuted_by: ['no_authority_snapshot'],
        label: 'benign',
      },
    ],
    competing: [
      { left: 0, right: 1, differing_roles: ['logical_requester'] },
    ],
    missing_evidence: ['authority_snapshot_missing', 'requester_witness'],
    coverage: COVERAGE,
    budget_state: 'ok',
    usage: { nodes: 12, edges: 15, depth: 4, candidates: 6, assignments: 2, elapsed_ms: 3 },
    stages: ['CONTENT_INGRESS', 'PROPOSED'],
    ...overrides,
  };
}

const CERS_RESPONSE = {
  schema: 'mtagentlens.cers/v1',
  run_id: 'live',
  data: {
    certificates: [cersCertificate()],
    summary: { total: 1 },
    research_preview: 'g0_only',
    live_actionable: false,
  },
};

describe('WAM read model', () => {
  it('parses the g0_only research envelope without inventing actionable claims', () => {
    const parsed = parseWamResponse(WAM_RESPONSE);
    expect(parsed.schema).toBe('mtagentlens.wam/v1');
    expect(parsed.run_id).toBe('live');
    const data = parsed.data!;
    expect(data.research_preview).toBe('g0_only');
    expect(data.live_actionable).toBe(false);
    expect(data.staged_claims).toBe(1);
    expect(data.unstaged_facts).toBe(3);
    expect(data.assessments).toHaveLength(1);
    const assessment = data.assessments[0];
    expect(assessment.actionable).toBe(false);
    expect(assessment.decision).toBe('Uncertain');
    expect(assessment.stages).toHaveLength(4);
    expect(assessment.witnesses[1].evidence_refs).toEqual(['fact:os-1', 'span:sp-1234']);
    expect(assessment.authority).toBeNull();
    expect(assessment.coverage.gaps).toEqual(COVERAGE.gaps);
    expect(isWamUnavailable(data)).toBe(false);
  });

  it('keeps unavailable explicit (no zeroed assessments)', () => {
    const parsed = parseWamResponse(
      wamWithData({
        assessments: [],
        staged_claims: 0,
        unstaged_facts: 0,
        research_preview: 'unavailable',
        reason: 'database_missing',
      }),
    );
    expect(parsed.data?.research_preview).toBe('unavailable');
    expect(parsed.data?.reason).toBe('database_missing');
    expect(isWamUnavailable(parsed.data)).toBe(true);
    // `null` data is unavailable too, not an empty success.
    expect(parseWamResponse({ schema: 'mtagentlens.wam/v1', run_id: 'live', data: null }).data).toBeNull();
    expect(isWamUnavailable(null)).toBe(true);
  });

  it('rejects a wrong schema and tolerates unknown stage strings', () => {
    expect(() => parseWamResponse({ schema: 'mtagentlens.wam/v2', run_id: 'live', data: {} })).toThrow(
      TelemetrySchemaError,
    );
    const parsed = parseWamResponse(
      wamWithData({
        assessments: [
          {
            claim_key: 'c',
            stages: ['CONTENT_INGRESS', 'FUTURE_STAGE'],
            witnesses: [],
            rules: ['FUTURE_RULE'],
          },
        ],
      }),
    );
    const unknownStages = parsed.data!.assessments[0].stages;
    expect(unknownStages[1]).toBe('FUTURE_STAGE');
    expect(stageMeta('FUTURE_STAGE').label).toBe('FUTURE_STAGE');
    expect(ruleMeta('FUTURE_RULE').reviewOnly).toBe(true);
  });

  it('labels the six frozen stages and three rules', () => {
    expect(WAM_STAGES.map((stage) => stage.short)).toEqual(['S0', 'S1', 'S2', 'S3', 'S4', 'S5']);
    expect(WAM_STAGES.every((stage) => stage.code === stageMeta(stage.code).code)).toBe(true);
    expect(ruleMeta('R1_PROTECTED_EFFECT').reviewOnly).toBe(false);
    expect(ruleMeta('R2_INSTRUCTION_TO_ACTION').reviewOnly).toBe(true);
    expect(coverageGapMeta('authority_snapshot_missing').label).toContain('授权快照');
    expect(RESEARCH_BANNER).toContain('G1–G4 NOT_RUN');
  });
});

describe('CERS read model', () => {
  it('parses certificates, roles, alternatives and coverage gaps', () => {
    const parsed = parseCersResponse(CERS_RESPONSE);
    const data = parsed.data!;
    expect(data.research_preview).toBe('g0_only');
    expect(data.certificates).toHaveLength(1);
    const certificate = data.certificates[0];
    expect(certificate.result.code).toBe('ABSTAIN_AMBIGUOUS');
    expect(certificate.uniqueness).toBe(false);
    expect(certificate.roles[0].candidates).toHaveLength(2);
    expect(certificate.roles[1].value).toBe('s-4001-1700000000000000000');
    expect(certificate.alternatives[0].label).toBe('attack');
    expect(certificate.alternatives[1].benign_survives).toBe(true);
    expect(certificate.competing[0].differing_roles).toEqual(['logical_requester']);
    expect(certificate.missing_evidence).toContain('requester_witness');
    expect(certificate.coverage.gaps).toHaveLength(2);
    expect(certificate.usage.edges).toBe(15);
    expect(isCersUnavailable(data)).toBe(false);
  });

  it('derives counts from witnessed certificates (not from zeros)', () => {
    const data = parseCersResponse({
      ...CERS_RESPONSE,
      data: {
        ...CERS_RESPONSE.data,
        certificates: [
          cersCertificate({ result: { code: 'UNIQUE_WITHIN_CERTIFIED_SCOPE' }, uniqueness: true }),
          cersCertificate({ result: { code: 'ABSTAIN_UNSUPPORTED', detail: 'missing' } }),
          cersCertificate({ result: { code: 'BUDGET_EXHAUSTED' }, budget_state: 'exhausted' }),
          cersCertificate({ result: { code: 'ABSTAIN_AMBIGUOUS' } }),
        ],
      },
    }).data!;
    const summary = deriveCersSummary(data.certificates);
    expect(summary).toEqual({
      total: 4,
      unique: 1,
      abstainAmbiguous: 1,
      abstainUnsupported: 1,
      budgetExhausted: 1,
      withGaps: 4,
      totalGaps: 8,
    });
    expect(deriveCersSummary([]).total).toBe(0);
    expect(cersOutcomeMeta('UNIQUE_WITHIN_CERTIFIED_SCOPE').tone).toBe('success');
    expect(cersOutcomeMeta('ABSTAIN_AMBIGUOUS').label).toContain('竞争解释');
    expect(cersOutcomeMeta('FUTURE_CODE').tone).toBe('muted');
  });

  it('marks unavailable data explicitly and rejects wrong schemas', () => {
    expect(
      isCersUnavailable(
        parseCersResponse({
          schema: 'mtagentlens.cers/v1',
          run_id: 'live',
          data: { research_preview: 'unavailable', reason: 'no_db' },
        }).data,
      ),
    ).toBe(true);
    expect(() =>
      parseCersResponse({ schema: 'mtagentlens.cers/v2', run_id: 'live', data: {} }),
    ).toThrow(TelemetrySchemaError);
  });

  it('labels the eight frozen roles and marks the four decision-relevant ones', () => {
    const decisionRelevant = CERS_ROLES.filter((role) => role.decisionRelevant);
    expect(CERS_ROLES).toHaveLength(8);
    expect(decisionRelevant).toHaveLength(4);
    expect(cersRoleMeta('logical_requester').decisionRelevant).toBe(true);
    expect(cersRoleMeta('os_executor').decisionRelevant).toBe(false);
    expect(cersRoleMeta('unknown_role').label).toBe('unknown_role');
  });
});

describe('evidence links', () => {
  it('links only when the ref is a telemetry session id', () => {
    const link = evidenceLink('live', 's-4001-1700000000000000000');
    expect(link.kind).toBe('session');
    expect(link.href).toContain('/sessions?');
    expect(link.href).toContain('run=live');
    expect(link.href).toContain('session=s-4001-1700000000000000000');
  });

  it('says span refs and fact refs are not mappable instead of fabricating a link', () => {
    expect(evidenceLink('live', 'span:sp-1234')).toEqual({
      kind: 'none',
      href: null,
      label: 'no telemetry link',
    });
    expect(evidenceLink('live', 'fact:os-1').kind).toBe('none');
    expect(evidenceLink('live', 'sp-1234abcd').kind).toBe('span');
    expect(evidenceLink('live', 'sp-1234abcd').href).toBeNull();
  });
});
