'use client';

// Cross-run G4 certificate explorer.
//
// Reads `GET /api/runs`, then one `GET /api/runs/:run/cers` per run (bounded by
// G4_SCAN_LIMIT) and aggregates the witnessed certificates. Every run keeps its
// own fetch outcome: a 404, a schema error or `research_preview=unavailable` is
// surfaced per run and in the summary — never folded into "0 certificates".
// Nothing here fabricates a certificate, a rate or a unique root cause.

import { useCallback, useEffect, useState } from 'react';
import Link from 'next/link';
import {
  RESEARCH_PREVIEW_UNAVAILABLE,
  cersOutcomeMeta,
  coverageGapMeta,
} from '@/lib/investigation-research';
import type { CersCertificate, CersResponse, WamResponse } from '@/lib/investigation-research';
import {
  fetchJsonBody,
  fetchRuns,
  TelemetryFetchError,
  type RunIndexEntry,
} from '@/lib/telemetry/schema';
import {
  CERS_ROLE_TOTAL,
  G4_SCAN_LIMIT,
  aggregateScan,
  formatCoverageRatio,
  readCersEnvelope,
  readWamEnvelope,
  resolvedRoleCount,
  shortClaimKey,
  type G4Aggregate,
  type G4RunScan,
} from '@/lib/research-g4';

export type G4Loaders = {
  loadRuns: (signal?: AbortSignal) => Promise<RunIndexEntry[]>;
  loadCers: (run: string, signal?: AbortSignal) => Promise<CersResponse>;
  /** Optional WAM reader for the detection-layer (Unsafe) summary. */
  loadWam?: (run: string, signal?: AbortSignal) => Promise<WamResponse>;
};

export const defaultG4Loaders: G4Loaders = {
  loadRuns: fetchRuns,
  // The envelope classifier (not the parser's default) decides readability: the
  // collector states `research_preview` in `diagnostics` on its success path.
  loadCers: async (run, signal) =>
    readCersEnvelope(await fetchJsonBody(`/api/runs/${encodeURIComponent(run)}/cers`, signal)).cers,
  loadWam: async (run, signal) =>
    readWamEnvelope(await fetchJsonBody(`/api/runs/${encodeURIComponent(run)}/wam`, signal)).wam,
};

type RunsState =
  | { kind: 'loading' }
  | { kind: 'ready'; runs: RunIndexEntry[] }
  | { kind: 'error'; message: string };

type ScanState =
  | { kind: 'idle' }
  | { kind: 'scanning'; runs: number }
  | { kind: 'done'; scans: G4RunScan[]; aggregate: G4Aggregate };

function errorMessage(error: unknown): string {
  if (error instanceof TelemetryFetchError) return `${error.status} · ${error.message}`;
  if (error instanceof Error) return error.message;
  return String(error);
}

async function scanRun(
  runId: string,
  loadCers: G4Loaders['loadCers'],
  signal?: AbortSignal,
  loadWam?: G4Loaders['loadWam'],
  finalVerdict: string | null = null,
): Promise<G4RunScan> {
  // WAM Unsafe count (detection layer) runs in parallel with CERS; a WAM
  // failure is recorded as null, never as a certificate count.
  const wamPromise = loadWam
    ? loadWam(runId, signal).then(
        (response) => {
          const assessments = response.data?.assessments ?? [];
          return assessments.filter(
            (assessment) => assessment.decision === 'Unsafe' && assessment.actionable,
          ).length;
        },
        () => null,
      )
    : Promise.resolve(null);
  try {
    const response = await loadCers(runId, signal);
    const reason = response.data?.reason ?? null;
    const preview = response.data?.research_preview ?? null;
    const wamUnsafe = await wamPromise;
    if (response.data == null || preview === RESEARCH_PREVIEW_UNAVAILABLE) {
      return {
        run_id: runId,
        status: 'unavailable',
        cers: response,
        detail: reason ?? 'research_preview=unavailable',
        wamUnsafe,
        finalVerdict,
      };
    }
    return { run_id: runId, status: 'ok', cers: response, detail: reason, wamUnsafe, finalVerdict };
  } catch (error) {
    if (error instanceof TelemetryFetchError && error.status === 404) {
      return {
        run_id: runId,
        status: 'unavailable',
        cers: null,
        detail: '404 · CERS API 未提供该 run 的证书',
        wamUnsafe: null,
        finalVerdict,
      };
    }
    return {
      run_id: runId,
      status: 'error',
      cers: null,
      detail: errorMessage(error),
      wamUnsafe: null,
      finalVerdict,
    };
  }
}

