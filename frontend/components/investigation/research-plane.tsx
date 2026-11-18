'use client';

import { useEffect, useState } from 'react';
import Link from 'next/link';
import {
  fetchJsonBody,
  TelemetryFetchError,
} from '@/lib/telemetry/schema';
import {
  CERS_ROLES,
  CERS_SCHEMA,
  RESEARCH_BANNER,
  RESEARCH_PREVIEW_G0_ONLY,
  RESEARCH_PREVIEW_UNAVAILABLE,
  WAM_SCHEMA,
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
  type CersCertificate,
  type CersResponse,
  type CoverageCertificate,
  type WamAssessment,
  type WamResponse,
} from '@/lib/investigation-research';

export type ResearchPlaneLoaders = {
  loadWam: (run: string, signal?: AbortSignal) => Promise<WamResponse>;
  loadCers: (run: string, signal?: AbortSignal) => Promise<CersResponse>;
};

export const defaultResearchPlaneLoaders: ResearchPlaneLoaders = {
  loadWam: async (run, signal) =>
    parseWamResponse(await fetchJsonBody(`/api/runs/${encodeURIComponent(run)}/wam`, signal)),
  loadCers: async (run, signal) =>
    parseCersResponse(await fetchJsonBody(`/api/runs/${encodeURIComponent(run)}/cers`, signal)),
};

type SourceState<T> =
  | { kind: 'loading' }
  | { kind: 'ready'; value: T }
  | { kind: 'missing' }
  | { kind: 'error'; message: string };

function isMissing(error: unknown): boolean {
  return error instanceof TelemetryFetchError && error.status === 404;
}

function useSource<T>(
  run: string,
  load: (run: string, signal?: AbortSignal) => Promise<T>,
): SourceState<T> {
  const [state, setState] = useState<SourceState<T>>({ kind: 'loading' });
  useEffect(() => {
    let cancelled = false;
    const controller = new AbortController();
    setState({ kind: 'loading' });
    load(run, controller.signal)
      .then((value) => {
        if (!cancelled) setState({ kind: 'ready', value });
      })
      .catch((error: unknown) => {
        if (cancelled) return;
        if (isMissing(error)) setState({ kind: 'missing' });
        else {
          setState({
            kind: 'error',
            message: error instanceof Error ? error.message : String(error),
          });
        }
      });
    return () => {
      cancelled = true;
      controller.abort();
    };
  }, [run, load]);
  return state;
}

const T = {
  xs: 9.5,
  sm: 10.5,
  md: 12,
  lg: 14,
} as const;

const C = {
  text: 'var(--ln-text, #ececef)',
  secondary: 'var(--ln-text-secondary, #b9b9be)',
  muted: 'var(--ln-text-secondary, #a6a6ac)',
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
  const color =
    tone === 'success'
      ? C.green
      : tone === 'warning'
        ? C.amber
        : tone === 'danger'
          ? C.red
          : tone === 'info'
            ? C.blue
            : C.secondary;
  return (
    <span className="rp-chip" data-tone={tone} title={title} style={{ color }}>
      {children}
    </span>
  );
}

function CoverageBlock({
  coverage,
  testId,
}: {
  coverage: CoverageCertificate;
  testId?: string;
}) {
  const complete = coverage.gaps.length === 0 && !coverage.truncated && !coverage.scope_reduced;
  return (
    <div className="rp-coverage" data-testid={testId}>
      <div className="rp-row rp-row--wrap">
        <Chip tone={complete ? 'success' : 'warning'}>
          {complete ? 'coverage complete' : `coverage gaps ${coverage.gaps.length}`}
        </Chip>
        <Chip>nodes {coverage.nodes}</Chip>
        <Chip>edges {coverage.edges}</Chip>
        {coverage.truncated ? <Chip tone="warning">window truncated</Chip> : null}
        {coverage.scope_reduced ? <Chip tone="warning">scope reduced</Chip> : null}
      </div>
      {coverage.gaps.length > 0 ? (
        <ul className="rp-gap-list">
          {coverage.gaps.map((gap) => {
            const meta = coverageGapMeta(gap);
            return (
              <li key={gap} title={meta.desc}>
                <code>{gap}</code> {meta.label}
              </li>
            );
          })}
        </ul>
      ) : null}
    </div>
  );
}

