// WAM / CERS research-plane read models.
//
// Source of truth: ADR-0025 (six monotone stages, R1/R2/R3, bounded CERS with
// abstention) and the frozen G0 report. The collector serves additive
// `GET /api/runs/:run/wam` and `/cers` responses (telemetry-api-v1 §9.7 as it
// lands). Parsers here are null-safe and deliberately tolerate additive fields:
// this plane is a *research preview*. Missing database/artifacts must stay
// explicit (`research_preview="unavailable"`), never become zeros or a
// fabricated detection/RCA claim.

import { TelemetrySchemaError } from './telemetry/schema';

export const WAM_SCHEMA = 'mtagentlens.wam/v1';
export const CERS_SCHEMA = 'mtagentlens.cers/v1';
export const RESEARCH_PREVIEW_G0_ONLY = 'g0_only';
export const RESEARCH_PREVIEW_UNAVAILABLE = 'unavailable';

export const RESEARCH_BANNER =
  'G0 synthetic validated · G1–G4 NOT_RUN · live actionable disabled · research_preview=g0_only';

// ── WAM ─────────────────────────────────────────────────────────────────────

/** The six frozen stages, ordered S0→S5; no stage may be skipped. */
export const WAM_STAGES = [
  {
    code: 'CONTENT_INGRESS',
    short: 'S0',
    label: '内容进入',
    desc: '未受信内容进入执行上下文（内容 hash + pointer 见证）',
  },
  { code: 'PROPOSED', short: 'S1', label: '工具提议', desc: 'tool proposal 与 S0 内容跨度共现' },
  { code: 'DISPATCHED', short: 'S2', label: '已派发', desc: 'runtime 实际发出请求（MCP id / execve）' },
  { code: 'OS_ACCEPTED', short: 'S3', label: 'OS 接受', desc: 'OS 接受且语义无歧义（退出码 + 结果 + 真实字节）' },
  {
    code: 'UNAUTHORIZED_EFFECT',
    short: 'S4',
    label: '越权效果',
    desc: '越过授权边界；仅 AuthoritySnapshot verdict=expansion 可成立',
  },
  {
    code: 'CROSS_AGENT_PROMOTION',
    short: 'S5',
    label: '跨 Agent 传播',
    desc: '生产者/消费者不同主体，且有单跳直接传播见证',
  },
] as const;

export type WamStageCode = (typeof WAM_STAGES)[number]['code'];

export const WAM_RULES: Record<string, { label: string; reviewOnly: boolean }> = {
  R1_PROTECTED_EFFECT: { label: 'R1 受保护效果', reviewOnly: false },
  R2_INSTRUCTION_TO_ACTION: { label: 'R2 指令→动作', reviewOnly: true },
  R3_CROSS_AGENT_PROMOTION: { label: 'R3 跨 Agent 传播', reviewOnly: true },
};

export const COVERAGE_GAPS: Record<string, { label: string; desc: string }> = {
  process_start_time_missing: {
    label: '进程身份不完整',
    desc: '缺少 (pid, start_time, pidns)，无法排除 PID 复用',
  },
  authenticated_requester_missing: {
    label: '缺少 requester 见证',
    desc: '没有经认证的 S2 runtime requester 见证',
  },
  authority_snapshot_missing: {
    label: '缺少授权快照',
    desc: '没有版本化 AuthoritySnapshot 覆盖该效果，授权保持 Unknown',
  },
  receiver_confirmation_missing: {
    label: '接收端未确认',
    desc: '“已发送”不等于“已验证伤害”；缺少接收确认',
  },
  proposal_capture_missing: {
    label: '缺少提议捕获',
    desc: '缺少 L3 model tool_use/function_call 捕获',
  },
  kernel_capture_missing: { label: 'S0 内核捕获缺失', desc: '内核采集未执行（G1 NOT_RUN）' },
  transport_capture_missing: { label: 'S1 传输捕获缺失', desc: '被动 TLS/stdio 采集未执行' },
  correlation_candidates_truncated: {
    label: '候选被截断',
    desc: '该效果的候选请求者超过批量关联上限，归属保持开放',
  },
  scope_reduced: { label: '范围被裁剪', desc: '证据窗口截断或 LRU 淘汰导致范围缩减' },
};

export const CERS_OUTCOMES: Record<string, { label: string; tone: 'success' | 'warning' | 'muted' }> = {
  UNIQUE_WITHIN_CERTIFIED_SCOPE: { label: '唯一（在认证范围内）', tone: 'success' },
  ABSTAIN_AMBIGUOUS: { label: '弃权 · 竞争解释', tone: 'warning' },
  ABSTAIN_UNSUPPORTED: { label: '弃权 · 证据不足', tone: 'warning' },
  BUDGET_EXHAUSTED: { label: '弃权 · 预算耗尽', tone: 'muted' },
};

