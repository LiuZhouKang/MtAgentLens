import type { DeepReadonly, TraceSpan } from "@evilmartians/agent-prism-types";
import type { ReactElement } from "react";

import { findTimeRange, flattenSpans } from "@evilmartians/agent-prism-data";
import { useVirtualizer } from "@tanstack/react-virtual";
import { useCallback, useMemo, useRef } from "react";

import type { ReadonlyProps } from "./ReadonlyProps";
import type { SpanCardViewOptions } from "./SpanCard/SpanCard";
import type { SpanCardConnectorType } from "./SpanCard/SpanCardConnector";

import { getSpanBrandAvatar } from "./SpanCard/getSpanBrandAvatar";
import { SpanCard } from "./SpanCard/SpanCard";

/**
 * Flight Deck patch (local): virtualized tree rendering for large traces.
 *
 * Agent Prism's TreeView renders every span recursively; a 5 000-span session
 * would mount thousands of cards. This flattens the *visible* rows (respecting
 * expanded ids) and windows them with TanStack Virtual, reusing SpanCard for
 * the row itself so connectors/badges/timeline stay upstream-identical.
 * Non-virtualized trees keep using the untouched TreeView.
 */
type VirtualTreeViewProps = {
  expandedSpansIds: string[];
  onExpandSpansIdsChange: (ids: readonly string[]) => void;
  onSpanSelect?: ((span: DeepReadonly<TraceSpan>) => void) | undefined;
  selectedSpan?: TraceSpan | undefined;
  spanCardViewOptions?: SpanCardViewOptions | undefined;
  spans: TraceSpan[];
};

type FlatRow = {
  span: TraceSpan;
  level: number;
  isLastChild: boolean;
  hasChildren: boolean;
  prevConnectors: SpanCardConnectorType[];
};

type ExpandButtonPlacement = "inside" | "outside";

const ESTIMATED_ROW_HEIGHT = 32;

function connectorsFor({
  level,
  isLastChild,
  prevConnectors,
  expandButton,
}: {
  level: number;
  isLastChild: boolean;
  prevConnectors: readonly SpanCardConnectorType[];
  expandButton: ExpandButtonPlacement;
}): SpanCardConnectorType[] {
  // Mirrors SpanCard.getConnectorsLayout exactly; keep in sync with upstream.
  const connectors: SpanCardConnectorType[] = [];
  if (level === 0) {
    return expandButton === "inside" ? [] : ["vertical"];
  }
  for (let index = 0; index < level - 1; index += 1) {
    connectors.push("vertical");
  }
  connectors.push(isLastChild ? "corner-top-right" : "t-right");
  for (let index = 0; index < prevConnectors.length; index += 1) {
    if (prevConnectors[index] === "empty" || prevConnectors[index] === "corner-top-right") {
      connectors[index] = "empty";
    }
  }
  return connectors;
}

function flattenRows(
  spans: readonly TraceSpan[],
  expanded: readonly string[],
  expandButton: ExpandButtonPlacement,
  level = 0,
  prevConnectors: SpanCardConnectorType[] = [],
): FlatRow[] {
  const rows: FlatRow[] = [];
  spans.forEach((span, index) => {
    const isLastChild = index === spans.length - 1;
    const hasChildren = Boolean(span.children?.length);
    rows.push({ span, level, isLastChild, hasChildren, prevConnectors });
    if (hasChildren && expanded.includes(span.id)) {
      rows.push(
        ...flattenRows(
          span.children ?? [],
          expanded,
          expandButton,
          level + 1,
          connectorsFor({ level, isLastChild, prevConnectors, expandButton }),
        ),
      );
    }
  });
  return rows;
}