function EvidenceRef({ run, evidenceId }: { run: string; evidenceId: string }) {
  const reference = evidenceId;
  const link = evidenceLink(run, reference);
  if (link.kind === 'session' && link.href) {
    return (
      <Link className="rp-evidence-link" href={link.href} data-testid="research-evidence-link">
        {reference}
      </Link>
    );
  }
  return (
    <span
      className="rp-evidence-no-link"
      data-testid={link.kind === 'span' ? 'research-span-ref' : 'research-no-telemetry-link'}
      title={link.label}
    >
      {reference} <em>{link.label}</em>
    </span>
  );
}

function StageRail({ stages }: { stages: string[] }) {
  return (
    <ol className="rp-stages" aria-label="WAM 六阶段见证状态">
      {WAM_STAGES.map((stage) => {
        const witnessed = stages.includes(stage.code);
        return (
          <li
            key={stage.code}
            className="rp-stage"
            data-witnessed={witnessed ? 'true' : 'false'}
            data-testid="research-wam-stage"
            title={stage.desc}
          >
            <span className="rp-stage-short">{stage.short}</span>
            <span className="rp-stage-label">{stage.label}</span>
            <span className="rp-stage-state">{witnessed ? '已见证' : '未见证'}</span>
          </li>
        );
      })}
    </ol>
  );
}

