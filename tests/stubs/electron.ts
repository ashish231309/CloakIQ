// Stand-in for the "electron" module when main-process code is bundled for the
// unit tests (see scripts/run-tests.mjs). Only what electron/stealth.ts touches
// is provided; tests mutate `app` directly to simulate packaged vs. dev builds.
export const app = {
  isPackaged: true,
};

// stealth.ts imports BrowserWindow for its type only; esbuild drops the import.
export type BrowserWindow = unknown;
