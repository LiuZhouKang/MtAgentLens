// Cross-run G4 certificate aggregation (pure; unit-testable).
//
// The G4 explorer reads `GET /api/runs` then one `GET /api/runs/:run/cers`
// per run. Everything here is a derivation over *witnessed* certificates:
// no run and no certificate is invented, a run whose research plane is
// unavailable stays counted as unavailable (never as "0 certificates"), and a
// coverage ratio of 0/0 is `null`, not `0`.

import {
  CERS_ROLES,
  RESEARCH_PREVIEW_UNAVAILABLE,
  isCersUnavailable,
  parseCersResponse,
  parseWamResponse,
  type CersCertificate,
  type CersResponse,
  type WamResponse,
} from './investigation-research';

/** How many runs the explorer scans by default (bounded to keep fan-out small). */
export const G4_SCAN_LIMIT = 20;

/** Marker used when a served payload never states `research_preview`. */
export const CERS_PREVIEW_UNSPECIFIED = 'unspecified';

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/**
 * `research_preview` as actually served: `data.research_preview` first, then the
 * envelope `diagnostics.research_preview` the collector writes on both paths.
 */
function servedPreview(raw: unknown): string | null {
  if (!isRecord(raw)) return null;
  const data = isRecord(raw.data) ? raw.data : null;
  const diagnostics = isRecord(raw.diagnostics) ? raw.diagnostics : null;
  if (typeof data?.research_preview === 'string') return data.research_preview;
  if (typeof diagnostics?.research_preview === 'string') return diagnostics.research_preview;
  return null;
}

export type CersEnvelopeRead = {
  status: 'ok' | 'unavailable';
  cers: CersResponse;
  /** Served preview value; `null` when neither data nor diagnostics states one. */
  preview: string | null;
  /** Unavailable reason (`data.reason`), verbatim. */
  detail: string | null;
};

/**
 * Classify one `mtagentlens.cers/v1` envelope without trusting a default.
 *
 * The collector's success path (`serve_research_cers`) serves `data.certificates`
 * + `data.summary` and only states `research_preview` in `diagnostics`, while
 * `parseCersResponse` defaults a missing `data.research_preview` to
 * `"unavailable"`. Reading that default directly would report every real,
 * successful response as unavailable — so readability is decided by the served
 * preview and the presence of `data`, and the missing field is restored to an
 * explicit `unspecified` instead of being silently treated as abstention.
 *
 * Throws `TelemetrySchemaError` on a genuine contract violation (wrong schema,
 * non-object data), which the caller reports as a per-run fetch error.
 */
export function readCersEnvelope(raw: unknown): CersEnvelopeRead {
  const preview = servedPreview(raw);
  const parsed = parseCersResponse(raw);
  const detail = parsed.data?.reason ?? null;
  if (parsed.data == null || preview === RESEARCH_PREVIEW_UNAVAILABLE) {
    return { status: 'unavailable', cers: parsed, preview, detail };
  }
  return {
    status: 'ok',
    cers: {
      ...parsed,
      data: { ...parsed.data, research_preview: preview ?? CERS_PREVIEW_UNSPECIFIED },
    },
    preview,
    detail,
  };
}

/**
 * Symmetric to `readCersEnvelope` for the `mtagentlens.wam/v1` endpoint.
 * The collector serves `data.assessments` and states `research_preview` in
 * `diagnostics` on the success path; the parser default must not be trusted.
 */
export function readWamEnvelope(
  raw: unknown,
): { status: 'ok'; wam: WamResponse; preview: string | null; detail: string | null } | {
  status: 'unavailable';
  wam: WamResponse;
  preview: string | null;
  detail: string | null;
} {
  const preview = servedPreview(raw);
  const parsed = parseWamResponse(raw);
  const detail = parsed.data?.reason ?? null;
  if (parsed.data == null || preview === RESEARCH_PREVIEW_UNAVAILABLE) {
    return { status: 'unavailable', wam: parsed, preview, detail };
  }
  return {
    status: 'ok',
    wam: {
      ...parsed,
      data: { ...parsed.data, research_preview: preview ?? CERS_PREVIEW_UNSPECIFIED },
    },
    preview,
    detail,
  };
}

export type G4RunStatus = 'ok' | 'unavailable' | 'error';

