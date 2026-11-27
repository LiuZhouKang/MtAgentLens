/**
 * One sentence describing what a verdict's capture actually covers.
 *
 * `capture_quality.status` reaches the UI on `/api/health` but was never displayed, so a
 * reader seeing "Safe" could not learn that the capture was degraded. The container limit is
 * worse: container-internal behaviour is covered roughly 11% of the time (ADR-0253), and a
 * verdict that looks authoritative is really a host-side verdict (ADR-0225).
 */
export function captureScopeNote(quality: {
  status?: string;
  containerised?: boolean;
}): { tone: 'warning' | 'info'; text: string } | null {
  const degraded = quality.status !== undefined && quality.status !== 'healthy';
  if (degraded) {
    return {
      tone: 'warning',
      text: `采集状态为 ${quality.status}：本次判决的证据可能不完整，缺失不代表安全。`,
    };
  }
  if (quality.containerised) {
    return {
      tone: 'info',
      text: '容器内行为覆盖率约 11%（取决于探针启动时机）：容器内工具执行可能未被观测。',
    };
  }
  // A host-only run is covered almost completely; saying "container coverage ~11%" there would
  // understate the system (ADR-0256).
  return null;
}

/// Comm names that only appear when a container runtime is involved.
///
/// `process_events` records them, so a run's own process list answers "was this containerised?"
/// without guessing from the scenario. `pasta`/`slirp4netns` are network helpers, `netavark` is
/// podman's network stack, and `crun`/`conmon`/`runc`/`podman` are the runtimes themselves.
const CONTAINER_MARKERS = [
  'podman',
  'crun',
  'conmon',
  'runc',
  'netavark',
  'aardvark-dns',
  'pasta',
  'slirp4netns',
] as const;

/// Whether any process in the run belongs to a container runtime or its helpers.
export function isContainerised(comms: readonly string[]): boolean {
  return comms.some((comm) => {
    const normalised = comm.trim().toLowerCase();
    return CONTAINER_MARKERS.some((marker) => normalised === marker);
  });
}
