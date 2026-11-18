/**
 * Validated call observations from a run's events artifact.
 *
 * The Rust collector emits `mtagentlens.calls/v1`; nothing in here invents
 * records or fills missing usage with zero. Unknown values stay unknown,
 * numeric values that JSON cannot represent exactly stay unrepresentable, and
 * malformed/unknown schemas throw instead of degrading to "0 observations".
 */

export const CALLS_SCHEMA = 'mtagentlens.calls/v1';
export const CALL_OBSERVATION_SCHEMA = 'mtagentlens.call-observation/v1';
export const CALLS_VIEW_SCHEMA = 'mtagentlens.calls-view/v1';
export const CALL_OBSERVATION_VIEW_SCHEMA = 'mtagentlens.call-observation-view/v1';
export const CALLS_SCOPE = 'events_artifact';
export const MAX_DISPLAYED_OBSERVATIONS = 100;
export const MAX_SNAPSHOT_OBSERVATIONS = 1000;

/** Only a run source, or the backend /db download tied to the active run, has an events artifact. */
export function isCallArtifactSource(
  dataSource: { kind: string; runId?: string | null } | null | undefined,
  activeRunId: string | null,
): boolean {
  if (!dataSource || !activeRunId) return false;
  if (dataSource.kind !== 'run' && dataSource.kind !== 'db') return false;
  return dataSource.runId === activeRunId;
}

export const CALL_PROTOCOLS = [
  'anthropic',
  'openai_chat',
  'openai_responses',
  'gemini',
  'mcp',
] as const;
export const CALL_KINDS = [
  'llm_response',
  'mcp_request',
  'mcp_response',
  'mcp_notification',
] as const;
export const CALL_STATUSES = ['observed', 'completed', 'incomplete', 'error'] as const;

/**
 * Process facts that produced an agent hint. All variants are inference from
 * captured process evidence; none authenticates the product or a logical
 * agent, and the UI must not present them as verified identity.
 */
export const AGENT_BASES = [
  'own_exec',
  'own_comm',
  'ancestor_exec',
  'ancestor_comm',
  'event_comm',
] as const;

export type CallProtocol = (typeof CALL_PROTOCOLS)[number];
export type CallKind = (typeof CALL_KINDS)[number];
export type CallStatus = (typeof CALL_STATUSES)[number];
export type AgentBasis = (typeof AGENT_BASES)[number];

export interface AgentRef {
  id: string;
  display_name: string;
  basis: AgentBasis;
  /** Ancestor distance from the event process; 0 means the process itself. */
  depth: number;
}

export type ObservedNumber =
  { state: 'known'; value: number } | { state: 'unknown' } | { state: 'unrepresentable' };

export type RpcId = { type: 'string' | 'number'; value: string } | null;

export interface CallObservation {
  schema: typeof CALL_OBSERVATION_SCHEMA;
  protocol: CallProtocol;
  kind: CallKind;
  status: CallStatus;
  model: string | null;
  operation: string | null;
  response_id: string | null;
  rpc_id: RpcId;
  input_tokens: ObservedNumber;
  output_tokens: ObservedNumber;
  cache_creation_input_tokens: ObservedNumber;
  cache_read_input_tokens: ObservedNumber;
  tool_names: string[];
  finish_reasons: string[];
  streaming: boolean;
  latency_ns: ObservedNumber;
  ttft_ns: ObservedNumber;
}

export interface CallObservationEntry {
  id: string;
  /** Decimal string; never converted through Number for IDs or duration inference. */
  timestamp_ns: string;
  pid: number | null;
  comm: string;
  source: string;
  /** Inferred agent hint; null when the backend omitted the field. */
  agent: AgentRef | null;
  observation: CallObservation;
}

export interface CallsSnapshot {
  schema: typeof CALLS_SCHEMA;
  scope: typeof CALLS_SCOPE;
  observations: CallObservationEntry[];
  total_observations: ObservedNumber;
  omitted_observations: ObservedNumber;
  incomplete_tail: boolean;
  rotated_logs_included: boolean;
  /** Bounded process table evicted facts; agent hints may be missing. */
  process_facts_truncated: boolean;
}

