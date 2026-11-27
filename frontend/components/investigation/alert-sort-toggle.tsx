'use client';

import type { AlertSort } from '@/lib/alert-sort';

const OPTIONS: { value: AlertSort; label: string; hint: string }[] = [
  { value: 'time', label: '时间', hint: '最新告警在前' },
  { value: 'weight', label: '证据', hint: '决定性的告警在前（Unsafe → Uncertain → Safe）' },
];

/**
 * 告警排序切换（ADR-0079/0081）。
 *
 * 默认「时间」是既有契约；「证据」把决定性告警提到前面。两者都由
 * `orderAlertsForDisplay` 在前端完成，所以切换是即时的、不需要重新请求。
 */
export function AlertSortToggle({
  sort,
  onChange,
}: {
  sort: AlertSort;
  onChange: (next: AlertSort) => void;
}) {
  return (
    <div
      role="group"
      aria-label="告警排序"
      style={{ display: 'flex', alignItems: 'center', gap: 6, marginBottom: 10 }}
    >
      <span style={{ fontSize: 12, color: 'var(--ln-text-secondary, #b9b9be)' }}>排序</span>
      {OPTIONS.map((option) => {
        const active = sort === option.value;
        return (
          <button
            key={option.value}
            type="button"
            data-testid={`alert-sort-${option.value}`}
            aria-pressed={active}
            title={option.hint}
            onClick={() => {
              // Re-clicking the active option is a no-op: firing a reload for a
              // non-change would discard the user's scroll position for nothing.
              if (active) return;
              onChange(option.value);
            }}
            style={{
              fontSize: 12,
              padding: '2px 10px',
              borderRadius: 999,
              cursor: active ? 'default' : 'pointer',
              border: `1px solid ${active ? 'var(--ln-accent, #6ea8fe)' : 'rgba(148,163,184,0.3)'}`,
              background: active ? 'rgba(110,168,254,0.15)' : 'transparent',
              color: active ? 'var(--ln-accent, #6ea8fe)' : 'var(--ln-text-secondary, #b9b9be)',
            }}
          >
            {option.label}
          </button>
        );
      })}
    </div>
  );
}
