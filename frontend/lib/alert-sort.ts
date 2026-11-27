import type { ResponsibilityAlert } from '@/lib/types';

/** 告警展示排序（ADR-0079/0081）。 */
export type AlertSort = 'time' | 'weight';

const DECISION_RANK: Record<string, number> = {
  Unsafe: 0,
  Uncertain: 1,
  Safe: 2,
};

const SEVERITY_RANK: Record<string, number> = {
  Critical: 0,
  Warning: 1,
  Info: 2,
};

/**
 * 按所选方式排序告警，返回新数组（不修改输入）。
 *
 * `time` 是既有契约：时间倒序，最新在前。
 *
 * `weight` 是证据序：先 decision（Unsafe > Uncertain > Safe），再 severity
 * （Critical > Warning > Info），最后时间倒序。**时间只作末位 tiebreak**——
 * 一条旧的 Unsafe 必须排在新的 Safe 之前，否则运维会先看到无害的新记录。
 *
 * 与后端 `get_alerts_by_weight` 的排序键保持一致；两处若不一致，切换排序时
 * 列表会跳动。
 */
export function orderAlertsForDisplay(
  alerts: ResponsibilityAlert[],
  sort: AlertSort,
): ResponsibilityAlert[] {
  const copy = [...alerts];
  if (sort === 'time') {
    copy.sort((a, b) => b.timestamp_ns - a.timestamp_ns);
    return copy;
  }
  copy.sort((a, b) => {
    const byDecision =
      (DECISION_RANK[a.decision] ?? 9) - (DECISION_RANK[b.decision] ?? 9);
    if (byDecision !== 0) return byDecision;
    const bySeverity =
      (SEVERITY_RANK[a.severity] ?? 9) - (SEVERITY_RANK[b.severity] ?? 9);
    if (bySeverity !== 0) return bySeverity;
    return b.timestamp_ns - a.timestamp_ns;
  });
  return copy;
}
