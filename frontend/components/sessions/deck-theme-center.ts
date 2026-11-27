/**
 * Session Flight Deck stylesheet part: DECK_THEME_CENTER.
 * Concatenated by sessions-theme.tsx; keep CSS order stable.
 */
export const DECK_THEME_CENTER = `/* ── Identity header ─────────────────────────────────────────── */
.deck-identity {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 14px 18px;
  border-bottom: 1px solid var(--deck-line);
  background: linear-gradient(180deg, rgba(255, 255, 255, 0.02), transparent);
}

.deck-avatar {
  position: relative;
  flex: 0 0 auto;
  display: grid;
  place-items: center;
  width: 42px;
  height: 42px;
  border: 1px solid rgba(224, 166, 58, 0.45);
  background: radial-gradient(circle at 30% 25%, rgba(224, 166, 58, 0.2), rgba(224, 166, 58, 0.03));
}
.deck-avatar::after {
  content: '';
  position: absolute;
  inset: 4px;
  border: 1px solid rgba(224, 166, 58, 0.16);
}
.deck-avatar span {
  font-family: var(--deck-wide);
  font-size: 12px;
  letter-spacing: 0.02em;
  color: var(--deck-amber);
}

.deck-identity-main { min-width: 0; flex: 1 1 auto; }

.deck-identity-title {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
}

.deck-identity-name {
  margin: 0 4px 0 0;
  font-size: 16px;
  font-weight: 600;
  letter-spacing: -0.02em;
}

.deck-identity-meta {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 4px 8px;
  margin-top: 6px;
  font-family: var(--deck-mono);
  font-size: 9px;
  color: var(--deck-text-3);
}
.deck-identity-meta b { font-weight: 500; color: var(--deck-text-2); }
.deck-identity-model { color: var(--deck-text-2); }
.deck-meta-sep { color: rgba(255, 255, 255, 0.16); }

.deck-identity-facts {
  flex: 0 0 auto;
  display: flex;
  gap: 18px;
  margin: 0;
  padding-left: 18px;
  border-left: 1px solid var(--deck-line);
}
.deck-identity-facts > div { min-width: 0; }
.deck-identity-facts dt {
  font-family: var(--deck-mono);
  font-size: 7.5px;
  letter-spacing: 0.12em;
  text-transform: uppercase;
  color: var(--deck-text-3);
}
.deck-identity-facts dd {
  margin: 4px 0 0;
  font-family: var(--deck-mono);
  font-size: 10px;
  color: var(--deck-text);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

/* ── KPI strip ───────────────────────────────────────────────── */
.deck-kpis {
  display: grid;
  grid-template-columns: 1fr 1.1fr 0.85fr 0.95fr 0.95fr 1fr 1.05fr;
  border-bottom: 1px solid var(--deck-line-strong);
}

.deck-kpi {
  min-width: 0;
  padding: 11px 14px 12px;
  border-left: 1px solid var(--deck-line);
}
.deck-kpi:first-child { border-left: 0; padding-left: 18px; }
.deck-kpi:last-child { padding-right: 18px; }

.deck-kpi-label {
  display: block;
  font-family: var(--deck-wide);
  font-size: 7px;
  font-weight: 500;
  letter-spacing: 0.14em;
  color: var(--deck-text-3);
  white-space: nowrap;
}

.deck-kpi-value {
  display: block;
  margin-top: 6px;
  font-family: var(--deck-mono);
  font-variant-numeric: tabular-nums;
  font-size: clamp(17px, 1.55vw, 24px);
  font-weight: 400;
  line-height: 1;
  letter-spacing: -0.04em;
  color: var(--deck-text);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-kpi-value[data-tone='dim'] { color: var(--deck-text-3); }
.deck-kpi-value[data-tone='danger'] { color: var(--deck-red); }
.deck-kpi-value[data-tone='warning'] { color: var(--deck-amber); }

.deck-kpi-foot {
  display: block;
  margin-top: 6px;
  font-family: var(--deck-mono);
  font-size: 8px;
  line-height: 1.5;
  color: var(--deck-text-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-kpi-foot b { font-weight: 500; color: var(--deck-text-2); }
.deck-kpi-foot b[data-tone='danger'] { color: var(--deck-red); }

/* ── Sections (center) ───────────────────────────────────────── */
.deck-sec {
  border-bottom: 1px solid var(--deck-line);
  min-width: 0;
}
.deck-sec-head {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 9px 18px 8px;
  border-bottom: 1px solid var(--deck-line);
}
.deck-sec-title {
  margin: 0;
  font-size: 11.5px;
  font-weight: 500;
  letter-spacing: -0.01em;
  color: var(--deck-text);
  white-space: nowrap;
}
.deck-sec-meta {
  margin-left: auto;
  display: flex;
  align-items: center;
  gap: 8px;
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  white-space: nowrap;
  min-width: 0;
  overflow: hidden;
}
.deck-sec-body { padding: 10px 18px 12px; min-width: 0; }
.deck-sec-body--flush { padding: 0; }

.deck-hero { background: rgba(255, 255, 255, 0.006); }
.deck-hero-head { background: rgba(255, 255, 255, 0.014); }

.deck-basis {
  padding: 1px 5px;
  border: 1px solid var(--deck-line-strong);
  color: var(--deck-text-3);
  letter-spacing: 0.08em;
}
.deck-basis[data-basis='spans'] { color: var(--deck-green); border-color: rgba(74, 222, 128, 0.32); }
.deck-basis[data-basis='trajectory'] { color: var(--deck-amber); border-color: rgba(224, 166, 58, 0.34); }
.deck-basis[data-basis='none'] { color: var(--deck-text-3); }

.deck-trace-id {
  max-width: 150px;
  overflow: hidden;
  text-overflow: ellipsis;
  color: var(--deck-text-3);
}

/* ── Legend ──────────────────────────────────────────────────── */
.deck-legend {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 4px 12px;
  padding: 6px 18px 7px;
  border-bottom: 1px solid var(--deck-line);
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
}
.deck-legend-item { display: inline-flex; align-items: center; gap: 5px; }
.deck-legend-item b { font-weight: 500; color: var(--deck-text-2); }
.deck-legend-hint { margin-left: auto; color: rgba(255, 255, 255, 0.24); }

.deck-coverage {
  display: grid;
  grid-template-columns: minmax(190px, 34%) minmax(120px, 1fr);
  align-items: center;
  gap: 10px;
  padding: 6px 18px 5px;
  border-bottom: 1px solid var(--deck-line);
}
.deck-coverage-label {
  font-family: var(--deck-mono);
  font-size: 7px;
  letter-spacing: 0.12em;
  color: var(--deck-text-3);
}
.deck-coverage-track {
  position: relative;
  display: block;
  height: 10px;
  background: rgba(255, 255, 255, 0.035);
  border-top: 1px solid rgba(255, 255, 255, 0.05);
  border-bottom: 1px solid rgba(255, 255, 255, 0.05);
}
.deck-coverage-seg {
  position: absolute;
  top: 2px;
  height: 5px;
  min-width: 1px;
  background: var(--deck-text-3);
  opacity: 0.9;
}
.deck-coverage-seg[data-lane='request'] { background: var(--deck-blue); }
.deck-coverage-seg[data-lane='tool_proposed'],
.deck-coverage-seg[data-lane='tool_dispatched'] { background: var(--deck-amber); }
.deck-coverage-seg[data-lane='process'] { background: #d4d4d8; }
.deck-coverage-seg[data-lane='file'] { background: #a1a1aa; }
.deck-coverage-seg[data-lane='network'] { background: #7e7e86; }
.deck-coverage-seg[data-lane='error'] { background: var(--deck-red); }
.deck-coverage-seg[data-lane='agent'] { background: var(--deck-text-2); }
.deck-coverage-seg[data-lane='effect'] { background: #63636a; }
.deck-coverage-seg[data-lane='unknown'] { background: #52525b; }
.deck-coverage-seg[data-known='true'] { top: 1px; height: 7px; }

.deck-lane-glyph {
  width: 5px;
  height: 5px;
  flex: 0 0 auto;
  background: var(--deck-text-3);
  transform: rotate(45deg);
}
.deck-lane-glyph[data-lane='request'] { background: var(--deck-blue); }
.deck-lane-glyph[data-lane='tool_proposed'],
.deck-lane-glyph[data-lane='tool_dispatched'] { background: var(--deck-amber); }
.deck-lane-glyph[data-lane='process'] { background: #d4d4d8; }
.deck-lane-glyph[data-lane='file'] { background: #a1a1aa; }
.deck-lane-glyph[data-lane='network'] { background: #7e7e86; }
.deck-lane-glyph[data-lane='effect'] { background: #63636a; }
.deck-lane-glyph[data-lane='reasoning'] { background: #b8b8bf; }
.deck-lane-glyph[data-lane='memory'] { background: #8b9cff; }
.deck-lane-glyph[data-lane='error'] { background: var(--deck-red); }
.deck-lane-glyph[data-lane='agent'] { background: var(--deck-text-2); }
.deck-lane-glyph[data-lane='unknown'] { background: var(--deck-text-3); }

/* ── Waterfall ───────────────────────────────────────────────── */
.deck-wf-scroll {
  min-width: 0;
  max-height: clamp(232px, 40vh, 470px);
  overflow-y: auto;
  overflow-x: hidden;
  scrollbar-width: thin;
  scrollbar-color: rgba(255, 255, 255, 0.14) transparent;
  mask-image: linear-gradient(to bottom, #000 calc(100% - 20px), transparent 100%);
}

.deck-wf-head {
  display: grid;
  grid-template-columns: minmax(190px, 34%) minmax(120px, 1fr) 70px 56px;
  align-items: center;
  gap: 10px;
  padding: 6px 18px;
  border-bottom: 1px solid var(--deck-line);
  font-family: var(--deck-mono);
  font-size: 7.5px;
  letter-spacing: 0.08em;
  text-transform: uppercase;
  color: var(--deck-text-3);
}
.deck-wf-head-duration { text-align: right; }
.deck-wf-head-status { text-align: right; }

.deck-ruler { position: relative; height: 12px; }
.deck-ruler-tick {
  position: absolute;
  top: 0;
  bottom: 0;
  width: 1px;
  background: rgba(255, 255, 255, 0.09);
}
.deck-ruler-tick:last-child { transform: translateX(-1px); }
.deck-ruler-label {
  position: absolute;
  top: 1px;
  left: 4px;
  font-family: var(--deck-mono);
  font-size: 7px;
  color: var(--deck-text-3);
  white-space: nowrap;
}
.deck-ruler-tick:last-child .deck-ruler-label { left: auto; right: 4px; }

.deck-waterfall { display: flex; flex-direction: column; }

.deck-wf-row {
  display: grid;
  grid-template-columns: minmax(190px, 34%) minmax(120px, 1fr) 70px 56px;
  align-items: center;
  gap: 10px;
  width: 100%;
  padding: 4px 18px;
  border: 0;
  border-bottom: 1px solid rgba(255, 255, 255, 0.035);
  background: transparent;
  color: inherit;
  text-align: left;
  cursor: pointer;
  transition: background 100ms ease;
}
.deck-wf-row:hover { background: rgba(255, 255, 255, 0.028); }
.deck-wf-row.is-selected { background: rgba(224, 166, 58, 0.075); }
.deck-wf-row.is-selected .deck-wf-title { color: #fff; }

.deck-wf-label { display: flex; align-items: center; gap: 6px; min-width: 0; }
.deck-wf-indent { flex: 0 0 auto; }
.deck-wf-text { display: flex; flex-direction: column; min-width: 0; }
.deck-wf-title {
  font-size: 10.5px;
  line-height: 1.35;
  color: var(--deck-text);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-wf-sub { display: flex; align-items: baseline; gap: 6px; margin-top: 1px; min-width: 0; }
.deck-wf-lane {
  flex: 0 0 auto;
  font-family: var(--deck-mono);
  font-size: 7.5px;
  letter-spacing: 0.04em;
  color: var(--deck-text-3);
}
.deck-wf-detail {
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.deck-wf-track {
  position: relative;
  height: 14px;
  min-width: 0;
  background-image: linear-gradient(
    90deg,
    rgba(255, 255, 255, 0.045) 0 1px,
    transparent 1px 100%
  );
  background-size: 25% 100%;
  background-position: 0 0;
}
.deck-wf-track::before {
  content: '';
  position: absolute;
  left: 0;
  right: 0;
  top: 50%;
  height: 1px;
  background: rgba(255, 255, 255, 0.045);
}
.deck-wf-bar {
  position: absolute;
  top: 4px;
  height: 6px;
  min-width: 2px;
  background: var(--deck-text-3);
  opacity: 0.85;
}
.deck-wf-bar[data-lane='request'] { background: var(--deck-blue); }
.deck-wf-bar[data-lane='tool_proposed'],
.deck-wf-bar[data-lane='tool_dispatched'] { background: var(--deck-amber); }
.deck-wf-bar[data-lane='process'] { background: #d4d4d8; }
.deck-wf-bar[data-lane='file'] { background: #a1a1aa; }
.deck-wf-bar[data-lane='network'] { background: #7e7e86; }
.deck-wf-bar[data-lane='effect'] { background: #63636a; }
.deck-wf-bar[data-lane='error'] { background: var(--deck-red); }
.deck-wf-bar[data-lane='agent'] { background: var(--deck-text-2); }

.deck-wf-marker {
  position: absolute;
  top: -1px;
  width: 1px;
  height: 14px;
  margin-left: 0;
  background: var(--deck-text-2);
}
.deck-wf-marker::after {
  content: '';
  position: absolute;
  top: -1px;
  left: -2px;
  width: 5px;
  height: 5px;
  background: var(--deck-text-2);
}
.deck-wf-marker[data-open='true']::after {
  background: transparent;
  border: 1px solid var(--deck-text-2);
  box-sizing: border-box;
}
.deck-wf-marker[data-lane='request'] { background: var(--deck-blue); }
.deck-wf-marker[data-lane='request']::after { background: var(--deck-blue); }
.deck-wf-marker[data-lane='tool_proposed'],
.deck-wf-marker[data-lane='tool_dispatched'] { background: var(--deck-amber); }
.deck-wf-marker[data-lane='tool_proposed']::after,
.deck-wf-marker[data-lane='tool_dispatched']::after { background: var(--deck-amber); }
.deck-wf-marker[data-lane='error'] { background: var(--deck-red); }
.deck-wf-marker[data-lane='error']::after { background: var(--deck-red); }
.deck-wf-marker[data-lane='process'] { background: #d4d4d8; }
.deck-wf-marker[data-lane='process']::after { background: #d4d4d8; }
.deck-wf-marker[data-lane='file'] { background: #a1a1aa; }
.deck-wf-marker[data-lane='file']::after { background: #a1a1aa; }
.deck-wf-marker[data-lane='network'] { background: #7e7e86; }
.deck-wf-marker[data-lane='network']::after { background: #7e7e86; }

.deck-wf-duration {
  font-family: var(--deck-mono);
  font-variant-numeric: tabular-nums;
  font-size: 9px;
  color: var(--deck-text-2);
  text-align: right;
  white-space: nowrap;
}
.deck-wf-duration[data-unknown='true'] { color: var(--deck-text-3); }

.deck-wf-status {
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  text-align: right;
  white-space: nowrap;
}
.deck-wf-status[data-tone='danger'] { color: var(--deck-red); }
.deck-wf-row[data-lane='error'] .deck-wf-status { color: var(--deck-red); }

/* ── Inline span detail ──────────────────────────────────────── */
.deck-wf-inspector {
  border-top: 1px solid var(--deck-line-strong);
  padding: 11px 18px 14px;
  background: rgba(224, 166, 58, 0.028);
}
.deck-wf-inspector-head { display: flex; align-items: flex-start; gap: 12px; margin-bottom: 9px; }
.deck-wf-inspector-kicker {
  margin: 0 0 3px;
  font-family: var(--deck-mono);
  font-size: 7.5px;
  letter-spacing: 0.1em;
  color: var(--deck-amber);
  text-transform: uppercase;
}
.deck-wf-inspector-title {
  margin: 0;
  font-size: 13px;
  font-weight: 500;
  letter-spacing: -0.01em;
  overflow-wrap: anywhere;
}
.deck-wf-inspector-head .deck-drawer-close { margin-left: auto; }

.deck-wf-note {
  margin: 8px 0 0;
  font-size: 9px;
  line-height: 1.55;
  color: var(--deck-amber);
}

/* ── Facts / attributes ──────────────────────────────────────── */
.deck-facts {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 0 20px;
  margin: 0;
  padding: 0;
}
.deck-facts--2col { grid-template-columns: repeat(2, minmax(0, 1fr)); }
.deck-facts--stack { grid-template-columns: minmax(0, 1fr); }

.deck-fact {
  display: flex;
  align-items: baseline;
  gap: 10px;
  min-width: 0;
  padding: 4.5px 0;
  border-bottom: 1px dotted rgba(255, 255, 255, 0.06);
}
.deck-fact dt {
  flex: 0 0 auto;
  font-size: 9px;
  color: var(--deck-text-3);
}
.deck-fact dd {
  margin: 0 0 0 auto;
  font-family: var(--deck-mono);
  font-variant-numeric: tabular-nums;
  font-size: 9.5px;
  color: var(--deck-text);
  text-align: right;
  overflow-wrap: anywhere;
}
.deck-fact dd[data-mono='false'] { font-family: var(--deck-font, var(--deck-display)); }
.deck-fact dd[data-tone='warning'] { color: var(--deck-amber); }
.deck-fact dd[data-tone='danger'] { color: var(--deck-red); }
.deck-fact dd[data-tone='success'] { color: var(--deck-green); }

.deck-kv-title {
  margin: 11px 0 5px;
  font-family: var(--deck-wide);
  font-size: 7px;
  letter-spacing: 0.14em;
  color: var(--deck-text-3);
}
.deck-kv-title:first-child { margin-top: 0; }

.deck-attrs {
  margin: 0;
  padding: 0;
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 0 20px;
  border-top: 1px solid var(--deck-line);
}
.deck-attr {
  display: flex;
  align-items: baseline;
  gap: 10px;
  min-width: 0;
  padding: 3.5px 0;
  border-bottom: 1px dotted rgba(255, 255, 255, 0.05);
}
.deck-attr dt {
  flex: 0 0 auto;
  max-width: 60%;
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.deck-attr dd {
  margin: 0 0 0 auto;
  font-family: var(--deck-mono);
  font-size: 8.5px;
  color: var(--deck-text-2);
  text-align: right;
  overflow-wrap: anywhere;
}

.deck-events { margin: 0; padding: 0; list-style: none; }
.deck-events li {
  display: grid;
  grid-template-columns: minmax(120px, 22%) 90px minmax(0, 1fr);
  gap: 10px;
  align-items: baseline;
  padding: 4px 0;
  border-bottom: 1px dotted rgba(255, 255, 255, 0.05);
  font-family: var(--deck-mono);
  font-size: 8.5px;
}
.deck-event-name { color: var(--deck-text); }
.deck-event-time { color: var(--deck-text-3); }
.deck-event-attrs { color: var(--deck-text-3); overflow-wrap: anywhere; }

.deck-list-empty {
  margin: 0;
  padding: 8px 0;
  font-size: 10px;
  line-height: 1.6;
  color: var(--deck-text-3);
}

/* ── Request / effects tables ────────────────────────────────── */
.deck-grid2 {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
}
.deck-grid2 > .deck-sec:first-child { border-bottom: 1px solid var(--deck-line); }

.deck-table-wrap { min-width: 0; overflow-x: auto; }
.deck-table { width: 100%; border-collapse: collapse; table-layout: fixed; }
.deck-table thead th {
  padding: 5px 6px;
  border-bottom: 1px solid var(--deck-line-strong);
  font-family: var(--deck-mono);
  font-size: 7.5px;
  font-weight: 500;
  letter-spacing: 0.1em;
  text-transform: uppercase;
  color: var(--deck-text-3);
  text-align: left;
  white-space: nowrap;
}
.deck-table tbody td {
  padding: 5px 6px;
  border-bottom: 1px solid rgba(255, 255, 255, 0.035);
  font-family: var(--deck-mono);
  font-variant-numeric: tabular-nums;
  font-size: 9px;
  color: var(--deck-text-2);
  vertical-align: baseline;
  white-space: nowrap;
}
.deck-table tbody tr:hover { background: rgba(255, 255, 255, 0.024); }
.deck-table th:first-child, .deck-table td:first-child { padding-left: 0; }
.deck-table th:last-child, .deck-table td:last-child { padding-right: 0; }
.deck-table td[data-unknown='true'] { color: var(--deck-text-3); }
.deck-table td[data-col='main'] { white-space: normal; }
.deck-table th[data-col='num'], .deck-table td[data-col='num'] { text-align: right; }
.deck-table th[data-col='index'], .deck-table td[data-col='index'] { width: 30px; color: var(--deck-text-3); }
.deck-table th[data-col='time'], .deck-table td[data-col='time'] { width: 82px; color: var(--deck-text-3); }
.deck-table th[data-col='kind'], .deck-table td[data-col='kind'] { width: 92px; }
.deck-table th[data-col='status'], .deck-table td[data-col='status'] { width: 78px; }
.deck-table th[data-col='pairing'], .deck-table td[data-col='pairing'] { width: 76px; }
.deck-table th[data-col='prov'], .deck-table td[data-col='prov'] {
  width: 132px;
  color: var(--deck-text-3);
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-table td[data-col='main'] { color: var(--deck-text); }

.deck-table-status { display: inline-flex; align-items: center; gap: 4px; }
.deck-table-status[data-tone='success'] { color: var(--deck-green); }
.deck-table-status[data-tone='danger'] { color: var(--deck-red); }
.deck-table-status[data-tone='warning'] { color: var(--deck-amber); }
.deck-table-status[data-tone='muted'] { color: var(--deck-text-3); }

.deck-erows { margin: 0; padding: 0; list-style: none; }
.deck-erow {
  display: grid;
  grid-template-columns: 64px 54px minmax(0, 1fr) 68px;
  align-items: baseline;
  gap: 8px;
  padding: 5px 0;
  border-bottom: 1px solid rgba(255, 255, 255, 0.035);
}
.deck-erow:last-child { border-bottom: 0; }
.deck-erow-time {
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  white-space: nowrap;
}
.deck-erow-kind {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-2);
  white-space: nowrap;
}
.deck-erow-main { min-width: 0; }
.deck-erow-main b {
  display: block;
  font-family: var(--deck-mono);
  font-size: 9px;
  font-weight: 400;
  color: var(--deck-text);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-erow-main em {
  display: block;
  margin-top: 1px;
  font-style: normal;
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.deck-erow-outcome {
  display: inline-flex;
  align-items: center;
  justify-content: flex-end;
  gap: 4px;
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  white-space: nowrap;
}
.deck-erow-outcome[data-tone='success'] { color: var(--deck-green); }
.deck-erow-outcome[data-tone='danger'] { color: var(--deck-red); }

.deck-effect-title { display: block; font-family: var(--deck-mono); font-size: 9px; color: var(--deck-text); }
.deck-effect-detail {
  display: block;
  margin-top: 1px;
  font-family: var(--deck-mono);
  font-size: 8px;
  color: var(--deck-text-3);
  overflow: hidden;
  text-overflow: ellipsis;
}

.deck-note {
  margin: 9px 0 0;
  padding-top: 7px;
  border-top: 1px solid var(--deck-line);
  font-size: 8.5px;
  line-height: 1.65;
  color: var(--deck-text-3);
}
.deck-note code { font-family: var(--deck-mono); font-size: 8px; color: var(--deck-text-2); }

/* ── Token composition ───────────────────────────────────────── */
.deck-comp-bar {
  display: flex;
  width: 100%;
  height: 10px;
  background: rgba(255, 255, 255, 0.05);
  overflow: hidden;
}
.deck-comp-seg { height: 100%; min-width: 1px; }
.deck-comp-seg[data-tone='info'] { background: var(--deck-blue); opacity: 0.85; }
.deck-comp-seg[data-tone='muted'] { background: #6b6b70; }
.deck-comp-seg[data-tone='violet'] { background: #a1a1a6; }
.deck-comp-seg[data-tone='amber'] { background: var(--deck-amber); }

.deck-comp-legend {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 8px;
  margin: 8px 0 0;
  padding: 0;
  list-style: none;
}
.deck-comp-legend li { display: flex; align-items: baseline; gap: 5px; min-width: 0; }
.deck-comp-swatch { width: 6px; height: 6px; flex: 0 0 auto; background: var(--deck-text-3); }
.deck-comp-legend li[data-tone='info'] .deck-comp-swatch { background: var(--deck-blue); }
.deck-comp-legend li[data-tone='muted'] .deck-comp-swatch { background: #6b6b70; }
.deck-comp-legend li[data-tone='violet'] .deck-comp-swatch { background: #a1a1a6; }
.deck-comp-legend li[data-tone='amber'] .deck-comp-swatch { background: var(--deck-amber); }
.deck-comp-label { font-size: 9px; color: var(--deck-text-3); white-space: nowrap; }
.deck-comp-value {
  margin-left: auto;
  font-family: var(--deck-mono);
  font-variant-numeric: tabular-nums;
  font-size: 9px;
  color: var(--deck-text-2);
  white-space: nowrap;
}
.deck-comp-value em { font-style: normal; margin-left: 4px; font-size: 8px; color: var(--deck-text-3); }

`;
