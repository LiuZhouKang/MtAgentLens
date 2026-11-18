'use client';

import dynamic from 'next/dynamic';
import { Suspense } from 'react';
// Flight Deck type system: self-hosted Space Grotesk (UI/display) and
// Unbounded (instrument labels). Fonts are already part of the dependency set.
import '@fontsource/space-grotesk/400.css';
import '@fontsource/space-grotesk/500.css';
import '@fontsource/space-grotesk/600.css';
import '@fontsource/unbounded/500.css';

const SessionsPageClient = dynamic(() => import('@/components/sessions/sessions-page-client'), {
  ssr: false,
});

export default function SessionsPage() {
  return (
    <Suspense
      fallback={
        <div
          className="linear-root ln-page"
          style={{ display: 'grid', placeItems: 'center', height: '100%', minHeight: 240 }}
          role="status"
          aria-live="polite"
        >
          <span
            style={{
              fontFamily: 'var(--ln-mono, monospace)',
              fontSize: 10,
              letterSpacing: '0.14em',
              color: 'var(--ln-text-muted, #5c5c5f)',
            }}
          >
            LOADING SESSIONS…
          </span>
        </div>
      }
    >
      <SessionsPageClient />
    </Suspense>
  );
}
