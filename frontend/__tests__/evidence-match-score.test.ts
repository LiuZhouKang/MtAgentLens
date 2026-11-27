/**
 * Correlation evidence's `confidence` is a heuristic match score, not a probability.
 *
 * `evidence/confidence.rs` builds it from a match-level base (L1Exact 0.90, L2Normalized
 * 0.75, …) minus time/tree-distance penalties plus a signal boost. Calling it "置信度"
 * alongside the alert's evidence strength gives a reader two different things under one
 * word — and neither is a probability (ADR-0236).
 */
import { describe, expect, it } from 'vitest';

import { evidenceMatchLabel } from '../lib/confidence-label';

describe('evidenceMatchLabel', () => {
  it('names a match score rather than a probability', () => {
    const label = evidenceMatchLabel('L1Exact', 0.9);
    expect(label.term).toBe('匹配分');
    expect(label.text).not.toContain('置信度');
  });

  it('keeps the match level visible', () => {
    expect(evidenceMatchLabel('L2Normalized', 0.75).text).toContain('L2Normalized');
  });

  it('states it is heuristic', () => {
    expect(evidenceMatchLabel('L1Exact', 0.9).hint).toContain('启发式');
  });

  it('formats the percentage', () => {
    expect(evidenceMatchLabel('L1Exact', 0.9).text).toContain('90%');
  });
});