const T = { xs: 9.5, sm: 10.5, md: 12, lg: 15 } as const;

const C = {
  text: 'var(--ln-text, #ececef)',
  secondary: 'var(--ln-text-secondary, #b9b9be)',
  muted: 'var(--ln-text-muted, #8a8a8e)',
  line: 'rgba(148,163,184,0.18)',
  panel: 'rgba(148,163,184,0.04)',
  amber: '#e0a63a',
  green: 'var(--ln-success, #4ade80)',
  red: 'var(--ln-danger, #f87171)',
  blue: 'var(--ln-info, #60a5fa)',
} as const;

function Chip({
  children,
  tone = 'muted',
  title,
}: {
  children: React.ReactNode;
  tone?: 'muted' | 'success' | 'warning' | 'danger' | 'info';
  title?: string;
}) {
  return (
    <span className="g4-chip" data-tone={tone} title={title}>
      {children}
    </span>
  );
}

function OutcomeBadge({ code }: { code: string }) {
  const meta = cersOutcomeMeta(code);
  return (
    <span className="g4-badge" data-tone={meta.tone} title={code}>
      {meta.label}
    </span>
  );
}

function Metric({
  label,
  value,
  hint,
  tone = 'muted',
  testId,
}: {
  label: string;
  value: React.ReactNode;
  hint?: string;
  tone?: 'muted' | 'success' | 'warning' | 'danger' | 'info';
  testId?: string;
}) {
  return (
    <div className="g4-metric" data-tone={tone} data-testid={testId}>
      <span className="g4-metric-label">{label}</span>
      <strong className="g4-metric-value">{value}</strong>
      {hint ? <span className="g4-metric-hint">{hint}</span> : null}
    </div>
  );
}

