/**
 * Adapters from the frozen telemetry projection to the Agent Prism OTLP input.
 *
 * Two sources, one hierarchy:
 * - `mtagentlens.spans/v1` spans carry the witnessed `parent_span_id`
 *   connections, so the tree mirrors the backend instead of being re-invented
 *   here.
 * - When the spans projection is not served yet, the trajectory ledger is
 *   used instead (same facts, no hierarchy witness) and flagged as derived.
 *
 * Durations stay `null` unless measured: open/instant spans get the
 * `mtl.duration.unknown` attribute, which the vendored SpanCard renders as `—`
 * (never `0ms`). Instant spans are still handed to the adapter with
 * `endTimeUnixNano = startTimeUnixNano` so the tree can render a marker.
 */
import { openTelemetrySpanAdapter } from '@evilmartians/agent-prism-data';
import type { TraceRecord, TraceSpan } from '@evilmartians/agent-prism-types';
import {
  laneForTrajectoryKind,
  sessionTokenTotal,
  spanLane,
  type SessionSummary,
  type Span,
  type SpanAttribute,
  type SpanKind,
  type SpanStatusCode,
  type TrajectoryRow,
} from './schema';

export type AgentPrismTrace = {
  traceRecord: TraceRecord;
  spans: TraceSpan[];
};

const OTEL_KIND: Record<SpanKind, number> = {
  INTERNAL: 1,
  SERVER: 2,
  CLIENT: 3,
  PRODUCER: 4,
  CONSUMER: 5,
};

const OTEL_STATUS: Record<SpanStatusCode, number> = {
  UNSET: 0,
  OK: 1,
  ERROR: 2,
};

function hashId(value: string, length: number): string {
  let hash = 2166136261;
  for (let index = 0; index < value.length; index += 1) {
    hash ^= value.charCodeAt(index);
    hash = Math.imul(hash, 16777619);
  }
  let output = '';
  let state = hash >>> 0;
  while (output.length < length) {
    state = Math.imul(state ^ (state >>> 13), 1274126177) >>> 0;
    output += state.toString(16).padStart(8, '0');
  }
  return output.slice(0, length);
}

function stringAttribute(key: string, value: string): SpanAttribute {
  return { key, value: { stringValue: value } };
}

function intAttribute(key: string, value: number): SpanAttribute {
  return { key, value: { intValue: String(value) } };
}

function boolAttribute(key: string, value: boolean): SpanAttribute {
  return { key, value: { boolValue: value } };
}

function withoutDuplicates(attributes: SpanAttribute[]): SpanAttribute[] {
  const seen = new Set<string>();
  return attributes.filter((attribute) => {
    if (seen.has(attribute.key)) return false;
    seen.add(attribute.key);
    return true;
  });
}

function deriveTraceRecord(
  session: SessionSummary,
  spansCount: number,
  startNs: number | null,
  endNs: number | null,
  traceId: string,
): TraceRecord {
  const durationMs =
    startNs != null && endNs != null && endNs >= startNs ? (endNs - startNs) / 1_000_000 : null;
  return {
    id: traceId,
    name: session.agent?.name ?? session.agent?.id ?? 'session',
    spansCount,
    durationMs: durationMs ?? 0,
    agentDescription: `${session.model ?? '模型未知'} · ${session.requests} requests · ${session.profile}`,
    startTime: Math.floor((startNs ?? session.started_at_ns ?? 0) / 1_000_000),
    totalTokens: sessionTokenTotal(session) ?? undefined,
  };
}

