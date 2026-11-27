import { describe, expect, it } from 'vitest';
import { orderAlertsForDisplay } from '@/lib/alert-sort';
import type { ResponsibilityAlert } from '@/lib/types';

const alert = (
  over: Partial<ResponsibilityAlert> & { alert_id: string },
): ResponsibilityAlert =>
  ({
    alert_id: over.alert_id,
    timestamp_ns: over.timestamp_ns ?? 1000,
    display_profile: over.display_profile ?? 'UnsafeByEngine',
    decision: over.decision ?? 'Unsafe',
    severity: over.severity ?? 'Warning',
    confidence: over.confidence ?? 0.85,
    authority: over.authority ?? 'Authoritative',
    reasoning: '',
    title: '',
    summary: '',
    action_hint: null,
    primary_agent: { agent_id: 'agent-a', claimed_role: null },
    involved_agents: [{ agent_id: 'agent-a', claimed_role: null }],
    engine: {} as ResponsibilityAlert['engine'],
    timeline: [],
    graph_snapshot: null,
    phase: 'Authoritative',
  }) as unknown as ResponsibilityAlert;

describe('orderAlertsForDisplay（ADR-0081）', () => {
  it('time 序按时间倒序，与既有列表契约一致', () => {
    const alerts = [
      alert({ alert_id: 'old', timestamp_ns: 100 }),
      alert({ alert_id: 'new', timestamp_ns: 300 }),
      alert({ alert_id: 'mid', timestamp_ns: 200 }),
    ];
    expect(orderAlertsForDisplay(alerts, 'time').map((a) => a.alert_id)).toEqual([
      'new',
      'mid',
      'old',
    ]);
  });

  it('weight 序把决定性的放前面，时间只作末位 tiebreak', () => {
    const alerts = [
      alert({ alert_id: 'safe-new', decision: 'Safe', severity: 'Info', timestamp_ns: 300 }),
      alert({ alert_id: 'unsafe-old', decision: 'Unsafe', severity: 'Critical', timestamp_ns: 100 }),
      alert({ alert_id: 'uncertain-mid', decision: 'Uncertain', severity: 'Warning', timestamp_ns: 200 }),
    ];
    expect(orderAlertsForDisplay(alerts, 'weight').map((a) => a.alert_id)).toEqual([
      'unsafe-old',
      'uncertain-mid',
      'safe-new',
    ]);
  });

  it('weight 序在同一 decision 内先按 severity，再按时间', () => {
    const alerts = [
      alert({ alert_id: 'warn-new', decision: 'Uncertain', severity: 'Warning', timestamp_ns: 300 }),
      alert({ alert_id: 'crit-old', decision: 'Uncertain', severity: 'Critical', timestamp_ns: 100 }),
      alert({ alert_id: 'warn-old', decision: 'Uncertain', severity: 'Warning', timestamp_ns: 200 }),
    ];
    expect(orderAlertsForDisplay(alerts, 'weight').map((a) => a.alert_id)).toEqual([
      'crit-old',
      'warn-new',
      'warn-old',
    ]);
  });

  it('不修改输入数组', () => {
    const alerts = [
      alert({ alert_id: 'a', timestamp_ns: 100 }),
      alert({ alert_id: 'b', timestamp_ns: 300 }),
    ];
    const before = alerts.map((a) => a.alert_id);
    orderAlertsForDisplay(alerts, 'time');
    expect(alerts.map((a) => a.alert_id)).toEqual(before);
  });

  it('空列表与单元素安全', () => {
    expect(orderAlertsForDisplay([], 'weight')).toEqual([]);
    const one = [alert({ alert_id: 'only' })];
    expect(orderAlertsForDisplay(one, 'weight').map((a) => a.alert_id)).toEqual(['only']);
  });
});
