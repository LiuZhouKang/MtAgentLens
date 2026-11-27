'use client';

import { useEffect } from 'react';
import { useAppStore } from '@/lib/store';
import { FuxiBenchAtlas } from '@/components/research/fuxibench-atlas';

export default function FuxiBenchResearchPage() {
  const setPageReady = useAppStore((state) => state.setPageReady);
  useEffect(() => setPageReady(true), [setPageReady]);

  return (
    <main
      style={{
        minHeight: '100vh',
        padding: '40px 20px',
        background:
          'radial-gradient(circle at 50% 12%, rgba(96,165,250,.08), transparent 28%), linear-gradient(180deg,#02040b 0%,#06101c 100%)',
        color: '#e8e8ed',
      }}
    >
      <div style={{ width: 'min(1180px,100%)', margin: '0 auto' }}>
        <FuxiBenchAtlas />
      </div>
    </main>
  );
}
