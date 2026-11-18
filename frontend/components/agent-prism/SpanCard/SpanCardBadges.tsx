import type { TraceSpan } from "@evilmartians/agent-prism-types";
import type { ReactElement } from "react";

import {
  getTotalCost,
  getTotalTokens,
  hasReportedCost,
} from "@evilmartians/agent-prism-data";
import { CircleDot } from "lucide-react";

import type { ReadonlyProps } from "../ReadonlyProps";

import { getMtlKindBadge } from "../mtlSpanKindBadge";
import { Badge } from "../Badge";
import { PriceBadge } from "../PriceBadge";
import { SpanBadge } from "../SpanBadge";
import { TokensBadge } from "../TokensBadge";

type SpanCardBagdesProps = {
  data: TraceSpan;
};

/**
 * Flight Deck patch: spans from `mtl.*` are not GenAI/OAI spans, so the upstream
 * category would render every process/file/effect span as UNKNOWN. When the
 * contract lane (`mtl.span.kind`) is present, show that instead.
 */
export const SpanCardBadges = ({
  data,
}: ReadonlyProps<SpanCardBagdesProps>): ReactElement => {
  const mtlBadge = getMtlKindBadge(data);

  return (
    <div className="flex flex-wrap items-center justify-start gap-1">
      {mtlBadge ? (
        <Badge
          className={mtlBadge.className}
          iconStart={<CircleDot className="size-2.5" />}
          label={mtlBadge.label}
          unstyled
        />
      ) : (
        <SpanBadge category={data.type} />
      )}

      {data.tokenUsage ? (
        <>
          <TokensBadge tokensCount={getTotalTokens(data.tokenUsage)} />
          {hasReportedCost(data.tokenUsage) && (
            <PriceBadge cost={getTotalCost(data.tokenUsage)} />
          )}
        </>
      ) : null}
    </div>
  );
};
