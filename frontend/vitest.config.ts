import { defineConfig } from 'vitest/config';
import path from 'path';
import { availableParallelism } from 'node:os';

export default defineConfig({
  test: {
    environment: 'node',
    // verify.sh runs this suite next to the Rust tests. Twelve workers is the
    // best wall time on the 32-core reference machine; cap it on smaller hosts
    // so Vitest never oversubscribes the CPU.
    maxWorkers: Math.min(12, Math.max(1, availableParallelism())),
    // Use synchronous worker logging to avoid Vitest's pending-console RPC race.
    // https://github.com/vitest-dev/vitest/issues/11153
    disableConsoleIntercept: true,
    setupFiles: ['test/setup.ts'],
    include: ['__tests__/**/*.test.{ts,tsx}'],
    exclude: ['e2e/**', 'test-results/**'],
    coverage: {
      provider: 'v8',
      reporter: ['text', 'json-summary', 'html'],
      include: [
        'lib/store.ts',
        'lib/investigation.ts',
        'lib/investigation-route.ts',
        'components/ui/theme-toggle.tsx',
        'components/ui/user-profile.tsx',
        'lib/traceback.ts',
        'lib/severity-palette.ts',
        'lib/theme.ts',
      ],
      thresholds: {
        lines: 90,
        functions: 90,
        branches: 85,
        statements: 90,
      },
    },
  },
  resolve: {
    alias: {
      '@': path.resolve(__dirname, '.'),
    },
  },
});