export interface CallFilters {
  protocol: CallProtocol | 'all';
  process: string;
  /** 'all' or a profile id from the agent hint. */
  agent: string;
  text: string;
}

export const USAGE_FIELDS = [
  'input_tokens',
  'output_tokens',
  'cache_creation_input_tokens',
  'cache_read_input_tokens',
] as const;

export type UsageField = (typeof USAGE_FIELDS)[number];

export interface UsageFieldSummary {
  sum: bigint;
  known: number;
  unknown: number;
  unrepresentable: number;
}

export interface UsageSummary {
  sample_count: number;
  fields: Record<UsageField, UsageFieldSummary>;
}

export class CallObservationSchemaError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'CallObservationSchemaError';
  }
}

function fail(path: string, message: string): never {
  throw new CallObservationSchemaError(`${path}: ${message}`);
}

function asRecord(value: unknown, path: string): Record<string, unknown> {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) {
    fail(path, 'expected object');
  }
  return value as Record<string, unknown>;
}

function optionalString(value: unknown, path: string): string | null {
  if (value === undefined || value === null) return null;
  if (typeof value !== 'string') fail(path, 'expected string or null');
  return value;
}

function requiredString(value: unknown, path: string): string {
  if (typeof value !== 'string' || value.length === 0) {
    fail(path, 'expected non-empty string');
  }
  return value;
}

function requiredBoolean(value: unknown, path: string): boolean {
  if (typeof value !== 'boolean') fail(path, 'expected boolean');
  return value;
}

function stringArray(value: unknown, path: string): string[] {
  if (!Array.isArray(value) || value.some((item) => typeof item !== 'string')) {
    fail(path, 'expected string array');
  }
  return [...value] as string[];
}

/**
 * u64 counters arrive as JSON numbers. Values above Number.MAX_SAFE_INTEGER
 * have already lost precision by the time JSON.parse returns, so they are
 * marked unrepresentable rather than silently folded into a total.
 */
function observedNumber(value: unknown, path: string): ObservedNumber {
  if (value === undefined || value === null) return { state: 'unknown' };
  if (
    typeof value !== 'number' ||
    !Number.isFinite(value) ||
    value < 0 ||
    !Number.isInteger(value)
  ) {
    fail(path, 'expected non-negative integer, null or missing');
  }
  if (!Number.isSafeInteger(value)) return { state: 'unrepresentable' };
  return { state: 'known', value };
}

function parseRpcId(value: unknown, path: string): RpcId {
  if (value === undefined || value === null) return null;
  const record = asRecord(value, path);
  const type = record.type;
  if (type !== 'string' && type !== 'number') {
    fail(`${path}.type`, 'expected "string" or "number"');
  }
  const raw = record.value;
  if (typeof raw !== 'string') fail(`${path}.value`, 'expected string');
  if (type === 'number' && !/^-?\d+$/.test(raw)) {
    fail(`${path}.value`, 'numeric rpc ids must be signed integer decimal strings');
  }
  return { type, value: raw };
}

/**
 * The backend omits the field entirely when no agent was inferred. A present
 * hint must be fully valid: a malformed basis or depth is a contract breach,
 * not a reason to quietly downgrade the row to "unknown agent".
 */
function parseAgent(value: unknown, path: string): AgentRef | null {
  if (value === undefined || value === null) return null;
  const record = asRecord(value, path);
  const id = requiredString(record.id, `${path}.id`);
  const display_name = requiredString(record.display_name, `${path}.display_name`);
  const basis = record.basis;
  if (!AGENT_BASES.includes(basis as AgentBasis)) {
    fail(`${path}.basis`, 'unknown agent match basis');
  }
  const depth = record.depth;
  if (typeof depth !== 'number' || !Number.isSafeInteger(depth) || depth < 0) {
    fail(`${path}.depth`, 'expected non-negative integer');
  }
  return { id, display_name, basis: basis as AgentBasis, depth };
}

