'use client';

import { useEffect } from 'react';
import { G4Explorer } from '@/components/research/g4-explorer';
import { useAppStore } from '@/lib/store';

/**
 * G4 certificate explorer: a cross-run read-only view over the CERS research
 * plane. The page reports readiness immediately (like the other static-shell
 * research routes) so the global layout loader never sticks waiting on a
 * per-run fan-out.
 */
export default function G4ResearchPage() {
  const setPageReady = useAppStore((s) => s.setPageReady);
  useEffect(() => {
    setPageReady(true);
  }, [setPageReady]);

  return (
    <div className="ln-page__inner" style={{ maxWidth: 1300, margin: '0 auto' }}>
      <G4Explorer />
    </div>
  );
}
