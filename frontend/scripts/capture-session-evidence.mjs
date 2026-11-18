#!/usr/bin/env node
/**
 * Session Flight Deck evidence capture (P5 final acceptance).
 *
 * Acceptance evidence runs against the REAL collector serving the static
 * export (no route mocks). For every viewport (1440x900 / 1600x1000 / 390x844)
 * and every surface (overview / cross-run INDEX / cross-run search / trace /
 * stats / trajectory / inspector) it
 *   - screenshots the page (plus a full-page 390 mobile shot),
 *   - measures horizontal overflow (scrollWidth > clientWidth) and names the
 *     offending elements,
 *   - collects console errors / page errors (documented optional-artifact
 *     404s are recorded separately),
 *   - runs axe with color-contrast enabled and stores the full result,
 *   - audits cost (`—` while the price book is not wired into rows) and Web
 *     clock consistency against the projection instant (UTC),
 *   - writes PNGs + per-combo axe JSON + report JSON under /tmp/mtl-evidence/.
 *
 * Exits non-zero when any viewport overflows, the page logs a console error,
 * axe reports a serious/critical violation, a cost cell is fabricated, a clock
 * fails to match the API instant, or the trace tree loses its hierarchy.
 *
 * Usage:
 *   node scripts/capture-session-evidence.mjs
 *   BASE_URL=http://127.0.0.1:7395 node scripts/capture-session-evidence.mjs
 *   BASE_URL=... MTL_EVIDENCE_DIR=/tmp/mtl-evidence MTL_RUN=live node scripts/...
 *
 * Run from the `frontend/` directory (resolves playwright from its node_modules).
 */
import { chromium } from 'playwright';
import AxeBuilder from '@axe-core/playwright';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const BASE_URL = process.env.BASE_URL || process.env.MTL_BASE_URL || 'http://127.0.0.1:7395';
const RUN = process.env.MTL_RUN || 'live';
const OUT_DIR = process.env.MTL_EVIDENCE_DIR || '/tmp/mtl-evidence';
const TZ = process.env.MTL_TZ || 'Asia/Shanghai';
const OVERFLOW_TOLERANCE_PX = 1;
const VIEWPORTS = [
  { width: 1440, height: 900 },
  { width: 1600, height: 1000 },
  { width: 390, height: 844 },
];

/**
 * `scope` is `run` (run-scoped deck) or `cross` (cross-run INDEX workspace).
 * `view` selects the tab; `search` adds `q=&sort=` state.
 */
const SURFACES = [
  { id: 'overview', scope: 'run', view: 'overview' },
  { id: 'cross-run', scope: 'cross', view: 'overview' },
  { id: 'cross-run-search', scope: 'cross', view: 'overview', search: true },
  { id: 'trace', scope: 'run', view: 'trace' },
  { id: 'stats', scope: 'run', view: 'stats' },
  { id: 'trajectory', scope: 'run', view: 'trajectory' },
  { id: 'inspector', scope: 'run', view: 'inspector' },
  { id: 'investigations', scope: 'page', view: 'investigations' },
];

const DASH = '—';

function timestamp() {
  return new Date().toISOString().replace(/[:.]/g, '-');
}

function pad(value, width = 2) {
  return String(value).padStart(width, '0');
}

/** Mirrors frontend/lib/telemetry/schema.ts `formatCostEstimate`. */
function formatCostEstimate(cost) {
  if (!cost || cost.cost_micros == null || !Number.isFinite(cost.cost_micros)) return DASH;
  const currency = cost.cost_currency ?? 'USD';
  const value = cost.cost_micros / 1_000_000;
  if (value > 0 && value < 0.01) {
    return currency === 'USD' ? '< $0.01 est.' : `< ${currency} 0.01 est.`;
  }
  const amount = currency === 'USD' ? `$${value.toFixed(2)}` : `${currency} ${value.toFixed(2)}`;
  return `${amount} est.`;
}

/** Same contract as frontend/lib/telemetry/schema.ts `formatClockNs` (UTC). */
function formatClockUtc(ns) {
  if (ns == null) return DASH;
  const date = new Date(ns / 1_000_000);
  return `${pad(date.getUTCHours())}:${pad(date.getUTCMinutes())}:${pad(
    date.getUTCSeconds(),
  )}.${pad(date.getUTCMilliseconds(), 3)}`;
}

/** The TUI now renders local time for the same instant; record it for the diff. */
function formatClockLocal(ns) {
  if (ns == null) return DASH;
  const date = new Date(ns / 1_000_000);
  const parts = new Intl.DateTimeFormat('en-GB', {
    timeZone: TZ,
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hour12: false,
  }).format(date);
  return `${parts}.${pad(date.getUTCMilliseconds(), 3)}`;
}

