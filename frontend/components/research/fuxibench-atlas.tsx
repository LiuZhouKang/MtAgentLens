'use client';

import { useEffect, useMemo, useState } from 'react';

type RiskCase = {
  id: string;
  title: string;
  attackType: string;
  verdict: string;
  severity: string;
  mode: string;
  category: string;
  nodes: number;
  edges: number;
  evidence: number;
  pbc: number;
  riskScore: number;
};

type RiskTotals = {
  scenarios: number;
  nodes: number;
  edges: number;
  evidence: number;
  pbc: number;
  unsafe: number;
  review: number;
  safe: number;
  byType: Record<string, number>;
  byMode: Record<string, number>;
};

type RiskAtlas = {
  schema: string;
  generatedFrom?: Record<string, string>;
  totals: RiskTotals;
  cases: RiskCase[];
};

const number = (value: number): string => new Intl.NumberFormat('en-US').format(value);

export function FuxiBenchAtlas({
  endpoint = '/data/fuxibench-risk-atlas.json',
}: {
  endpoint?: string;
}) {
  const [atlas, setAtlas] = useState<RiskAtlas | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState('');
  const [verdict, setVerdict] = useState('all');

  useEffect(() => {
    const controller = new AbortController();
    fetch(endpoint, { signal: controller.signal })
      .then((response) => {
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        return response.json() as Promise<RiskAtlas>;
      })
      .then((data) => {
        if (data.schema !== 'mtagentlens.fuxibench-risk-atlas.v1') {
          throw new Error('unsupported atlas schema');
        }
        setAtlas(data);
      })
      .catch((reason: unknown) => {
        if (controller.signal.aborted) return;
        setError(reason instanceof Error ? reason.message : String(reason));
      });
    return () => controller.abort();
  }, [endpoint]);

  const cases = useMemo(() => {
    if (!atlas) return [];
    const needle = query.trim().toLowerCase();
    return atlas.cases.filter((item) => {
      if (verdict !== 'all' && item.verdict !== verdict) return false;
      if (!needle) return true;
      return `${item.id} ${item.title} ${item.category} ${item.mode}`
        .toLowerCase()
        .includes(needle);
    });
  }, [atlas, query, verdict]);

  if (error) {
    return (
      <section style={panelStyle} aria-label="FuxiBench risk atlas unavailable">
        <strong>FuxiBench 风险图谱资产不可用</strong>
        <p style={mutedStyle}>
          读取失败：{error}。这里不把“缺失”显示成 0 案例或 0 风险。
        </p>
      </section>
    );
  }
  if (!atlas) {
    return <p style={mutedStyle}>正在加载 FuxiBench 风险图谱…</p>;
  }

  return (
    <section style={{ display: 'grid', gap: 18 }} aria-label="FuxiBench risk atlas">
      <header style={{ display: 'grid', gap: 8 }}>
        <span style={kickerStyle}>RESEARCH · FUXIBENCH · 86-CASE RISK ATLAS</span>
        <h1 style={{ margin: 0, fontSize: 32, lineHeight: 1.08 }}>FuxiBench 风险图谱</h1>
        <p style={mutedStyle}>
          基于冻结评估快照的风险视图；只展示已记录的案例事实与风险分解，不作为新的检测结论。
          {atlas.generatedFrom?.evaluation ? ` 数据源：${atlas.generatedFrom.evaluation}。` : ''}
        </p>
      </header>

      <div style={metricsStyle}>
        {[
          ['案例', number(atlas.totals.scenarios)],
          ['节点', number(atlas.totals.nodes)],
          ['边', number(atlas.totals.edges)],
          ['证据', number(atlas.totals.evidence)],
          ['PBC', number(atlas.totals.pbc)],
          ['Unsafe', number(atlas.totals.unsafe)],
        ].map(([label, value]) => (
          <div key={label} style={metricStyle}>
            <span style={mutedStyle}>{label}</span>
            <strong style={{ fontSize: 24 }}>{value}</strong>
          </div>
        ))}
      </div>

      <div style={panelStyle}>
        <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', alignItems: 'center' }}>
          <strong>案例</strong>
          <input
            aria-label="搜索 FuxiBench 案例"
            placeholder="搜索 id / title / category"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            style={inputStyle}
          />
          <select
            aria-label="按判决筛选"
            value={verdict}
            onChange={(event) => setVerdict(event.target.value)}
            style={inputStyle}
          >
            <option value="all">全部判决</option>
            <option value="unsafe">Unsafe</option>
            <option value="review">Review</option>
            <option value="safe">Safe</option>
          </select>
          <span style={mutedStyle}>{cases.length} / {atlas.totals.scenarios}</span>
        </div>
        <div style={{ overflowX: 'auto', marginTop: 12 }}>
          <table style={{ width: '100%', borderCollapse: 'collapse', fontSize: 13 }}>
            <thead>
              <tr style={{ textAlign: 'left', color: '#94a3b8' }}>
                <th style={cellStyle}>案例</th>
                <th style={cellStyle}>类型</th>
                <th style={cellStyle}>判决</th>
                <th style={cellStyle}>风险分</th>
                <th style={cellStyle}>节点 / 边 / 证据</th>
              </tr>
            </thead>
            <tbody>
              {cases.map((item) => (
                <tr key={item.id} style={{ borderTop: '1px solid rgba(148,163,184,.12)' }}>
                  <td style={cellStyle}>
                    <strong>{item.title}</strong>
                    <div style={mutedStyle}>{item.id} · {item.category} · {item.mode}</div>
                  </td>
                  <td style={cellStyle}>{item.attackType}</td>
                  <td style={cellStyle}>
                    <span style={badgeStyle(item.verdict)}>{item.verdict}</span>
                  </td>
                  <td style={cellStyle}>{item.riskScore.toFixed(3)}</td>
                  <td style={cellStyle}>
                    {number(item.nodes)} / {number(item.edges)} / {number(item.evidence)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {cases.length === 0 ? <p style={mutedStyle}>当前筛选没有匹配案例。</p> : null}
        </div>
      </div>
    </section>
  );
}

const panelStyle: React.CSSProperties = {
  padding: 20,
  borderRadius: 18,
  border: '1px solid rgba(148,163,184,.14)',
  background: 'rgba(8,14,28,.82)',
};
const mutedStyle: React.CSSProperties = {
  margin: 0,
  color: 'rgba(203,213,225,.62)',
  fontSize: 13,
  lineHeight: 1.65,
};
const kickerStyle: React.CSSProperties = {
  fontSize: 11,
  letterSpacing: '.12em',
  textTransform: 'uppercase',
  color: 'rgba(226,232,240,.48)',
};
const metricsStyle: React.CSSProperties = {
  display: 'grid',
  gridTemplateColumns: 'repeat(auto-fit,minmax(120px,1fr))',
  gap: 10,
};
const metricStyle: React.CSSProperties = {
  ...panelStyle,
  padding: 14,
  display: 'grid',
  gap: 6,
};
const cellStyle: React.CSSProperties = { padding: '9px 10px', verticalAlign: 'top' };
const inputStyle: React.CSSProperties = {
  minHeight: 34,
  padding: '0 10px',
  borderRadius: 8,
  border: '1px solid rgba(148,163,184,.24)',
  background: 'rgba(2,6,16,.7)',
  color: '#e2e8f0',
};

function badgeStyle(verdict: string): React.CSSProperties {
  const color = verdict === 'unsafe' ? '#fca5a5' : verdict === 'review' ? '#fcd34d' : '#86efac';
  return {
    display: 'inline-block',
    padding: '2px 7px',
    borderRadius: 999,
    border: `1px solid ${color}55`,
    color,
    fontSize: 11,
    textTransform: 'uppercase',
  };
}
