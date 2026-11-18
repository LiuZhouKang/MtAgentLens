import type { DeepReadonly, TraceSpan } from "@evilmartians/agent-prism-types";

import { findTimeRange, flattenSpans } from "@evilmartians/agent-prism-data";
import cn from "classnames";
import { type FC, type KeyboardEvent, useCallback, useRef } from "react";

import type { ReadonlyProps } from "./ReadonlyProps";
import type { SpanCardViewOptions } from "./SpanCard/SpanCard";

import { getSpanBrandAvatar } from "./SpanCard/getSpanBrandAvatar";
import { SpanCard } from "./SpanCard/SpanCard";
import { TreeViewVirtual } from "./TreeViewVirtual";

type TreeViewProps = {
  className?: string | undefined;
  expandedSpansIds: string[];
  onExpandSpansIdsChange: (ids: readonly string[]) => void;
  onSpanSelect?: ((span: DeepReadonly<TraceSpan>) => void) | undefined;
  selectedSpan?: TraceSpan | undefined;
  spanCardViewOptions?: SpanCardViewOptions | undefined;
  spans: TraceSpan[];
};

export const TreeView: FC<ReadonlyProps<TreeViewProps>> = ({
  className = "",
  expandedSpansIds,
  onExpandSpansIdsChange,
  onSpanSelect,
  selectedSpan,
  spanCardViewOptions,
  spans,
}) => {
  const allCards = flattenSpans(spans);
  const { maxEnd, minStart } = findTimeRange(allCards);
  const treeRef = useRef<HTMLUListElement>(null);

  // Keyboard tree navigation for non-virtualized traces (the virtualized
  // renderer owns its own roving focus): ↑/↓/Home/End move, ←/→ expand and
  // collapse the focused row's toggle.
  const handleKeyDown = useCallback((event: KeyboardEvent<HTMLUListElement>) => {
    const container = treeRef.current;
    if (!container) return;
    const nodes = Array.from(container.querySelectorAll<HTMLElement>('[role="treeitem"]'));
    const active = document.activeElement as HTMLElement | null;
    const index = active ? nodes.indexOf(active.closest('[role="treeitem"]') as HTMLElement) : -1;
    if (index < 0) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const next = Math.max(0, Math.min(nodes.length - 1, index + (event.key === "ArrowDown" ? 1 : -1)));
      nodes[next]?.focus();
    } else if (event.key === "Home" || event.key === "End") {
      event.preventDefault();
      nodes[event.key === "Home" ? 0 : nodes.length - 1]?.focus();
    } else if (event.key === "ArrowRight" || event.key === "ArrowLeft") {
      const node = nodes[index];
      const expanded = node.getAttribute("aria-expanded");
      if (expanded === "false" && event.key === "ArrowRight") {
        event.preventDefault();
        node.querySelector<HTMLButtonElement>('button[aria-label^="Expand"]')?.click();
      } else if (expanded === "true" && event.key === "ArrowLeft") {
        event.preventDefault();
        node.querySelector<HTMLButtonElement>('button[aria-label^="Collapse"]')?.click();
      }
    }
  }, []);

  // Flight Deck patch: large traces are windowed; small traces keep the
  // upstream recursive renderer (identical DOM, no virtualizer overhead).
  if (allCards.length > 200) {
    return (
      <TreeViewVirtual
        expandedSpansIds={expandedSpansIds}
        onExpandSpansIdsChange={onExpandSpansIdsChange}
        onSpanSelect={onSpanSelect}
        selectedSpan={selectedSpan}
        spanCardViewOptions={spanCardViewOptions}
        spans={spans}
      />
    );
  }

  return (
    <div className="w-full min-w-0 px-4">
      <ul
        ref={treeRef}
        aria-label="Hierarchical card list"
        className={cn(className, "overflow-x-auto pt-2")}
        role="tree"
        onKeyDown={handleKeyDown}
      >
        {spans.map((span, idx) => (
          <SpanCard
            avatar={getSpanBrandAvatar(span)}
            data={span}
            expandedSpansIds={expandedSpansIds}
            isLastChild={idx === spans.length - 1}
            key={span.id}
            level={0}
            maxEnd={maxEnd}
            minStart={minStart}
            onExpandSpansIdsChange={onExpandSpansIdsChange}
            onSpanSelect={onSpanSelect}
            selectedSpan={selectedSpan}
            viewOptions={spanCardViewOptions}
          />
        ))}
      </ul>
    </div>
  );
};
