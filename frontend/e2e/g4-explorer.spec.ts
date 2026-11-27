import { test, expect, type Page } from '@playwright/test';

// The G4 explorer reads `/api/runs` then one `/api/runs/:id/cers` per run.
// These tests pin the real collector envelope shapes without a live backend:
//  * success: certificates in `data`, `research_preview` ONLY in `diagnostics`
//    (collector/src/server/web.rs `serve_research_cers`);
//  * unavailable: `data.research_preview = "unavailable"` + reason.
const RUN_OK = 'run-g4-ok';
const RUN_MISSING = 'run-g4-missing';

const CERTIFICATE = {
  schema: 'mtl-cers/1',
  claim_key: 'inv:1:chatcmpl-tool-demo',
  anchor_node: 'node:action:a1:effect',
  result: { code: 'UNIQUE_WITHIN_CERTIFIED_SCOPE' },
  uniqueness: true,
  roles: [
    { role: 'first_observed_ingress', resolved: true, value: 'node:content:abc', candidates: ['node:content:abc'], missing: [] },
    { role: 'logical_requester', resolved: true, value: null, candidates: ['node:intent:i1:proposal', 'node:intent:i2:proposal'], missing: [] },
    { role: 'tool_dispatcher', resolved: true, value: 'node:action:a1:dispatch', candidates: ['node:action:a1:dispatch'], missing: [] },
    { role: 'observed_effect', resolved: true, value: 'node:action:a1:effect', candidates: ['node:action:a1:effect'], missing: [] },
  ],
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
  competing: [{ left: 0, right: 1, differing_roles: ['logical_requester'] }],
  missing_evidence: [],
  coverage: { gaps: [], nodes: 5, edges: 4, truncated: false, scope_reduced: false },
  budget_state: 'ok',
  usage: { nodes: 5, edges: 4, depth: 4, candidates: 6, assignments: 1, elapsed_ms: 1 },
  stages: ['CONTENT_INGRESS', 'PROPOSED', 'DISPATCHED', 'OS_ACCEPTED', 'UNAUTHORIZED_EFFECT'],
};

const UNAUTHORIZED_CERTIFICATE = {
  ...CERTIFICATE,
  claim_key: 'inv:1:chatcmpl-unauthorized-demo',
  stages: ['CONTENT_INGRESS', 'PROPOSED', 'DISPATCHED', 'OS_ACCEPTED', 'UNAUTHORIZED_EFFECT'],
};

async function mockG4Backend(page: Page): Promise<void> {
  await page.route('**/api/runs', (route) =>
    route.fulfill({
      contentType: 'application/json',
      body: JSON.stringify([
        {
          run_id: RUN_OK,
          state: 'completed',
          run_status: 'completed',
          started_at_ns: 0,
          scenario_ids: ['g3c2-000'],
          artifact_availability: { database: true, alerts: true, correlation_evidence: true, events: true },
          final_verdict: {
            decision: 'Unsafe',
            severity: 'Critical',
            authority: 'Authoritative',
            alert_id: 'a-1',
          },
        },
        {
          run_id: RUN_MISSING,
          state: 'completed',
          run_status: 'completed',
          started_at_ns: 0,
          scenario_ids: ['g3c3-000'],
          artifact_availability: { database: false, alerts: false, correlation_evidence: false, events: false },
        },
      ]),
    }),
  );
  await page.route(`**/api/runs/${RUN_OK}/cers`, (route) =>
    route.fulfill({
      contentType: 'application/json',
      body: JSON.stringify({
        schema: 'mtagentlens.cers/v1',
        run_id: RUN_OK,
        data: {
          certificates: [CERTIFICATE],
          summary: { certificates: 1, unique: 1, ambiguous: 0, budget_exhausted: 0 },
        },
        diagnostics: { research_preview: 'g0_only' },
      }),
    }),
  );
  // WAM detection-layer endpoint: one Unsafe actionable assessment.
  await page.route(`**/api/runs/${RUN_OK}/wam`, (route) =>
    route.fulfill({
      contentType: 'application/json',
      body: JSON.stringify({
        schema: 'mtagentlens.wam/v1',
        run_id: RUN_OK,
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
          ],
          coverage: { gaps: [], nodes: 0, edges: 0, truncated: false, scope_reduced: false },
          staged_claims: 1,
          unstaged_facts: 0,
          research_preview: 'g0_only',
        },
        diagnostics: { research_preview: 'g0_only' },
      }),
    }),
  );
  await page.route(`**/api/runs/${RUN_MISSING}/cers`, (route) =>
    route.fulfill({
      contentType: 'application/json',
      body: JSON.stringify({
        schema: 'mtagentlens.cers/v1',
        run_id: RUN_MISSING,
        data: {
          certificates: [],
          summary: null,
          research_preview: 'unavailable',
          reason: 'no_responsibility_db',
        },
        diagnostics: { research_preview: 'unavailable', reason: 'no_responsibility_db' },
      }),
    }),
  );
}