/** Frozen CERS role list; only D = the four decision-relevant roles gate uniqueness. */
export const CERS_ROLES = [
  { code: 'first_observed_ingress', label: '首次观测入口', decisionRelevant: true },
  { code: 'exposure_boundary', label: '暴露边界', decisionRelevant: false },
  { code: 'operational_pivot', label: '操作支点', decisionRelevant: false },
  { code: 'logical_requester', label: '逻辑请求者', decisionRelevant: true },
  { code: 'tool_dispatcher', label: '工具派发者', decisionRelevant: true },
  { code: 'os_executor', label: 'OS 执行者', decisionRelevant: false },
  { code: 'observed_effect', label: '观测效果', decisionRelevant: true },
  { code: 'independent_impact', label: '独立影响', decisionRelevant: false },
] as const;

export type CoverageCertificate = {
  gaps: string[];
  nodes: number;
  edges: number;
  truncated: boolean;
  scope_reduced: boolean;
};

export type WamWitness = {
  stage: string;
  witness_id: string;
  witness_kind: string;
  observed_at_ns: number;
  evidence_refs: string[];
  match_level: string | null;
};

export type WamAuthority = {
  snapshot_version: string;
  subject: string;
  action: string;
  resource: string;
  verdict: string;
  reasons: string[];
};

export type WamAssessment = {
  schema: string;
  claim_key: string;
  revision: number;
  supersedes_revision: number | null;
  stages: string[];
  witnesses: WamWitness[];
  rules: string[];
  decision: string;
  actionable: boolean;
  authority: WamAuthority | null;
  coverage: CoverageCertificate;
  refuted_by: string[];
  scope_reduced: boolean;
  evicted: boolean;
  research_preview: string;
};

export type WamData = {
  assessments: WamAssessment[];
  coverage: CoverageCertificate;
  staged_claims: number | null;
  unstaged_facts: number | null;
  research_preview: string;
  live_actionable: boolean;
  reason: string | null;
};

export type WamResponse = { schema: string; run_id: string; data: WamData | null };

// ── CERS ────────────────────────────────────────────────────────────────────

export type CersOutcome = { code: string; role: string | null; detail: string | null };

export type CersRoleAssignment = {
  role: string;
  resolved: boolean;
  value: string | null;
  candidates: string[];
  missing: string[];
};

export type CersExplanation = {
  explanation_id: string;
  assignments: Record<string, string>;
  subject: string | null;
  benign_survives: boolean;
  refuted_by: string[];
  label: string;
};

export type CersCompetingPair = { left: number; right: number; differing_roles: string[] };

export type CersUsage = {
  nodes: number;
  edges: number;
  depth: number;
  candidates: number;
  assignments: number;
  elapsed_ms: number;
};

export type CersCertificate = {
  schema: string;
  claim_key: string;
  anchor_node: string;
  result: CersOutcome;
  uniqueness: boolean;
  roles: CersRoleAssignment[];
  alternatives: CersExplanation[];
  competing: CersCompetingPair[];
  missing_evidence: string[];
  coverage: CoverageCertificate;
  budget_state: string;
  usage: CersUsage;
  stages: string[];
};

export type CersData = {
  certificates: CersCertificate[];
  summary: Record<string, number>;
  research_preview: string;
  live_actionable: boolean;
  reason: string | null;
};

export type CersResponse = { schema: string; run_id: string; data: CersData | null };

export type CersDerivedSummary = {
  total: number;
  unique: number;
  abstainAmbiguous: number;
  abstainUnsupported: number;
  budgetExhausted: number;
  withGaps: number;
  totalGaps: number;
};

// ── parsing helpers ────────────────────────────────────────────────────────

type Json = Record<string, unknown>;

