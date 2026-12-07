// Text versions of an exchange for the copy menu, in the legacy app's format.

import {bodyText, headersText, statusLine} from "./http";
import type {Exchange} from "./store.svelte";

export function requestHead(ex: Exchange): string {
  return `${ex.method} ${ex.url}\n${headersText(ex.reqHeaders)}`;
}

export function responseHead(ex: Exchange): string {
  return ex.status ? `${statusLine(ex.status)}\n${headersText(ex.resHeaders)}` : "";
}

/** Request and response, as the legacy "Copy request & response". */
export function exchangeText(ex: Exchange): string {
  return `${requestHead(ex)}\n\n${bodyText(ex.req)}\n\n${responseHead(ex)}\n\n${bodyText(ex.res)}`;
}
