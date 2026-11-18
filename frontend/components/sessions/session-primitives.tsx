'use client';

import { useEffect, useId, useRef } from 'react';
import type { ReactNode } from 'react';

export type Tone = 'muted' | 'success' | 'warning' | 'danger' | 'info' | 'violet' | 'amber';

export function toneForStatus(status: string): Tone {
  const normalized = status.toLowerCase();
  if (['ok', 'completed', 'success', 'verified', 'observed', 'low'].includes(normalized)) {
    return normalized === 'low' ? 'info' : 'success';
  }
  if (
    ['error', 'danger', 'failed', 'critical', 'high', 'degraded', 'unavailable'].includes(
      normalized,
    )
  ) {
    return 'danger';
  }
  if (['warning', 'candidate', 'starting', 'pending', 'medium', 'unknown'].includes(normalized)) {
    return normalized === 'unknown' ? 'muted' : 'warning';
  }
  return 'muted';
}

export function Chip({
  children,
  tone = 'muted',
  plain = false,
  title,
}: {
  children: ReactNode;
  tone?: Tone;
  plain?: boolean;
  title?: string;
}) {
  return (
    <span className={`deck-chip${plain ? 'deck-chip--plain' : ''}`} data-tone={tone} title={title}>
      {children}
    </span>
  );
}

/** Small mono status dot used by rails and ledgers. */
export function StatusDot({ tone, pulse = false }: { tone: Tone; pulse?: boolean }) {
  return (
    <span
      className={`deck-dot${pulse ? 'deck-dot--pulse' : ''}`}
      data-tone={tone}
      aria-hidden="true"
    />
  );
}

export function Kicker({ children }: { children: ReactNode }) {
  return (
    <p className="deck-kicker">
      <span className="deck-kicker-rule" aria-hidden="true" />
      {children}
    </p>
  );
}

export function WorkbenchState({
  tone = 'muted',
  title,
  body,
  detail,
  retry,
  testId,
}: {
  tone?: 'muted' | 'danger' | 'warning';
  title: string;
  body: string;
  detail?: string | null;
  retry?: () => void;
  testId?: string;
}) {
  return (
    <div
      className="deck-state"
      data-tone={tone}
      data-testid={testId}
      role={tone === 'muted' ? 'status' : 'alert'}
    >
      <p className="deck-state-title">{title}</p>
      <p className="deck-state-body">{body}</p>
      {detail ? <p className="deck-state-detail">{detail}</p> : null}
      {retry ? (
        <div className="deck-state-actions">
          <button type="button" className="deck-btn" onClick={retry}>
            重试
          </button>
        </div>
      ) : null}
    </div>
  );
}

export function LoadingRows({ label, lines = 4 }: { label: string; lines?: number }) {
  return (
    <div className="deck-skeleton" role="status" aria-live="polite" data-testid="sessions-loading">
      <span className="deck-sr-only">{label}</span>
      {Array.from({ length: lines }, (_, index) => (
        <span
          key={index}
          className="deck-skeleton-line"
          style={{ width: `${88 - index * 9}%` }}
          aria-hidden="true"
        />
      ))}
    </div>
  );
}

/** Right-hand detail drawer with Escape/backdrop close and focus restore. */
export function DetailDrawer({
  kicker,
  title,
  onClose,
  children,
  testId,
}: {
  kicker: string;
  title: string;
  onClose: () => void;
  children: ReactNode;
  testId?: string;
}) {
  const titleId = useId();
  const closeRef = useRef<HTMLButtonElement>(null);
  const restoreRef = useRef<HTMLElement | null>(null);
  const onCloseRef = useRef(onClose);

  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    restoreRef.current =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    closeRef.current?.focus();
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        onCloseRef.current();
      }
    };
    document.addEventListener('keydown', onKeyDown);
    return () => {
      document.removeEventListener('keydown', onKeyDown);
      restoreRef.current?.focus?.();
    };
  }, []);

  return (
    <>
      <button type="button" className="deck-backdrop" aria-label="关闭详情面板" onClick={onClose} />
      <div
        className="deck-drawer"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        data-testid={testId}
      >
        <header className="deck-drawer-head">
          <div>
            <p className="deck-drawer-kicker">{kicker}</p>
            <h2 className="deck-drawer-title" id={titleId}>
              {title}
            </h2>
          </div>
          <button
            ref={closeRef}
            type="button"
            className="deck-drawer-close"
            aria-label="关闭"
            onClick={onClose}
          >
            ×
          </button>
        </header>
        <div className="deck-drawer-body" tabIndex={0}>
          {children}
        </div>
      </div>
    </>
  );
}

export function DefinitionRow({
  label,
  value,
  tone,
  mono = true,
}: {
  label: string;
  value: ReactNode;
  tone?: 'danger' | 'warning' | 'success';
  mono?: boolean;
}) {
  return (
    <div className="deck-fact">
      <dt>{label}</dt>
      <dd data-tone={tone} data-mono={mono ? 'true' : undefined}>
        {value}
      </dd>
    </div>
  );
}

/** Hairline section header shared by the center panes. */
export function DeckSection({
  index,
  title,
  meta,
  children,
  testId,
  className,
}: {
  index: string;
  title: string;
  meta?: ReactNode;
  children: ReactNode;
  testId?: string;
  className?: string;
}) {
  return (
    <section className={`deck-sec${className ? ` ${className}` : ''}`} data-testid={testId}>
      <header className="deck-sec-head">
        <span className="deck-sec-index">{index}</span>
        <h2 className="deck-sec-title">{title}</h2>
        {meta ? <div className="deck-sec-meta">{meta}</div> : null}
      </header>
      <div className="deck-sec-body">{children}</div>
    </section>
  );
}