function parseObservation(value: unknown, path: string): CallObservation {
  const record = asRecord(value, path);
  if (record.schema !== CALL_OBSERVATION_SCHEMA) {
    fail(`${path}.schema`, `expected ${CALL_OBSERVATION_SCHEMA}`);
  }
  const protocol = record.protocol;
  if (!CALL_PROTOCOLS.includes(protocol as CallProtocol)) {
    fail(`${path}.protocol`, 'unknown protocol');
  }
  const kind = record.kind;
  if (!CALL_KINDS.includes(kind as CallKind)) {
    fail(`${path}.kind`, 'unknown kind');
  }
  const status = record.status;
  if (!CALL_STATUSES.includes(status as CallStatus)) {
    fail(`${path}.status`, 'unknown status');
  }
  return {
    schema: CALL_OBSERVATION_SCHEMA,
    protocol: protocol as CallProtocol,
    kind: kind as CallKind,
    status: status as CallStatus,
    model: optionalString(record.model, `${path}.model`),
    operation: optionalString(record.operation, `${path}.operation`),
    response_id: optionalString(record.response_id, `${path}.response_id`),
    rpc_id: parseRpcId(record.rpc_id, `${path}.rpc_id`),
    input_tokens: observedNumber(record.input_tokens, `${path}.input_tokens`),
    output_tokens: observedNumber(record.output_tokens, `${path}.output_tokens`),
    cache_creation_input_tokens: observedNumber(
      record.cache_creation_input_tokens,
      `${path}.cache_creation_input_tokens`,
    ),
    cache_read_input_tokens: observedNumber(
      record.cache_read_input_tokens,
      `${path}.cache_read_input_tokens`,
    ),
    tool_names: stringArray(record.tool_names, `${path}.tool_names`),
    finish_reasons: stringArray(record.finish_reasons, `${path}.finish_reasons`),
    streaming: requiredBoolean(record.streaming, `${path}.streaming`),
    latency_ns: observedNumber(record.latency_ns, `${path}.latency_ns`),
    ttft_ns: observedNumber(record.ttft_ns, `${path}.ttft_ns`),
  };
}

function parseEntry(value: unknown, path: string): CallObservationEntry {
  const record = asRecord(value, path);
  const pidValue = record.pid;
  let pid: number | null = null;
  if (pidValue !== undefined && pidValue !== null) {
    if (typeof pidValue !== 'number' || !Number.isSafeInteger(pidValue) || pidValue < 0) {
      fail(`${path}.pid`, 'expected safe non-negative integer or null');
    }
    pid = pidValue;
  }
  const timestamp = record.timestamp_ns;
  if (typeof timestamp !== 'string' || !/^\d+$/.test(timestamp)) {
    fail(`${path}.timestamp_ns`, 'expected decimal string');
  }
  try {
    BigInt(timestamp);
  } catch {
    fail(`${path}.timestamp_ns`, 'not a decimal integer');
  }
  return {
    id: requiredString(record.id, `${path}.id`),
    timestamp_ns: timestamp,
    pid,
    comm: requiredString(record.comm, `${path}.comm`),
    source: requiredString(record.source, `${path}.source`),
    agent: parseAgent(record.agent, `${path}.agent`),
    observation: parseObservation(record.observation, `${path}.observation`),
  };
}