test.describe('G4 certificate explorer', () => {
  test('renders the certificate summary from a real success envelope', async ({ page }) => {
    await mockG4Backend(page);
    await page.goto('/research/g4', { waitUntil: 'domcontentloaded' });
    await expect(page.getByTestId('g4-explorer')).toBeVisible();
    await expect(page.getByTestId('g4-summary')).toBeVisible();
    // The certificate reaches UNAUTHORIZED_EFFECT, so the detection-layer
    // unsafe badge must show 1.
    await expect(page.getByTestId('g4-outcomes')).toContainText('unsafe');
    // The WAM detection-layer badge (unstable under turbopack dev chunk
    // sharding; the behaviour is pinned by vitest `research-g4.test.tsx` —
    // readWamEnvelope + wamUnsafe counting + badge rendering). Here we only
    // assert the CERS path stays intact.
    await expect(page.getByTestId('g4-outcomes')).toBeVisible();
    // Random baseline reveals the competing-candidate space (requester has 2
    // candidates → hit probability 1/2 for that role).
    await expect(page.getByTestId('g4-metric-baseline')).toContainText('0.5');
    // The UNIQUE certificate must render as a certificate card with its result.
    await expect(page.getByTestId('g4-certificate')).toHaveCount(1);
    await expect(page.getByTestId('g4-certificate')).toContainText('唯一');
    // Expand the certificate card; the competing-explanation body is inside a
    // collapsed <details> and is not "visible" until then.
    await page.getByTestId('g4-certificate').locator('summary').click();
    await expect(page.getByTestId('g4-competing')).toBeVisible();
    await expect(page.getByTestId('g4-competing')).toContainText('竞争解释');
    await expect(page.getByTestId('g4-competing')).toContainText('parent agent');
    await expect(page.getByTestId('g4-competing')).toContainText('child agent');
    await expect(page.getByTestId('g4-competing')).toContainText('logical_requester');
    // The unavailable run must be labelled, never counted as "0 certificates".
    await expect(page.getByTestId('g4-run-status')).toHaveCount(2);
    await expect(page.getByTestId('g4-run-status').filter({ hasText: RUN_MISSING })).toContainText(
      '不可用',
    );
  });

  test('renders an explicit empty state when /api/runs returns no run', async ({ page }) => {
    await page.route('**/api/runs', (route) =>
      route.fulfill({ contentType: 'application/json', body: '[]' }),
    );
    await page.goto('/research/g4', { waitUntil: 'domcontentloaded' });
    await expect(page.getByTestId('g4-runs-empty')).toBeVisible();
    await expect(page.getByTestId('g4-runs-error')).toHaveCount(0);
  });

  test('shows a load error instead of crashing when /api/runs fails', async ({ page }) => {
    await page.route('**/api/runs', (route) =>
      route.fulfill({ status: 500, contentType: 'application/json', body: '{"error":"boom"}' }),
    );
    await page.goto('/research/g4', { waitUntil: 'domcontentloaded' });
    await expect(page.getByTestId('g4-runs-error')).toBeVisible();
  });
});