function toOtlpSpan(
  span: Span,
  rowsByObservation: Map<string, TrajectoryRow>,
  rowsBySpanId: Map<string, TrajectoryRow>,
): Record<string, unknown> {
  const row =
    (span.mtl_observation_id ? rowsByObservation.get(span.mtl_observation_id) : undefined) ??
    rowsBySpanId.get(span.span_id);
  // A point/open span has no measured duration: `end == start` or a missing
  // end must render `—` (0ms is reserved for a real measured zero).
  const durationUnknown =
    span.open ||
    span.end_time_ns == null ||
    span.duration_ms == null ||
    span.end_time_ns === span.start_time_ns;

  const attributes = [...span.attributes];
  const existing = new Set(attributes.map((attribute) => attribute.key));
  const add = (attribute: SpanAttribute) => {
    if (!existing.has(attribute.key)) {
      attributes.push(attribute);
      existing.add(attribute.key);
    }
  };

  if (!existing.has('gen_ai.request.model') && row?.model) {
    add(stringAttribute('gen_ai.request.model', row.model));
  }
  if (!existing.has('gen_ai.usage.input_tokens') && row?.input_tokens != null) {
    add(intAttribute('gen_ai.usage.input_tokens', row.input_tokens));
  }
  if (!existing.has('gen_ai.usage.output_tokens') && row?.output_tokens != null) {
    add(intAttribute('gen_ai.usage.output_tokens', row.output_tokens));
  }
  if (!existing.has('gen_ai.tool.name') && row?.tool_name) {
    add(stringAttribute('gen_ai.tool.name', row.tool_name));
  }
  add(stringAttribute('mtl.span.kind', spanLane(span)));
  add(boolAttribute('mtl.duration.unknown', durationUnknown));
  const observationId = span.mtl_observation_id ?? row?.row_id ?? null;
  if (observationId) add(stringAttribute('mtl.observation_id', observationId));
  if (row?.provenance) add(stringAttribute('mtl.provenance', row.provenance));
  if (row?.pairing) add(stringAttribute('mtl.pairing', row.pairing));
  if (row?.tool_call_id) add(stringAttribute('gen_ai.tool.call.id', row.tool_call_id));

  return {
    traceId: span.trace_id,
    spanId: span.span_id,
    ...(span.parent_span_id ? { parentSpanId: span.parent_span_id } : {}),
    name: span.name,
    kind: OTEL_KIND[span.kind],
    startTimeUnixNano: String(span.start_time_ns),
    // Instant/open spans get a zero-width marker; the duration display is the
    // explicit `—` because `mtl.duration.unknown` is true.
    endTimeUnixNano: String(span.end_time_ns ?? span.start_time_ns),
    status: {
      code: OTEL_STATUS[span.status.code],
      ...(span.status.message ? { message: span.status.message } : {}),
    },
    attributes: withoutDuplicates(attributes),
    events: span.events.map((event) => ({
      name: event.name,
      timeUnixNano: String(event.time_ns),
      attributes: event.attributes,
    })),
  };
}

export type TraceBuildOptions = {
  /**
   * Re-root the forest at these span ids (Trace tab scope: Root/Entrypoint).
   * Every retained span keeps its witnessed parent unless the parent is
   * outside the scope, in which case it becomes a top-level row.
   */
  rootSpanIds?: ReadonlySet<string> | null;
  /** Witnessed critical-path span ids (highlight only; no cost inference). */
  criticalPathIds?: readonly string[] | null;
};

