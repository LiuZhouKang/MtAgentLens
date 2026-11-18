/**
 * Flight Deck patch (local, not upstream): spans produced by the MtAgentLens
 * projection are not GenAI/OpenInference spans, so their Agent Prism category
 * is `unknown`. The frozen telemetry contract carries the display lane in
 * `mtl.span.kind`; this maps it to the vendored badge palette so the tree and
 * details header agree with the Session Flight Deck lanes.
 */
export type MtlKindBadge = { label: string; className: string };

export const MTL_KIND_BADGES: Record<string, MtlKindBadge> = {
  request: {
    label: "REQUEST",
    className: "bg-agentprism-badge-llm text-agentprism-badge-llm-foreground",
  },
  tool_proposed: {
    label: "TOOL PROPOSED",
    className: "bg-agentprism-badge-tool text-agentprism-badge-tool-foreground",
  },
  tool_dispatched: {
    label: "TOOL DISPATCH",
    className: "bg-agentprism-badge-tool text-agentprism-badge-tool-foreground",
  },
  process: {
    label: "PROCESS",
    className: "bg-agentprism-badge-agent text-agentprism-badge-agent-foreground",
  },
  file: {
    label: "FILE",
    className: "bg-agentprism-badge-chain text-agentprism-badge-chain-foreground",
  },
  network: {
    label: "NETWORK",
    className: "bg-agentprism-badge-retrieval text-agentprism-badge-retrieval-foreground",
  },
  effect: {
    label: "EFFECT",
    className: "bg-agentprism-badge-unknown text-agentprism-badge-unknown-foreground",
  },
  reasoning: {
    label: "REASONING",
    className:
      "bg-agentprism-badge-claude-thinking text-agentprism-badge-claude-thinking-foreground",
  },
  agent: {
    label: "AGENT",
    className: "bg-agentprism-badge-agent text-agentprism-badge-agent-foreground",
  },
  session: {
    label: "SESSION",
    className: "bg-agentprism-badge-agent text-agentprism-badge-agent-foreground",
  },
  error: {
    label: "ERROR",
    className: "bg-agentprism-error-muted text-agentprism-error-muted-foreground",
  },
};

type ReadonlyAttributeList = {
  attributes?:
    | readonly {
        readonly key: string;
        readonly value: {
          readonly arrayValue?: unknown;
          readonly boolValue?: boolean | undefined;
          readonly bytesValue?: unknown;
          readonly doubleValue?: number | undefined;
          readonly intValue?: number | string | undefined;
          readonly kvlistValue?: unknown;
          readonly stringValue?: string | undefined;
        };
      }[]
    | undefined;
};

export const getMtlSpanKind = (data: ReadonlyAttributeList): string | undefined => {
  const attribute = data.attributes?.find(
    (entry) => entry.key === "mtl.span.kind",
  );
  return attribute?.value.stringValue;
};

export const getMtlKindBadge = (
  data: ReadonlyAttributeList,
): MtlKindBadge | undefined => {
  const kind = getMtlSpanKind(data);
  return kind ? MTL_KIND_BADGES[kind] : undefined;
};