async function json(request, path) {
  const response = await request.get(path, { timeout: 20_000 });
  return { status: response.status(), body: response.ok() ? await response.json() : null };
}

async function resolveContext(request) {
  const info = { sessionId: null, searchToken: 'claude', indexCount: null, errors: [] };
  try {
    const sessions = await json(request, `/api/runs/${encodeURIComponent(RUN)}/sessions`);
    const rows = Array.isArray(sessions.body?.data) ? sessions.body.data : [];
    const ranked = rows
      .filter((session) => session.requests > 0)
      .sort((left, right) => (right.requests ?? 0) - (left.requests ?? 0));
    const chosen = ranked[0] ?? rows.find((row) => row.derivation === 'agent_root') ?? rows[0];
    info.sessionId = chosen?.session_id ?? null;
    info.diagnosticsPairing = sessions.body?.diagnostics?.pairing ?? null;
    info.sessionCount = rows.length;

    if (info.sessionId) {
      const trajectory = await json(
        request,
        `/api/runs/${RUN}/sessions/${encodeURIComponent(info.sessionId)}/trajectory?limit=200`,
      );
      const trajectoryRows = Array.isArray(trajectory.body?.data) ? trajectory.body.data : [];
      const requestRow = trajectoryRows.find((row) => row.kind === 'request');
      if (requestRow) {
        info.firstRequestNs = requestRow.timestamp_ns;
        info.expectedUtcClock = formatClockUtc(requestRow.timestamp_ns);
        info.expectedLocalClock = formatClockLocal(requestRow.timestamp_ns);
      }
      info.requestCosts = trajectoryRows
        .filter((row) => row.kind === 'request')
        .map((row) => ({
          row_id: row.row_id,
          cost_micros: row.cost_micros ?? null,
          cost_currency: row.cost_currency ?? null,
          cost_kind: row.cost_kind ?? null,
        }));

      const stats = await json(
        request,
        `/api/runs/${RUN}/sessions/${encodeURIComponent(info.sessionId)}/stats`,
      );
      const statsData = stats.body?.data ?? null;
      if (statsData) {
        info.statsCost = {
          cost_micros: statsData.cost_micros ?? null,
          cost_currency: statsData.cost_currency ?? null,
          cost_priced_requests: statsData.cost_priced_requests ?? null,
          requests: statsData.requests ?? null,
          display: formatCostEstimate({
            cost_micros: statsData.cost_micros ?? null,
            cost_currency: statsData.cost_currency ?? null,
          }),
        };
      }
    }

    const index = await json(request, '/api/sessions?limit=500');
    info.indexStatus = index.status;
    const indexRows = Array.isArray(index.body?.data) ? index.body.data : [];
    info.indexCount = indexRows.length;
    const anchor = indexRows[0];
    if (anchor) {
      info.searchToken = (anchor.agent?.name ?? anchor.model ?? anchor.status ?? 'claude')
        .split(/\s+/)[0]
        .toLowerCase();
    }
  } catch (error) {
    info.errors.push(String(error && error.message ? error.message : error));
  }
  return info;
}

/** Horizontal overflow plus the elements whose box exceeds the viewport. */
async function measureOverflow(page) {
  return page.evaluate(() => {
    const doc = document.documentElement;
    const viewportWidth = doc.clientWidth;
    const offenders = [];
    for (const element of document.querySelectorAll('body *')) {
      const rect = element.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      const right = rect.left + rect.width;
      if (right > viewportWidth + 1) {
        offenders.push({
          tag: element.tagName.toLowerCase(),
          testid: element.getAttribute('data-testid') ?? null,
          className: typeof element.className === 'string' ? element.className.slice(0, 120) : null,
          right: Math.round(right),
          width: Math.round(rect.width),
        });
        if (offenders.length >= 8) break;
      }
    }
    return {
      viewportWidth,
      documentScrollWidth: doc.scrollWidth,
      documentClientWidth: doc.clientWidth,
      bodyScrollWidth: document.body.scrollWidth,
      overflowPx: doc.scrollWidth - doc.clientWidth,
      offenders,
    };
  });
}

async function treeDepth(page) {
  // Both responsive layouts are mounted; count only the visible tree.
  return page
    .locator('[data-testid="session-trace"] [role="treeitem"]:visible')
    .evaluateAll((cards) => {
      let maxLevel = 0;
      for (const card of cards) {
        const match = /at level (\d+)/.exec(card.getAttribute('aria-label') ?? '');
        if (match) maxLevel = Math.max(maxLevel, Number(match[1]));
      }
      return { count: cards.length, maxLevel };
    });
}