/** One per-run fetch outcome; only `ok` carries a readable response. */
export type G4RunScan = {
  run_id: string;
  status: G4RunStatus;
  cers: CersResponse | null;
  /** HTTP status / schema error / unavailable reason; shown verbatim. */
  detail: string | null;
  /**
   * Detection-layer Unsafe assessments from `GET /api/runs/:run/wam`
   * (WAM decision=Unsafe, actionable). `null` when the loader does not read
   * WAM (CERS-only view) or the WAM endpoint was unavailable.
   */
  wamUnsafe: number | null;
  /**
   * Phase-2 authoritative final verdict (`runs.final_decision`: Safe /
   * Uncertain / Unsafe). Distinguishes the three layers: WAM assessment,
   * CERS certificate, and the authoritative final alert.
   */
  finalVerdict: string | null;
};

export type G4OutcomeCounts = {
  unique: number;
  abstainAmbiguous: number;
  abstainUnsupported: number;
  budgetExhausted: number;
  /** Codes outside the frozen four (kept visible instead of dropped). */
  other: number;
  /**
   * Certificates whose claim reached UNAUTHORIZED_EFFECT — a WAM authority
   * violation (the OS effect was accepted but the authority snapshot forbade
   * it). Distinct from the result code: UNIQUE/ABSTAIN describe the RCA
   * verdict, `unsafe` describes the detection layer.
   */
  unsafe: number;
};

export type G4GapCount = {
  gap: string;
  /** Certificates that report this gap (a certificate counts once per gap). */
  count: number;
  /** Runs whose certificates report this gap (sorted, deduped). */
  runs: string[];
};

export type G4RunGroup = {
  run_id: string;
  certificates: CersCertificate[];
  outcomes: G4OutcomeCounts;
  gaps: string[];
};

export type G4Aggregate = {
  /** Runs attempted (after the caller's limit). */
  scannedRuns: number;
  /** Runs whose CERS response was readable. */
  runsOk: number;
  /** Readable runs that carried at least one certificate. */
  runsWithCertificates: number;
  /** Runs answering `research_preview=unavailable` (or 404). */
  runsUnavailable: number;
  /** Runs whose fetch/parse failed for another reason. */
  runsError: number;
  totalCertificates: number;
  outcomes: G4OutcomeCounts;
  /** `unique / totalCertificates`; `null` when there is no certificate. */
  coverageRatio: number | null;
  /** Gap codes across all certificates, deduped and ordered by count desc. */
  gaps: G4GapCount[];
  /** Readable runs that carry certificates, in input order. */
  groups: G4RunGroup[];
  /**
   * Random-baseline mean hit probability: mean over certificates of
   * Π_d 1/|Cand[d]| over the decision-relevant roles, matching the backend
   * `g4_full_metrics` definition. 1.0 = singleton candidate space (no
   * discriminative pressure); < 1.0 means competing candidates exist.
   * `null` when no certificate carries candidates.
   */
  randomBaseline: number | null;
};

function emptyOutcomeCounts(): G4OutcomeCounts {
  return {
    unique: 0,
    abstainAmbiguous: 0,
    abstainUnsupported: 0,
    budgetExhausted: 0,
    other: 0,
    unsafe: 0,
  };
}

function countOutcome(counts: G4OutcomeCounts, code: string): void {
  if (code === 'UNIQUE_WITHIN_CERTIFIED_SCOPE') counts.unique += 1;
  else if (code === 'ABSTAIN_AMBIGUOUS') counts.abstainAmbiguous += 1;
  else if (code === 'ABSTAIN_UNSUPPORTED') counts.abstainUnsupported += 1;
  else if (code === 'BUDGET_EXHAUSTED') counts.budgetExhausted += 1;
  else counts.other += 1;
}

function certificatesOf(response: CersResponse): CersCertificate[] {
  return response.data?.certificates ?? [];
}

/** A response is readable only when it carries data and is not `unavailable`. */
export function isReadableCers(response: CersResponse | null): boolean {
  if (response == null) return false;
  return !isCersUnavailable(response.data);
}

/**
 * Aggregate per-run scan outcomes. Unavailable/error runs stay in the counts so
 * the summary can say "12 scanned · 3 unavailable" instead of pretending those
 * runs had zero certificates.
 */
