/**
 * Pure derivations for the Session Flight Deck.
 *
 * Everything here is a projection of the frozen telemetry contract shapes —
 * the deck never invents a value. Lanes/outcomes are display labels derived
 * from witnessed `mtl.*` / `gen_ai.*` attributes, span names, or trajectory
 * kinds; unknown things stay `unknown`/`—` rather than defaulting to 0.
 */
import {
  formatSessionStatus,
  laneForTrajectoryKind,
  spanAttributeText,
  spanLane,
  type SessionStats,
  type SessionSummary,
  type Span,
  type SpanAttribute,
  type SpanAttributeValue,
  type SpanLane,
  type TrajectoryRow,
} from '@/lib/telemetry/schema';

import { formatAgent, sessionTokenTotal } from '@/lib/telemetry/schema';

export type DeckAttribute = { key: string; value: string };

/**
 * Rail ranking is also the default selection order: token volume first, then
 * request count, then agent name. Keeping one rank function keeps the deck and
 * the rail pointed at the same session.
 */
export function rankSessions(sessions: SessionSummary[]): SessionSummary[] {
  return [...sessions].sort((left, right) => {
    const leftTokens = sessionTokenTotal(left);
    const rightTokens = sessionTokenTotal(right);
    if (leftTokens !== rightTokens) {
      if (leftTokens == null) return 1;
      if (rightTokens == null) return -1;
      return rightTokens - leftTokens;
    }
    if (left.requests !== right.requests) return right.requests - left.requests;
    return formatAgent(left.agent).localeCompare(formatAgent(right.agent));
  });
}

export type DeckEventView = {
  name: string;
  timeNs: number;
  attributes: DeckAttribute[];
};

export type DeckEntry = {
  id: string;
  lane: SpanLane;
  label: string;
  detail: string | null;
  startNs: number;
  endNs: number | null;
  durationMs: number | null;
  depth: number;
  status: string;
  statusLabel: string;
  observationId: string | null;
  spanId: string;
  parentSpanId: string | null;
  kindLabel: string;
  provenance: string | null;
  pairing: string | null;
  attributes: DeckAttribute[];
  events: DeckEventView[];
  open: boolean;
};

export type DeckTimeline = {
  basis: 'spans' | 'trajectory';
  traceId: string | null;
  entries: DeckEntry[];
  windowStartNs: number;
  windowEndNs: number;
};

function attributeText(value: SpanAttributeValue): string {
  if (value.stringValue != null) return value.stringValue;
  if (value.intValue != null) return value.intValue;
  if (value.doubleValue != null) return String(value.doubleValue);
  if (value.boolValue != null) return value.boolValue ? 'true' : 'false';
  if (value.arrayValue != null) {
    return value.arrayValue.values.map((entry) => attributeText(entry)).join(', ');
  }
  return '';
}

export function deckAttributes(attributes: SpanAttribute[]): DeckAttribute[] {
  return attributes.map((attribute) => ({
    key: attribute.key,
    value: attributeText(attribute.value),
  }));
}

function firstAttribute(attributes: SpanAttribute[], keys: string[]): string | null {
  for (const key of keys) {
    const value = attributes.find((attribute) => attribute.key === key);
    if (value) {
      const text = attributeText(value.value);
      if (text) return text;
    }
  }
  return null;
}

const DETAIL_KEYS: Record<string, string[]> = {
  request: ['gen_ai.request.model', 'gen_ai.response.model', 'mtl.protocol.family', 'mtl.reasoning.chars'],
  tool_proposed: ['gen_ai.tool.name', 'mtl.link.basis', 'gen_ai.tool.call.id'],
  tool_dispatched: ['gen_ai.tool.name', 'mtl.link.basis', 'gen_ai.tool.call.id'],
  process: ['process.executable.name', 'process.command', 'process.pid'],
  file: ['file.path', 'mtl.file.path', 'mtl.effect.outcome'],
  network: ['net.peer.name', 'server.address', 'mtl.effect.outcome'],
  effect: ['mtl.effect.kind', 'mtl.effect.outcome'],
  agent: ['gen_ai.agent.name', 'mtl.agent.name', 'mtl.agent.local_id'],
  reasoning: ['mtl.reasoning.chars', 'mtl.reasoning.visibility', 'mtl.reasoning.source'],
  memory: ['mtl.memory.target_digest', 'mtl.effect.outcome', 'mtl.effect.kind'],
  error: ['error.type', 'mtl.error.type'],
  unknown: ['mtl.effect.kind', 'mtl.status'],
};