/**
 * List-price audit: each request-ledger cost cell must be either `—` or the
 * exact estimate the versioned price book implies for that request. A raw
 * number or `$0.00` for an unpriced request would be a fabrication.
 */
async function costAudit(page, context) {
  const expected = new Set((context.requestCosts ?? []).map((cost) => formatCostEstimate(cost)));
  const cells = await page
    .locator('[data-testid="request-ledger"] .deck-cost, [data-testid="session-stats"] .deck-cost')
    .allInnerTexts();
  const trimmed = cells.map((text) => text.trim()).filter((text) => text.length > 0);
  const estimates = trimmed.filter((text) => text !== DASH);
  return {
    total: trimmed.length,
    dash: trimmed.filter((text) => text === DASH).length,
    estimates,
    expected: [...expected],
    unexpected: estimates.filter((text) => !expected.has(text)),
  };
}

/** Stats aggregates: `List-price est.` row + `priced k/n` coverage. */
async function statsCostAudit(page, context) {
  const expected = context.statsCost;
  if (!expected) return null;
  const panel = page.locator('[data-testid="session-stats"]');
  const row = panel.getByRole('row', { name: /List-price est\./ });
  const rowValue =
    (
      await row
        .locator('td')
        .first()
        .innerText()
        .catch(() => null)
    )?.trim() ?? null;
  const coverage = `priced ${expected.cost_priced_requests}/${expected.requests}`;
  // The narrow layout collapses KPI footnotes via CSS, so the DOM text is the
  // coverage witness; `foundVisible` records whether it is on-screen.
  const domText = (await panel.textContent()) ?? '';
  const visibleText = await panel.innerText();
  return {
    expected: expected.display,
    rowValue,
    coverage: {
      expected: coverage,
      found: domText.includes(coverage),
      foundVisible: visibleText.includes(coverage),
    },
    costMicros: expected.cost_micros,
    ok: rowValue === expected.display && domText.includes(coverage),
  };
}

async function timestampAudit(page, expectedUtc) {
  if (!expectedUtc) return { expectedUtc: null, foundDom: null, foundVisible: null };
  // The narrow layout hides the request-ledger `start` column via CSS, so the
  // DOM value is the consistency witness; `foundVisible` records whether the
  // clock is also on-screen at this width (responsive column hiding is expected).
  const dom = (await page.locator('body').textContent()) ?? '';
  const visible = await page.locator('body').innerText();
  return {
    expectedUtc,
    foundDom: dom.includes(expectedUtc),
    foundVisible: visible.includes(expectedUtc),
  };
}

async function waitForSurface(page, surface) {
  if (surface.scope === 'page') {
    // Investigation page: the research plane is the acceptance surface.
    await page.waitForSelector('[data-testid="research-plane"]', { timeout: 25_000 });
    await page.waitForSelector('[data-testid="research-plane-banner"]', { timeout: 25_000 });
    await page.waitForTimeout(1_200);
    return;
  }
  await page.waitForSelector('[data-testid="sessions-page"]', { timeout: 25_000 });
  await page.waitForSelector('[data-testid="session-list"]', { timeout: 25_000 });

  switch (surface.id) {
    case 'overview':
      await page.waitForSelector('[data-testid="session-waterfall"]', { timeout: 25_000 });
      await page.waitForSelector('[data-testid^="waterfall-row-"]', { timeout: 25_000 });
      await page.waitForSelector('[data-testid="session-diagnostics"]', { timeout: 25_000 });
      break;
    case 'cross-run':
    case 'cross-run-search':
      await page.waitForSelector(
        '[data-testid="session-list"] [data-session-item], [data-testid="sessions-filter-empty"], [data-testid="session-list-empty"]',
        {
          timeout: 25_000,
        },
      );
      break;
    case 'trace':
      await page.waitForSelector('[data-testid="session-trace"] [role="treeitem"]:visible', {
        timeout: 25_000,
      });
      break;
    case 'stats':
      await page.waitForSelector('[data-testid="session-stats"] table tbody tr', {
        timeout: 25_000,
      });
      break;
    case 'trajectory':
      await page.waitForSelector('[data-testid="session-trajectory"]', { timeout: 25_000 });
      await page.waitForSelector(
        '[data-testid="session-trajectory"] button[aria-label*="，"], [data-testid="trajectory-empty"], [data-testid="trajectory-error"]',
        { timeout: 25_000 },
      );
      break;
    case 'inspector':
      await page.waitForSelector('[data-testid="session-inspector"]', { timeout: 25_000 });
      await page.waitForSelector(
        '[data-testid="session-inspector"] li button, [data-testid="inspector-empty"], [data-testid="inspector-error"]',
        { timeout: 25_000 },
      );
      break;
    case 'investigations':
      await page.waitForSelector('[data-testid="research-plane"]', { timeout: 25_000 });
      await page.waitForSelector('[data-testid="research-plane-banner"]', { timeout: 25_000 });
      break;
    default:
      break;
  }
  // Let polled data settle (run-scoped feeds poll; axios/networkidle is brief).
  await page.waitForTimeout(1_200);
}

