import { afterAll, afterEach, beforeAll } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { cleanup, configure } from '@testing-library/react';
import initSqlJs from 'sql.js';
import { ScrollTrigger } from 'gsap/ScrollTrigger';
import { server } from '@/mocks/server';

// Provide the SQLite engine for db-import tests. The app loads it in the
// browser via <script src="/sql-wasm.js"> (a public asset, see lib/db-import.ts);
// vitest runs in Node where there is no script tag, so the real module is
// injected here. This file only ever runs under vitest — never part of the
// Next.js browser bundle — so the CJS glue's Node-only requires are safe.
(globalThis as unknown as { initSqlJs?: typeof initSqlJs }).initSqlJs = initSqlJs;

// verify.sh runs this suite beside cargo clippy and the Rust tests. The default
// 1s async deadline is enough on an idle machine but can expire while the CPU is
// compiling; a passing wait resolves immediately, so this only widens the
// deadline for genuinely slow reactions.
configure({ asyncUtilTimeout: 5000 });

// Mock ResizeObserver for ReactFlow (@xyflow/react)
globalThis.ResizeObserver = class ResizeObserver {
  observe() {}
  unobserve() {}
  disconnect() {}
};

// jsdom lacks matchMedia — gsap's ScrollTrigger reads it at module load, so this
// must be in place before any test file imports a component that registers gsap.
globalThis.matchMedia =
  globalThis.matchMedia ??
  function matchMedia() {
    return {
      matches: false,
      media: '',
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    };
  };

globalThis.IntersectionObserver =
  globalThis.IntersectionObserver ??
  class IntersectionObserver {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
    root = null;
    rootMargin = '';
    thresholds = [];
  };

beforeAll(() => {
  server.listen({ onUnhandledRequest: 'bypass' });
});

afterEach(() => {
  cleanup();
  server.resetHandlers();
});

afterAll(() => {
  server.close();
  // ScrollTrigger starts a 250 ms interval and document listeners on first
  // use. jsdom teardown removes requestAnimationFrame, so an interval that
  // outlives the test file throws on its next tick and Vitest fails the run
  // even though every assertion passed. The plugin is only imported by jsdom
  // component tests, hence the guard for environments where it never ran.
  try {
    ScrollTrigger.disable(false, true);
  } catch {
    // ScrollTrigger was never initialized in this environment.
  }
});