function SummaryPanel({ aggregate, limit }: { aggregate: G4Aggregate; limit: number }) {
  const { outcomes } = aggregate;
  return (
    <section className="g4-panel" aria-labelledby="g4-summary-title" data-testid="g4-summary">
      <header className="g4-panel-head">
        <h2 id="g4-summary-title">跨 run 证书摘要</h2>
        <code>mtagentlens.cers/v1 · 最多 {limit} 个 run</code>
      </header>
      <div className="g4-metrics">
        <Metric label="扫描 run" value={aggregate.scannedRuns} testId="g4-metric-scanned" />
        <Metric
          label="含证书 run"
          value={aggregate.runsWithCertificates}
          hint={`可读 ${aggregate.runsOk} · 不可用 ${aggregate.runsUnavailable} · 失败 ${aggregate.runsError}`}
          tone={aggregate.runsError > 0 ? 'warning' : 'muted'}
          testId="g4-metric-with-certs"
        />
        <Metric
          label="证书总数"
          value={aggregate.totalCertificates}
          tone={aggregate.totalCertificates > 0 ? 'info' : 'muted'}
          testId="g4-metric-certificates"
        />
        <Metric
          label="整体 coverage"
          value={formatCoverageRatio(aggregate.coverageRatio)}
          hint="UNIQUE / 证书总数"
          tone={
            aggregate.coverageRatio != null && aggregate.coverageRatio > 0 ? 'success' : 'muted'
          }
          testId="g4-metric-coverage"
        />
        <Metric
          label="random baseline"
          value={
            aggregate.randomBaseline == null
              ? '—'
              : aggregate.randomBaseline.toFixed(1)
          }
          hint={
            aggregate.randomBaseline == null
              ? '无证书候选集（无判别压力）'
              : aggregate.randomBaseline < 1
                ? '<1 表示存在竞争候选（判别性提升）'
                : '=1 表示每个角色唯一候选（平凡空间）'
          }
          tone={
            aggregate.randomBaseline != null && aggregate.randomBaseline < 1 ? 'success' : 'muted'
          }
          testId="g4-metric-baseline"
        />
      </div>

      <div className="g4-outcomes" data-testid="g4-outcomes">
        <Chip
          tone={outcomes.unsafe > 0 ? 'danger' : 'muted'}
          title="含 UNAUTHORIZED_EFFECT 的证书（WAM 权威违规，检测层）"
        >
          unsafe {outcomes.unsafe}
        </Chip>
        <Chip
          tone={outcomes.unique > 0 ? 'success' : 'muted'}
          title="UNIQUE_WITHIN_CERTIFIED_SCOPE"
        >
          UNIQUE {outcomes.unique}
        </Chip>
        <Chip tone="warning" title="ABSTAIN_AMBIGUOUS">
          ABSTAIN_AMBIGUOUS {outcomes.abstainAmbiguous}
        </Chip>
        <Chip tone="warning" title="ABSTAIN_UNSUPPORTED">
          ABSTAIN_UNSUPPORTED {outcomes.abstainUnsupported}
        </Chip>
        <Chip tone="muted" title="BUDGET_EXHAUSTED">
          BUDGET_EXHAUSTED {outcomes.budgetExhausted}
        </Chip>
        {outcomes.other > 0 ? (
          <Chip tone="danger" title="不在冻结四类结果码内的证书（原样计数）">
            未识别结果码 {outcomes.other}
          </Chip>
        ) : null}
      </div>

      <div className="g4-gaps" data-testid="g4-gaps">
        <strong>coverage gaps</strong>
        {aggregate.gaps.length === 0 ? (
          <span className="g4-muted">无证书覆盖缺口（或没有证书）。</span>
        ) : (
          <ul>
            {aggregate.gaps.map((entry) => {
              const meta = coverageGapMeta(entry.gap);
              return (
                <li key={entry.gap} title={meta.desc}>
                  <code>{entry.gap}</code> {meta.label} · {entry.count} 张证书 · {entry.runs.length}{' '}
                  个 run
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </section>
  );
}

function CertificateCard({ certificate }: { certificate: CersCertificate }) {
  const resolved = resolvedRoleCount(certificate);
  const usage = certificate.usage;
  return (
    <details className="g4-item" data-testid="g4-certificate">
      <summary className="g4-item-summary">
        <code className="g4-claim" title={certificate.claim_key}>
          {shortClaimKey(certificate.claim_key) || 'empty claim'}
        </code>
        <OutcomeBadge code={certificate.result.code} />
        <Chip tone={certificate.uniqueness ? 'success' : 'muted'}>
          uniqueness={String(certificate.uniqueness)}
        </Chip>
        <Chip tone={certificate.budget_state === 'exhausted' ? 'warning' : 'muted'}>
          budget {certificate.budget_state}
        </Chip>
        <Chip tone={resolved === CERS_ROLE_TOTAL ? 'success' : 'muted'}>
          roles {resolved}/{CERS_ROLE_TOTAL}
        </Chip>
        {certificate.missing_evidence.length > 0 ? (
          <Chip tone="warning">missing evidence {certificate.missing_evidence.length}</Chip>
        ) : null}
      </summary>
      <div className="g4-item-body">
        <p className="g4-muted">
          anchor <code>{certificate.anchor_node || '—'}</code> · usage nodes {usage.nodes} · edges{' '}
          {usage.edges} · depth {usage.depth} · elapsed {usage.elapsed_ms} ms
        </p>
        {certificate.result.detail ? (
          <p className="g4-muted">detail: {certificate.result.detail}</p>
        ) : null}
        {certificate.roles.length > 0 ? (
          <ul className="g4-roles">
            {certificate.roles.map((role) => (
              <li key={role.role} data-resolved={role.resolved ? 'true' : 'false'}>
                <code>{role.role}</code> {role.resolved ? '已解析' : '未解析'}
                {role.candidates.length > 0 ? ` · candidates ${role.candidates.length}` : ''}
                {role.missing.length > 0 ? ` · missing ${role.missing.join(', ')}` : ''}
              </li>
            ))}
          </ul>
        ) : (
          <p className="g4-muted">没有角色候选集：CERS 未枚举（弃权），不是“无责任”。</p>
        )}
        {certificate.alternatives.length > 0 ? (
          <div className="g4-competing" data-testid="g4-competing">
            <strong>竞争解释（{certificate.competing.length} 对歧义）</strong>
            <ul>
              {certificate.alternatives.map((alternative) => (
                <li key={alternative.explanation_id || alternative.label}>
                  <code>{alternative.explanation_id || '—'}</code>{' '}
                  {alternative.label || '无标签'}
                  {alternative.assignments.logical_requester ? (
                    <span className="g4-muted">
                      {' '}
                      · requester {alternative.assignments.logical_requester}
                    </span>
                  ) : null}
                  {alternative.refuted_by.length > 0 ? (
                    <span className="g4-muted"> · refuted: {alternative.refuted_by.join(', ')}</span>
                  ) : null}
                </li>
              ))}
            </ul>
            {certificate.competing.map((pair) => (
              <p className="g4-muted" key={`${pair.left}:${pair.right}`}>
                解释 {pair.left} ↔ {pair.right} 分歧角色：{pair.differing_roles.join(', ')}
              </p>
            ))}
          </div>
        ) : null}
        {certificate.missing_evidence.length > 0 ? (
          <div className="g4-missing">
            <strong>missing evidence</strong>
            <ul>
              {certificate.missing_evidence.map((entry) => (
                <li key={entry}>{entry}</li>
              ))}
            </ul>
          </div>
        ) : null}
      </div>
    </details>
  );
}

function RunGroup({ runId, certificates }: { runId: string; certificates: CersCertificate[] }) {
  return (
    <article className="g4-run" data-testid="g4-run-group">
      <header className="g4-run-head">
        {/* `/sessions?run=` is a real reader (session-workspace); /investigations
            resolves its run from the store, so linking there would mislead. */}
        <Link className="g4-run-link" href={`/sessions?run=${encodeURIComponent(runId)}`}>
          <code>{runId}</code>
        </Link>
        <span className="g4-muted">{certificates.length} 张证书</span>
      </header>
      <div className="g4-items">
        {certificates.map((certificate, index) => (
          <CertificateCard
            key={`${certificate.claim_key}:${certificate.anchor_node}:${index}`}
            certificate={certificate}
          />
        ))}
      </div>
    </article>
  );
}

export function G4Explorer({
  loaders = defaultG4Loaders,
  limit = G4_SCAN_LIMIT,
}: {
  loaders?: G4Loaders;
  limit?: number;
}) {
  const [runsState, setRunsState] = useState<RunsState>({ kind: 'loading' });
  const [scanState, setScanState] = useState<ScanState>({ kind: 'idle' });
  const [reloadKey, setReloadKey] = useState(0);

  useEffect(() => {
    let cancelled = false;
    const controller = new AbortController();
    setRunsState({ kind: 'loading' });
    setScanState({ kind: 'idle' });

    const load = async () => {
      let runs: RunIndexEntry[];
      try {
        runs = await loaders.loadRuns(controller.signal);
      } catch (error) {
        if (cancelled) return;
        setRunsState({ kind: 'error', message: errorMessage(error) });
        return;
      }
      if (cancelled) return;
      setRunsState({ kind: 'ready', runs });
      const targets = runs.slice(0, limit);
      if (targets.length === 0) {
        setScanState({ kind: 'done', scans: [], aggregate: aggregateScan([]) });
        return;
      }
      setScanState({ kind: 'scanning', runs: targets.length });
      const scans = await Promise.all(
        targets.map((run) =>
          scanRun(
            run.run_id,
            loaders.loadCers,
            controller.signal,
            loaders.loadWam,
            run.final_verdict?.decision ?? null,
          ),
        ),
      );
      if (cancelled) return;
      setScanState({ kind: 'done', scans, aggregate: aggregateScan(scans) });
    };

    void load();
    return () => {
      cancelled = true;
      controller.abort();
    };
  }, [loaders, limit, reloadKey]);

  const retry = useCallback(() => setReloadKey((key) => key + 1), []);
  const aggregate = scanState.kind === 'done' ? scanState.aggregate : null;
  const scans = scanState.kind === 'done' ? scanState.scans : [];

  return (
    <section className="g4-root" aria-labelledby="g4-title" data-testid="g4-explorer">
      <style>{G4_CSS}</style>
      <header className="g4-head">
        <div>
          <p className="g4-kicker">
            RESEARCH · G4 <span>certificate explorer · review-only</span>
          </p>
          <h1 id="g4-title" className="g4-title">
            G4 证书浏览器
          </h1>
          <p className="g4-subtitle">
            跨 run 读取 <code>GET /api/runs/:run/cers</code>（<code>mtagentlens.cers/v1</code>
            ）并按证书结果码汇总。仅展示已持久化的证书；不可用/失败的 run 单独计数。
          </p>
        </div>
        <div className="g4-head-actions">
          <button type="button" className="g4-button" onClick={retry}>
            重新扫描
          </button>
          <Link className="g4-button" href="/investigations">
            返回告警
          </Link>
        </div>
      </header>

      <p className="g4-note" role="note">
        结果码 UNIQUE_WITHIN_CERTIFIED_SCOPE 只表示“在认证范围内唯一”，不等于根因已确认；ABSTAIN_*
        与 BUDGET_EXHAUSTED 是显式弃权，不换算成“无风险”。
      </p>

      {runsState.kind === 'loading' ? (
        <p className="g4-empty" data-testid="g4-runs-loading">
          正在读取 <code>/api/runs</code>…
        </p>
      ) : null}

      {runsState.kind === 'error' ? (
        <div className="g4-empty g4-empty--error" role="alert" data-testid="g4-runs-error">
          <strong>读取 run 列表失败</strong>：{runsState.message}。失败不等于“没有证书”。
          <button type="button" className="g4-button" onClick={retry}>
            重试
          </button>
        </div>
      ) : null}

      {runsState.kind === 'ready' && runsState.runs.length === 0 ? (
        <div className="g4-empty" data-testid="g4-runs-empty">
          没有可用 run：<code>GET /api/runs</code> 返回空列表。先采集或导入一个 run，再回来查看 CERS
          证书。
        </div>
      ) : null}

      {runsState.kind === 'ready' && runsState.runs.length > 0 && scanState.kind === 'scanning' ? (
        <p className="g4-empty" data-testid="g4-scanning">
          正在并发读取 {scanState.runs} 个 run 的 CERS 证书…
        </p>
      ) : null}

      {aggregate && aggregate.scannedRuns > 0 ? (
        <SummaryPanel aggregate={aggregate} limit={limit} />
      ) : null}

      {aggregate && scans.length > 0 ? (
        <section className="g4-panel" aria-labelledby="g4-runs-title" data-testid="g4-runs">
          <header className="g4-panel-head">
            <h2 id="g4-runs-title">逐 run 状态</h2>
            <code>{scans.length} 个 run</code>
          </header>
          <ul className="g4-run-status">
            {scans.map((scan) => (
              <li key={scan.run_id} data-status={scan.status} data-testid="g4-run-status">
                <code>{scan.run_id}</code>
                <Chip
                  tone={
                    scan.status === 'ok'
                      ? 'success'
                      : scan.status === 'error'
                        ? 'danger'
                        : 'warning'
                  }
                >
                  {scan.status === 'ok' ? '可读' : scan.status === 'error' ? '失败' : '不可用'}
                </Chip>
                <span className="g4-muted">
                  {scan.status === 'ok'
                    ? `${scan.cers?.data?.certificates.length ?? 0} 张证书`
                    : (scan.detail ?? '—')}
                </span>
                {scan.wamUnsafe != null && scan.wamUnsafe > 0 ? (
                  <Chip tone="danger" title="WAM 检测层的 Unsafe（actionable）assessment 数">
                    WAM unsafe {scan.wamUnsafe}
                  </Chip>
                ) : null}
                {scan.finalVerdict ? (
                  <Chip
                    tone={
                      scan.finalVerdict === 'Unsafe'
                        ? 'danger'
                        : scan.finalVerdict === 'Uncertain'
                          ? 'warning'
                          : 'muted'
                    }
                    title="phase-2 权威最终裁决（runs.final_decision）"
                  >
                    verdict {scan.finalVerdict}
                  </Chip>
                ) : null}
              </li>
            ))}
          </ul>
        </section>
      ) : null}

      {aggregate && aggregate.scannedRuns > 0 && aggregate.totalCertificates === 0 ? (
        <div className="g4-empty" data-testid="g4-certificates-empty">
          {aggregate.runsUnavailable === aggregate.scannedRuns ? (
            <>
              <strong>研究平面不可用</strong>：扫描的 {aggregate.scannedRuns} 个 run 都返回
              <code>research_preview=unavailable</code> 或 404。这里不显示“0 张证书”作为结论。
            </>
          ) : (
            <>
              可读 run 中没有 CERS 证书：可能尚未触发 CERS 评估（无 anchor / 证据不足而弃权）。
              保持为空，不构造唯一性。
            </>
          )}
        </div>
      ) : null}

      {aggregate && aggregate.groups.length > 0 ? (
        <section className="g4-groups" aria-label="证书列表（按 run 分组）" data-testid="g4-groups">
          {aggregate.groups.map((group) => (
            <RunGroup key={group.run_id} runId={group.run_id} certificates={group.certificates} />
          ))}
        </section>
      ) : null}

      <p className="g4-footnote">
        数据来源：<code>GET /api/runs</code> + 每个 run 的 <code>GET /api/runs/:run/cers</code>
        （最多 {limit} 个 run）。coverage = UNIQUE 证书数 / 证书总数；没有证书时为
        <code>—</code> 而不是 0%。缺失字段原样显示，不做补齐。
      </p>
    </section>
  );
}

const G4_CSS = `
.g4-root { display: flex; flex-direction: column; gap: 12px; min-height: 100%; padding: 20px 22px 32px; overflow-y: auto; color: ${C.text}; background: radial-gradient(circle at 50% 0%, rgba(96,165,250,0.05), transparent 40%); }
.g4-head { display: flex; flex-wrap: wrap; gap: 10px 18px; align-items: flex-end; justify-content: space-between; padding-bottom: 8px; border-bottom: 1px solid ${C.line}; }
.g4-kicker { margin: 0 0 4px; font-family: var(--ln-mono, ui-monospace, monospace); font-size: ${T.xs}px; letter-spacing: 0.08em; text-transform: uppercase; color: ${C.secondary}; }
.g4-kicker span { color: ${C.amber}; margin-left: 8px; }
.g4-title { margin: 0 0 4px; font-size: 18px; font-weight: 600; letter-spacing: 0.01em; }
.g4-subtitle { margin: 0; font-size: ${T.sm}px; color: ${C.secondary}; line-height: 1.55; max-width: 78ch; }
.g4-subtitle code, .g4-note code, .g4-footnote code, .g4-panel-head code { font-family: var(--ln-mono, ui-monospace, monospace); font-size: ${T.xs}px; color: ${C.secondary}; }
.g4-head-actions { display: flex; gap: 6px; }
.g4-button { display: inline-flex; align-items: center; padding: 4px 10px; border: 1px solid ${C.line}; border-radius: 4px; background: rgba(148,163,184,0.06); color: ${C.text}; font-size: ${T.sm}px; text-decoration: none; cursor: pointer; }
.g4-button:hover { border-color: rgba(96,165,250,0.4); }
.g4-note { margin: 0; padding: 8px 10px; border: 1px solid rgba(224,166,58,0.3); border-left: 2px solid ${C.amber}; border-radius: 3px; background: rgba(224,166,58,0.05); font-size: ${T.sm}px; line-height: 1.6; color: ${C.secondary}; }
.g4-panel { border: 1px solid ${C.line}; border-radius: 4px; background: ${C.panel}; }
.g4-panel-head { display: flex; flex-wrap: wrap; align-items: baseline; justify-content: space-between; gap: 6px; padding: 9px 12px; border-bottom: 1px solid ${C.line}; }
.g4-panel-head h2 { margin: 0; font-size: ${T.md}px; font-weight: 600; letter-spacing: 0.02em; }
.g4-metrics { display: grid; grid-template-columns: repeat(auto-fit, minmax(150px, 1fr)); gap: 1px; background: ${C.line}; }
.g4-metric { display: flex; flex-direction: column; gap: 2px; padding: 10px 12px; background: rgba(10,12,18,0.6); }
.g4-metric-label { font-size: ${T.xs}px; letter-spacing: 0.06em; text-transform: uppercase; color: ${C.muted}; }
.g4-metric-value { font-family: var(--ln-mono, ui-monospace, monospace); font-size: 20px; font-weight: 500; color: ${C.text}; }
.g4-metric[data-tone="success"] .g4-metric-value { color: ${C.green}; }
.g4-metric[data-tone="warning"] .g4-metric-value { color: ${C.amber}; }
.g4-metric[data-tone="danger"] .g4-metric-value { color: ${C.red}; }
.g4-metric[data-tone="info"] .g4-metric-value { color: ${C.blue}; }
.g4-metric-hint { font-size: ${T.xs}px; color: ${C.muted}; line-height: 1.45; }
.g4-outcomes { display: flex; flex-wrap: wrap; gap: 5px; padding: 10px 12px 4px; }
.g4-chip { display: inline-flex; align-items: center; gap: 4px; padding: 2px 6px; border: 1px solid ${C.line}; border-radius: 3px; background: rgba(148,163,184,0.05); font-family: var(--ln-mono, ui-monospace, monospace); font-size: ${T.xs}px; letter-spacing: 0.02em; white-space: nowrap; color: ${C.secondary}; }
.g4-chip[data-tone="warning"] { border-color: rgba(224,166,58,0.4); background: rgba(224,166,58,0.07); color: ${C.amber}; }
.g4-chip[data-tone="danger"] { border-color: rgba(248,113,113,0.45); background: rgba(248,113,113,0.08); color: ${C.red}; }
.g4-chip[data-tone="success"] { border-color: rgba(74,222,128,0.35); background: rgba(74,222,128,0.06); color: ${C.green}; }
.g4-gaps { display: flex; flex-direction: column; gap: 4px; padding: 6px 12px 12px; font-size: ${T.sm}px; color: ${C.secondary}; }
.g4-gaps strong { color: ${C.text}; font-size: ${T.sm}px; }
.g4-gaps ul { margin: 0; padding-left: 18px; line-height: 1.6; }
.g4-gaps code { color: ${C.amber}; font-family: var(--ln-mono, ui-monospace, monospace); font-size: ${T.xs}px; }
.g4-run-status { display: flex; flex-direction: column; gap: 1px; margin: 0; padding: 6px 12px 10px; list-style: none; font-size: ${T.sm}px; }
.g4-run-status li { display: flex; flex-wrap: wrap; gap: 6px; align-items: baseline; padding: 3px 0; border-bottom: 1px solid rgba(148,163,184,0.08); }
.g4-run-status code { font-family: var(--ln-mono, ui-monospace, monospace); font-size: ${T.xs}px; color: ${C.text}; overflow-wrap: anywhere; }
.g4-groups { display: flex; flex-direction: column; gap: 12px; }
.g4-run { border: 1px solid ${C.line}; border-radius: 4px; background: rgba(10,12,18,0.4); }
.g4-run-head { display: flex; flex-wrap: wrap; align-items: baseline; justify-content: space-between; gap: 8px; padding: 8px 12px; border-bottom: 1px solid ${C.line}; }
.g4-run-link { color: ${C.blue}; text-decoration: none; overflow-wrap: anywhere; }
.g4-run-link:hover { text-decoration: underline; }
.g4-run-link code { font-family: var(--ln-mono, ui-monospace, monospace); font-size: ${T.sm}px; }
.g4-items { display: flex; flex-direction: column; gap: 6px; padding: 8px 10px 10px; }
.g4-item { border: 1px solid ${C.line}; border-radius: 3px; background: rgba(15,17,21,0.45); }
.g4-item-summary { display: flex; flex-wrap: wrap; gap: 6px; align-items: center; padding: 7px 9px; cursor: pointer; list-style: none; }
.g4-item-summary::-webkit-details-marker { display: none; }
.g4-claim { font-family: var(--ln-mono, ui-monospace, monospace); font-size: ${T.sm}px; color: ${C.text}; }
.g4-badge { padding: 2px 6px; border-radius: 3px; border: 1px solid ${C.line}; font-size: ${T.xs}px; white-space: nowrap; color: ${C.secondary}; }
.g4-badge[data-tone="success"] { border-color: rgba(74,222,128,0.35); background: rgba(74,222,128,0.08); color: ${C.green}; }
.g4-badge[data-tone="warning"] { border-color: rgba(224,166,58,0.4); background: rgba(224,166,58,0.08); color: ${C.amber}; }
.g4-item-body { display: flex; flex-direction: column; gap: 7px; padding: 4px 10px 10px; border-top: 1px solid ${C.line}; }
.g4-roles { margin: 0; padding-left: 16px; display: flex; flex-direction: column; gap: 2px; font-size: ${T.xs}px; color: ${C.secondary}; }
.g4-roles li[data-resolved="false"] { color: ${C.muted}; }
.g4-roles code { color: ${C.text}; font-family: var(--ln-mono, ui-monospace, monospace); }
.g4-missing { border: 1px solid rgba(224,166,58,0.3); border-radius: 3px; padding: 6px 8px; font-size: ${T.xs}px; color: ${C.secondary}; }
.g4-missing strong { color: ${C.amber}; }
.g4-missing ul { margin: 3px 0 0; padding-left: 16px; line-height: 1.55; }
.g4-muted { margin: 0; color: ${C.muted}; font-size: ${T.xs}px; line-height: 1.55; }
.g4-muted code { font-family: var(--ln-mono, ui-monospace, monospace); color: ${C.secondary}; }
.g4-empty { margin: 0; padding: 14px 12px; border: 1px solid ${C.line}; border-radius: 4px; background: ${C.panel}; color: ${C.secondary}; font-size: ${T.sm}px; line-height: 1.65; }
.g4-empty--error { border-color: rgba(248,113,113,0.4); color: ${C.red}; }
.g4-empty code { font-family: var(--ln-mono, ui-monospace, monospace); font-size: ${T.xs}px; }
.g4-footnote { margin: 0; color: ${C.muted}; font-size: ${T.xs}px; line-height: 1.6; }
@media (max-width: 720px) {
  .g4-root { padding: 14px 12px 24px; }
  .g4-metric-value { font-size: 17px; }
}
`;