export function buildAgentPrismTraceFromSpans(
  session: SessionSummary,
  spans: Span[],
  rows: TrajectoryRow[] = [],
  options: TraceBuildOptions = {},
): AgentPrismTrace {
  const rowsByObservation = new Map<string, TrajectoryRow>();
  const rowsBySpanId = new Map<string, TrajectoryRow>();
  for (const row of rows) {
    rowsByObservation.set(row.row_id, row);
    if (!rowsBySpanId.has(row.span_id)) rowsBySpanId.set(row.span_id, row);
  }

  // Scope re-rooting: retain roots + descendants, then drop parent links that
  // point outside the retained set so the tree stays valid.
  const retained =
    options.rootSpanIds == null
      ? spans
      : (() => {
          const keep = new Set<string>(options.rootSpanIds);
          let changed = true;
          while (changed) {
            changed = false;
            for (const span of spans) {
              if (
                !keep.has(span.span_id) &&
                span.parent_span_id != null &&
                keep.has(span.parent_span_id)
              ) {
                keep.add(span.span_id);
                changed = true;
              }
            }
          }
          return spans.filter((span) => keep.has(span.span_id));
        })();
  const keptIds = new Set(retained.map((span) => span.span_id));
  const critical = new Set(options.criticalPathIds ?? []);
  const rawSpans = retained.map((span) => {
    const converted = toOtlpSpan(span, rowsByObservation, rowsBySpanId);
    if (span.parent_span_id != null && !keptIds.has(span.parent_span_id)) {
      delete converted.parentSpanId;
    }
    if (critical.has(span.span_id)) {
      const attributes = (converted.attributes as SpanAttribute[]) ?? [];
      attributes.push(boolAttribute('mtl.critical_path', true));
    }
    return converted;
  });
  const traceId = spans[0]?.trace_id ?? hashId(session.session_id, 32);
  const startNs = spans.reduce<number | null>(
    (min, span) => (min == null || span.start_time_ns < min ? span.start_time_ns : min),
    null,
  );
  const endNs = spans.reduce<number | null>((max, span) => {
    const end = span.end_time_ns;
    if (end == null) return max;
    return max == null || end > max ? end : max;
  }, null);

  const converted = openTelemetrySpanAdapter.convertRawDocumentsToSpans({
    resourceSpans: [
      {
        resource: {
          attributes: [
            stringAttribute('service.name', 'mtagentlens'),
            stringAttribute('mtl.run.id', session.run_id),
            stringAttribute('mtl.session.id', session.session_id),
          ],
        },
        scopeSpans: [
          {
            scope: { name: 'io.mtagentlens.telemetry', version: 'v1' },
            spans: rawSpans,
          },
        ],
      },
    ],
  } as never);

  const traceRecord = deriveTraceRecord(
    session,
    retained.length,
    startNs ?? session.started_at_ns,
    endNs ?? session.ended_at_ns,
    traceId,
  );
  return { traceRecord, spans: converted };
}

/**
 * Derived hierarchy from the trajectory ledger. Used only while the spans
 * projection is unavailable: rows already carry `parent_span_id`, model,
 * tokens, provenance and pairing, so nothing is invented — the missing link is
 * the backend-witnessed span tree, which is stated in the UI.
 */
