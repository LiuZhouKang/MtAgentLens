import { test, expect, type Page } from '@playwright/test';
import path from 'node:path';
import { readFileSync } from 'node:fs';

/**
 * /traces 调用观测面板（API run + events artifact）。
 *
 * 所有后端响应都是 Playwright route mock；测试不依赖实时 collector、真实
 * agent、数据库或凭据。唯一真实依赖是 Next dev server 里的浏览器渲染。
 */

const SCHEMA = 'mtagentlens.call-observation/v1';

async function waitForPageReveal(page: Page) {
  const overlay = page
    .locator('div[aria-hidden="true"]')
    .filter({ has: page.locator('.mtl-load-pulse') });
  await expect(overlay).toHaveCSS('opacity', '0');
}

const RUN_A = {
  run_id: 'calls-run-a',
  started_at_ns: 1_700_000_000_000_000_000,
  state: 'archived',
  scenario_ids: ['calls-a'],
  artifact_availability: { events: true, alerts: false },
};
const RUN_B = {
  run_id: 'calls-run-b',
  started_at_ns: 1_700_000_100_000_000_000,
  state: 'archived',
  scenario_ids: ['calls-b'],
  artifact_availability: { events: true, alerts: false },
};

function observation(overrides: Record<string, unknown>) {
  return {
    schema: SCHEMA,
    protocol: 'anthropic',
    kind: 'llm_response',
    status: 'completed',
    model: 'synthetic-model',
    operation: 'generate',
    response_id: 'synthetic-response',
    rpc_id: null,
    input_tokens: 10,
    output_tokens: 2,
    cache_creation_input_tokens: null,
    cache_read_input_tokens: null,
    tool_names: ['Read'],
    finish_reasons: ['tool_use'],
    streaming: false,
    latency_ns: null,
    ttft_ns: null,
    ...overrides,
  };
}

function entry(id: string, comm: string, obs: Record<string, unknown>) {
  return {
    id,
    timestamp_ns: '1700000000000000000',
    pid: 4201,
    comm,
    source: 'http_parser',
    observation: obs,
  };
}

function snapshot(observations: unknown[]) {
  return {
    schema: 'mtagentlens.calls/v1',
    scope: 'events_artifact',
    observations,
    total_observations: observations.length,
    omitted_observations: 0,
    incomplete_tail: false,
    rotated_logs_included: false,
  };
}

const CALLS_A = snapshot([
  entry('run:a:0', 'synthetic-agent', observation({ input_tokens: 0, output_tokens: null })),
  entry(
    'run:a:1',
    'synthetic-agent',
    observation({
      protocol: 'mcp',
      kind: 'mcp_response',
      status: 'completed',
      model: null,
      tool_names: ['search'],
      input_tokens: 9007199254740993,
      output_tokens: 2,
    }),
  ),
  entry(
    'run:a:2',
    'other-agent',
    observation({
      protocol: 'openai_chat',
      model: 'model-a',
      response_id: 'resp-a',
      input_tokens: 7,
      output_tokens: 3,
      tool_names: [],
    }),
  ),
]);

const CALLS_B = snapshot([
  entry(
    'run:b:0',
    'beta-agent',
    observation({ protocol: 'gemini', model: 'model-b', tool_names: [] }),
  ),
]);

async function mockBackend(page: Page, options: { callsA?: unknown; callsB?: unknown } = {}) {
  await page.route('**/api/runs', (route) =>
    route.fulfill({
      contentType: 'application/json',
      body: JSON.stringify({ data: [RUN_A, RUN_B] }),
    }),
  );
  await page.route('**/api/runs/active', (route) =>
    route.fulfill({
      contentType: 'application/json',
      body: JSON.stringify({ data: null }),
    }),
  );
  await page.route('**/api/runs/*/db', (route) =>
    route.fulfill({
      status: 404,
      contentType: 'application/json',
      body: JSON.stringify({ message: 'no db artifact' }),
    }),
  );
  await page.route('**/api/runs/*/graph', (route) =>
    route.fulfill({
      contentType: 'application/json',
      body: JSON.stringify({ data: { nodes: [], edges: [] } }),
    }),
  );
  await page.route('**/api/runs/*/alerts*', (route) =>
    route.fulfill({ contentType: 'application/json', body: JSON.stringify({ data: [] }) }),
  );
  await page.route('**/api/runs/*/evidence', (route) =>
    route.fulfill({
      contentType: 'application/json',
      body: JSON.stringify({
        data: { evidence: [], intents: [], actions: [], non_links: [] },
      }),
    }),
  );
  await page.route('**/api/runs/*/snapshots', (route) =>
    route.fulfill({ contentType: 'application/json', body: JSON.stringify({ data: [] }) }),
  );
  await page.route('**/api/runs/*/calls', (route) => {
    const isB = String(route.request().url()).includes('/calls-run-b/');
    const body = isB ? (options.callsB ?? CALLS_B) : (options.callsA ?? CALLS_A);
    return route.fulfill({
      contentType: 'application/json',
      body: JSON.stringify({ data: body }),
    });
  });
}

