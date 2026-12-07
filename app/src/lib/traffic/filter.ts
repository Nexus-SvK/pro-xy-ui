// The request list's filters: URL regular expression and "replaced only".

import type {Exchange} from "./store.svelte";

export interface Filter {
  pattern: RegExp | null;
  /** Why the pattern is invalid; the list then shows everything. */
  error: string | null;
  replacedOnly: boolean;
}

export function compileFilter(pattern: string, replacedOnly: boolean): Filter {
  if (!pattern.trim()) {
    return {pattern: null, error: null, replacedOnly};
  }
  try {
    return {pattern: new RegExp(pattern), error: null, replacedOnly};
  } catch (e) {
    return {pattern: null, error: e instanceof Error ? e.message : String(e), replacedOnly};
  }
}

export function isReplaced(ex: Exchange): boolean {
  return !!ex.origUrl;
}

/** Matches the request URL, and the original URL of a replaced request. */
export function matches(ex: Exchange, filter: Filter): boolean {
  if (filter.replacedOnly && !isReplaced(ex)) {
    return false;
  }
  if (!filter.pattern) {
    return true;
  }
  return filter.pattern.test(ex.url) || (!!ex.origUrl && filter.pattern.test(ex.origUrl));
}

export function applyFilter(rows: Exchange[], filter: Filter): Exchange[] {
  return !filter.pattern && !filter.replacedOnly ? rows : rows.filter((ex) => matches(ex, filter));
}
