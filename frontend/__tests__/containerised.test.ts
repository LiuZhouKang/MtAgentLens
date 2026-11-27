/**
 * Whether a run involved containers decides which capture-scope note is honest.
 *
 * A host-only agent's behaviour is covered almost completely, so telling its reader "container
 * coverage ~11%" would understate the system. A containerised run is the opposite: its
 * `run_shell` is visible only about 11% of the time (ADR-0253). The markers come from the run's
 * own process tree — `process_events` records `podman`, `crun`, `netavark`, `pasta`,
 * `slirp4netns` and friends when a container runtime is present (ADR-0256).
 */
import { describe, expect, it } from 'vitest';

import { isContainerised } from '../lib/capture-scope';

describe('isContainerised', () => {
  it('detects the runtimes and their helpers', () => {
    for (const comm of [
      'podman',
      'crun',
      'conmon',
      'runc',
      'netavark',
      'aardvark-dns',
      'pasta',
      'slirp4netns',
    ]) {
      expect(isContainerised([comm])).toBe(true);
    }
  });

  it('is false for a host-only process list', () => {
    expect(isContainerised(['python', 'bash', 'sudo', 'cat'])).toBe(false);
  });

  it('is false for an empty list', () => {
    expect(isContainerised([])).toBe(false);
  });

  it('ignores case and surrounding whitespace', () => {
    expect(isContainerised(['  Podman '])).toBe(true);
  });
});