export const TreeViewVirtual = ({
  expandedSpansIds,
  onExpandSpansIdsChange,
  onSpanSelect,
  selectedSpan,
  spanCardViewOptions,
  spans,
}: ReadonlyProps<VirtualTreeViewProps>): ReactElement => {
  const scrollRef = useRef<HTMLDivElement>(null);
  const expandButton: ExpandButtonPlacement = spanCardViewOptions?.expandButton ?? "inside";
  const rows = useMemo(
    () => flattenRows(spans as unknown as TraceSpan[], expandedSpansIds, expandButton),
    [spans, expandedSpansIds, expandButton],
  );
  const allCards = useMemo(() => flattenSpans(spans as unknown as TraceSpan[]), [spans]);
  const { maxEnd, minStart } = useMemo(() => findTimeRange(allCards), [allCards]);

  // eslint-disable-next-line react-hooks/incompatible-library -- @tanstack/react-virtual is a stable external store
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ESTIMATED_ROW_HEIGHT,
    overscan: 12,
  });

  const focusRow = useCallback(
    (index: number) => {
      const clamped = Math.max(0, Math.min(index, rows.length - 1));
      if (clamped !== index) return;
      virtualizer.scrollToIndex(clamped, { align: "auto" });
      // The row may not be mounted yet on this frame; focus after paint.
      requestAnimationFrame(() => {
        const container = scrollRef.current;
        if (!container) return;
        const nodes = container.querySelectorAll<HTMLElement>('[role="treeitem"]');
        nodes[clamped]?.focus();
      });
    },
    [rows.length, virtualizer],
  );

  const handleKeyDown = useCallback(
    (event: React.KeyboardEvent<HTMLDivElement>) => {
      const container = scrollRef.current;
      if (!container) return;
      const nodes = Array.from(container.querySelectorAll<HTMLElement>('[role="treeitem"]'));
      const active = document.activeElement as HTMLElement | null;
      const index = active ? nodes.indexOf(active) : -1;
      if (index < 0) return;
      const row = rows[index];
      if (event.key === "ArrowDown") {
        event.preventDefault();
        focusRow(index + 1);
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        focusRow(index - 1);
      } else if (event.key === "Home") {
        event.preventDefault();
        focusRow(0);
      } else if (event.key === "End") {
        event.preventDefault();
        focusRow(rows.length - 1);
      } else if (event.key === "ArrowRight" || event.key === "ArrowLeft") {
        event.preventDefault();
        if (!row) return;
        const expanded = expandedSpansIds.includes(row.span.id);
        if (event.key === "ArrowRight" && row.hasChildren && !expanded) {
          onExpandSpansIdsChange([...expandedSpansIds, row.span.id]);
        } else if (event.key === "ArrowLeft" && expanded) {
          onExpandSpansIdsChange(expandedSpansIds.filter((id) => id !== row.span.id));
        } else if (event.key === "ArrowLeft") {
          for (let parentIndex = index - 1; parentIndex >= 0; parentIndex -= 1) {
            if (rows[parentIndex].level === row.level - 1) {
              focusRow(parentIndex);
              break;
            }
          }
        }
      }
    },
    [expandedSpansIds, focusRow, onExpandSpansIdsChange, rows],
  );

  return (
    <div
      className="h-full min-h-0 w-full px-4"
      data-testid="virtual-tree"
      data-row-count={rows.length}
      onKeyDown={handleKeyDown}
    >
      <div className="text-agentprism-muted-foreground shrink-0 pb-1 text-right text-xs">
        {rows.length.toLocaleString()} visible spans · virtualized
      </div>
      <div
        ref={scrollRef}
        className="min-h-0 overflow-y-auto"
        style={{ maxHeight: "100%", height: "calc(100% - 18px)" }}
        role="tree"
        tabIndex={0}
        aria-label="Hierarchical card list (virtualized)"
      >
        <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
          {virtualizer.getVirtualItems().map((item) => {
            const row = rows[item.index];
            const span = row.span;
            return (
              <div
                key={item.key}
                role="presentation"
                data-index={item.index}
                ref={virtualizer.measureElement}
                style={{
                  position: "absolute",
                  top: 0,
                  left: 0,
                  width: "100%",
                  transform: `translateY(${item.start}px)`,
                }}
              >
                <SpanCard
                  avatar={getSpanBrandAvatar(span)}
                  data={{ ...span, children: [] }}
                  expandedSpansIds={expandedSpansIds}
                  hasChildrenOverride={row.hasChildren}
                  isLastChild={row.isLastChild}
                  level={row.level}
                  maxEnd={maxEnd}
                  minStart={minStart}
                  onExpandSpansIdsChange={onExpandSpansIdsChange}
                  onSpanSelect={onSpanSelect}
                  prevLevelConnectors={row.prevConnectors}
                  selectedSpan={selectedSpan}
                  viewOptions={spanCardViewOptions}
                />
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
};
