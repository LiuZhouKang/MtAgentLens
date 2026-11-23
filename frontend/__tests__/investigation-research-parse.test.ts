// @vitest-environment node
import { describe, expect, it } from 'vitest';
import {
  isCersUnavailable,
  isWamUnavailable,
  parseCersResponse,
  parseWamResponse,
  RESEARCH_PREVIEW_G0_ONLY,
  RESEARCH_PREVIEW_UNAVAILABLE,
} from '@/lib/investigation-research';

// The collector's *success* envelope (collector/src/server/web.rs
// `serve_research_cers`/`serve_research_wam`) puts `research_preview` ONLY in
// `diagnostics.research_preview` (e.g. `g0_only`); `data.research_preview` is
// absent. The unavailable envelope sets `data.research_preview='unavailable'`.
// A regression that defaulted missing `data.research_preview` to `unavailable`
// mislabelled every real success as unavailable — these tests pin the fix.

describe('CERS envelope parsing matches the real collector shapes', () => {
  it('treats a diagnostics-only g0_only success envelope as available', () => {
    const response = parseCersResponse({
      schema: 'mtagentlens.cers/v1',
      run_id: 'run-1',
      data: {
        certificates: [
          {
            schema: 'mtl-cers/1',
            claim_key: 'claim:x',
            anchor_node: 'node:action:a:effect',
            result: { code: 'UNIQUE_WITHIN_CERTIFIED_SCOPE' },
            uniqueness: true,
            roles: [],
            alternatives: [],
            competing: [],
            missing_evidence: [],
            coverage: { gaps: [], nodes: 5, edges: 4, truncated: false, scope_reduced: false },
            budget_state: 'ok',
            usage: { nodes: 5, edges: 4, depth: 4, candidates: 1, assignments: 1, elapsed_ms: 0 },
            stages: ['CONTENT_INGRESS'],
          },
        ],
        summary: { certificates: 1, unique: 1 },
      },
      diagnostics: { research_preview: 'g0_only' },
    });
    expect(response.data?.research_preview).toBe(RESEARCH_PREVIEW_G0_ONLY);
    expect(isCersUnavailable(response.data)).toBe(false);
  });

  it('treats the explicit unavailable envelope as unavailable with its reason', () => {
    const response = parseCersResponse({
      schema: 'mtagentlens.cers/v1',
      run_id: 'run-1',
      data: {
        certificates: [],
        summary: null,
        research_preview: RESEARCH_PREVIEW_UNAVAILABLE,
        reason: 'no_responsibility_db',
      },
      diagnostics: { research_preview: 'unavailable', reason: 'no_responsibility_db' },
    });
    expect(response.data?.research_preview).toBe(RESEARCH_PREVIEW_UNAVAILABLE);
    expect(response.data?.reason).toBe('no_responsibility_db');
    expect(isCersUnavailable(response.data)).toBe(true);
  });

  it('lets an explicit data.research_preview win over diagnostics', () => {
    const response = parseCersResponse({
      schema: 'mtagentlens.cers/v1',
      run_id: 'run-1',
      data: { certificates: [], summary: {}, research_preview: 'unavailable' },
      diagnostics: { research_preview: 'g0_only' },
    });
    expect(response.data?.research_preview).toBe(RESEARCH_PREVIEW_UNAVAILABLE);
  });
});

describe('WAM envelope parsing matches the real collector shapes', () => {
  it('treats a diagnostics-only g0_only success envelope as available', () => {
    const response = parseWamResponse({
      schema: 'mtagentlens.wam/v1',
      run_id: 'run-1',
      data: {
        assessments: [],
        coverage: { gaps: [], nodes: 5, edges: 0, truncated: false, scope_reduced: false },
        staged_claims: 0,
        unstaged_facts: 0,
        live_actionable: false,
      },
      diagnostics: { research_preview: 'g0_only' },
    });
    expect(response.data?.research_preview).toBe(RESEARCH_PREVIEW_G0_ONLY);
    expect(isWamUnavailable(response.data)).toBe(false);
  });
});
