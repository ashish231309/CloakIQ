// Remembers providers whose last failure will still be a failure ten minutes
// from now — a bad key (401/403), a model that does not exist (404) or one
// that has retired (410) — so the
// next answers do not pay the same doomed request before reaching a provider
// that works.
//
// Quota (429) and server (5xx) errors are deliberately NOT remembered: they
// are temporary, and skipping a provider for ten minutes because it was busy
// for one second would be worse than retrying it.
//
// Nothing here is persisted. The map lives for the app session and is keyed by
// a fingerprint of the key and model that failed, so changing either one in
// Settings makes the provider eligible again immediately.

import type { ProviderName } from "./types";

const UNHEALTHY_MS = 10 * 60 * 1000;

interface Entry {
  until: number;
  fingerprint: string;
}

const unhealthy = new Map<ProviderName, Entry>();

/** Identity of the key + model a failure belongs to. */
export function failureFingerprint(apiKey: string, model: string): string {
  return `${apiKey.trim()}\u0000${model}`;
}

/** Records that `name` failed with a status that will not fix itself. */
export function markUnhealthy(name: ProviderName, fingerprint: string, now = Date.now()): void {
  unhealthy.set(name, { until: now + UNHEALTHY_MS, fingerprint });
}

/** True while `name` should be tried last (or not at all) for this key + model. */
export function isUnhealthy(name: ProviderName, fingerprint: string, now = Date.now()): boolean {
  const entry = unhealthy.get(name);
  if (!entry) return false;
  if (entry.fingerprint !== fingerprint) {
    // The user changed the key or the model — the old failure says nothing
    // about the new pair.
    unhealthy.delete(name);
    return false;
  }
  if (now >= entry.until) {
    unhealthy.delete(name);
    return false;
  }
  return true;
}

/** Forgets one provider, or all of them (tests; a new session). */
export function clearUnhealthy(name?: ProviderName): void {
  if (name) unhealthy.delete(name);
  else unhealthy.clear();
}

/** 401/403 (bad key, no access), 404 (model gone) and 410 (model retired —
 * NVIDIA's end-of-life answer) are the sticky ones. */
export function isStickyStatus(status: number | undefined): boolean {
  return status === 401 || status === 403 || status === 404 || status === 410;
}

export const UNHEALTHY_WINDOW_MS = UNHEALTHY_MS;