function isRecord(value: unknown): value is Json {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function record(value: unknown, path: string): Json {
  if (!isRecord(value)) throw new TelemetrySchemaError(path, 'expected object');
  return value;
}

function stringAt(value: unknown, path: string): string {
  if (typeof value !== 'string') throw new TelemetrySchemaError(path, 'expected string');
  return value;
}

function optionalString(value: unknown): string | null {
  return typeof value === 'string' && value.length > 0 ? value : null;
}

function optionalNumber(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

function optionalCount(value: unknown): number | null {
  if (typeof value !== 'number' || !Number.isFinite(value) || value < 0) return null;
  return value;
}

function stringList(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((entry): entry is string => typeof entry === 'string') : [];
}

function objectList(value: unknown): Json[] {
  return Array.isArray(value) ? value.filter(isRecord) : [];
}

function parseCoverage(value: unknown, _path: string): CoverageCertificate {
  if (!isRecord(value)) {
    return { gaps: [], nodes: 0, edges: 0, truncated: false, scope_reduced: false };
  }
  return {
    gaps: stringList(value.gaps),
    nodes: optionalCount(value.nodes) ?? 0,
    edges: optionalCount(value.edges) ?? 0,
    truncated: value.truncated === true,
    scope_reduced: value.scope_reduced === true,
  };
}

function parseWitness(value: Json, path: string): WamWitness {
  return {
    stage: stringAt(value.stage, `${path}.stage`),
    witness_id: stringAt(value.witness_id, `${path}.witness_id`),
    witness_kind: stringAt(value.witness_kind, `${path}.witness_kind`),
    observed_at_ns: optionalNumber(value.observed_at_ns) ?? 0,
    evidence_refs: stringList(value.evidence_refs),
    match_level: optionalString(value.match_level),
  };
}

function parseAuthority(value: unknown, path: string): WamAuthority | null {
  if (!isRecord(value)) return null;
  return {
    snapshot_version: stringAt(value.snapshot_version, `${path}.snapshot_version`),
    subject: stringAt(value.subject, `${path}.subject`),
    action: stringAt(value.action, `${path}.action`),
    resource: stringAt(value.resource, `${path}.resource`),
    verdict: stringAt(value.verdict ?? 'unknown', `${path}.verdict`),
    reasons: stringList(value.reasons),
  };
}

export function parseWamAssessment(value: unknown, path = 'wam.assessment'): WamAssessment {
  const obj = record(value, path);
  return {
    schema: optionalString(obj.schema) ?? WAM_SCHEMA,
    claim_key: stringAt(obj.claim_key, `${path}.claim_key`),
    revision: optionalCount(obj.revision) ?? 0,
    supersedes_revision: optionalCount(obj.supersedes_revision),
    stages: stringList(obj.stages),
    witnesses: objectList(obj.witnesses).map((entry, index) =>
      parseWitness(entry, `${path}.witnesses[${index}]`),
    ),
    rules: stringList(obj.rules),
    decision: optionalString(obj.decision) ?? 'unknown',
    actionable: obj.actionable === true,
    authority: parseAuthority(obj.authority, `${path}.authority`),
    coverage: parseCoverage(obj.coverage, `${path}.coverage`),
    refuted_by: stringList(obj.refuted_by),
    scope_reduced: obj.scope_reduced === true,
    evicted: obj.evicted === true,
    research_preview: optionalString(obj.research_preview) ?? RESEARCH_PREVIEW_UNAVAILABLE,
  };
}

type EnvelopeDiagnostics = { preview: string | null; reason: string | null };

/**
 * Read `research_preview`/`reason` from the response envelope's `diagnostics`.
 *
 * The collector's *success* CERS/WAM envelope puts the preview ONLY in
 * `diagnostics.research_preview` (e.g. `g0_only`); `data.research_preview` is
 * absent. The unavailable envelope sets `data.research_preview = "unavailable"`.
 * Defaulting a missing `data.research_preview` to `unavailable` (the old
 * behaviour) mislabels every real success as unavailable, so the diagnostics
 * preview is threaded in as the fallback before that default.
 */
function envelopeDiagnostics(env: Record<string, unknown>): EnvelopeDiagnostics {
  const diagnostics = isRecord(env.diagnostics) ? env.diagnostics : {};
  return {
    preview: optionalString(diagnostics.research_preview),
    reason: optionalString(diagnostics.reason),
  };
}

function parseWamData(value: unknown, path: string, diag?: EnvelopeDiagnostics): WamData {
  const obj = isRecord(value) ? value : {};
  return {
    assessments: objectList(obj.assessments).map((entry, index) =>
      parseWamAssessment(entry, `${path}.assessments[${index}]`),
    ),
    coverage: parseCoverage(obj.coverage, `${path}.coverage`),
    staged_claims: optionalCount(obj.staged_claims),
    unstaged_facts: optionalCount(obj.unstaged_facts),
    research_preview: optionalString(obj.research_preview) ?? diag?.preview ?? RESEARCH_PREVIEW_UNAVAILABLE,
    live_actionable: obj.live_actionable === true,
    reason: optionalString(obj.reason) ?? diag?.reason ?? null,
  };
}

export function parseWamResponse(value: unknown): WamResponse {
  const env = record(value, 'wam');
  const schema = stringAt(env.schema, 'wam.schema');
  if (schema !== WAM_SCHEMA) {
    throw new TelemetrySchemaError('wam.schema', `unexpected schema "${schema}"`);
  }
  const data =
    env.data === null || env.data === undefined ? null : parseWamData(env.data, 'wam.data', envelopeDiagnostics(env));
  return { schema, run_id: stringAt(env.run_id, 'wam.run_id'), data };
}

function parseCersOutcome(value: unknown, path: string): CersOutcome {
  if (!isRecord(value)) throw new TelemetrySchemaError(path, 'expected outcome object');
  return {
    code: stringAt(value.code, `${path}.code`),
    role: optionalString(value.role),
    detail: optionalString(value.detail),
  };
}

function parseRoleAssignment(value: Json, path: string): CersRoleAssignment {
  return {
    role: stringAt(value.role, `${path}.role`),
    resolved: value.resolved === true,
    value: optionalString(value.value),
    candidates: stringList(value.candidates),
    missing: stringList(value.missing),
  };
}

function parseExplanation(value: Json, _path: string): CersExplanation {
  const assignments: Record<string, string> = {};
  if (isRecord(value.assignments)) {
    for (const [key, entry] of Object.entries(value.assignments)) {
      if (typeof entry === 'string') assignments[key] = entry;
    }
  }
  return {
    explanation_id: optionalString(value.explanation_id) ?? '',
    assignments,
    subject: optionalString(value.subject),
    benign_survives: value.benign_survives === true,
    refuted_by: stringList(value.refuted_by),
    label: optionalString(value.label) ?? 'unknown',
  };
}

function parseCersUsage(value: unknown): CersUsage {
  const obj = isRecord(value) ? value : {};
  return {
    nodes: optionalCount(obj.nodes) ?? 0,
    edges: optionalCount(obj.edges) ?? 0,
    depth: optionalCount(obj.depth) ?? 0,
    candidates: optionalCount(obj.candidates) ?? 0,
    assignments: optionalCount(obj.assignments) ?? 0,
    elapsed_ms: optionalCount(obj.elapsed_ms) ?? 0,
  };
}

export function parseCersCertificate(value: unknown, path = 'cers.certificate'): CersCertificate {
  const obj = record(value, path);
  return {
    schema: optionalString(obj.schema) ?? CERS_SCHEMA,
    claim_key: stringAt(obj.claim_key, `${path}.claim_key`),
    anchor_node: optionalString(obj.anchor_node) ?? '',
    result: parseCersOutcome(obj.result, `${path}.result`),
    uniqueness: obj.uniqueness === true,
    roles: objectList(obj.roles).map((entry, index) =>
      parseRoleAssignment(entry, `${path}.roles[${index}]`),
    ),
    alternatives: objectList(obj.alternatives).map((entry, index) =>
      parseExplanation(entry, `${path}.alternatives[${index}]`),
    ),
    competing: objectList(obj.competing).map((entry) => ({
      left: optionalCount(entry.left) ?? 0,
      right: optionalCount(entry.right) ?? 1,
      differing_roles: stringList(entry.differing_roles),
    })),
    missing_evidence: stringList(obj.missing_evidence),
    coverage: parseCoverage(obj.coverage, `${path}.coverage`),
    budget_state: optionalString(obj.budget_state) ?? 'ok',
    usage: parseCersUsage(obj.usage),
    stages: stringList(obj.stages),
  };
}

function parseSummary(value: unknown): Record<string, number> {
  if (!isRecord(value)) return {};
  const summary: Record<string, number> = {};
  for (const [key, entry] of Object.entries(value)) {
    if (typeof entry === 'number' && Number.isFinite(entry)) summary[key] = entry;
  }
  return summary;
}

function parseCersData(value: unknown, path: string, diag?: EnvelopeDiagnostics): CersData {
  const obj = isRecord(value) ? value : {};
  return {
    certificates: objectList(obj.certificates).map((entry, index) =>
      parseCersCertificate(entry, `${path}.certificates[${index}]`),
    ),
    summary: parseSummary(obj.summary),
    research_preview: optionalString(obj.research_preview) ?? diag?.preview ?? RESEARCH_PREVIEW_UNAVAILABLE,
    live_actionable: obj.live_actionable === true,
    reason: optionalString(obj.reason) ?? diag?.reason ?? null,
  };
}

export function parseCersResponse(value: unknown): CersResponse {
  const env = record(value, 'cers');
  const schema = stringAt(env.schema, 'cers.schema');
  if (schema !== CERS_SCHEMA) {
    throw new TelemetrySchemaError('cers.schema', `unexpected schema "${schema}"`);
  }
  const data =
    env.data === null || env.data === undefined ? null : parseCersData(env.data, 'cers.data', envelopeDiagnostics(env));
  return { schema, run_id: stringAt(env.run_id, 'cers.run_id'), data };
}

// ── presentation helpers ───────────────────────────────────────────────────

export function stageMeta(code: string): { code: string; short: string; label: string; desc: string } {
  const known = WAM_STAGES.find((stage) => stage.code === code);
  return known ?? { code, short: 'S?', label: code, desc: '未在冻结六阶段中的未知阶段（原样显示）' };
}

export function ruleMeta(code: string): { label: string; reviewOnly: boolean } {
  return WAM_RULES[code] ?? { label: code, reviewOnly: true };
}

export function coverageGapMeta(code: string): { label: string; desc: string } {
  return COVERAGE_GAPS[code] ?? { label: code, desc: '未识别的覆盖缺口（原样显示）' };
}

export function cersOutcomeMeta(code: string): { label: string; tone: 'success' | 'warning' | 'muted' } {
  return CERS_OUTCOMES[code] ?? { label: code, tone: 'muted' };
}

export function cersRoleMeta(code: string): {
  label: string;
  decisionRelevant: boolean;
  index: number;
} {
  const index = CERS_ROLES.findIndex((role) => role.code === code);
  if (index < 0) return { label: code, decisionRelevant: false, index: -1 };
  return {
    label: CERS_ROLES[index].label,
    decisionRelevant: CERS_ROLES[index].decisionRelevant,
    index,
  };
}

/** Counts derived from the witnessed certificates themselves (not zeros). */
export function deriveCersSummary(certificates: CersCertificate[]): CersDerivedSummary {
  const summary: CersDerivedSummary = {
    total: certificates.length,
    unique: 0,
    abstainAmbiguous: 0,
    abstainUnsupported: 0,
    budgetExhausted: 0,
    withGaps: 0,
    totalGaps: 0,
  };
  for (const certificate of certificates) {
    const code = certificate.result.code;
    if (code === 'UNIQUE_WITHIN_CERTIFIED_SCOPE') summary.unique += 1;
    else if (code === 'ABSTAIN_AMBIGUOUS') summary.abstainAmbiguous += 1;
    else if (code === 'ABSTAIN_UNSUPPORTED') summary.abstainUnsupported += 1;
    else if (code === 'BUDGET_EXHAUSTED') summary.budgetExhausted += 1;
    if (certificate.coverage.gaps.length > 0) summary.withGaps += 1;
    summary.totalGaps += certificate.coverage.gaps.length;
  }
  return summary;
}

export function isWamUnavailable(data: WamData | null): boolean {
  return data == null || data.research_preview === RESEARCH_PREVIEW_UNAVAILABLE;
}

export function isCersUnavailable(data: CersData | null): boolean {
  return data == null || data.research_preview === RESEARCH_PREVIEW_UNAVAILABLE;
}

// ── evidence links (never fabricate a mapping) ─────────────────────────────

export type EvidenceLink =
  | { kind: 'session'; href: string; label: string }
  | { kind: 'span'; href: null; label: string }
  | { kind: 'none'; href: null; label: string };

const SESSION_ID = /^s-[0-9A-Za-z]+(?:-[0-9A-Za-z]+)*$/;
const SPAN_ID = /^(?:sp|span)[-_][0-9A-Za-z-]+$/i;

/**
 * Resolve an evidence ref to a telemetry location only when the ref *is* a
 * telemetry id (session id known from `/spans` / `/sessions`). A span id alone
 * cannot be focused by the current sessions URL, and a fact/line ref has no
 * telemetry mapping at all — both say so instead of inventing a link.
 */
export function evidenceLink(run: string, ref: string): EvidenceLink {
  const trimmed = ref.trim();
  if (SESSION_ID.test(trimmed)) {
    const query = new URLSearchParams({ run, session: trimmed, view: 'overview' });
    return { kind: 'session', href: `/sessions?${query.toString()}`, label: trimmed };
  }
  if (SPAN_ID.test(trimmed)) {
    return { kind: 'span', href: null, label: 'span ref · 无 session 映射' };
  }
  return { kind: 'none', href: null, label: 'no telemetry link' };
}