export function buildAgentPrismTraceFromRows(
  session: SessionSummary,
  rows: TrajectoryRow[],
): AgentPrismTrace {
  const traceId = hashId(session.session_id, 32);
  const rootId = hashId(`${session.session_id}:root`, 16);
  const startNs = session.started_at_ns ?? rows[0]?.timestamp_ns ?? null;
  const endNs = session.ended_at_ns ?? rows[rows.length - 1]?.timestamp_ns ?? startNs;
  const spanIdFor = (row: TrajectoryRow, index: number) =>
    hashId(`${row.span_id}:${index}:${row.row_id}`, 16);
  const convertedIdBySpanId = new Map<string, string>();
  rows.forEach((row, index) => {
    if (!convertedIdBySpanId.has(row.span_id)) {
      convertedIdBySpanId.set(row.span_id, spanIdFor(row, index));
    }
  });

  const rawSpans: Record<string, unknown>[] = [
    {
      traceId,
      spanId: rootId,
      name: session.agent?.name ?? session.agent?.id ?? 'session',
      kind: OTEL_KIND.INTERNAL,
      startTimeUnixNano: String(startNs ?? 0),
      endTimeUnixNano: String(endNs ?? startNs ?? 0),
      status: {
        code: session.status === 'error' ? OTEL_STATUS.ERROR : OTEL_STATUS.UNSET,
      },
      attributes: [
        stringAttribute('service.name', 'mtagentlens'),
        stringAttribute('mtl.run.id', session.run_id),
        stringAttribute('mtl.session.id', session.session_id),
        stringAttribute('mtl.span.kind', 'agent'),
        stringAttribute('gen_ai.operation.name', 'invoke_agent'),
        stringAttribute('gen_ai.agent.name', session.agent?.name ?? 'unknown agent'),
        stringAttribute('mtl.agent.basis', session.agent?.basis ?? 'run'),
        stringAttribute('mtl.profile', session.profile),
        stringAttribute('mtl.session.derivation', session.derivation),
        boolAttribute('mtl.synthetic_ids', true),
      ],
    },
    ...rows.map((row, index) => {
      const durationUnknown =
        row.duration_ms == null ||
        row.end_timestamp_ns == null ||
        row.end_timestamp_ns === row.timestamp_ns;
      const attributes: SpanAttribute[] = [
        stringAttribute('mtl.span.kind', laneForTrajectoryKind(row.kind, row.title)),
        boolAttribute('mtl.duration.unknown', durationUnknown),
        stringAttribute('mtl.status', row.status),
        stringAttribute('mtl.observation_id', row.row_id),
        ...(row.model ? [stringAttribute('gen_ai.request.model', row.model)] : []),
        ...(row.input_tokens != null
          ? [intAttribute('gen_ai.usage.input_tokens', row.input_tokens)]
          : []),
        ...(row.output_tokens != null
          ? [intAttribute('gen_ai.usage.output_tokens', row.output_tokens)]
          : []),
        ...(row.tool_name ? [stringAttribute('gen_ai.tool.name', row.tool_name)] : []),
        ...(row.agent ? [stringAttribute('mtl.agent.local_id', row.agent.id)] : []),
        ...(row.provenance ? [stringAttribute('mtl.provenance', row.provenance)] : []),
        ...(row.pairing ? [stringAttribute('mtl.pairing', row.pairing)] : []),
        ...(row.tool_call_id ? [stringAttribute('gen_ai.tool.call.id', row.tool_call_id)] : []),
      ];
      if (row.kind === 'request') {
        attributes.push(stringAttribute('gen_ai.operation.name', 'chat'));
      } else if (row.kind === 'tool_proposed' || row.kind === 'tool_dispatched') {
        attributes.push(stringAttribute('gen_ai.operation.name', 'execute_tool'));
      }
      const parentId =
        row.parent_span_id != null ? convertedIdBySpanId.get(row.parent_span_id) : undefined;
      return {
        traceId,
        spanId: spanIdFor(row, index),
        ...(parentId ? { parentSpanId: parentId } : { parentSpanId: rootId }),
        name: row.title,
        kind: OTEL_KIND.INTERNAL,
        startTimeUnixNano: String(row.timestamp_ns),
        endTimeUnixNano: String(row.end_timestamp_ns ?? row.timestamp_ns),
        status:
          row.status === 'error'
            ? { code: OTEL_STATUS.ERROR, message: 'provider error (captured status)' }
            : { code: OTEL_STATUS.OK },
        attributes: withoutDuplicates(attributes),
        events: [],
      };
    }),
  ];

  const converted = openTelemetrySpanAdapter.convertRawDocumentsToSpans({
    resourceSpans: [
      {
        resource: {
          attributes: [
            stringAttribute('service.name', 'mtagentlens'),
            stringAttribute('mtl.run.id', session.run_id),
          ],
        },
        scopeSpans: [
          {
            scope: { name: 'io.mtagentlens.telemetry', version: 'v1' },
            spans: rawSpans,
          },
        ],
      },
    ],
  } as never);

  return {
    traceRecord: deriveTraceRecord(session, rows.length + 1, startNs, endNs, traceId),
    spans: converted,
  };
}

/** Backwards-compatible name used by the Trace tab before /spans landed. */
export function buildAgentPrismTrace(
  session: SessionSummary,
  rows: TrajectoryRow[],
): AgentPrismTrace {
  return buildAgentPrismTraceFromRows(session, rows);
}

/** Reads a display string from a converted Agent Prism span attribute. */
export function convertedSpanAttribute(span: TraceSpan, key: string): string | null {
  const attribute = span.attributes?.find((entry) => entry.key === key);
  return attribute ? spanAttributeTextFromValue(attribute.value) : null;
}

function spanAttributeTextFromValue(value: {
  stringValue?: string;
  intValue?: number | string;
  doubleValue?: number;
  boolValue?: boolean;
}): string | null {
  if (value.stringValue != null) return value.stringValue;
  if (value.intValue != null) return String(value.intValue);
  if (value.doubleValue != null) return String(value.doubleValue);
  if (value.boolValue != null) return value.boolValue ? 'true' : 'false';
  return null;
}
