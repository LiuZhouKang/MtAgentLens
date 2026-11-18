/**
 * Critical path for the Trace tab.
 *
 * Computed strictly from witnessed span durations (`duration_ms` non-null and
 * the span not open). Unknown durations are excluded from the sum — a span
 * with an unmeasured duration contributes 0 and is reported as
 * `unknownCount`, never coerced to a measured zero. When no span has a
 * witnessed duration the whole path is `unknown`.
 *
 * Algorithm: exclusive self time = span.duration - sum(known child durations),
 * clamped ≥ 0; the critical path is the root→leaf path with the largest known
 * self-time sum (ties: fewer unknown nodes).
 */
import { spanAttributeText, spanLane, type Span, type SpanLane } from './schema';

export type CriticalPathState = 'unknown' | 'partial' | 'complete';

export type CriticalPathResult = {
  state: CriticalPathState;
  /** Span ids on the chosen path (root first, leaf last). */
  spanIds: string[];
  /** Known duration sum along the path; null when nothing is witnessed. */
  totalMs: number | null;
  /** Spans on the path whose duration is unknown (excluded from totalMs). */
  unknownCount: number;
  /** Number of spans in the trace that carry a witnessed duration. */
  witnessedCount: number;
};

const EMPTY: CriticalPathResult = {
  state: 'unknown',
  spanIds: [],
  totalMs: null,
  unknownCount: 0,
  witnessedCount: 0,
};

type Node = {
  span: Span;
  known: boolean;
  selfMs: number;
  children: string[];
  parent: string | null;
};

export function computeCriticalPath(spans: Span[]): CriticalPathResult {
  if (spans.length === 0) return EMPTY;

  const nodes = new Map<string, Node>();
  for (const span of spans) {
    const known =
      !span.open && span.duration_ms != null && Number.isFinite(span.duration_ms) && span.duration_ms >= 0;
    nodes.set(span.span_id, {
      span,
      known,
      selfMs: known ? span.duration_ms ?? 0 : 0,
      children: [],
      parent: span.parent_span_id,
    });
  }

  const roots: string[] = [];
  for (const node of nodes.values()) {
    if (node.parent != null && nodes.has(node.parent)) {
      nodes.get(node.parent)!.children.push(node.span.span_id);
    } else {
      roots.push(node.span.span_id);
    }
  }

  // Exclusive self time: subtract known child durations that sit inside it.
  for (const node of nodes.values()) {
    if (!node.known) continue;
    const childKnown = node.children.reduce((sum, id) => {
      const child = nodes.get(id);
      return sum + (child?.known ? child.selfMs : 0);
    }, 0);
    node.selfMs = Math.max(0, (node.span.duration_ms ?? 0) - childKnown);
  }

  const witnessedCount = Array.from(nodes.values()).filter((node) => node.known).length;
  if (witnessedCount === 0) return { ...EMPTY, witnessedCount: 0 };

  type Best = { knownMs: number; unknownCount: number; path: string[] };
  const memo = new Map<string, Best>();

  const bestPath = (id: string): Best => {
    const cached = memo.get(id);
    if (cached) return cached;
    const node = nodes.get(id)!;
    let bestChild: Best | null = null;
    for (const childId of node.children) {
      const candidate = bestPath(childId);
      if (
        bestChild == null ||
        candidate.knownMs > bestChild.knownMs ||
        (candidate.knownMs === bestChild.knownMs && candidate.unknownCount < bestChild.unknownCount)
      ) {
        bestChild = candidate;
      }
    }
    const self: Best = {
      knownMs: node.selfMs,
      unknownCount: node.known ? 0 : 1,
      path: [id],
    };
    const result: Best =
      bestChild == null
        ? self
        : {
            knownMs: self.knownMs + bestChild.knownMs,
            unknownCount: self.unknownCount + bestChild.unknownCount,
            path: [...self.path, ...bestChild.path],
          };
    memo.set(id, result);
    return result;
  };

  let best: Best | null = null;
  for (const rootId of roots) {
    const candidate = bestPath(rootId);
    if (
      best == null ||
      candidate.knownMs > best.knownMs ||
      (candidate.knownMs === best.knownMs && candidate.unknownCount < best.unknownCount)
    ) {
      best = candidate;
    }
  }
  if (best == null) return { ...EMPTY, witnessedCount };

  // Reported time is the union of witnessed wall-clock intervals on the path
  // (nested ancestry → root's witnessed interval covers its known children).
  // Unknown spans contribute nothing but are counted; never coerced to 0.
  const intervals = best.path
    .map((id) => nodes.get(id)!.span)
    .filter(
      (span) =>
        !span.open &&
        span.duration_ms != null &&
        span.end_time_ns != null &&
        span.end_time_ns > span.start_time_ns,
    )
    .map((span) => [span.start_time_ns, span.end_time_ns as number] as const)
    .sort((left, right) => left[0] - right[0]);
  let mergedMs = 0;
  let currentStart: number | null = null;
  let currentEnd: number | null = null;
  for (const [start, end] of intervals) {
    if (currentStart == null || currentEnd == null) {
      currentStart = start;
      currentEnd = end;
    } else if (start <= currentEnd) {
      currentEnd = Math.max(currentEnd, end);
    } else {
      mergedMs += (currentEnd - currentStart) / 1_000_000;
      currentStart = start;
      currentEnd = end;
    }
  }
  if (currentStart != null && currentEnd != null) {
    mergedMs += (currentEnd - currentStart) / 1_000_000;
  }

  return {
    state: best.unknownCount === 0 ? 'complete' : mergedMs > 0 ? 'partial' : 'unknown',
    spanIds: best.path,
    totalMs: mergedMs,
    unknownCount: best.unknownCount,
    witnessedCount,
  };
}

export type SpanScope = 'all' | 'root' | 'entrypoint';

export const SPAN_SCOPES: readonly SpanScope[] = ['all', 'root', 'entrypoint'];

export const SPAN_SCOPE_LABELS: Record<SpanScope, string> = {
  all: 'All',
  root: 'Root',
  entrypoint: 'Entrypoint',
};

const ENTRYPOINT_LANES: readonly SpanLane[] = ['request'];

/**
 * Root span ids for a scope. `all` keeps the projection roots untouched;
 * `root` shows only spans without a witnessed parent; `entrypoint` re-roots
 * the forest at witnessed request spans (the HTTP entry of each exchange) so
 * the tree stays a valid hierarchy instead of dropping orphaned children.
 */
export function scopeRootIds(spans: Span[], scope: SpanScope): Set<string> | null {
  if (scope === 'all') return null;
  const roots = new Set(spans.filter((span) => span.parent_span_id == null).map((span) => span.span_id));
  if (scope === 'root') return roots;
  const entrypoints = spans
    .filter((span) => {
      const lane = spanLane(span);
      const pairing = spanAttributeText(span, 'mtl.link.basis');
      return ENTRYPOINT_LANES.includes(lane) || pairing === 'http_pairing';
    })
    .map((span) => span.span_id);
  if (entrypoints.length > 0) return new Set(entrypoints);
  return roots;
}