function spanDetail(span: Span, lane: SpanLane): string | null {
  const keys = DETAIL_KEYS[lane] ?? [];
  const direct = firstAttribute(span.attributes, keys);
  if (direct) return direct;
  const fallback = span.attributes.find(
    (attribute) =>
      !attribute.key.startsWith('service.') &&
      attribute.key !== 'mtl.duration.unknown' &&
      attribute.key !== 'mtl.span.kind',
  );
  return fallback ? `${fallback.key}=${attributeText(fallback.value)}` : null;
}

function spanDepth(span: Span, byId: Map<string, Span>, seen = new Set<string>()): number {
  if (!span.parent_span_id || seen.has(span.span_id)) return 0;
  const parent = byId.get(span.parent_span_id);
  if (!parent) return 0;
  seen.add(span.span_id);
  return 1 + spanDepth(parent, byId, seen);
}

function rowDepth(
  row: TrajectoryRow,
  bySpanId: Map<string, TrajectoryRow>,
  seen = new Set<string>(),
): number {
  if (!row.parent_span_id || seen.has(row.span_id)) return 0;
  const parent = bySpanId.get(row.parent_span_id);
  if (!parent) return 0;
  seen.add(row.span_id);
  return 1 + rowDepth(parent, bySpanId, seen);
}

function entryFromSpan(
  span: Span,
  byId: Map<string, Span>,
  row: TrajectoryRow | undefined,
): DeckEntry {
  const lane = spanLane(span);
  const detail = row?.detail ?? spanDetail(span, lane);
  const observationId = span.mtl_observation_id ?? row?.row_id ?? null;
  // Point/open spans carry no measured duration; `end === start` is a marker,
  // not a measured 0ms, so the hero renders an open-ended tick and `—`.
  const pointSpan =
    span.open ||
    span.end_time_ns == null ||
    span.duration_ms == null ||
    span.end_time_ns === span.start_time_ns;
  return {
    id: span.span_id,
    lane,
    label: span.name,
    detail,
    startNs: span.start_time_ns,
    endNs: pointSpan ? null : span.end_time_ns,
    durationMs: pointSpan ? null : span.duration_ms,
    depth: spanDepth(span, byId),
    status: span.status.code,
    statusLabel: formatSessionStatus(span.status.code),
    observationId,
    spanId: span.span_id,
    parentSpanId: span.parent_span_id,
    kindLabel: span.kind,
    provenance: row?.provenance ?? spanAttributeText(span, 'mtl.provenance'),
    pairing: row?.pairing ?? spanAttributeText(span, 'mtl.pairing'),
    attributes: deckAttributes(span.attributes),
    events: span.events.map((event) => ({
      name: event.name,
      timeNs: event.time_ns,
      attributes: deckAttributes(event.attributes),
    })),
    open: pointSpan,
  };
}

function entryFromRow(row: TrajectoryRow, bySpanId: Map<string, TrajectoryRow>): DeckEntry {
  const lane = laneForTrajectoryKind(row.kind, row.title);
  const attributes: DeckAttribute[] = [];
  if (row.model) attributes.push({ key: 'gen_ai.request.model', value: row.model });
  if (row.input_tokens != null) {
    attributes.push({ key: 'gen_ai.usage.input_tokens', value: String(row.input_tokens) });
  }
  if (row.output_tokens != null) {
    attributes.push({ key: 'gen_ai.usage.output_tokens', value: String(row.output_tokens) });
  }
  if (row.tool_name) attributes.push({ key: 'gen_ai.tool.name', value: row.tool_name });
  if (row.provenance) attributes.push({ key: 'mtl.provenance', value: row.provenance });
  if (row.pairing) attributes.push({ key: 'mtl.pairing', value: row.pairing });
  if (row.tool_call_id) attributes.push({ key: 'gen_ai.tool.call.id', value: row.tool_call_id });
  attributes.push({ key: 'mtl.row.kind', value: row.kind });

  // Same rule as spans: a trajectory row without a closed end is a point in
  // time, not a measured 0ms duration.
  const pointRow =
    row.end_timestamp_ns == null ||
    row.duration_ms == null ||
    row.end_timestamp_ns === row.timestamp_ns;
  return {
    id: row.row_id,
    lane,
    label: row.title,
    detail: row.detail,
    startNs: row.timestamp_ns,
    endNs: pointRow ? null : row.end_timestamp_ns,
    durationMs: pointRow ? null : row.duration_ms,
    depth: rowDepth(row, bySpanId),
    status: row.status,
    statusLabel: formatSessionStatus(row.status),
    observationId: row.row_id,
    spanId: row.span_id,
    parentSpanId: row.parent_span_id,
    kindLabel: row.kind,
    provenance: row.provenance,
    pairing: row.pairing,
    attributes,
    events: [],
    open: pointRow,
  };
}