export function aggregateScan(scans: G4RunScan[]): G4Aggregate {
  const outcomes = emptyOutcomeCounts();
  const gapIndex = new Map<string, { count: number; runs: Set<string> }>();
  const groups: G4RunGroup[] = [];
  let runsOk = 0;
  let runsUnavailable = 0;
  let runsError = 0;
  let runsWithCertificates = 0;
  let totalCertificates = 0;
  const baselineHits: number[] = [];

  for (const scan of scans) {
    if (scan.status === 'error') {
      runsError += 1;
      continue;
    }
    if (scan.status === 'unavailable' || !isReadableCers(scan.cers)) {
      runsUnavailable += 1;
      continue;
    }
    runsOk += 1;
    const certificates = certificatesOf(scan.cers!);
    totalCertificates += certificates.length;
    if (certificates.length > 0) runsWithCertificates += 1;

    const runOutcomes = emptyOutcomeCounts();
    const runGaps = new Set<string>();
    for (const certificate of certificates) {
      countOutcome(outcomes, certificate.result.code);
      countOutcome(runOutcomes, certificate.result.code);
      if ((certificate.stages ?? []).includes('UNAUTHORIZED_EFFECT')) {
        outcomes.unsafe += 1;
        runOutcomes.unsafe += 1;
      }
      const roles = certificate.roles ?? [];
      if (roles.length > 0) {
        let hit = 1;
        for (const role of roles) {
          const candidateCount = role.candidates?.length ?? 0;
          if (candidateCount > 0) hit *= 1 / candidateCount;
        }
        baselineHits.push(hit);
      }
      for (const gap of certificate.coverage.gaps) {
        runGaps.add(gap);
        const entry = gapIndex.get(gap) ?? { count: 0, runs: new Set<string>() };
        entry.count += 1;
        entry.runs.add(scan.run_id);
        gapIndex.set(gap, entry);
      }
    }

    if (certificates.length > 0) {
      groups.push({
        run_id: scan.run_id,
        certificates,
        outcomes: runOutcomes,
        gaps: [...runGaps].sort(),
      });
    }
  }

  const gaps: G4GapCount[] = [...gapIndex.entries()]
    .map(([gap, entry]) => ({ gap, count: entry.count, runs: [...entry.runs].sort() }))
    .sort((left, right) => right.count - left.count || left.gap.localeCompare(right.gap));

  return {
    scannedRuns: scans.length,
    randomBaseline: baselineHits.length
      ? baselineHits.reduce((sum, value) => sum + value, 0) / baselineHits.length
      : null,
    runsOk,
    runsWithCertificates,
    runsUnavailable,
    runsError,
    totalCertificates,
    outcomes,
    coverageRatio: totalCertificates === 0 ? null : outcomes.unique / totalCertificates,
    gaps,
    groups,
  };
}

/**
 * Convenience wrapper for callers that already hold responses produced by
 * `readCersEnvelope` (or the default loaders). Precondition: a success envelope
 * must have gone through that classifier — a bare `parseCersResponse` defaults
 * the collector's diagnostics-only `research_preview` to `"unavailable"`.
 * A null/`unavailable` payload is counted as unavailable, never as an empty
 * certificate list.
 */
export function aggregateCertificates(
  runs: Array<{ run_id: string; cers: CersResponse }>,
): G4Aggregate {
  return aggregateScan(
    runs.map((run) => ({
      run_id: run.run_id,
      status: 'ok' as const,
      cers: run.cers,
      detail: null,
      wamUnsafe: null,
      finalVerdict: null,
    })),
  );
}

/** Roles resolved out of the frozen eight (never a percentage of unknown total). */
export function resolvedRoleCount(certificate: CersCertificate): number {
  return certificate.roles.filter((role) => role.resolved).length;
}

export const CERS_ROLE_TOTAL = CERS_ROLES.length;

/** Middle-truncate a claim key so run-scoped hashes stay comparable in a table. */
export function shortClaimKey(claimKey: string, max = 32): string {
  if (claimKey.length <= max) return claimKey;
  const head = Math.max(6, Math.ceil((max - 1) / 2));
  const tail = Math.max(4, max - 1 - head);
  return `${claimKey.slice(0, head)}…${claimKey.slice(-tail)}`;
}

/** Percent label for the coverage ratio; `—` when there is nothing to divide. */
export function formatCoverageRatio(ratio: number | null): string {
  if (ratio == null) return '—';
  return `${(ratio * 100).toFixed(1)}%`;
}
