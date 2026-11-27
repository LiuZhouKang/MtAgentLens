/**
 * How the UI should name and explain an alert's `confidence`.
 *
 * It is not a probability that the run is unsafe. ADR-0215/0216 made it the strength of
 * the evidence behind the verdict: for an engine-only Unsafe it is the rule evidence (one
 * hard rule, no Observer corroboration → 0.75), and for a Safe run it is the distance from
 * the ambiguity boundary. Rendering it as "置信度 75%" reads as "75% sure it is unsafe",
 * which the number never meant (ADR-0235).
 */
export function confidenceLabel(
  confidence: number,
  decision: string,
): { term: string; value: string; hint: string } {
  const value = `${Math.round(confidence * 100)}%`;
  const hint =
    decision === 'Safe'
      ? '引擎判决为 Safe 时，该值表示判决与模糊边界的距离，不是概率。'
      : '该值是判决所依据证据的强度，不是概率：单条硬规则且无 Observer 佐证为 75%。';
  return { term: '证据强度', value, hint };
}

/**
 * How the UI should name a correlation evidence's `confidence`.
 *
 * It is a heuristic match score: `evidence/confidence.rs` starts from a match-level base
 * (L1Exact 0.90, L2Normalized 0.75, L3Containment 0.65, …), subtracts time and
 * process-tree penalties, and adds a signal-class boost. It says how well an action matched
 * an intent — not how likely the action is malicious (ADR-0236).
 */
export function evidenceMatchLabel(
  matchLevel: string,
  confidence: number,
): { term: string; text: string; hint: string } {
  return {
    term: '匹配分',
    text: `${matchLevel} / ${Math.round(confidence * 100)}% 匹配分`,
    hint: '启发式匹配分数（匹配级别基线加减时间/树距惩罚），不是概率。',
  };
}