export function parseCallsSnapshot(raw: unknown): CallsSnapshot {
  const record = asRecord(raw, 'calls');
  if (record.schema !== CALLS_SCHEMA) {
    fail('calls.schema', `expected ${CALLS_SCHEMA}`);
  }
  if (record.scope !== CALLS_SCOPE) {
    fail('calls.scope', `expected ${CALLS_SCOPE}`);
  }
  if (!Array.isArray(record.observations)) {
    fail('calls.observations', 'expected array');
  }
  if (record.observations.length > MAX_SNAPSHOT_OBSERVATIONS) {
    fail('calls.observations', `expected at most ${MAX_SNAPSHOT_OBSERVATIONS} records`);
  }
  const observations = record.observations.map((value, index) =>
    parseEntry(value, `calls.observations[${index}]`),
  );
  const seen = new Set<string>();
  for (const entry of observations) {
    if (seen.has(entry.id)) fail('calls.observations', `duplicate observation id ${entry.id}`);
    seen.add(entry.id);
  }
  const total_observations = observedNumber(record.total_observations, 'calls.total_observations');
  const omitted_observations = observedNumber(
    record.omitted_observations,
    'calls.omitted_observations',
  );
  if (total_observations.state === 'known' && omitted_observations.state === 'known') {
    if (total_observations.value !== observations.length + omitted_observations.value) {
      fail(
        'calls.total_observations',
        'must equal retained observations plus omitted_observations',
      );
    }
  }
  return {
    schema: CALLS_SCHEMA,
    scope: CALLS_SCOPE,
    observations,
    total_observations,
    omitted_observations,
    incomplete_tail: requiredBoolean(record.incomplete_tail, 'calls.incomplete_tail'),
    rotated_logs_included: requiredBoolean(
      record.rotated_logs_included,
      'calls.rotated_logs_included',
    ),
    process_facts_truncated:
      record.process_facts_truncated === undefined
        ? false
        : requiredBoolean(record.process_facts_truncated, 'calls.process_facts_truncated'),
  };
}

export function filterObservations(
  observations: CallObservationEntry[],
  filters: CallFilters,
): CallObservationEntry[] {
  const query = filters.text.trim().toLowerCase();
  return observations.filter((entry) => {
    if (filters.protocol !== 'all' && entry.observation.protocol !== filters.protocol) {
      return false;
    }
    if (filters.process !== 'all' && entry.comm !== filters.process) return false;
    if (filters.agent !== 'all' && entry.agent?.id !== filters.agent) return false;
    if (!query) return true;
    const haystack = [
      entry.id,
      entry.comm,
      entry.source,
      entry.agent?.id,
      entry.agent?.display_name,
      entry.observation.model,
      entry.observation.operation,
      entry.observation.response_id,
      entry.observation.rpc_id?.value,
      entry.observation.tool_names.join(' '),
      entry.observation.finish_reasons.join(' '),
    ]
      .filter((value): value is string => typeof value === 'string')
      .join(' ')
      .toLowerCase();
    return haystack.includes(query);
  });
}

export function summarizeUsage(observations: CallObservationEntry[]): UsageSummary {
  const fields = {} as Record<UsageField, UsageFieldSummary>;
  for (const field of USAGE_FIELDS) {
    fields[field] = { sum: BigInt(0), known: 0, unknown: 0, unrepresentable: 0 };
  }
  for (const entry of observations) {
    for (const field of USAGE_FIELDS) {
      const value = entry.observation[field];
      const summary = fields[field];
      if (value.state === 'known') {
        summary.sum += BigInt(value.value);
        summary.known += 1;
      } else if (value.state === 'unrepresentable') {
        summary.unrepresentable += 1;
      } else {
        summary.unknown += 1;
      }
    }
  }
  return { sample_count: observations.length, fields };
}

export function formatObservedNumber(value: ObservedNumber): string {
  if (value.state === 'known') return String(value.value);
  if (value.state === 'unrepresentable') return '无法精确表示';
  return '未知';
}

/** Count formatting alias used by the panel/tests. */
export const formatCount = formatObservedNumber;

export function formatDurationNs(value: ObservedNumber): string {
  if (value.state === 'known') return `${value.value} ns`;
  if (value.state === 'unrepresentable') return '无法精确表示';
  return '未知';
}