/**
 * The app shell always probes optional run artifacts (`/db`, `/graph`,
 * `/alerts`, `/snapshots`); the synthetic `live` run has none, so Chromium logs
 * resource 404s that are outside the sessions deck. They are recorded as
 * `ignoredConsoleErrors` instead of failing the evidence run. The cross-run
 * index endpoint is served now, but keep its 404 tolerance for progressive
 * backends (the deck marks the fallback as COMPOSED).
 */
const OPTIONAL_RUN_ARTIFACT_404 =
  /^Failed to load resource: the server responded with a status of 404/;
const OPTIONAL_RUN_ARTIFACT_PATH = /\/api\/runs\/[^/]+\/(db|graph|alerts|snapshots|evidence)(\?|$)/;

function isOptionalArtifactNoise(entry) {
  if (!OPTIONAL_RUN_ARTIFACT_404.test(entry.text)) return false;
  const url = entry.location?.url ?? '';
  return /\/api\/sessions(\?|$)/.test(url) || OPTIONAL_RUN_ARTIFACT_PATH.test(url);
}

function blockingViolations(results) {
  return results.violations.filter(
    (violation) => violation.impact === 'serious' || violation.impact === 'critical',
  );
}

function buildUrl(surface, context) {
  if (surface.scope === 'page') {
    return `${BASE_URL}/investigations#alertId=demo-alert-1`;
  }
  const query = new URLSearchParams();
  if (surface.scope === 'cross') {
    query.set('run', 'all');
    if (surface.search) {
      query.set('q', context.searchToken);
      query.set('sort', 'requests');
    }
  } else {
    query.set('run', RUN);
    if (context.sessionId) query.set('session', context.sessionId);
    if (surface.view !== 'overview') query.set('view', surface.view);
  }
  return `${BASE_URL}/sessions?${query.toString()}`;
}