test('API run without alerts shows unknown/zero/unsafe call data, filters and downloads metadata', async ({
  page,
}, testInfo) => {
  await mockBackend(page);
  await page.goto('/traces', { waitUntil: 'domcontentloaded' });

  const panel = page.getByTestId('call-observations-panel');
  await expect(panel).toBeVisible({ timeout: 30_000 });
  await expect(page.getByText('暂无追踪数据')).toBeVisible();
  const table = page.getByTestId('calls-table');
  await expect(table).toBeVisible();
  await expect(table).toContainText('synthetic-model');
  await expect(table).toContainText('无法精确表示');
  await expect(table).toContainText('未知');
  await expect(table).toContainText('协议响应完成');
  await expect(page.getByTestId('calls-mcp-note')).toContainText('不代表工具已执行');

  await page.getByLabel('协议筛选').selectOption('mcp');
  await expect(page.getByTestId('call-observation-row')).toHaveCount(1);
  await expect(page.getByTestId('calls-window-count')).toContainText('1 / 3');
  await page.getByLabel('协议筛选').selectOption('all');
  await page.getByLabel('进程筛选').selectOption('other-agent');
  await expect(page.getByTestId('call-observation-row')).toHaveCount(1);
  await page.getByLabel('文本筛选').fill('resp-a');
  await expect(page.getByTestId('call-observation-row')).toHaveCount(1);

  const downloadPromise = page.waitForEvent('download');
  await page.getByRole('button', { name: '下载元数据 JSON' }).click();
  const download = await downloadPromise;
  expect(download.suggestedFilename()).toContain('call-observations-calls-run-a');
  const downloadPath = await download.path();
  expect(downloadPath).not.toBeNull();
  const exported = JSON.parse(readFileSync(downloadPath as string, 'utf8'));
  expect(exported.scope).toBe('events_artifact');
  expect(exported.observations).toHaveLength(3);
  expect(JSON.stringify(exported)).not.toContain('"body"');
  expect(JSON.stringify(exported)).not.toContain('"args"');
  expect(JSON.stringify(exported)).not.toContain('"headers"');
  expect(exported.observations[1].observation.input_tokens).toEqual({
    state: 'unrepresentable',
  });

  await waitForPageReveal(page);
  await page.screenshot({
    path: '/tmp/call-observations-zero-alerts.png',
    fullPage: true,
  });
  testInfo.annotations.push({
    type: 'screenshot',
    description: '/tmp/call-observations-zero-alerts.png',
  });
});

test('switching the active API run clears filters and never shows previous rows', async ({
  page,
}) => {
  await mockBackend(page);
  await page.goto('/traces', { waitUntil: 'domcontentloaded' });
  await expect(page.getByTestId('calls-table')).toContainText('model-a', { timeout: 30_000 });

  await page.getByLabel('协议筛选').selectOption('anthropic');
  await expect(page.getByTestId('call-observation-row')).toHaveCount(1);

  await page.getByTestId('data-source-trigger').click();
  const option = page.getByRole('option', { name: /calls-b/ });
  await expect(option).toBeVisible();
  await option.click();

  await expect(page.getByTestId('calls-table')).toContainText('model-b', { timeout: 30_000 });
  await expect(page.getByText('model-a')).toHaveCount(0);
  await expect(page.getByTestId('call-observation-row')).toHaveCount(1);
  await expect(page.getByLabel('协议筛选')).toHaveValue('all');
  await waitForPageReveal(page);
  await page.screenshot({ path: '/tmp/call-observations-run-switch.png', fullPage: true });
});

const DB_RUN = {
  run_id: 'calls-db-run',
  started_at_ns: 1_700_000_200_000_000_000,
  state: 'archived',
  scenario_ids: ['calls-db'],
  artifact_availability: {
    database: true,
    events: true,
    alerts: true,
    correlation_evidence: true,
    evaluation: true,
  },
};