function WamAssessmentCard({
  run,
  assessment,
  index,
}: {
  run: string;
  assessment: WamAssessment;
  index: number;
}) {
  const open = index === 0;
  return (
    <details className="rp-item" data-testid="research-wam-assessment" open={open}>
      <summary className="rp-item-summary">
        <span className="rp-item-index">#{index + 1}</span>
        <code className="rp-claim">{assessment.claim_key || 'empty claim'}</code>
        <Chip>rev {assessment.revision}</Chip>
        <Chip tone={assessment.decision === 'Unsafe' ? 'danger' : 'muted'}>
          decision {assessment.decision}
        </Chip>
        <Chip tone={assessment.actionable ? 'danger' : 'success'}>
          {assessment.actionable ? 'actionable=true（异常）' : 'actionable=false'}
        </Chip>
        {assessment.evicted ? <Chip tone="warning">evicted</Chip> : null}
        <span className="rp-item-progress">
          {assessment.stages.length}/{WAM_STAGES.length} stages · {assessment.witnesses.length} witnesses
        </span>
      </summary>
      <div className="rp-item-body">
        <StageRail stages={assessment.stages} />
        <div className="rp-row rp-row--wrap">
          {assessment.rules.length > 0 ? (
            assessment.rules.map((rule) => {
              const meta = ruleMeta(rule);
              return (
                <Chip key={rule} tone={meta.reviewOnly ? 'muted' : 'warning'}>
                  {meta.label}
                  {meta.reviewOnly ? ' · review-only' : ''}
                </Chip>
              );
            })
          ) : (
            <Chip tone="muted">未触发规则</Chip>
          )}
          {assessment.scope_reduced ? <Chip tone="warning">scope reduced</Chip> : null}
        </div>

        {assessment.witnesses.length > 0 ? (
          <div className="rp-table-wrap" tabIndex={0} aria-label="证据表格（可横向滚动）">
            <table className="rp-table">
              <caption className="rp-sr-only">WAM 阶段见证</caption>
              <thead>
                <tr>
                  <th scope="col">stage</th>
                  <th scope="col">witness kind</th>
                  <th scope="col">witness id</th>
                  <th scope="col">evidence</th>
                </tr>
              </thead>
              <tbody>
                {assessment.witnesses.map((witness) => (
                  <tr key={`${witness.stage}:${witness.witness_id}`}>
                    <td>{stageMeta(witness.stage).short}</td>
                    <td>{witness.witness_kind}</td>
                    <td>
                      <code>{witness.witness_id}</code>
                    </td>
                    <td className="rp-evidence-cell">
                      {witness.evidence_refs.length === 0 ? (
                        <span className="rp-evidence-no-link">无 evidence ref</span>
                      ) : (
                        witness.evidence_refs.map((reference) => (
                          <EvidenceRef key={reference} run={run} evidenceId={reference} />
                        ))
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ) : (
          <p className="rp-empty">该 assessment 没有 typed witness（不应出现；保持原样展示）。</p>
        )}

        {assessment.authority ? (
          <div className="rp-authority">
            <strong>AuthoritySnapshot</strong> <code>{assessment.authority.snapshot_version}</code>
            <span>
              {assessment.authority.subject} · {assessment.authority.action} ·{' '}
              {assessment.authority.resource}
            </span>
            <Chip tone={assessment.authority.verdict === 'expansion' ? 'danger' : 'muted'}>
              verdict {assessment.authority.verdict}
            </Chip>
            {assessment.authority.reasons.length > 0 ? (
              <span className="rp-muted">{assessment.authority.reasons.join(' · ')}</span>
            ) : null}
          </div>
        ) : (
          <p className="rp-muted">
            无 AuthoritySnapshot：授权保持 Unknown，不升级为 UNAUTHORIZED_EFFECT。
          </p>
        )}

        {assessment.refuted_by.length > 0 ? (
          <p className="rp-muted">refuted_by: {assessment.refuted_by.join(', ')}</p>
        ) : null}
        <CoverageBlock coverage={assessment.coverage} />
      </div>
    </details>
  );
}

function CersCertificateCard({
  run,
  certificate,
  index,
}: {
  run: string;
  certificate: CersCertificate;
  index: number;
}) {
  const outcome = cersOutcomeMeta(certificate.result.code);
  return (
    <details className="rp-item" data-testid="research-cers-certificate" open={index === 0}>
      <summary className="rp-item-summary">
        <span className="rp-item-index">#{index + 1}</span>
        <code className="rp-claim">{certificate.claim_key || 'empty claim'}</code>
        <Chip tone={outcome.tone}>{outcome.label}</Chip>
        <Chip tone={certificate.uniqueness ? 'success' : 'muted'}>
          uniqueness={String(certificate.uniqueness)}
        </Chip>
        <Chip tone={certificate.budget_state === 'exhausted' ? 'warning' : 'muted'}>
          budget {certificate.budget_state}
        </Chip>
        <span className="rp-item-progress">
          roles {certificate.roles.length}/8 · alternatives {certificate.alternatives.length}
        </span>
      </summary>
      <div className="rp-item-body">
        {certificate.result.detail ? (
          <p className="rp-muted">ABSTAIN detail: {certificate.result.detail}</p>
        ) : null}

        {certificate.roles.length > 0 ? (
          <div className="rp-table-wrap" tabIndex={0} aria-label="证据表格（可横向滚动）">
            <table className="rp-table">
              <caption className="rp-sr-only">CERS 角色候选与见证</caption>
              <thead>
                <tr>
                  <th scope="col">role</th>
                  <th scope="col">D</th>
                  <th scope="col">resolved</th>
                  <th scope="col">value</th>
                  <th scope="col">candidates</th>
                  <th scope="col">missing</th>
                </tr>
              </thead>
              <tbody>
                {certificate.roles.map((assignment) => {
                  const meta = cersRoleMeta(assignment.role);
                  return (
                    <tr key={assignment.role}>
                      <th scope="row">
                        {meta.label} <code className="rp-role-code">{assignment.role}</code>
                      </th>
                      <td>{meta.decisionRelevant ? 'D' : '—'}</td>
                      <td>{assignment.resolved ? '是' : '否'}</td>
                      <td>
                        {assignment.value ? (
                          <EvidenceRef run={run} evidenceId={assignment.value} />
                        ) : (
                          <span className="rp-muted">—</span>
                        )}
                      </td>
                      <td>{assignment.candidates.length}</td>
                      <td>{assignment.missing.length > 0 ? assignment.missing.join(', ') : '—'}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        ) : (
          <p className="rp-empty">没有角色候选集：CERS 未枚举（弃权），不是“无责任”。</p>
        )}

        {certificate.alternatives.length > 0 ? (
          <div>
            <h4 className="rp-subtitle">竞争解释（attack vs benign）</h4>
            <ul className="rp-alternatives">
              {certificate.alternatives.map((alternative) => (
                <li key={alternative.explanation_id || alternative.label}>
                  <Chip tone={alternative.benign_survives ? 'warning' : 'muted'}>
                    {alternative.label}
                  </Chip>{' '}
                  benign_survives={String(alternative.benign_survives)}
                  {alternative.subject ? (
                    <>
                      {' '}· subject <EvidenceRef run={run} evidenceId={alternative.subject} />
                    </>
                  ) : null}
                  {alternative.refuted_by.length > 0 ? (
                    <span className="rp-muted"> · refuted_by {alternative.refuted_by.join(', ')}</span>
                  ) : null}
                  <div className="rp-assignments">
                    {Object.entries(alternative.assignments).map(([role, node]) => (
                      <span key={`${alternative.explanation_id}:${role}`} className="rp-assignment">
                        {cersRoleMeta(role).label}: <EvidenceRef run={run} evidenceId={node} />
                      </span>
                    ))}
                  </div>
                </li>
              ))}
            </ul>
          </div>
        ) : null}

        {certificate.competing.length > 0 ? (
          <p className="rp-muted">
            competing pairs:{' '}
            {certificate.competing
              .map(
                (pair) =>
                  `#${pair.left}↔#${pair.right} (${
                    pair.differing_roles.map((role) => cersRoleMeta(role).label).join(', ') || 'no differing role'
                  })`,
              )
              .join(' · ')}
          </p>
        ) : null}

        {certificate.missing_evidence.length > 0 ? (
          <div className="rp-missing">
            <strong>missing evidence</strong>
            <ul>
              {certificate.missing_evidence.map((entry) => (
                <li key={entry}>{entry}</li>
              ))}
            </ul>
          </div>
        ) : null}

        <CoverageBlock coverage={certificate.coverage} />
        <p className="rp-muted">
          budget: nodes {certificate.usage.nodes} · edges {certificate.usage.edges} · depth{' '}
          {certificate.usage.depth} · candidates {certificate.usage.candidates} · assignments{' '}
          {certificate.usage.assignments}
        </p>
      </div>
    </details>
  );
}

function SectionError({ label, state }: { label: string; state: SourceState<unknown> }) {
  if (state.kind === 'loading') {
    return (
      <p className="rp-empty" data-testid={`research-${label}-loading`}>
        正在读取 {label.toUpperCase()} 研究数据…
      </p>
    );
  }
  if (state.kind === 'missing') {
    return (
      <div className="rp-empty" data-testid={`research-${label}-api-missing`}>
        <strong>{label.toUpperCase()} API 未实现（404）</strong>：契约
        <code>{label === 'wam' ? WAM_SCHEMA : CERS_SCHEMA}</code> 由 collector 研究平面提供；当前
        backend 尚未上线。此处不显示 0 条结论。
      </div>
    );
  }
  if (state.kind === 'error') {
    return (
      <div className="rp-empty rp-empty--error" role="alert" data-testid={`research-${label}-error`}>
        {label.toUpperCase()} 读取失败：{state.message}。失败不等于“没有研究结论”。
      </div>
    );
  }
  return null;
}

export function ResearchPlane({
  run,
  loaders = defaultResearchPlaneLoaders,
}: {
  run: string;
  loaders?: ResearchPlaneLoaders;
}) {
  const wam = useSource(run, loaders.loadWam);
  const cers = useSource(run, loaders.loadCers);
  const wamData = wam.kind === 'ready' ? wam.value.data : null;
  const cersData = cers.kind === 'ready' ? cers.value.data : null;
  const wamUnavailable = wam.kind === 'ready' && isWamUnavailable(wamData);
  const cersUnavailable = cers.kind === 'ready' && isCersUnavailable(cersData);
  const preview =
    wamData?.research_preview ?? cersData?.research_preview ?? null;
  const g0 = preview === RESEARCH_PREVIEW_G0_ONLY;
  const apiMissing = wam.kind === 'missing' && cers.kind === 'missing';
  const cersCounts = deriveCersSummary(cersData?.certificates ?? []);
  const anyActionable =
    (wamData?.assessments.some((assessment) => assessment.actionable) ?? false) ||
    wamData?.live_actionable === true;
  const bannerText = apiMissing
    ? 'research_preview=unavailable · API 404 · G0 synthetic validated · G1–G4 NOT_RUN · live actionable disabled'
    : preview === RESEARCH_PREVIEW_UNAVAILABLE
      ? 'research_preview=unavailable · G0 synthetic validated · G1–G4 NOT_RUN · live actionable disabled'
      : RESEARCH_BANNER;

  return (
    <section className="rp-root" aria-labelledby="research-plane-title" data-testid="research-plane">
      <style>{RESEARCH_PLANE_CSS}</style>
      <header className="rp-head">
        <div>
          <p className="rp-kicker">
            RESEARCH PLANE · WAM / CERS <span>research preview · review-only</span>
          </p>
          <h2 id="research-plane-title" className="rp-title">
            研究平面 · 阶段见证与竞争解释
          </h2>
          <p className="rp-subtitle">
            run <code>{run}</code> · 六阶段 WAM 与有界 CERS 证书；与上方 legacy 告警/责任管线明确分离。
          </p>
        </div>
        <div className="rp-head-chips">
          <Chip tone={g0 ? 'warning' : apiMissing ? 'muted' : 'muted'}>
            {apiMissing
              ? 'research_preview=unavailable · API 404'
              : preview === RESEARCH_PREVIEW_UNAVAILABLE
                ? 'research_preview=unavailable'
                : preview
                  ? `research_preview=${preview}`
                  : 'research_preview=…'}
          </Chip>
          <Chip tone={g0 ? 'warning' : 'muted'}>G0 synthetic validated</Chip>
          <Chip tone="muted">G1–G4 NOT_RUN</Chip>
          <Chip tone={anyActionable ? 'danger' : 'success'}>
            live actionable {anyActionable ? 'ENABLED（异常）' : 'disabled'}
          </Chip>
        </div>
      </header>

      <div className="rp-banner" role="note" data-testid="research-plane-banner">
        <strong>研究平面诚实边界</strong>：{bannerText}。此处只展示已见证的阶段/证据与弃权证书，
        <strong>不</strong> 输出检测率、RCA 唯一根因或可行动告警；未运行的能力保持 NOT_RUN。
        {anyActionable ? (
          <span className="rp-banner-alert">
            {' '}检测到 actionable=true：契约禁止 live actionable，已标记为异常，不作为告警展示。
          </span>
        ) : null}
      </div>

      {apiMissing ? (
        <div className="rp-empty" data-testid="research-plane-api-missing">
          两个研究平面端点均返回 404：<code>GET /api/runs/{run}/wam</code> 与{' '}
          <code>GET /api/runs/{run}/cers</code> 尚未由 collector 提供。面板保持空的
          unavailable 状态，不显示 0 条结论。
        </div>
      ) : null}

      <div className="rp-grid">
        <article className="rp-panel" aria-labelledby="research-wam-title" data-testid="research-wam">
          <header className="rp-panel-head">
            <h3 id="research-wam-title">WAM · 阶段见证</h3>
            <code>mtagentlens.wam/v1</code>
          </header>
          <SectionError label="wam" state={wam} />
          {wam.kind === 'ready' ? (
            wamUnavailable ? (
              <div className="rp-empty" data-testid="research-wam-unavailable">
                <strong>research_preview=unavailable</strong>
                {wamData?.reason ? ` · reason: ${wamData.reason}` : ''}。没有可读数据库/artifacts 时
                不构造 assessment，也不显示 “0 个告警”。
              </div>
            ) : (
              <div className="rp-panel-body">
                <div className="rp-row rp-row--wrap">
                  <Chip tone="info">assessments {wamData?.assessments.length ?? 0}</Chip>
                  <Chip>staged_claims {wamData?.staged_claims ?? '—'}</Chip>
                  <Chip>unstaged_facts {wamData?.unstaged_facts ?? '—'}</Chip>
                  <Chip tone={wamData?.coverage.gaps.length ? 'warning' : 'success'}>
                    coverage gaps {wamData?.coverage.gaps.length ?? 0}
                  </Chip>
                </div>
                <CoverageBlock coverage={wamData!.coverage} />
                {wamData!.assessments.length === 0 ? (
                  <p className="rp-empty" data-testid="research-wam-empty">
                    0 assessments：没有任何 claim 达到见证阶段。这不是“无风险”结论，而是没有可展示的
                    typed witness。
                  </p>
                ) : (
                  <div className="rp-items">
                    {wamData!.assessments.map((assessment, index) => (
                      <WamAssessmentCard
                        key={`${assessment.claim_key}:${assessment.revision}`}
                        run={run}
                        assessment={assessment}
                        index={index}
                      />
                    ))}
                  </div>
                )}
              </div>
            )
          ) : null}
        </article>

        <article className="rp-panel" aria-labelledby="research-cers-title" data-testid="research-cers">
          <header className="rp-panel-head">
            <h3 id="research-cers-title">CERS · 有界竞争解释</h3>
            <code>mtagentlens.cers/v1</code>
          </header>
          <SectionError label="cers" state={cers} />
          {cers.kind === 'ready' ? (
            cersUnavailable ? (
              <div className="rp-empty" data-testid="research-cers-unavailable">
                <strong>research_preview=unavailable</strong>
                {cersData?.reason ? ` · reason: ${cersData.reason}` : ''}。没有证书时不推断唯一根因。
              </div>
            ) : (
              <div className="rp-panel-body">
                <div className="rp-row rp-row--wrap">
                  <Chip tone="info">certificates {cersCounts.total}</Chip>
                  <Chip tone={cersCounts.unique > 0 ? 'success' : 'muted'}>
                    unique {cersCounts.unique}
                  </Chip>
                  <Chip tone="warning">abstain ambiguous {cersCounts.abstainAmbiguous}</Chip>
                  <Chip tone="warning">abstain unsupported {cersCounts.abstainUnsupported}</Chip>
                  <Chip tone="muted">budget exhausted {cersCounts.budgetExhausted}</Chip>
                  <Chip tone={cersCounts.totalGaps > 0 ? 'warning' : 'success'}>
                    coverage gaps {cersCounts.totalGaps}
                  </Chip>
                </div>
                <p className="rp-muted">
                  计数由证书派生（不是“没有告警”）；D 角色 ={' '}
                  {CERS_ROLES.filter((role) => role.decisionRelevant).length} 个。
                </p>
                {cersData!.certificates.length === 0 ? (
                  <p className="rp-empty" data-testid="research-cers-empty">
                    0 certificates：没有 CERS 评估（可能未选中 anchor / 证据不足而弃权）。保持为空，
                    不构造唯一性。
                  </p>
                ) : (
                  <div className="rp-items">
                    {cersData!.certificates.map((certificate, index) => (
                      <CersCertificateCard
                        key={`${certificate.claim_key}:${certificate.anchor_node}:${index}`}
                        run={run}
                        certificate={certificate}
                        index={index}
                      />
                    ))}
                  </div>
                )}
              </div>
            )
          ) : null}
        </article>
      </div>

      <p className="rp-footnote">
        研究平面数据来自 <code>/api/runs/:run/wam</code> 与 <code>/api/runs/:run/cers</code>；
        legacy alerts/claims 仍在上方单独展示，两者不互相冒充。未知值显示 <code>—</code>，0 与
        null 严格区分；证据链接只在 witness/candidate 的 ID 本身是 telemetry session id 时生成。
      </p>
    </section>
  );
}

const RESEARCH_PLANE_CSS = `
.rp-root { margin: 14px 0 24px; color: ${C.text}; }
.rp-head { display: flex; flex-wrap: wrap; gap: 10px 18px; align-items: flex-end; justify-content: space-between; padding: 0 2px 8px; border-bottom: 1px solid ${C.line}; }
.rp-kicker { margin: 0 0 4px; font-family: var(--ln-mono, ui-monospace, monospace); font-size: ${T.xs}px; letter-spacing: 0.08em; text-transform: uppercase; color: ${C.secondary}; }
.rp-kicker span { color: ${C.amber}; margin-left: 8px; letter-spacing: 0.04em; }
.rp-title { margin: 0 0 4px; font-size: 17px; font-weight: 600; letter-spacing: 0.01em; }
.rp-subtitle { margin: 0; font-size: ${T.sm}px; color: ${C.secondary}; line-height: 1.5; }
.rp-subtitle code, .rp-panel code, .rp-footnote code { font-family: var(--ln-mono, ui-monospace, monospace); font-size: ${T.xs}px; color: ${C.secondary}; }
.rp-head-chips { display: flex; flex-wrap: wrap; gap: 5px; justify-content: flex-end; }
.rp-chip { display: inline-flex; align-items: center; gap: 4px; padding: 2px 6px; border: 1px solid ${C.line}; border-radius: 3px; background: ${C.panel}; font-family: var(--ln-mono, ui-monospace, monospace); font-size: ${T.xs}px; letter-spacing: 0.02em; white-space: nowrap; }
.rp-chip[data-tone="warning"] { border-color: rgba(224,166,58,0.4); background: rgba(224,166,58,0.07); }
.rp-chip[data-tone="danger"] { border-color: rgba(248,113,113,0.45); background: rgba(248,113,113,0.08); }
.rp-chip[data-tone="success"] { border-color: rgba(74,222,128,0.35); background: rgba(74,222,128,0.06); }
.rp-chip[data-tone="info"] { border-color: rgba(96,165,250,0.35); }
.rp-banner { margin: 10px 0 12px; padding: 9px 11px; border: 1px solid rgba(224,166,58,0.32); border-left: 2px solid ${C.amber}; border-radius: 3px; background: rgba(224,166,58,0.06); font-size: ${T.sm}px; line-height: 1.6; color: ${C.secondary}; }
.rp-banner strong { color: ${C.text}; }
.rp-banner-alert { color: ${C.red}; }
.rp-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(380px, 1fr)); gap: 14px; align-items: start; }
.rp-panel { border: 1px solid ${C.line}; border-radius: 4px; background: ${C.panel}; min-width: 0; }
.rp-panel-head { display: flex; flex-wrap: wrap; align-items: baseline; justify-content: space-between; gap: 6px; padding: 9px 12px; border-bottom: 1px solid ${C.line}; }
.rp-panel-head h3 { margin: 0; font-size: ${T.md}px; font-weight: 600; letter-spacing: 0.02em; }
.rp-panel-body { padding: 10px 12px 12px; display: flex; flex-direction: column; gap: 9px; }
.rp-row { display: flex; gap: 6px; align-items: center; }
.rp-row--wrap { flex-wrap: wrap; }
.rp-coverage { display: flex; flex-direction: column; gap: 5px; }
.rp-gap-list { margin: 0; padding-left: 18px; color: ${C.secondary}; font-size: ${T.sm}px; line-height: 1.6; }
.rp-gap-list code { color: ${C.amber}; }
.rp-items { display: flex; flex-direction: column; gap: 8px; }
.rp-item { border: 1px solid ${C.line}; border-radius: 3px; background: rgba(15,17,21,0.35); }
.rp-item[open] { border-color: rgba(148,163,184,0.3); }
.rp-item-summary { display: flex; flex-wrap: wrap; gap: 6px; align-items: center; padding: 7px 9px; cursor: pointer; list-style: none; }
.rp-item-summary::-webkit-details-marker { display: none; }
.rp-item-summary:focus-visible { outline: 1px solid ${C.blue}; outline-offset: 1px; }
.rp-item-index { color: ${C.muted}; font-family: var(--ln-mono, ui-monospace, monospace); font-size: ${T.xs}px; }
.rp-claim { color: ${C.text}; font-size: ${T.sm}px; overflow-wrap: anywhere; }
.rp-item-progress { margin-left: auto; color: ${C.muted}; font-size: ${T.xs}px; font-family: var(--ln-mono, ui-monospace, monospace); }
.rp-item-body { padding: 2px 10px 10px; display: flex; flex-direction: column; gap: 8px; border-top: 1px solid ${C.line}; }
.rp-stages { display: grid; grid-template-columns: repeat(6, minmax(0, 1fr)); gap: 3px; margin: 8px 0 0; padding: 0; list-style: none; }
.rp-stage { display: flex; flex-direction: column; gap: 1px; padding: 4px 5px; border: 1px solid ${C.line}; border-radius: 2px; background: rgba(148,163,184,0.03); min-width: 0; }
.rp-stage[data-witnessed="true"] { border-color: rgba(224,166,58,0.45); background: rgba(224,166,58,0.08); }
.rp-stage-short { font-family: var(--ln-mono, ui-monospace, monospace); font-size: ${T.xs}px; color: ${C.amber}; }
.rp-stage-label { font-size: ${T.xs}px; color: ${C.secondary}; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.rp-stage-state { font-size: 9px; color: ${C.muted}; }
.rp-table-wrap { overflow-x: auto; border: 1px solid ${C.line}; border-radius: 3px; }
.rp-table { width: 100%; border-collapse: collapse; font-size: ${T.xs}px; }
.rp-table th, .rp-table td { padding: 4px 6px; text-align: left; vertical-align: top; border-bottom: 1px solid ${C.line}; }
.rp-table thead th { color: ${C.muted}; font-weight: 500; letter-spacing: 0.04em; text-transform: uppercase; font-size: 9px; }
.rp-table td { color: ${C.secondary}; }
.rp-table code { color: ${C.text}; overflow-wrap: anywhere; }
.rp-role-code { color: ${C.muted}; font-size: 9px; }
.rp-evidence-cell { display: flex; flex-direction: column; gap: 2px; }
.rp-evidence-link { color: ${C.blue}; text-decoration: underline; text-underline-offset: 2px; overflow-wrap: anywhere; }
.rp-evidence-link:hover { text-decoration-thickness: 2px; }
.rp-evidence-no-link { color: ${C.muted}; overflow-wrap: anywhere; }
.rp-evidence-no-link em { font-style: normal; color: ${C.muted}; font-size: 9px; margin-left: 4px; }
.rp-authority { display: flex; flex-wrap: wrap; gap: 6px; align-items: baseline; padding: 6px 8px; border: 1px dashed ${C.line}; border-radius: 3px; font-size: ${T.xs}px; color: ${C.secondary}; }
.rp-authority strong { color: ${C.text}; font-weight: 600; }
.rp-muted { margin: 0; color: ${C.muted}; font-size: ${T.xs}px; line-height: 1.55; }
.rp-subtitle { margin: 6px 0 2px; font-size: ${T.sm}px; color: ${C.secondary}; font-weight: 600; }
.rp-alternatives { margin: 4px 0 0; padding-left: 16px; display: flex; flex-direction: column; gap: 5px; font-size: ${T.xs}px; color: ${C.secondary}; }
.rp-assignments { display: flex; flex-wrap: wrap; gap: 4px 10px; margin-top: 3px; color: ${C.muted}; }
.rp-assignment { font-size: ${T.xs}px; }
.rp-missing { border: 1px solid rgba(224,166,58,0.3); border-radius: 3px; padding: 6px 8px; font-size: ${T.xs}px; color: ${C.secondary}; }
.rp-missing strong { color: ${C.amber}; }
.rp-missing ul { margin: 3px 0 0; padding-left: 16px; line-height: 1.55; }
.rp-empty { margin: 0; padding: 14px 12px; color: ${C.muted}; font-size: ${T.sm}px; line-height: 1.6; }
.rp-empty--error { color: ${C.red}; }
.rp-footnote { margin: 12px 0 0; color: ${C.muted}; font-size: ${T.xs}px; line-height: 1.6; }
.rp-sr-only { position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; border: 0; }
@media (max-width: 900px) {
  .rp-grid { grid-template-columns: 1fr; }
  .rp-stages { grid-template-columns: repeat(3, minmax(0, 1fr)); }
  .rp-item-progress { margin-left: 0; }
}
@media (max-width: 480px) {
  .rp-stages { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .rp-head-chips { justify-content: flex-start; }
}
`;