async function main() {
  mkdirSync(OUT_DIR, { recursive: true });
  const browser = await chromium.launch({ headless: true });
  const apiContext = await browser.newContext({ baseURL: BASE_URL });
  const context = await resolveContext(apiContext.request);
  await apiContext.close();
  if (context.errors.length > 0) {
    console.error('context resolution errors:', context.errors);
  }

  const entries = [];
  for (const viewport of VIEWPORTS) {
    for (const surface of SURFACES) {
      const url = buildUrl(surface, context);
      const browserContext = await browser.newContext({
        viewport: { width: viewport.width, height: viewport.height },
        deviceScaleFactor: 1,
      });
      const page = await browserContext.newPage();
      const consoleErrors = [];
      const ignoredConsoleErrors = [];
      page.on('console', (message) => {
        if (message.type() !== 'error') return;
        const entry = { text: message.text(), location: message.location() };
        if (isOptionalArtifactNoise(entry)) ignoredConsoleErrors.push(entry);
        else consoleErrors.push(entry);
      });
      page.on('pageerror', (error) => {
        consoleErrors.push({ text: `pageerror: ${error.message}` });
      });

      const entry = {
        surface: surface.id,
        view: surface.view,
        scope: surface.scope,
        viewport: `${viewport.width}x${viewport.height}`,
        url,
      };
      try {
        await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 30_000 });
        await waitForSurface(page, surface);

        const overflow = await measureOverflow(page);
        const suffix = `${surface.id}-${viewport.width}x${viewport.height}`;
        const pngPath = join(OUT_DIR, `sessions-${suffix}.png`);
        await page.screenshot({ path: pngPath, fullPage: false });
        let fullPngPath = null;
        if (viewport.width <= 500) {
          fullPngPath = join(OUT_DIR, `sessions-${suffix}-full.png`);
          await page.screenshot({ path: fullPngPath, fullPage: true });
        }

        const axe = await new AxeBuilder({ page }).include('#app-main').analyze();
        const blocking = blockingViolations(axe);
        const axePath = join(OUT_DIR, `axe-harness-${suffix}.json`);
        writeFileSync(
          axePath,
          JSON.stringify(
            {
              url,
              viewport,
              generatedAt: new Date().toISOString(),
              counts: {
                violations: axe.violations.length,
                seriousOrCritical: blocking.length,
                passes: axe.passes.length,
                incomplete: axe.incomplete.length,
              },
              violations: axe.violations,
            },
            null,
            2,
          ),
        );

        const auditCost = surface.id === 'overview' ? await costAudit(page, context) : null;
        const auditStatsCost = surface.id === 'stats' ? await statsCostAudit(page, context) : null;
        const auditTimestamp =
          surface.id === 'overview' || surface.id === 'trajectory'
            ? await timestampAudit(page, context.expectedUtcClock)
            : null;

        Object.assign(entry, {
          screenshot: pngPath,
          fullPageScreenshot: fullPngPath,
          axeResult: axePath,
          overflow,
          overflowOk: overflow.overflowPx <= OVERFLOW_TOLERANCE_PX,
          consoleErrors,
          ignoredConsoleErrors,
          axe: {
            violations: axe.violations.map((violation) => ({
              id: violation.id,
              impact: violation.impact,
              nodes: violation.nodes.map((node) => node.target),
            })),
            seriousOrCritical: blocking.map((violation) => violation.id),
          },
          tree: surface.id === 'trace' ? await treeDepth(page) : null,
          cost: auditCost,
          statsCost: auditStatsCost,
          timestamp: auditTimestamp,
        });
      } catch (error) {
        Object.assign(entry, {
          error: String(error && error.message ? error.message : error),
          consoleErrors,
        });
      } finally {
        await browserContext.close();
      }
      const ok =
        !entry.error &&
        entry.overflowOk === true &&
        entry.consoleErrors.length === 0 &&
        (entry.axe?.seriousOrCritical?.length ?? 0) === 0 &&
        (entry.cost?.unexpected?.length ?? 0) === 0 &&
        (entry.statsCost?.ok === false ? false : true) &&
        (entry.timestamp?.foundDom === false ? false : true) &&
        (entry.tree == null || entry.tree.maxLevel > 1);
      entry.ok = ok;
      entries.push(entry);
      console.log(
        `${ok ? 'PASS' : 'FAIL'} ${entry.surface.padEnd(17)} ${entry.viewport.padEnd(9)} ` +
          `overflow=${entry.overflow?.overflowPx ?? '?'}px consoleErrors=${entry.consoleErrors.length} ` +
          `axeSerious=${entry.axe?.seriousOrCritical?.join(',') || '0'}` +
          (entry.cost
            ? ` cost=${entry.cost.dash}unknown/${entry.cost.total} estimates=${entry.cost.estimates.length}`
            : '') +
          (entry.statsCost ? ` statsCost=${entry.statsCost.ok ? 'ok' : 'MISMATCH'}` : '') +
          (entry.timestamp
            ? ` clock=${entry.timestamp.foundDom ? 'ok' : 'MISMATCH'}${entry.timestamp.foundVisible ? '' : '(hidden@width)'}`
            : '') +
          (entry.tree ? ` tree=${entry.tree.count}/${entry.tree.maxLevel}` : '') +
          (entry.error ? ` error=${entry.error}` : ''),
      );
    }
  }

  const report = {
    kind: 'session-flight-deck-evidence',
    generatedAt: new Date().toISOString(),
    baseUrl: BASE_URL,
    run: RUN,
    timezone: TZ,
    sessionId: context.sessionId,
    api: context,
    tolerancePx: OVERFLOW_TOLERANCE_PX,
    viewports: VIEWPORTS.map((viewport) => `${viewport.width}x${viewport.height}`),
    surfaces: SURFACES.map((surface) => surface.id),
    pass: entries.every((entry) => entry.ok),
    entries,
  };
  const reportPath = join(OUT_DIR, `report-${timestamp()}.json`);
  writeFileSync(reportPath, JSON.stringify(report, null, 2));
  writeFileSync(join(OUT_DIR, 'report.json'), JSON.stringify(report, null, 2));
  await browser.close();

  console.log(`\nreport: ${reportPath}`);
  console.log(`latest: ${join(OUT_DIR, 'report.json')}`);
  console.log(report.pass ? 'EVIDENCE PASS' : 'EVIDENCE FAIL');
  process.exit(report.pass ? 0 : 1);
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
