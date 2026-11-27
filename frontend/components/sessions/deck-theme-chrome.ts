/**
 * Session Flight Deck stylesheet part: DECK_THEME_CHROME.
 * Concatenated by sessions-theme.tsx; keep CSS order stable.
 */
export const DECK_THEME_CHROME = `/* ── Right diagnostics rail ──────────────────────────────────── */
.deck-rail-right {
  min-width: 0;
  min-height: 0;
  overflow-y: auto;
  border-left: 1px solid var(--deck-line-strong);
  padding: 0 14px 20px;
  scrollbar-width: thin;
  scrollbar-color: rgba(255, 255, 255, 0.14) transparent;
  background: rgba(255, 255, 255, 0.006);
}

.deck-block { padding: 11px 0 12px; border-bottom: 1px solid var(--deck-line); }
.deck-block-head { display: flex; align-items: center; gap: 8px; margin-bottom: 7px; }
.deck-block-title {
  margin: 0;
  font-family: var(--deck-wide);
  font-size: 7.5px;
  font-weight: 500;
  letter-spacing: 0.12em;
  text-transform: uppercase;
  color: var(--deck-text-2);
}
.deck-block-meta {
  margin-left: auto;
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
}

.deck-meter { margin: 4px 0 8px; }
.deck-meter-row {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  font-family: var(--deck-mono);
  font-size: 8.5px;
  color: var(--deck-text-3);
}
.deck-meter-row b { font-weight: 500; color: var(--deck-text); }
.deck-meter-bar {
  display: flex;
  height: 3px;
  margin: 5px 0;
  background: rgba(255, 255, 255, 0.05);
}
.deck-meter-seg { height: 100%; }
.deck-meter-seg[data-tone='success'] { background: var(--deck-green); opacity: 0.8; }
.deck-meter-seg[data-tone='danger'] { background: var(--deck-red); opacity: 0.85; }
.deck-meter-legend {
  display: flex;
  flex-wrap: wrap;
  gap: 3px 8px;
  font-family: var(--deck-mono);
  font-size: 7.5px;
  color: var(--deck-text-3);
}
.deck-meter-legend span[data-tone='success'] { color: var(--deck-green); }
.deck-meter-legend span[data-tone='danger'] { color: var(--deck-red); }

.deck-rail-right .deck-facts--stack { grid-template-columns: minmax(0, 1fr); }
.deck-rail-right .deck-fact { padding: 4px 0; }
.deck-rail-right .deck-fact dt { font-size: 8.5px; }
.deck-rail-right .deck-fact dd { font-size: 8.5px; }

.deck-jump { padding-top: 11px; }
.deck-jump-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 5px; margin-top: 7px; }
.deck-jump-grid .deck-btn { justify-content: center; }

/* ── States ──────────────────────────────────────────────────── */
.deck-root-state { padding: 20px 18px; }
.deck-state {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 16px 14px;
  border: 1px solid var(--deck-line);
  background: rgba(255, 255, 255, 0.012);
}
.deck-state[data-tone='danger'] { border-color: rgba(248, 113, 113, 0.3); }
.deck-state[data-tone='warning'] { border-color: rgba(224, 166, 58, 0.3); }
.deck-state-title { margin: 0; font-size: 12px; font-weight: 500; }
.deck-state-body { margin: 0; font-size: 10px; line-height: 1.6; color: var(--deck-text-2); }
.deck-state-detail {
  margin: 0;
  font-family: var(--deck-mono);
  font-size: 8.5px;
  line-height: 1.55;
  color: var(--deck-text-3);
  overflow-wrap: anywhere;
}
.deck-state-actions { display: flex; gap: 6px; margin-top: 3px; }

.deck-skeleton { display: grid; gap: 7px; padding: 12px 0; }
.deck-skeleton-line {
  height: 8px;
  background: linear-gradient(90deg, rgba(255,255,255,0.045), rgba(255,255,255,0.085), rgba(255,255,255,0.045));
  background-size: 200% 100%;
  animation: deck-sweep 1.4s linear infinite;
}

.deck-sr-only {
  position: absolute;
  width: 1px;
  height: 1px;
  padding: 0;
  margin: -1px;
  overflow: hidden;
  clip: rect(0, 0, 0, 0);
  white-space: nowrap;
  border: 0;
}

/* ── Trajectory ledger ───────────────────────────────────────── */
.deck-pane-head {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 14px;
  padding: 12px 18px 10px;
  border-bottom: 1px solid var(--deck-line-strong);
}
.deck-pane-title { margin: 3px 0 0; font-size: 15px; font-weight: 600; letter-spacing: -0.02em; }
.deck-pane-head-meta {
  display: flex;
  align-items: center;
  gap: 10px;
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  white-space: nowrap;
}

.deck-filter-row {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  padding: 7px 18px;
  border-bottom: 1px solid var(--deck-line);
}
.deck-filter {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 2px 7px;
  border: 1px solid var(--deck-line);
  background: transparent;
  color: var(--deck-text-3);
  font-family: var(--deck-mono);
  font-size: 8.5px;
  line-height: 1.6;
  cursor: pointer;
  transition: color 100ms ease, border-color 100ms ease;
}
.deck-filter:hover { color: var(--deck-text-2); border-color: var(--deck-line-strong); }
.deck-filter[aria-pressed='true'] {
  color: var(--deck-text);
  border-color: rgba(224, 166, 58, 0.45);
  background: var(--deck-amber-soft);
}
.deck-filter span { font-size: 7.5px; color: var(--deck-text-3); }

.deck-lhead-row {
  display: grid;
  grid-template-columns: 78px 70px 112px minmax(0, 1fr) 96px 80px 86px 64px;
  gap: 8px;
  padding: 5px 18px;
  border-bottom: 1px solid var(--deck-line-strong);
  font-family: var(--deck-mono);
  font-size: 7px;
  letter-spacing: 0.1em;
  text-transform: uppercase;
  color: var(--deck-text-3);
}
.deck-lhead-row span:nth-child(6),
.deck-lhead-row span:nth-child(7) { text-align: right; }
.deck-lhead-row span:last-child { text-align: right; }

.deck-ledger { margin: 0; padding: 0; list-style: none; }
.deck-lrow {
  display: grid;
  grid-template-columns: 82px 74px 130px minmax(0, 1fr) 110px 86px 92px 70px;
  align-items: baseline;
  gap: 8px;
  width: 100%;
  padding: 6px 18px;
  border: 0;
  border-bottom: 1px solid rgba(255, 255, 255, 0.035);
  background: transparent;
  color: inherit;
  text-align: left;
  cursor: pointer;
  transition: background 100ms ease;
}
.deck-lrow:hover { background: rgba(255, 255, 255, 0.026); }
.deck-lrow[aria-expanded='true'] { background: rgba(224, 166, 58, 0.06); }
.deck-lrow-time { font-family: var(--deck-mono); font-size: 8.5px; color: var(--deck-text-3); white-space: nowrap; }
.deck-lrow-kind {
  font-family: var(--deck-mono);
  font-size: 8px;
  letter-spacing: 0.03em;
  color: var(--deck-text-2);
  white-space: nowrap;
}
.deck-lrow-kind[data-kind='request'] { color: var(--deck-blue); }
.deck-lrow-kind[data-kind='tool_proposed'] { color: var(--deck-amber); }
.deck-lrow-kind[data-kind='tool_dispatched'] { color: var(--deck-amber); }
.deck-lrow-kind[data-kind='reasoning'] { color: #b8b8bf; }
.deck-lrow-kind[data-kind='memory'] { color: #8b9cff; }
.deck-state-ribbon { display: flex; align-items: center; gap: 10px; padding: 8px 0 2px; flex-wrap: wrap; }
.deck-state-ribbon-label { font-size: 10px; letter-spacing: .08em; color: var(--deck-text-3); }
.deck-state-ribbon-note { font-size: 11px; color: var(--deck-text-3); }
.deck-state-ribbon-bar { display: flex; width: min(520px, 100%); height: 7px; border-radius: 2px; overflow: hidden; background: #27272a; }
.deck-state-ribbon-seg { display: block; height: 100%; border: 0; padding: 0; cursor: pointer; opacity: .85; }
.deck-state-ribbon-seg[data-selected='true'] { outline: 1px solid var(--deck-text-2); outline-offset: 1px; opacity: 1; }
.deck-state-ribbon-legend { display: flex; gap: 10px; flex-wrap: wrap; }
.deck-state-ribbon-legend-item { display: inline-flex; align-items: center; gap: 4px; font-size: 10px; color: var(--deck-text-3); }
.deck-state-ribbon-legend-item i { width: 6px; height: 6px; border-radius: 1px; display: inline-block; }
.deck-memory-filters { display: flex; gap: 14px; align-items: center; flex-wrap: wrap; padding: 6px 0 8px; font-size: 11px; color: var(--deck-text-3); }
.deck-memory-filters label { display: inline-flex; gap: 5px; align-items: center; }
.deck-memory-filters select { background: #18181b; color: var(--deck-text-2); border: 1px solid #27272a; border-radius: 3px; font-size: 11px; padding: 1px 4px; }
.deck-memory-table { overflow-x: auto; }
.deck-memory-table table { width: 100%; border-collapse: collapse; font-size: 11px; }
.deck-memory-table th { text-align: left; color: var(--deck-text-3); font-weight: 500; padding: 4px 8px; border-bottom: 1px solid #27272a; }
.deck-memory-table td { padding: 4px 8px; border-bottom: 1px solid #1f1f23; }
.deck-memory-table code { color: var(--deck-text-2); }
.deck-memory-digest { background: none; border: 0; padding: 0; cursor: pointer; }
.deck-memory-digest:hover code { color: var(--deck-text-1); }
.deck-memory-detail { display: grid; gap: 3px; padding: 6px 0; color: var(--deck-text-3); font-size: 10px; }
.deck-lrow-kind[data-kind='error'] { color: var(--deck-red); }
.deck-lrow-agent {
  font-size: 9px;
  color: var(--deck-text-2);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-lrow-main { min-width: 0; }
.deck-lrow-title {
  display: block;
  font-size: 10.5px;
  line-height: 1.35;
  color: var(--deck-text);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-lrow-detail {
  display: block;
  margin-top: 1px;
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-lrow-model {
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-lrow-duration,
.deck-lrow-tokens {
  font-family: var(--deck-mono);
  font-variant-numeric: tabular-nums;
  font-size: 8.5px;
  color: var(--deck-text-2);
  text-align: right;
  white-space: nowrap;
}
.deck-lrow-status {
  display: inline-flex;
  align-items: center;
  justify-content: flex-end;
  gap: 4px;
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  white-space: nowrap;
}
.deck-lrow-status[data-tone='danger'] { color: var(--deck-red); }
.deck-lrow-status[data-tone='warning'] { color: var(--deck-amber); }
.deck-lrow-status[data-tone='success'] { color: var(--deck-green); }

.deck-load-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
  padding: 10px 18px 14px;
}
.deck-span-status { font-family: var(--deck-mono); font-size: 8px; color: var(--deck-text-3); }
.deck-span-status[data-state='exhausted'] { color: var(--deck-green); }

/* ── Stats ───────────────────────────────────────────────────── */
.deck-stat-grid {
  display: grid;
  grid-template-columns: repeat(6, minmax(0, 1fr));
  border-bottom: 1px solid var(--deck-line-strong);
}
.deck-stat {
  min-width: 0;
  padding: 10px 12px;
  border-left: 1px solid var(--deck-line);
}
.deck-stat:first-child { border-left: 0; padding-left: 18px; }
.deck-stat b {
  display: block;
  margin-top: 5px;
  font-family: var(--deck-mono);
  font-variant-numeric: tabular-nums;
  font-size: 16px;
  font-weight: 400;
  letter-spacing: -0.03em;
  color: var(--deck-text);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-stat em {
  display: block;
  margin-top: 4px;
  font-style: normal;
  font-family: var(--deck-mono);
  font-size: 7.5px;
  color: var(--deck-text-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-table--metrics tbody th {
  padding: 5px 6px;
  border-bottom: 1px solid rgba(255, 255, 255, 0.035);
  font-family: var(--deck-display);
  font-size: 10px;
  font-weight: 400;
  text-align: left;
  color: var(--deck-text);
}
.deck-table--metrics tbody td { font-size: 10px; color: var(--deck-text-2); }
.deck-table--metrics td[data-mono='true'] { font-size: 10.5px; color: var(--deck-text); }
.deck-table--metrics tr[data-emphasis='true'] td[data-mono='true'] { font-size: 12px; }
.deck-table--metrics thead th { padding: 6px; }
.deck-table--metrics { margin: 10px 0 0; }
.deck-table--metrics thead th:nth-child(1) { width: 30%; }
.deck-table--metrics thead th:nth-child(2) { width: 12%; }
.deck-table--metrics thead th:nth-child(3) { width: 58%; }

/* ── Inspector ───────────────────────────────────────────────── */
.deck-inspector-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 10px;
  padding: 8px 18px;
  border-bottom: 1px solid var(--deck-line);
}
.deck-field { display: flex; flex-direction: column; gap: 3px; }
.deck-field label {
  font-family: var(--deck-mono);
  font-size: 7.5px;
  letter-spacing: 0.1em;
  text-transform: uppercase;
  color: var(--deck-text-3);
}
.deck-select {
  padding: 3px 6px;
  border: 1px solid var(--deck-line-strong);
  background: #0b0b0c;
  color: var(--deck-text);
  font-family: var(--deck-mono);
  font-size: 9px;
  line-height: 1.5;
  cursor: pointer;
}
.deck-inspector-bar .deck-span-status { margin-left: auto; }
.deck-inspector-bar .deck-btn { margin-left: auto; }
.deck-inspector-bar .deck-span-status + .deck-btn { margin-left: 0; }

.deck-ihead-row {
  display: grid;
  grid-template-columns: 40px 82px 128px minmax(0, 1fr) 100px;
  gap: 8px;
  padding: 5px 18px;
  border-bottom: 1px solid var(--deck-line-strong);
  font-family: var(--deck-mono);
  font-size: 7px;
  letter-spacing: 0.1em;
  text-transform: uppercase;
  color: var(--deck-text-3);
}
.deck-ihead-row span:last-child { text-align: right; }

.deck-inspector-list { margin: 0; padding: 0; list-style: none; }
.deck-irow {
  display: grid;
  grid-template-columns: 40px 82px 128px minmax(0, 1fr) 100px;
  align-items: baseline;
  gap: 8px;
  width: 100%;
  padding: 5.5px 18px;
  border: 0;
  border-bottom: 1px solid rgba(255, 255, 255, 0.035);
  background: transparent;
  color: inherit;
  text-align: left;
  cursor: pointer;
}
.deck-irow:hover { background: rgba(255, 255, 255, 0.026); }
.deck-irow[aria-expanded='true'] { background: rgba(224, 166, 58, 0.06); }
.deck-irow-seq { font-family: var(--deck-mono); font-size: 8px; color: var(--deck-text-3); }
.deck-irow-time { font-family: var(--deck-mono); font-size: 8px; color: var(--deck-text-3); white-space: nowrap; }
.deck-irow-kind {
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-2);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.deck-irow-summary {
  font-size: 9.5px;
  color: var(--deck-text);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-irow-comm {
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  text-align: right;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

/* ── Trace (Agent Prism host) ────────────────────────────────── */
.deck-trace {
  display: flex;
  flex-direction: column;
  min-height: 0;
  height: 100%;
  flex: 1 1 auto;
}
.deck-trace-head {
  flex: 0 0 auto;
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 14px;
  padding: 11px 16px 9px;
  border-bottom: 1px solid var(--deck-line-strong);
}
.deck-trace-meta {
  display: flex;
  align-items: center;
  gap: 10px;
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  white-space: nowrap;
}
.deck-trace-note {
  flex: 0 0 auto;
  margin: 0;
  padding: 6px 16px;
  border-bottom: 1px solid var(--deck-line);
  font-size: 9px;
  line-height: 1.55;
  color: var(--deck-amber);
  background: rgba(224, 166, 58, 0.04);
}
.deck-trace-state { padding: 16px; }
.deck-trace .sessions-agent-prism { flex: 1 1 auto; min-height: 0; height: 100%; }
.sessions-agent-prism {
  min-height: 0;
  color-scheme: dark;
  font-family: var(--deck-display);
  --agentprism-background: 4% 0 0;
  --agentprism-foreground: 95% 0 0;
  --agentprism-primary: 95% 0 0;
  --agentprism-primary-foreground: 4% 0 0;
  --agentprism-secondary: 14% 0 0;
  --agentprism-secondary-foreground: 65% 0 0;
  --agentprism-muted: 10% 0 0;
  --agentprism-muted-foreground: 62% 0 0;
  --agentprism-accent: 20% 0 0;
  --agentprism-accent-foreground: 95% 0 0;
  --agentprism-border: 24% 0 0;
  --agentprism-border-subtle: 16% 0 0;
  --agentprism-border-strong: 34% 0 0;
  --agentprism-brand: 74% 0.13 78;
  --agentprism-brand-secondary: 74% 0.13 78;
  --agentprism-success: 72% 0.18 150;
  --agentprism-error: 64% 0.22 25;
  --agentprism-warning: 80% 0.15 86;
  --agentprism-pending: 74% 0.13 78;
  --agentprism-timeline-llm: 62% 0.16 255;
  --agentprism-timeline-tool: 72% 0.14 78;
  --agentprism-timeline-agent: 70% 0 0;
  --agentprism-timeline-chain: 70% 0.05 200;
  --agentprism-timeline-retrieval: 70% 0.06 250;
  --agentprism-timeline-span: 70% 0 0;
  --agentprism-timeline-unknown: 55% 0 0;
}

/* Agent Prism polish: denser type, quieter surfaces, mono timestamps. */
.sessions-agent-prism [data-agentprism],
.sessions-agent-prism .text-xs { font-size: 10.5px; }
.sessions-agent-prism .text-sm { font-size: 11.5px; }
.sessions-agent-prism .rounded-md { border-radius: 1px; }
.sessions-agent-prism .rounded-lg { border-radius: 2px; }

/* ── Footnote / link ─────────────────────────────────────────── */
.deck-footnote {
  margin: 10px 18px 0;
  font-size: 8.5px;
  line-height: 1.6;
  color: rgba(255, 255, 255, 0.26);
}
.deck-footnote code { font-family: var(--deck-mono); font-size: 8px; color: var(--deck-text-3); }
.deck-footnote--root {
  flex: 0 0 auto;
  margin: 0;
  padding: 6px 16px;
  border-top: 1px solid var(--deck-line);
  background: rgba(255, 255, 255, 0.008);
}
.deck-link {
  color: var(--deck-text-2);
  text-decoration: none;
  border-bottom: 1px solid rgba(255, 255, 255, 0.18);
}
.deck-link:hover { color: var(--deck-text); }

/* ── Drawers ─────────────────────────────────────────────────── */
.deck-backdrop {
  position: fixed;
  inset: 0;
  z-index: 90;
  border: 0;
  padding: 0;
  background: rgba(0, 0, 0, 0.5);
  cursor: default;
  animation: deck-fade 140ms ease-out;
}
.deck-drawer {
  position: fixed;
  top: 32px;
  right: 0;
  bottom: 0;
  z-index: 91;
  display: flex;
  flex-direction: column;
  width: min(520px, 94vw);
  border-left: 1px solid var(--deck-line-strong);
  background: #070708;
  box-shadow: -30px 0 70px rgba(0, 0, 0, 0.55);
  animation: deck-slide 170ms cubic-bezier(0.2, 0.7, 0.2, 1);
}
.deck-drawer-head {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding: 12px 15px 10px;
  border-bottom: 1px solid var(--deck-line-strong);
}
.deck-drawer-kicker {
  margin: 0 0 4px;
  font-family: var(--deck-mono);
  font-size: 7.5px;
  letter-spacing: 0.12em;
  text-transform: uppercase;
  color: var(--deck-amber);
}
.deck-drawer-title {
  margin: 0;
  font-size: 13px;
  font-weight: 500;
  letter-spacing: -0.01em;
  overflow-wrap: anywhere;
}
.deck-drawer-close {
  flex: 0 0 auto;
  width: 22px;
  height: 22px;
  border: 1px solid var(--deck-line-strong);
  background: transparent;
  color: var(--deck-text-2);
  font-family: var(--deck-mono);
  font-size: 11px;
  line-height: 1;
  cursor: pointer;
}
.deck-drawer-close:hover { color: var(--deck-text); border-color: rgba(255, 255, 255, 0.3); }
.deck-drawer .deck-facts { grid-template-columns: minmax(0, 1fr); }
.deck-drawer .deck-fact { padding: 5px 0; }
.deck-drawer-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 12px 15px 20px;
  scrollbar-width: thin;
  scrollbar-color: rgba(255, 255, 255, 0.14) transparent;
}
.deck-json {
  margin: 0;
  padding: 10px;
  border: 1px solid var(--deck-line);
  background: rgba(255, 255, 255, 0.014);
  color: var(--deck-text-2);
  font-family: var(--deck-mono);
  font-size: 9px;
  line-height: 1.55;
  overflow: auto;
  max-height: 52vh;
  white-space: pre;
}

/* ── Keyframes ───────────────────────────────────────────────── */
@keyframes deck-pulse {
  0%, 100% { opacity: 1; }
  50% { opacity: 0.3; }
}
@keyframes deck-sweep {
  from { background-position: 180% 0; }
  to { background-position: -20% 0; }
}
@keyframes deck-fade { from { opacity: 0; } to { opacity: 1; } }
@keyframes deck-slide {
  from { transform: translateX(20px); opacity: 0; }
  to { transform: translateX(0); opacity: 1; }
}

/* ── Responsive ──────────────────────────────────────────────── */
@media (max-width: 1440px) {
  .deck-shell--overview { grid-template-columns: 280px minmax(0, 1fr) 272px; }
  .deck-shell--trace, .deck-shell--solo { grid-template-columns: 280px minmax(0, 1fr); }
  .deck-kpis { grid-template-columns: repeat(7, minmax(0, 1fr)); }
  .deck-lrow,
  .deck-lhead-row { grid-template-columns: 78px 70px 112px minmax(0, 1fr) 96px 80px 86px 64px; }
}

@media (max-width: 1280px) {
  .deck-shell--overview { grid-template-columns: 268px minmax(0, 1fr); }
  .deck-shell--trace, .deck-shell--solo { grid-template-columns: 268px minmax(0, 1fr); }
  .deck-shell--overview .deck-rail-right {
    grid-column: 1 / -1;
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 0 24px;
    overflow: visible;
    border-left: 0;
    border-top: 1px solid var(--deck-line-strong);
    padding: 0 16px 18px;
  }
  .deck-shell--overview .deck-rail-right .deck-block { border-bottom: 1px solid var(--deck-line); }
  /* Laptop heights (e.g. 1280x720): the overview stacks into a block flow so
     the centre pane cannot overlap the diagnostics rail drawn below it. */
  .deck-shell--overview { display: block; overflow-y: auto; }
  .deck-shell--overview .deck-rail {
    max-height: 260px;
    border-right: 0;
    border-bottom: 1px solid var(--deck-line-strong);
  }
  .deck-shell--overview .deck-center { max-height: none; overflow: visible; }
  .deck-shell--overview .deck-rail-right { overflow: visible; }
  .deck-stat-grid { grid-template-columns: repeat(3, minmax(0, 1fr)); }
  .deck-stat:nth-child(4) { border-left: 0; padding-left: 18px; }
  .deck-lrow,
  .deck-lhead-row { grid-template-columns: 74px 66px minmax(0, 1fr) 84px 78px 62px; }
  .deck-lrow-agent, .deck-lrow-model { display: none; }
  .deck-lhead-row span:nth-child(3),
  .deck-lhead-row span:nth-child(5) { display: none; }
}

@media (max-width: 1024px) {
  .deck-shell,
  .deck-shell--overview,
  .deck-shell--trace,
  .deck-shell--solo { grid-template-columns: minmax(0, 1fr); overflow: visible; }
  .deck-root { height: auto; min-height: 100%; overflow: visible; }
  .deck-center { overflow: visible; }
  .deck-center--fixed { overflow: visible; }
  .deck-rail {
    border-right: 0;
    border-bottom: 1px solid var(--deck-line-strong);
    max-height: 232px;
  }
  .deck-shell--overview .deck-rail-right {
    grid-column: auto;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    border-top: 0;
  }
  .deck-kpis { grid-template-columns: repeat(3, minmax(0, 1fr)); }
  .deck-kpi:nth-child(4) { border-left: 0; padding-left: 18px; }
  .deck-kpi:nth-child(n + 4) { border-top: 1px solid var(--deck-line); }
  .deck-identity { flex-wrap: wrap; }
  .deck-identity-facts { border-left: 0; padding-left: 0; }
  .deck-grid2 { grid-template-columns: minmax(0, 1fr); }
  .deck-grid2 > .deck-sec:first-child { border-right: 0; border-bottom: 1px solid var(--deck-line); }
  .deck-wf-head, .deck-wf-row { grid-template-columns: minmax(150px, 32%) minmax(90px, 1fr) 64px 50px; }
  .deck-wf-inspector .deck-attrs { grid-template-columns: minmax(0, 1fr); }
  .deck-lrow,
  .deck-lhead-row { grid-template-columns: 72px 64px minmax(0, 1fr) 70px 60px; }
  .deck-lrow-duration { display: none; }
  .deck-lhead-row span:nth-child(6) { display: none; }
}

@media (max-width: 760px) {
  .deck-command { align-items: flex-start; flex-direction: column; gap: 8px; padding: 10px 12px 9px; }
  .deck-command-right { justify-content: flex-start; }
  .deck-sync { max-width: 100%; }
  .deck-command-chips { flex-wrap: wrap; }
  .deck-tabs { padding: 0 4px; }
  .deck-tab { padding: 7px 9px; }
  .deck-root-state { padding: 14px 12px; }
  .deck-rail { max-height: 210px; }
  .deck-rail-head { padding: 8px 12px 6px; }
  .deck-session { padding: 8px 12px 9px 14px; }
  .deck-identity { padding: 12px; gap: 10px; }
  .deck-avatar { width: 36px; height: 36px; }
  .deck-identity-facts { width: 100%; gap: 14px; }
  .deck-identity-facts dd { font-size: 9px; }
  .deck-kpis { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .deck-kpi { padding: 9px 12px 10px; }
  .deck-kpi:first-child, .deck-kpi:last-child { padding-left: 12px; padding-right: 12px; }
  .deck-kpi:nth-child(odd) { border-left: 0; }
  .deck-kpi:nth-child(n + 3) { border-top: 1px solid var(--deck-line); }
  .deck-sec-head, .deck-pane-head, .deck-trace-head { padding-left: 12px; padding-right: 12px; }
  .deck-sec-body { padding-left: 12px; padding-right: 12px; }
  .deck-legend { padding-left: 12px; padding-right: 12px; }
  .deck-legend-hint { display: none; }
  .deck-wf-head { display: none; }
  .deck-coverage { grid-template-columns: minmax(0, 1fr); gap: 3px; padding-left: 12px; padding-right: 12px; }
  .deck-coverage-label { font-size: 6.5px; }
  .deck-wf-row {
    grid-template-columns: minmax(0, 1fr) 64px;
    gap: 3px 8px;
    padding: 6px 12px 7px;
  }
  .deck-wf-track { grid-column: 1 / -1; grid-row: 2; height: 12px; }
  .deck-wf-duration { grid-column: 2; grid-row: 1; }
  .deck-wf-status { display: none; }
  .deck-hero-head, .deck-sec-head { flex-wrap: wrap; row-gap: 4px; }
  .deck-hero-head .deck-sec-meta { width: 100%; margin-left: 0; }
  .deck-wf-scroll { max-height: none; overflow: visible; }
  .deck-erow { grid-template-columns: 64px minmax(0, 1fr) 52px; }
  .deck-erow-time { display: none; }
  .deck-wf-inspector { padding: 10px 12px 12px; }
  .deck-facts, .deck-facts--2col { grid-template-columns: minmax(0, 1fr); }
  .deck-table th[data-col='time'], .deck-table td[data-col='time'],
  .deck-table th[data-col='kind'], .deck-table td[data-col='kind'] { display: none; }
  .deck-table th[data-col='prov'], .deck-table td[data-col='prov'] { display: none; }
  .deck-table--metrics th:nth-child(3), .deck-table--metrics td:nth-child(3) { display: none; }
  .deck-comp-legend { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .deck-stat-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .deck-stat:nth-child(odd) { border-left: 0; padding-left: 12px; }
  .deck-stat:nth-child(n + 3) { border-top: 1px solid var(--deck-line); }
  .deck-lhead-row,
  .deck-ihead-row { display: none; }
  .deck-lrow {
    display: flex;
    flex-wrap: wrap;
    gap: 3px 10px;
    padding: 6px 12px;
  }
  .deck-lrow-time { order: 1; }
  .deck-lrow-kind { order: 2; }
  .deck-lrow-agent { order: 3; display: none; }
  .deck-lrow-main { order: 4; flex-basis: 100%; }
  .deck-lrow-model { order: 5; display: none; }
  .deck-lrow-tokens { order: 6; margin-left: auto; }
  .deck-lrow-status { order: 7; }
  .deck-lrow-duration { display: none; }
  .deck-filter-row { padding: 6px 12px; }
  .deck-inspector-bar { padding: 7px 12px; }
  .deck-irow { grid-template-columns: 32px 72px minmax(0, 1fr); }
  .deck-irow-comm, .deck-irow-kind { display: none; }
  .deck-footnote { margin: 8px 12px 0; }
  .deck-root > .deck-footnote--root { margin: 0; }
  .deck-shell--overview .deck-rail-right { grid-template-columns: minmax(0, 1fr); padding: 0 12px 14px; }
  .deck-drawer { top: 0; width: 100vw; }
  .deck-trace { height: auto; }
  .deck-trace-head { flex-wrap: wrap; }
  .deck-trace-meta { flex-wrap: wrap; white-space: normal; }
}

@media (max-width: 420px) {
  .deck-command-count { display: none; }
  .deck-kpi-value { font-size: 17px; }
}

@media (prefers-reduced-motion: reduce) {
  .deck-root *, .deck-root *::before, .deck-root *::after {
    animation-duration: 0.001ms !important;
    animation-iteration-count: 1 !important;
    transition-duration: 0.001ms !important;
    scroll-behavior: auto !important;
  }
}

/* ── P5: cross-run workspace / auth / trace controls / ledgers ── */

.deck-input {
  min-width: 0;
  padding: 4px 7px;
  border: 1px solid var(--deck-line-strong);
  background: #0b0b0c;
  color: var(--deck-text);
  font-family: var(--deck-mono);
  font-size: 9.5px;
  line-height: 1.5;
}
.deck-input::placeholder { color: rgba(255, 255, 255, 0.26); }
.deck-input:focus-visible { outline: 1.5px solid rgba(224, 166, 58, 0.85); outline-offset: 1px; }

.deck-run-select { display: inline-flex; align-items: center; gap: 6px; min-width: 0; }
.deck-run-select-label {
  font-family: var(--deck-mono);
  font-size: 8px;
  letter-spacing: 0.12em;
  text-transform: uppercase;
  color: var(--deck-text-3);
}
.deck-run-select-input { max-width: 260px; padding: 2px 5px; font-size: 8.5px; }
.deck-run-source,
.deck-rail-source {
  padding: 1px 5px;
  border: 1px solid var(--deck-line);
  font-family: var(--deck-mono);
  font-size: 7.5px;
  letter-spacing: 0.08em;
  color: var(--deck-text-3);
  white-space: nowrap;
}
.deck-run-source[data-source='index'],
.deck-rail-source[data-source='index'] { color: var(--deck-green); border-color: rgba(74, 222, 128, 0.32); }
.deck-run-source[data-source='composed'],
.deck-rail-source[data-source='composed'] { color: var(--deck-amber); border-color: rgba(224, 166, 58, 0.34); }

.deck-rail-controls {
  display: flex;
  flex-direction: column;
  gap: 5px;
  padding: 6px 12px 7px;
  border-bottom: 1px solid var(--deck-line);
}
.deck-rail-search { width: 100%; }
.deck-sort-row { display: flex; flex-wrap: wrap; gap: 3px; }
.deck-sort {
  padding: 1px 6px;
  border: 1px solid var(--deck-line);
  background: transparent;
  color: var(--deck-text-3);
  font-family: var(--deck-mono);
  font-size: 7.5px;
  letter-spacing: 0.04em;
  line-height: 1.7;
  cursor: pointer;
}
.deck-sort:hover { color: var(--deck-text-2); border-color: var(--deck-line-strong); }
.deck-sort[aria-pressed='true'] {
  color: var(--deck-amber);
  border-color: rgba(224, 166, 58, 0.45);
  background: var(--deck-amber-soft);
}
.deck-session-run {
  display: block;
  margin-top: 2px;
  font-family: var(--deck-mono);
  font-size: 7.5px;
  color: var(--deck-text-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-rail-more { margin-top: 6px; width: 100%; justify-content: center; }
.deck-rail-warn {
  margin: 6px 0 0;
  font-size: 7.5px;
  line-height: 1.5;
  color: var(--deck-amber);
}

.deck-auth-gate {
  margin: 18px;
  padding: 20px 18px;
  border: 1px solid rgba(224, 166, 58, 0.36);
  background: rgba(224, 166, 58, 0.045);
  max-width: 620px;
}
.deck-auth-title { margin: 6px 0 0; font-size: 18px; letter-spacing: -0.02em; }
.deck-auth-body { margin: 8px 0 0; font-size: 11px; line-height: 1.7; color: var(--deck-text-2); }
.deck-auth-body code, .deck-auth-note code {
  font-family: var(--deck-mono);
  font-size: 9px;
  color: var(--deck-amber);
}
.deck-auth-form { display: flex; flex-wrap: wrap; align-items: flex-end; gap: 8px; margin-top: 14px; }
.deck-auth-form .deck-field { flex: 1 1 260px; }
.deck-auth-form .deck-field span {
  font-family: var(--deck-mono);
  font-size: 7.5px;
  letter-spacing: 0.1em;
  text-transform: uppercase;
  color: var(--deck-text-3);
}
.deck-auth-form .deck-input { width: 100%; padding: 6px 8px; font-size: 11px; }
.deck-warming {
  padding: 1px 5px;
  border: 1px solid rgba(224, 166, 58, 0.5);
  color: var(--deck-amber);
  font-family: var(--deck-mono);
  font-size: 7.5px;
  letter-spacing: 0.08em;
  animation: deck-pulse 2.2s ease-in-out infinite;
}
.deck-auth-scope {
  padding: 2px 7px;
  border: 1px solid rgba(224, 166, 58, 0.45);
  color: var(--deck-amber);
  font-family: var(--deck-mono);
  font-size: 8px;
  letter-spacing: 0.06em;
}
.deck-auth-note { margin: 10px 0 0; font-size: 9px; line-height: 1.6; color: var(--deck-text-3); }

.deck-wf-ruler-cell { position: relative; display: block; min-width: 0; }
.deck-ruler { display: block; position: relative; width: 100%; height: 12px; touch-action: none; cursor: col-resize; }
.deck-ruler-zoom {
  position: absolute;
  top: 0;
  bottom: 0;
  border-left: 1px solid rgba(224, 166, 58, 0.5);
  border-right: 1px solid rgba(224, 166, 58, 0.5);
  background: rgba(224, 166, 58, 0.08);
  pointer-events: none;
}
.deck-ruler-selection {
  position: absolute;
  top: 0;
  bottom: 0;
  background: rgba(96, 165, 250, 0.24);
  border-left: 1px solid rgba(96, 165, 250, 0.6);
  border-right: 1px solid rgba(96, 165, 250, 0.6);
  pointer-events: none;
}
.deck-zoom-controls {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 4px 18px 5px;
  border-bottom: 1px solid var(--deck-line);
}
.deck-zoom-label {
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-amber);
}
.deck-wf-rows {
  max-height: clamp(232px, 40vh, 470px);
  overflow-y: auto;
  overflow-x: hidden;
  scrollbar-width: thin;
  scrollbar-color: rgba(255, 255, 255, 0.14) transparent;
}
.deck-truncated {
  padding: 1px 5px;
  border: 1px solid rgba(248, 113, 113, 0.36);
  color: var(--deck-red);
  font-size: 7.5px;
  letter-spacing: 0.06em;
}

.deck-trace-controls {
  flex: 0 0 auto;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 7px 10px;
  padding: 6px 16px;
  border-bottom: 1px solid var(--deck-line);
}
.deck-scope { display: inline-flex; }
.deck-scope-btn {
  padding: 2px 8px;
  border: 1px solid var(--deck-line);
  border-left: 0;
  background: transparent;
  color: var(--deck-text-3);
  font-family: var(--deck-mono);
  font-size: 8px;
  letter-spacing: 0.06em;
  line-height: 1.7;
  cursor: pointer;
}
.deck-scope-btn:first-child { border-left: 1px solid var(--deck-line); }
.deck-scope-btn:hover { color: var(--deck-text-2); }
.deck-scope-btn[aria-pressed='true'] {
  color: var(--deck-amber);
  border-color: rgba(224, 166, 58, 0.45);
  background: var(--deck-amber-soft);
}
.deck-scope-btn:disabled { opacity: 0.4; cursor: not-allowed; }
.deck-critical-toggle[aria-pressed='true'] { color: var(--deck-amber); border-color: rgba(224, 166, 58, 0.45); }
.deck-critical-toggle[data-state='unknown'] { color: var(--deck-text-3); }
.deck-trace-meta-inline {
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
}
/* Critical-path rows: amber inset marker; vanished when the toggle is off. */
li[data-critical='true'] > div {
  box-shadow: inset 2px 0 0 rgba(224, 166, 58, 0.9);
  background: rgba(224, 166, 58, 0.05);
}

.deck-ledger-wrap { max-height: 360px; overflow-y: auto; overscroll-behavior: contain; }
.deck-request-table th[data-col='main'], .deck-request-table td[data-col='main'] { width: auto; }
.deck-request-table th[data-col='num'], .deck-request-table td[data-col='num'] { width: 68px; }
.deck-request-table th[data-col='index'], .deck-request-table td[data-col='index'] { width: 46px; }
.deck-request-table th[data-col='status'], .deck-request-table td[data-col='status'] { width: 74px; }
.deck-request-table th[data-col='pairing'], .deck-request-table td[data-col='pairing'] { width: 72px; }
.deck-request-table th[data-col='time'], .deck-request-table td[data-col='time'] { width: 84px; }
.deck-request-table td[data-col='index'] { white-space: nowrap; }
.deck-group-toggle {
  width: 14px;
  margin-right: 3px;
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--deck-amber);
  font-size: 9px;
  line-height: 1;
  cursor: pointer;
}
.deck-ledger-main { display: block; font-family: var(--deck-mono); font-size: 9px; color: var(--deck-text); }
.deck-ledger-sub {
  display: block;
  margin-top: 1px;
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-ledger-child td { color: var(--deck-text-2); background: rgba(255, 255, 255, 0.012); }
.deck-child-indent { display: inline-block; color: rgba(224, 166, 58, 0.6); }
.deck-ledger-child-kind {
  display: inline-block;
  margin-right: 5px;
  padding: 0 3px;
  border: 1px solid var(--deck-line);
  font-family: var(--deck-mono);
  font-size: 6.5px;
  letter-spacing: 0.05em;
  color: var(--deck-text-3);
}
.deck-ledger-child-kind[data-kind='tool_proposed'],
.deck-ledger-child-kind[data-kind='tool_dispatched'] { color: var(--deck-amber); }
.deck-cost { color: var(--deck-text-3); }
.deck-compose-note {
  margin: 0;
  padding: 5px 16px;
  border-top: 1px solid var(--deck-line);
  font-size: 8.5px;
  color: var(--deck-text-3);
  background: rgba(255, 255, 255, 0.008);
}
.deck-compose-note code, .deck-footnote code { font-family: var(--deck-mono); font-size: 8px; }

@media (max-width: 1024px) {
  .deck-rail-controls { flex-direction: row; flex-wrap: wrap; align-items: center; }
  .deck-rail-search { flex: 1 1 160px; width: auto; }
}
@media (max-width: 760px) {
  .deck-command-line { flex-wrap: wrap; row-gap: 4px; }
  .deck-run-select-input { max-width: 190px; }
  .deck-auth-gate { margin: 12px; padding: 14px 12px; }
  .deck-ledger-wrap { max-height: 300px; }
  .deck-request-table th[data-col='time'], .deck-request-table td[data-col='time'],
  .deck-request-table th[data-col='pairing'], .deck-request-table td[data-col='pairing'] { display: none; }
  .deck-request-table th[data-col='num'], .deck-request-table td[data-col='num'] { width: 54px; }
  .deck-trace-controls { padding: 6px 12px; }
  .deck-zoom-controls { padding: 4px 12px 5px; }
}

`;
