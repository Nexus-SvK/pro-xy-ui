// The update notice (#14): compares this version with the latest GitHub release.
// The legacy app asked the npm registry; the app is no longer published there.

export const RELEASES_API = "https://api.github.com/repos/Nexus-SvK/pro-xy-ui/releases/latest";
export const CHECK_EVERY_MS = 24 * 60 * 60 * 1000;

/** Compares "1.2.3" style versions (a leading "v" and pre-release tags are ignored). */
export function newerThan(a: string, b: string): boolean {
  const parts = (v: string) => v.replace(/^v/i, "").split(/[-+]/)[0].split(".").map((n) => parseInt(n, 10) || 0);
  const [x, y] = [parts(a), parts(b)];
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const d = (x[i] ?? 0) - (y[i] ?? 0);
    if (d) return d > 0;
  }
  return false;
}

export interface Release {
  version: string;
  url: string;
}

/** The latest release if it is newer than `current`; null if not, or if there are no releases yet. */
export async function checkForUpdate(current: string, fetcher: typeof fetch = fetch): Promise<Release | null> {
  const res = await fetcher(RELEASES_API, {headers: {accept: "application/vnd.github+json"}});
  if (res.status === 404) {
    return null; // no releases published yet
  }
  if (!res.ok) {
    throw new Error(`GitHub answered ${res.status}`);
  }
  const data = (await res.json()) as {tag_name?: string; html_url?: string; draft?: boolean; prerelease?: boolean};
  if (!data.tag_name || data.draft || data.prerelease || !newerThan(data.tag_name, current)) {
    return null;
  }
  return {version: data.tag_name.replace(/^v/i, ""), url: data.html_url ?? "https://github.com/Nexus-SvK/pro-xy-ui/releases"};
}
