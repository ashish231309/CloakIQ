// Stand-in for the "electron" module when main-process code is bundled for the
// unit tests (see scripts/run-tests.mjs). Only what electron/stealth.ts touches
// is provided; tests mutate `app` directly to simulate packaged vs. dev builds.
export const app = {
  isPackaged: true,
};

// The pointer position. mouseCapture.ts asks for it every time it reports where
// the pointer is; its test moves the pointer by replacing this function.
export const screen = {
  getCursorScreenPoint: (): { x: number; y: number } => ({ x: 0, y: 0 }),
};

// stealth.ts and mouseCapture.ts import BrowserWindow for its type only;
// esbuild drops the import.
export type BrowserWindow = unknown;