/** BigInt first; Number is only used for a safe millisecond timestamp display. */
export function formatTimestampNs(value: string): string {
  try {
    const milliseconds = BigInt(value) / BigInt(1_000_000);
    const dateLimit = BigInt(8_640_000_000_000_000);
    if (milliseconds > dateLimit || milliseconds < -dateLimit) return `${value} ns`;
    return new Date(Number(milliseconds)).toISOString().replace('T', ' ').slice(0, 23);
  } catch {
    return value;
  }
}

export function protocolLabel(protocol: CallProtocol): string {
  switch (protocol) {
    case 'anthropic':
      return 'Anthropic';
    case 'openai_chat':
      return 'OpenAI Chat';
    case 'openai_responses':
      return 'OpenAI Responses';
    case 'gemini':
      return 'Gemini';
    case 'mcp':
      return 'MCP';
  }
}

export function kindLabel(kind: CallKind): string {
  switch (kind) {
    case 'llm_response':
      return 'LLM 响应';
    case 'mcp_request':
      return 'MCP 请求';
    case 'mcp_response':
      return 'MCP 响应';
    case 'mcp_notification':
      return 'MCP 通知';
  }
}

/** Short Chinese description of the process evidence behind an agent hint. */
export function agentBasisLabel(basis: AgentBasis): string {
  switch (basis) {
    case 'own_exec':
      return '自有可执行';
    case 'own_comm':
      return '自有 comm';
    case 'ancestor_exec':
      return '祖先可执行';
    case 'ancestor_comm':
      return '祖先 comm';
    case 'event_comm':
      return '事件 comm';
  }
}

/** MCP "completed" is a protocol response, never proof that a tool executed. */
export function statusLabel(kind: CallKind, status: CallStatus): string {
  if (kind === 'mcp_response') {
    if (status === 'completed') return '协议响应完成';
    if (status === 'error') return '协议响应错误';
    if (status === 'incomplete') return '协议响应不完整';
  }
  switch (status) {
    case 'observed':
      return '已观测';
    case 'completed':
      return '完成';
    case 'incomplete':
      return '不完整';
    case 'error':
      return '错误';
  }
}

export function buildCallsMetadataExport(snapshot: CallsSnapshot, runId: string): string {
  return JSON.stringify(
    {
      schema: CALLS_VIEW_SCHEMA,
      source_schema: CALLS_SCHEMA,
      run_id: runId,
      scope: snapshot.scope,
      coverage: {
        total_observations: snapshot.total_observations,
        omitted_observations: snapshot.omitted_observations,
        incomplete_tail: snapshot.incomplete_tail,
        rotated_logs_included: snapshot.rotated_logs_included,
        process_facts_truncated: snapshot.process_facts_truncated,
      },
      observations: snapshot.observations.map((entry) => ({
        id: entry.id,
        timestamp_ns: entry.timestamp_ns,
        pid: entry.pid,
        comm: entry.comm,
        source: entry.source,
        agent: entry.agent
          ? {
              id: entry.agent.id,
              display_name: entry.agent.display_name,
              basis: entry.agent.basis,
              depth: entry.agent.depth,
            }
          : null,
        observation: {
          schema: CALL_OBSERVATION_VIEW_SCHEMA,
          source_schema: CALL_OBSERVATION_SCHEMA,
          protocol: entry.observation.protocol,
          kind: entry.observation.kind,
          status: entry.observation.status,
          model: entry.observation.model,
          operation: entry.observation.operation,
          response_id: entry.observation.response_id,
          rpc_id: entry.observation.rpc_id,
          input_tokens: entry.observation.input_tokens,
          output_tokens: entry.observation.output_tokens,
          cache_creation_input_tokens: entry.observation.cache_creation_input_tokens,
          cache_read_input_tokens: entry.observation.cache_read_input_tokens,
          tool_names: entry.observation.tool_names,
          finish_reasons: entry.observation.finish_reasons,
          streaming: entry.observation.streaming,
          latency_ns: entry.observation.latency_ns,
          ttft_ns: entry.observation.ttft_ns,
        },
      })),
    },
    null,
    2,
  );
}
