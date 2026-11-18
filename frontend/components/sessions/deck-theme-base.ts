/**
 * Session Flight Deck stylesheet part: DECK_THEME_BASE.
 * Concatenated by sessions-theme.tsx; keep CSS order stable.
 */
export const DECK_THEME_BASE = `
.deck-root {
  --deck-bg: #060607;
  --deck-raise: rgba(255, 255, 255, 0.018);
  --deck-line: rgba(255, 255, 255, 0.07);
  --deck-line-strong: rgba(255, 255, 255, 0.135);
  --deck-text: #f2f2f3;
  --deck-text-2: #a1a1a6;
  --deck-text-3: #6b6b70;
  --deck-amber: #e0a63a;
  --deck-amber-soft: rgba(224, 166, 58, 0.12);
  --deck-green: #4ade80;
  --deck-red: #f87171;
  --deck-blue: #60a5fa;
  --deck-mono: 'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, monospace;
  --deck-display: 'Space Grotesk', ui-sans-serif, system-ui, -apple-system, 'PingFang SC',
    'Noto Sans SC', 'Microsoft YaHei', sans-serif;
  --deck-wide: 'Unbounded', 'Space Grotesk', ui-sans-serif, system-ui, sans-serif;
  position: relative;
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  overflow: hidden;
  box-sizing: border-box;
  background-color: var(--deck-bg);
  background-image:
    radial-gradient(760px 300px at 8% -8%, rgba(224, 166, 58, 0.045), transparent 62%),
    linear-gradient(to right, rgba(255, 255, 255, 0.012) 1px, transparent 1px),
    linear-gradient(to bottom, rgba(255, 255, 255, 0.012) 1px, transparent 1px);
  background-size: auto, 64px 64px, 64px 64px;
  color: var(--deck-text);
  font-family: var(--deck-display);
  font-size: 12px;
  -webkit-font-smoothing: antialiased;
}

.deck-root * { box-sizing: border-box; }

.deck-root :focus-visible {
  outline: 1.5px solid rgba(224, 166, 58, 0.85);
  outline-offset: 2px;
  border-radius: 2px;
}

.deck-root ::selection { background: rgba(224, 166, 58, 0.24); }

.deck-root button { font-family: inherit; }

/* ── Command bar ─────────────────────────────────────────────── */
.deck-command {
  flex: 0 0 auto;
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 18px;
  padding: 11px 16px 10px;
  border-bottom: 1px solid var(--deck-line-strong);
  background: rgba(6, 6, 7, 0.72);
}

.deck-command-brand { min-width: 0; }

.deck-kicker {
  margin: 0;
  display: flex;
  align-items: center;
  gap: 8px;
  font-family: var(--deck-wide);
  font-size: 7.5px;
  font-weight: 500;
  letter-spacing: 0.16em;
  text-transform: uppercase;
  color: var(--deck-text-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.deck-kicker-rule {
  flex: 0 0 auto;
  width: 18px;
  height: 1px;
  background: var(--deck-amber);
  opacity: 0.9;
}

.deck-command-line {
  display: flex;
  align-items: baseline;
  gap: 12px;
  margin-top: 4px;
  min-width: 0;
}

.deck-title {
  margin: 0;
  font-family: var(--deck-display);
  font-size: 18px;
  font-weight: 600;
  letter-spacing: -0.02em;
  line-height: 1.1;
  white-space: nowrap;
}

.deck-run {
  display: inline-flex;
  align-items: baseline;
  gap: 3px;
  font-family: var(--deck-mono);
  font-size: 9px;
  letter-spacing: 0.06em;
  color: var(--deck-text-3);
  text-transform: uppercase;
}
.deck-run b { color: var(--deck-text-2); font-weight: 500; }

.deck-command-count {
  font-family: var(--deck-mono);
  font-size: 9px;
  color: var(--deck-text-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.deck-command-right {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  flex-wrap: wrap;
  gap: 7px 10px;
  min-width: 0;
}

.deck-live {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 2px 8px;
  border: 1px solid var(--deck-line-strong);
  background: rgba(255, 255, 255, 0.02);
  white-space: nowrap;
}

.deck-live-dot {
  width: 5px;
  height: 5px;
  border-radius: 999px;
  background: var(--deck-green);
  box-shadow: 0 0 0 2px rgba(74, 222, 128, 0.14);
  animation: deck-pulse 2.2s ease-in-out infinite;
}

.deck-live[data-state='starting'] .deck-live-dot { background: var(--deck-amber); }
.deck-live[data-state='degraded'] .deck-live-dot { background: var(--deck-red); }
.deck-live[data-state='unknown'] .deck-live-dot,
.deck-live[data-state='stale'] .deck-live-dot {
  background: var(--deck-text-3);
  animation: none;
  box-shadow: none;
}

.deck-live-label {
  font-family: var(--deck-mono);
  font-size: 8.5px;
  letter-spacing: 0.14em;
  color: var(--deck-text);
}

.deck-live-health { font-size: 9.5px; color: var(--deck-text-2); }

.deck-sync {
  margin: 0;
  max-width: 240px;
  font-family: var(--deck-mono);
  font-size: 8.5px;
  line-height: 1.5;
  color: var(--deck-text-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-sync[data-state='stale'] { color: var(--deck-amber); }

.deck-profile-chips { display: inline-flex; gap: 1px; }

.deck-profile {
  padding: 1px 6px;
  border: 1px solid var(--deck-line);
  font-family: var(--deck-mono);
  font-size: 8px;
  letter-spacing: 0.08em;
  color: var(--deck-text-3);
}

.deck-profile[data-active='true'] {
  color: var(--deck-amber);
  border-color: rgba(224, 166, 58, 0.45);
  background: var(--deck-amber-soft);
}

.deck-command-chips { display: inline-flex; align-items: center; gap: 4px; }

.deck-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 1px 6px;
  border: 1px solid var(--deck-line);
  font-family: var(--deck-mono);
  font-size: 8px;
  line-height: 1.7;
  letter-spacing: 0.03em;
  color: var(--deck-text-2);
  white-space: nowrap;
}

.deck-chip::before {
  content: '';
  width: 3px;
  height: 3px;
  border-radius: 999px;
  background: currentColor;
  opacity: 0.9;
}

.deck-chip--plain::before { display: none; }
.deck-chip[data-tone='success'] { color: var(--deck-green); border-color: rgba(74, 222, 128, 0.3); }
.deck-chip[data-tone='warning'],
.deck-chip[data-tone='amber'] { color: var(--deck-amber); border-color: rgba(224, 166, 58, 0.34); }
.deck-chip[data-tone='danger'] { color: var(--deck-red); border-color: rgba(248, 113, 113, 0.32); }
.deck-chip[data-tone='info'] { color: var(--deck-blue); border-color: rgba(96, 165, 250, 0.3); }
.deck-chip[data-tone='violet'] { color: var(--deck-text-2); border-color: var(--deck-line); }
.deck-chip[data-tone='muted'] { color: var(--deck-text-3); }

.deck-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 3px 8px;
  border: 1px solid var(--deck-line-strong);
  background: rgba(255, 255, 255, 0.02);
  color: var(--deck-text-2);
  font-family: var(--deck-mono);
  font-size: 8.5px;
  letter-spacing: 0.03em;
  line-height: 1.6;
  text-decoration: none;
  cursor: pointer;
  transition: color 120ms ease, border-color 120ms ease, background 120ms ease;
}
.deck-btn:hover { color: var(--deck-text); border-color: rgba(255, 255, 255, 0.26); background: rgba(255, 255, 255, 0.05); }
.deck-btn[data-tone='accent'] { color: var(--deck-amber); border-color: rgba(224, 166, 58, 0.4); }
.deck-btn:disabled { opacity: 0.4; cursor: not-allowed; }

.deck-banner {
  flex: 1 0 100%;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  padding: 5px 8px;
  margin-top: 2px;
  border: 1px solid rgba(224, 166, 58, 0.32);
  background: rgba(46, 34, 12, 0.42);
  font-size: 9.5px;
  line-height: 1.5;
  color: var(--deck-amber);
}
.deck-banner-detail {
  font-family: var(--deck-mono);
  font-size: 8.5px;
  color: rgba(224, 166, 58, 0.72);
  overflow-wrap: anywhere;
}

/* ── Tabs ────────────────────────────────────────────────────── */
.deck-tabs {
  flex: 0 0 auto;
  display: flex;
  align-items: stretch;
  gap: 0;
  padding: 0 8px;
  border-bottom: 1px solid var(--deck-line-strong);
  overflow-x: auto;
  scrollbar-width: none;
}
.deck-tabs::-webkit-scrollbar { display: none; }

.deck-tab {
  position: relative;
  flex: 0 0 auto;
  padding: 7px 12px;
  border: 0;
  background: transparent;
  color: var(--deck-text-3);
  font-family: var(--deck-display);
  font-size: 10.5px;
  letter-spacing: 0.02em;
  cursor: pointer;
  transition: color 110ms ease, background 110ms ease;
}
.deck-tab:hover { color: var(--deck-text-2); background: rgba(255, 255, 255, 0.025); }
.deck-tab[aria-current='page'] { color: var(--deck-text); }
.deck-tab[aria-current='page']::after {
  content: '';
  position: absolute;
  left: 9px;
  right: 9px;
  bottom: -1px;
  height: 1px;
  background: var(--deck-amber);
}

/* ── Shell / columns ─────────────────────────────────────────── */
.deck-shell {
  flex: 1 1 auto;
  display: grid;
  min-height: 0;
  overflow: hidden;
}
.deck-shell--overview { grid-template-columns: 296px minmax(0, 1fr) 282px; }
.deck-shell--trace,
.deck-shell--solo { grid-template-columns: 296px minmax(0, 1fr); }

.deck-center {
  min-width: 0;
  min-height: 0;
  overflow-y: auto;
  overflow-x: hidden;
  scrollbar-width: thin;
  scrollbar-color: rgba(255, 255, 255, 0.14) transparent;
}
.deck-center--fixed { overflow: hidden; display: flex; flex-direction: column; }

.deck-pane { display: flex; flex-direction: column; min-width: 0; }

/* ── Session rail ────────────────────────────────────────────── */
.deck-rail {
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  border-right: 1px solid var(--deck-line-strong);
  background: rgba(255, 255, 255, 0.008);
}

.deck-rail-head {
  display: flex;
  align-items: baseline;
  gap: 8px;
  padding: 10px 14px 7px;
  border-bottom: 1px solid var(--deck-line);
}

.deck-sec-index {
  font-family: var(--deck-mono);
  font-size: 7.5px;
  letter-spacing: 0.1em;
  color: var(--deck-text-3);
}

.deck-rail-title {
  margin: 0;
  font-family: var(--deck-wide);
  font-size: 8.5px;
  font-weight: 500;
  letter-spacing: 0.13em;
  text-transform: uppercase;
  color: var(--deck-text-2);
}

.deck-rail-count {
  margin-left: auto;
  font-family: var(--deck-mono);
  font-size: 8.5px;
  color: var(--deck-text-3);
}

.deck-rail-caption {
  margin: 0;
  padding: 4px 14px 5px;
  border-bottom: 1px solid var(--deck-line);
  font-family: var(--deck-mono);
  font-size: 7.5px;
  letter-spacing: 0.08em;
  text-transform: uppercase;
  color: var(--deck-text-3);
}

.deck-rail-scroll {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  scrollbar-width: thin;
  scrollbar-color: rgba(255, 255, 255, 0.12) transparent;
}

.deck-rail-empty {
  padding: 14px;
  font-size: 10.5px;
  line-height: 1.6;
  color: var(--deck-text-3);
}

.deck-rail-foot {
  flex: 0 0 auto;
  padding: 8px 14px 9px;
  border-top: 1px solid var(--deck-line-strong);
  background: rgba(255, 255, 255, 0.014);
}
.deck-rail-totals {
  display: flex;
  justify-content: space-between;
  gap: 8px;
  font-family: var(--deck-mono);
  font-size: 8px;
  letter-spacing: 0.05em;
  color: var(--deck-text-3);
}
.deck-rail-totals b { font-weight: 500; color: var(--deck-text-2); }
.deck-rail-totals span[data-tone='danger'] b { color: var(--deck-red); }
.deck-rail-hint {
  margin: 6px 0 0;
  font-family: var(--deck-mono);
  font-size: 7.5px;
  color: rgba(255, 255, 255, 0.24);
}
.deck-rail-hint kbd {
  padding: 0 3px;
  border: 1px solid var(--deck-line);
  border-radius: 1px;
  font-family: inherit;
  font-size: 7px;
  color: var(--deck-text-3);
}

.deck-session {
  position: relative;
  display: block;
  width: 100%;
  padding: 9px 14px 10px 16px;
  border: 0;
  border-bottom: 1px solid var(--deck-line);
  background: transparent;
  color: inherit;
  text-align: left;
  cursor: pointer;
  transition: background 110ms ease;
}
.deck-session:hover { background: rgba(255, 255, 255, 0.03); }
.deck-session.is-selected { background: linear-gradient(90deg, rgba(224, 166, 58, 0.09), rgba(255, 255, 255, 0.012) 70%); }
.deck-session.is-selected::before {
  content: '';
  position: absolute;
  left: 0;
  top: 8px;
  bottom: 8px;
  width: 1px;
  background: var(--deck-amber);
}

.deck-session-top { display: flex; align-items: baseline; gap: 7px; }
.deck-session-rank {
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  letter-spacing: 0.04em;
}
.deck-session-agent {
  font-size: 12px;
  font-weight: 500;
  letter-spacing: -0.01em;
  color: var(--deck-text);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-session-state {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  white-space: nowrap;
}
.deck-session-state[data-tone='danger'] { color: var(--deck-red); }
.deck-session-state[data-tone='success'] { color: var(--deck-green); }
.deck-session-state[data-tone='warning'] { color: var(--deck-amber); }

.deck-dot {
  width: 4px;
  height: 4px;
  flex: 0 0 auto;
  border-radius: 999px;
  background: currentColor;
  opacity: 0.9;
}
.deck-dot--pulse { animation: deck-pulse 2.2s ease-in-out infinite; }
.deck-dot[data-tone='success'] { background: var(--deck-green); }
.deck-dot[data-tone='danger'] { background: var(--deck-red); }
.deck-dot[data-tone='warning'] { background: var(--deck-amber); }
.deck-dot[data-tone='info'] { background: var(--deck-blue); }
.deck-dot[data-tone='muted'] { background: var(--deck-text-3); }
.deck-dot[data-tone='amber'] { background: var(--deck-amber); }

.deck-session-model {
  display: block;
  margin-top: 3px;
  font-family: var(--deck-mono);
  font-size: 8.5px;
  color: var(--deck-text-2);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.deck-session-metrics {
  display: flex;
  gap: 12px;
  margin-top: 5px;
  font-family: var(--deck-mono);
  font-size: 8.5px;
  color: var(--deck-text-2);
}
.deck-session-metric em {
  font-style: normal;
  font-size: 7.5px;
  letter-spacing: 0.06em;
  color: var(--deck-text-3);
  margin-right: 2px;
}
.deck-session-metric[data-tone='danger'] { color: var(--deck-red); }

.deck-tokenbar {
  display: flex;
  width: 100%;
  height: 3px;
  margin-top: 7px;
  background: rgba(255, 255, 255, 0.055);
  overflow: hidden;
}
.deck-tokenbar--unknown { background: repeating-linear-gradient(90deg, rgba(255,255,255,0.07) 0 3px, transparent 3px 6px); }
.deck-tokenbar-seg { height: 100%; }
.deck-tokenbar-seg[data-seg='input'] { background: var(--deck-blue); opacity: 0.85; }
.deck-tokenbar-seg[data-seg='output'] { background: var(--deck-amber); opacity: 0.9; }

`;
