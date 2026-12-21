/**
 * Flags machines whose nod CLI is older than this app. The CLI does not update
 * itself, so a stale hook keeps old behaviour (e.g. false "waiting for you"
 * questions) long after the apps got the fix.
 */
import type { Item } from '@nod/protocol'

export interface OutdatedCli {
  host: string
  /** null: the CLI predates `session.cliVersion`. */
  version: string | null
}

/** Hosts that sent nothing for this long are ignored (old or retired machines). */
const RECENT_MS = 14 * 24 * 60 * 60 * 1000

const parts = (version: string): number[] =>
  version
    .replace(/^v/, '')
    .split(/[.-]/)
    .slice(0, 3)
    .map((n) => Number.parseInt(n, 10) || 0)

/** >0 if a is newer than b ("x.y.z"). */
export const compareVersions = (a: string, b: string): number => {
  const pa = parts(a)
  const pb = parts(b)
  for (let i = 0; i < 3; i++) {
    const diff = (pa[i] ?? 0) - (pb[i] ?? 0)
    if (diff !== 0) return diff
  }
  return 0
}

/** Hosts whose newest recent item came from a CLI older than `appVersion`. */
export const outdatedClis = (items: Item[], appVersion: string, now: number): OutdatedCli[] => {
  if (!/^\d+\.\d+\.\d+/.test(appVersion)) return []
  const newest = new Map<string, Item>()
  for (const item of items) {
    if (now - item.createdAt > RECENT_MS) continue
    const current = newest.get(item.session.host)
    if (!current || item.createdAt > current.createdAt) newest.set(item.session.host, item)
  }
  return [...newest.values()].flatMap((item) => {
    const version = item.session.cliVersion ?? null
    // "dev" runs from source and is as new as the checkout.
    if (version === 'dev' || (version && compareVersions(version, appVersion) >= 0)) return []
    return [{ host: item.session.host, version }]
  })
}