/**
 * Timeline entries for the hero waterfall. Spans win when the projection is
 * served (backend-witnessed hierarchy); otherwise the trajectory ledger is
 * used and the model is marked `basis: 'trajectory'`.
 */
export function buildDeckTimeline(
  session: SessionSummary,
  spans: Span[] | null,
  rows: TrajectoryRow[],
  traceId: string | null = null,
  stateFilter: string | null = null,
): DeckTimeline {
  const rowsByObservation = new Map<string, TrajectoryRow>();
  const rowsBySpanId = new Map<string, TrajectoryRow>();
  for (const row of rows) {
    rowsByObservation.set(row.row_id, row);
    if (!rowsBySpanId.has(row.span_id)) rowsBySpanId.set(row.span_id, row);
  }

  const bySpanId = new Map<string, TrajectoryRow>();
  for (const row of rows) {
    if (!bySpanId.has(row.span_id)) bySpanId.set(row.span_id, row);
  }

  const spanById = new Map<string, Span>();
  if (spans) for (const span of spans) spanById.set(span.span_id, span);

  const startCandidates: number[] = [];
  const endCandidates: number[] = [];
  const entries: DeckEntry[] = [];

  if (spans && spans.length > 0) {
    for (const span of spans) {
      const row =
        (span.mtl_observation_id ? rowsByObservation.get(span.mtl_observation_id) : undefined) ??
        rowsBySpanId.get(span.span_id);
      const entry = entryFromSpan(span, spanById, row);
      entries.push(entry);
      startCandidates.push(span.start_time_ns);
      endCandidates.push(entry.endNs ?? span.start_time_ns);
    }
  } else {
    for (const row of rows) {
      entries.push(entryFromRow(row, bySpanId));
      startCandidates.push(row.timestamp_ns);
      endCandidates.push(row.end_timestamp_ns ?? row.timestamp_ns);
    }
  }

  const sessionStart = session.started_at_ns;
  const sessionEnd = session.ended_at_ns;
  if (sessionStart != null) startCandidates.push(sessionStart);
  if (sessionEnd != null) endCandidates.push(sessionEnd);

  const windowStartNs = startCandidates.length > 0 ? Math.min(...startCandidates) : 0;
  const windowEndNs = endCandidates.length > 0 ? Math.max(...endCandidates) : windowStartNs;

  const filteredEntries = stateFilter ? entries.filter((entry) => stateMatchesLane(stateFilter, entry.lane)) : entries;
  return {
    basis: spans && spans.length > 0 ? 'spans' : 'trajectory',
    traceId,
    entries: filteredEntries,
    windowStartNs,
    windowEndNs: windowEndNs > windowStartNs ? windowEndNs : windowStartNs + 1_000_000,
  };
}

/** Map a state interval to the span lanes it contains. */
function stateMatchesLane(state: string, lane: SpanLane): boolean {
  switch (state) {
    case 'llm':
      return lane === 'request';
    case 'tool':
      return lane === 'tool_proposed' || lane === 'tool_dispatched';
    case 'memory':
    case 'memory_read':
    case 'memory_write':
      return lane === 'memory';
    case 'process':
      return lane === 'process';
    case 'effect':
      return lane === 'file' || lane === 'network' || lane === 'effect';
    case 'agent':
      return lane === 'agent';
    default:
      return true;
  }
}

export type EffectOutcome = 'success' | 'failure' | 'unknown';

export function effectOutcome(status: string): EffectOutcome {
  const normalized = status.toLowerCase();
  if (['success', 'ok', 'completed', 'allowed'].includes(normalized)) return 'success';
  if (['failure', 'failed', 'error', 'denied', 'blocked'].includes(normalized)) return 'failure';
  return 'unknown';
}

export function isRequestRow(row: TrajectoryRow): boolean {
  return row.kind === 'request';
}

export function isEffectRow(row: TrajectoryRow): boolean {
  return row.kind === 'effect';
}

export function requestRows(rows: TrajectoryRow[]): TrajectoryRow[] {
  return rows.filter(isRequestRow);
}

export function effectRows(rows: TrajectoryRow[]): TrajectoryRow[] {
  return rows.filter(isEffectRow);
}

export type TokenSegment = {
  id: 'input' | 'cache_read' | 'cache_write' | 'output';
  label: string;
  value: number | null;
  tone: 'info' | 'muted' | 'violet' | 'amber';
};

/**
 * Token composition segments. `input_tokens` is the normalized prompt total,
 * so cached prompt tokens are carved out of it instead of being added again.
 */
