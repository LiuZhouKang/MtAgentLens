'use client';

import { useState } from 'react';
import { setAuthToken } from '@/lib/telemetry/schema';

/**
 * Explicit 401/403 gate. The collector requires `MTAGENTLENS_AUTH_TOKEN` for
 * non-loopback binds (ADR-0023 §4); we never render a fake empty/zero deck.
 * The token is kept in sessionStorage and sent as a Bearer header only.
 */
export function SessionAuthGate({
  status,
  onSubmit,
}: {
  status: number | null;
  onSubmit: (token: string) => void;
}) {
  const [value, setValue] = useState('');
  return (
    <div className="deck-auth-gate" role="alert" data-testid="sessions-auth-required">
      <p className="deck-kicker">
        <span className="deck-kicker-rule" aria-hidden="true" />
        AUTH REQUIRED · {status ?? 401}
      </p>
      <h2 className="deck-auth-title">此 collector 要求访问令牌</h2>
      <p className="deck-auth-body">
        服务端以 <code>MTAGENTLENS_AUTH_TOKEN</code> 保护 API（非回环绑定 fail-closed）。
        输入令牌后所有 telemetry 请求会带上 <code>Authorization: Bearer</code>，令牌只保存在本标签页的
        sessionStorage，不写入 URL、不记录到日志。
      </p>
      <form
        className="deck-auth-form"
        onSubmit={(event) => {
          event.preventDefault();
          const token = value.trim();
          if (!token) return;
          setAuthToken(token);
          onSubmit(token);
        }}
      >
        <label htmlFor="mtl-auth-token" className="deck-field">
          <span>访问令牌</span>
          <input
            id="mtl-auth-token"
            className="deck-input"
            type="password"
            autoComplete="off"
            value={value}
            onChange={(event) => setValue(event.target.value)}
            placeholder="MTAGENTLENS_AUTH_TOKEN"
          />
        </label>
        <button type="submit" className="deck-btn" data-tone="accent" disabled={value.trim() === ''}>
          保存并重连
        </button>
      </form>
      <p className="deck-auth-note">
        回环绑定（127.0.0.1）的默认实例不需要令牌。若你是本机操作员，请确认
        <code>MTAGENTLENS_AUTH_TOKEN</code> 与服务端一致。
      </p>
    </div>
  );
}