/** Successful backend `/db` path: the synthetic SQLite fixture is downloaded. */
async function mockDbBackend(page: Page) {
  const dbBytes = readFileSync(
    path.join(process.cwd(), '__tests__', 'fixtures', 'db-sample.sqlite'),
  );
  await page.route('**/api/runs/active', (route) =>
    route.fulfill({ contentType: 'application/json', body: JSON.stringify({ data: null }) }),
  );
  await page.route('**/api/runs', (route) =>
    route.fulfill({ contentType: 'application/json', body: JSON.stringify({ data: [DB_RUN] }) }),
  );
  await page.route('**/api/runs/calls-db-run/db', (route) =>
    route.fulfill({ contentType: 'application/x-sqlite3', body: dbBytes }),
  );
  await page.route('**/api/runs/*/graph', (route) =>
    route.fulfill({
      contentType: 'application/json',
      body: JSON.stringify({ data: { nodes: [], edges: [] } }),
    }),
  );
  await page.route('**/api/runs/*/alerts*', (route) =>
    route.fulfill({ contentType: 'application/json', body: JSON.stringify({ data: [] }) }),
  );
  await page.route('**/api/runs/*/evidence', (route) =>
    route.fulfill({
      contentType: 'application/json',
      body: JSON.stringify({
        data: { evidence: [], intents: [], actions: [], non_links: [] },
      }),
    }),
  );
  await page.route('**/api/runs/*/snapshots', (route) =>
    route.fulfill({ contentType: 'application/json', body: JSON.stringify({ data: [] }) }),
  );
  await page.route('**/api/runs/*/calls', (route) =>
    route.fulfill({
      contentType: 'application/json',
      body: JSON.stringify({ data: CALLS_A }),
    }),
  );
}

test('successful backend /db download enables call observations for the associated run', async ({
  page,
}) => {
  await mockDbBackend(page);
  await page.goto('/traces', { waitUntil: 'domcontentloaded' });

  await expect(page.getByTestId('calls-table')).toContainText('synthetic-model', {
    timeout: 30_000,
  });
  await expect(page.getByTestId('calls-source-unavailable')).toHaveCount(0);
  await expect(page.getByTestId('call-observation-row')).toHaveCount(3);
  await expect(page.getByTestId('calls-coverage')).toContainText('当前日志窗口');

  // The panel is enabled because loadRun really consumed /db, not because it
  // silently fell back to the API-run source.
  const source = await page.evaluate(() => {
    const store = (
      window as unknown as {
        __MTA_LENS_STORE__?: {
          getState: () => { dataSource?: unknown; activeRunId?: unknown };
        };
      }
    ).__MTA_LENS_STORE__;
    return store?.getState() ?? null;
  });
  expect(source).toMatchObject({
    activeRunId: 'calls-db-run',
    dataSource: { kind: 'db', label: 'calls-db-run', runId: 'calls-db-run' },
  });

  await waitForPageReveal(page);
  await page.screenshot({ path: '/tmp/call-observations-db-source.png', fullPage: true });
});

test('scrollable call table is keyboard focusable and usable on a mobile viewport', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await mockBackend(page);
  await page.goto('/traces', { waitUntil: 'domcontentloaded' });

  const region = page.getByTestId('calls-table-scroll');
  await expect(region).toBeVisible({ timeout: 30_000 });
  await region.focus();
  await expect(region).toBeFocused();

  const metrics = await region.evaluate((el) => ({
    scrollWidth: el.scrollWidth,
    clientWidth: el.clientWidth,
  }));
  expect(metrics.scrollWidth).toBeGreaterThan(metrics.clientWidth);

  await page.keyboard.press('ArrowRight');
  await expect.poll(() => region.evaluate((el) => el.scrollLeft)).toBeGreaterThan(0);

  const pageOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(pageOverflow).toBeLessThanOrEqual(2);

  await waitForPageReveal(page);
  await page.screenshot({ path: '/tmp/call-observations-mobile.png', fullPage: true });
});

test('invalid artifact schema is unavailable, not a zero-success result', async ({ page }) => {
  await mockBackend(page, {
    callsA: { schema: 'mtagentlens.calls/v2', observations: [] },
  });
  await page.goto('/traces', { waitUntil: 'domcontentloaded' });

  const invalid = page.getByTestId('calls-invalid');
  await expect(invalid).toBeVisible({ timeout: 30_000 });
  await expect(invalid).toContainText('未按 0 条成功处理');
  await expect(page.getByTestId('calls-table')).toHaveCount(0);
  await expect(page.getByTestId('calls-empty')).toHaveCount(0);
});