export function tokenSegments(session: SessionSummary, stats: SessionStats | null): TokenSegment[] {
  const input = stats?.input_tokens ?? session.input_tokens ?? null;
  const output = stats?.output_tokens ?? session.output_tokens ?? null;
  const cacheRead = stats?.cache_read_tokens ?? session.cache_read_tokens ?? null;
  const cacheWrite = stats?.cache_write_tokens ?? session.cache_write_tokens ?? null;
  const uncached = input != null ? Math.max(0, input - (cacheRead ?? 0) - (cacheWrite ?? 0)) : null;
  return [
    { id: 'input', label: 'Input', value: uncached, tone: 'info' },
    { id: 'cache_read', label: 'Cache read', value: cacheRead, tone: 'muted' },
    { id: 'cache_write', label: 'Cache write', value: cacheWrite, tone: 'violet' },
    { id: 'output', label: 'Output', value: output, tone: 'amber' },
  ];
}

export function tokenTotal(segments: TokenSegment[]): number {
  return segments.reduce((total, segment) => total + (segment.value ?? 0), 0);
}

/** True when at least one span name/attribute shows a witnessed tool dispatch. */
export function hasWitnessedSpanTree(spans: Span[] | null): boolean {
  return spans != null && spans.length > 0;
}

// ── request ledger grouping (P5) ────────────────────────────────────────────

export type RequestChildRow = { row: TrajectoryRow; depth: number };

export type RequestGroup = {
  request: TrajectoryRow;
  children: RequestChildRow[];
};

export type GroupedRequestRows = {
  groups: RequestGroup[];
  /** Rows without a witnessed request ancestor (e.g. root-level effects). */
  unassigned: TrajectoryRow[];
  /** True when every group has witnessed parent links (basis available). */
  witnessed: boolean;
};

/**
 * Groups ledger rows by request using witnessed `parent_span_id` links only.
 * A tool/effect row is attached to the request that is its nearest request
 * ancestor; rows with no witnessed request ancestor stay `unassigned` instead
 * of being guessed into a group.
 */
export function groupRequestRows(rows: TrajectoryRow[]): GroupedRequestRows {
  const bySpanId = new Map<string, TrajectoryRow>();
  for (const row of rows) {
    if (row.span_id && !bySpanId.has(row.span_id)) bySpanId.set(row.span_id, row);
  }
  const requests = rows.filter((row) => row.kind === 'request');
  const requestBySpan = new Map<string, TrajectoryRow>();
  for (const request of requests) requestBySpan.set(request.span_id, request);

  const groups = new Map<string, RequestGroup>();
  for (const request of requests) {
    groups.set(request.span_id, { request, children: [] });
  }
  const unassigned: TrajectoryRow[] = [];

  for (const row of rows) {
    if (row.kind === 'request') continue;
    let current: TrajectoryRow | undefined = row;
    let depth = 0;
    const seen = new Set<string>();
    let owner: TrajectoryRow | null = null;
    while (current?.parent_span_id != null && !seen.has(current.span_id)) {
      seen.add(current.span_id);
      const parent = bySpanId.get(current.parent_span_id);
      if (!parent) break;
      depth += 1;
      if (requestBySpan.has(parent.span_id)) {
        owner = parent;
        break;
      }
      current = parent;
    }
    if (owner) {
      groups.get(owner.span_id)?.children.push({ row, depth });
    } else {
      unassigned.push(row);
    }
  }

  for (const group of groups.values()) {
    group.children.sort((left, right) => left.row.timestamp_ns - right.row.timestamp_ns);
  }

  return {
    groups: requests.map((request) => groups.get(request.span_id)!),
    unassigned,
    witnessed: requests.some((request) => request.parent_span_id != null || groups.get(request.span_id)!.children.length > 0),
  };
}

export type RequestDisplayRow =
  | { type: 'request'; request: TrajectoryRow; groupIndex: number; childCount: number }
  | { type: 'child'; row: TrajectoryRow; groupIndex: number; depth: number };

/** Flat display rows for the collapsible grouped ledger (virtualization input). */
export function requestDisplayRows(
  grouped: GroupedRequestRows,
  expanded: ReadonlySet<string>,
): RequestDisplayRow[] {
  const display: RequestDisplayRow[] = [];
  grouped.groups.forEach((group, groupIndex) => {
    display.push({
      type: 'request',
      request: group.request,
      groupIndex,
      childCount: group.children.length,
    });
    if (expanded.has(group.request.span_id)) {
      for (const child of group.children) {
        display.push({ type: 'child', row: child.row, groupIndex, depth: child.depth });
      }
    }
  });
  return display;
}
