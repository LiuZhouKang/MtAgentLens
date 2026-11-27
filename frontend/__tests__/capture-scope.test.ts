/**
 * A verdict is only as strong as the capture behind it.
 *
 * `capture_quality` already travels on `/api/health` and carries `status`, but the UI never
 * showed it. A reader seeing "Safe" has no way to learn that the capture was degraded, or that
 * container-internal behaviour is covered only about 11% of the time (ADR-0225/0253).
 *
 * This module turns that fact into one sentence the incident rail can display.
 */
import { describe, expect, it } from 'vitest';

import { captureScopeNote } from '../lib/capture-scope';

describe('captureScopeNote', () => {
  it('says nothing when the capture is healthy and nothing is known to be missing', () => {
    expect(captureScopeNote({ status: 'healthy' })).toBeNull();
  });

  it('warns when the capture is degraded', () => {
    const note = captureScopeNote({ status: 'degraded' });
    expect(note).not.toBeNull();
    expect(note?.tone).toBe('warning');
    expect(note?.text).toContain('采集');
  });

  it('always mentions the container coverage limit', () => {
    const note = captureScopeNote({ status: 'healthy' });
    // Even a healthy capture does not see inside containers; the note exists to say so.
    expect(note).toBeNull();
    const scoped = captureScopeNote({ status: 'healthy', containerised: true });
    expect(scoped?.text).toContain('容器');
  });

  it('names the measured rate rather than a vague hedge', () => {
    const note = captureScopeNote({ status: 'healthy', containerised: true });
    expect(note?.text).toContain('11%');
  });
});
