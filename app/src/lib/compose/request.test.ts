import {describe, expect, it} from "vitest";

import type {Exchange} from "../traffic/store.svelte";
import {SAMPLE_REQUEST, cannotReplay, composerText, parseRequest, replayRequest} from "./request";

describe("parseRequest", () => {
  it("reads the method, URL, headers in order and the body", () => {
    expect(parseRequest("post http://a.test/x?y=1\nContent-Type: text/plain\nX-A: 1\nX-A: 2\nX-Empty:\n\nline 1\n\nline 3")).toEqual({
      ok: true,
      request: {
        method: "POST",
        url: "http://a.test/x?y=1",
        headers: [["Content-Type", "text/plain"], ["X-A", "1"], ["X-A", "2"], ["X-Empty", ""]],
        body: "line 1\n\nline 3",
      },
    });
    expect(parseRequest(SAMPLE_REQUEST).ok).toBe(true);
    expect(parseRequest("GET http://a.test/\r\nAccept: */*").ok).toBe(true);
  });

  it("says what is wrong and on which line", () => {
    expect(parseRequest("")).toMatchObject({ok: false, line: 1});
    expect(parseRequest("G(T http://a.test/")).toMatchObject({ok: false, line: 1, error: '"G(T" is not a valid method'});
    expect(parseRequest("GET /relative")).toMatchObject({ok: false, error: '"/relative" is not an absolute URL'});
    expect(parseRequest("GET https://a.test/")).toMatchObject({ok: false, error: expect.stringContaining("tunnel HTTPS")});
    expect(parseRequest("GET http://a.test/\nAccept */*")).toMatchObject({ok: false, line: 2});
  });
});

function exchange(over: Partial<Exchange> = {}): Exchange {
  const done = {state: "done" as const, bytes: 7, cutByApp: false, cutByProxy: false, aborted: false, text: '{"a":1}', flags: []};
  return {
    key: 1, id: 1, method: "PUT", url: "http://dev.test/api/1", origUrl: "http://localhost:3000/api/1",
    host: "dev.test", path: "/api/1",
    reqHeaders: {host: "dev.test", "content-type": "application/json", cookie: ["a=1", "b=2"], "content-length": "7", connection: "keep-alive", "x-pro-xy-url-replace": "http://localhost:3000/api/1"},
    contentType: "", req: done, res: done, startedAt: 0, ...over,
  };
}

describe("captured requests", () => {
  it("turn into composer text with the original URL, without pro-xy's or the connection's headers", () => {
    expect(composerText(exchange())).toBe('PUT http://localhost:3000/api/1\ncontent-type: application/json\ncookie: a=1\ncookie: b=2\n\n{"a":1}');
  });

  it("replay as the browser sent them", () => {
    expect(replayRequest(exchange())).toEqual({
      method: "PUT",
      url: "http://localhost:3000/api/1",
      headers: [["content-type", "application/json"], ["cookie", "a=1"], ["cookie", "b=2"]],
      body: '{"a":1}',
    });
  });

  it("can't replay what the app doesn't have in full", () => {
    expect(cannotReplay(exchange())).toBeNull();
    expect(cannotReplay(exchange({origUrl: undefined, url: "https://a.test/"}))).toMatch(/http:\/\//);
    expect(cannotReplay(exchange({req: {...exchange().req, text: null}}))).toMatch(/binary/);
    expect(cannotReplay(exchange({req: {...exchange().req, cutByApp: true}}))).toMatch(/body limit/);
  });
});
