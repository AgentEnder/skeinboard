import { defineConfig } from 'vitest/config';

export default defineConfig({
  test: {
    // The first render loads the syntax highlighter, which is slow on a busy machine.
    testTimeout: 30_000,
    include: ['server/**/*.test.ts', 'pages/**/*.test.ts'],
  },
});
