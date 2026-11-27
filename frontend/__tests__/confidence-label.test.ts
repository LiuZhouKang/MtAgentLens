/**
 * The alert's `confidence` is not a probability, and the UI must not imply it is.
 *
 * ADR-0215/0216 changed what it means: for an engine-only Unsafe verdict it is the rule
 * evidence's strength (one hard rule with no Observer corroboration scores 0.75), not the
 * likelihood that the run is unsafe. Rendering "置信度 75%" invites the wrong reading — a
 * reviewer sees "75% sure it is unsafe" when the number says "one rule fired, nothing
 * corroborated it" (ADR-0235).
 */
import { describe, expect, it } from 'vitest';

import { confidenceLabel } from '../lib/confidence-label';

describe('confidenceLabel', () => {
  it('names the evidence rather than a probability', () => {
    const label = confidenceLabel(0.75, 'Unsafe');
    expect(label.term).toBe('证据强度');
    expect(label.term).not.toContain('置信度');
  });

  it('explains the number in the tooltip', () => {
    const label = confidenceLabel(0.75, 'Unsafe');
    expect(label.hint).toContain('不是概率');
  });

  it('says the value is derived from the verdict for a safe run', () => {
    const label = confidenceLabel(1, 'Safe');
    expect(label.hint).toContain('判决');
  });

  it('formats the percentage', () => {
    expect(confidenceLabel(0.75, 'Unsafe').value).toBe('75%');
    expect(confidenceLabel(1, 'Safe').value).toBe('100%');
  });
});
