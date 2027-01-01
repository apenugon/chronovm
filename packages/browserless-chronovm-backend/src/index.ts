/**
 * browserless-chronovm-backend — Adapter #62.
 *
 * Zero-dependency strict TypeScript microVM browser-session backend adapter
 * for browserless/browserless (and CDP/Playwright/Puppeteer workflows) backed
 * by ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.
 *
 * Each browser session is a hardware-isolated `desktop-agent` microVM running
 * headless Chromium under Xvfb. Warm logged-in states are snapshotted as
 * checkpoints and forked via Merkle CoW (~30ms) for parallel browser swarms;
 * idle sessions hibernate at $0/hr and wake in ~80ms.
 */

export {
  ChronoVMClient,
  ChronoVMError,
  shellQuote,
  utf8ToBase64,
  base64ToUtf8
} from './client.js';
export type {
  ChronoVMClientOptions,
  ExecResult,
  CreateVmResult,
  ExecOptions
} from './client.js';

export {
  ChronoVMBrowserPool,
  createBrowserlessLifecycleHooks
} from './pool.js';
export type {
  ChronoVMBrowserPoolOptions,
  SessionState,
  AcquireSessionOptions,
  NavigateAndEvalOptions,
  NavigateAndEvalResult,
  ScreenshotOptions,
  ScreenshotResult,
  ChronoVMBrowserSession,
  BrowserlessLifecycleHooks,
  BrowserlessHookAdapter
} from './pool.js';