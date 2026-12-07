import {describe, expect, it} from "vitest";

import {checkForUpdate, newerThan} from "./update";

const answer = (status: number, body: unknown = {}) =>
  (async () => new Response(JSON.stringify(body), {status})) as unknown as typeof fetch;

describe("update check", () => {
  it("compares versions", () => {
    expect(newerThan("v0.2.0", "0.1.9")).toBe(true);
    expect(newerThan("0.10.0", "0.9.0")).toBe(true);
    expect(newerThan("1.0.0", "1.0.0")).toBe(false);
    expect(newerThan("1.0", "1.0.1")).toBe(false);
    expect(newerThan("1.0.1-beta", "1.0.0")).toBe(true);
  });

  it("reports a newer release and ignores the rest", async () => {
    expect(await checkForUpdate("0.1.0", answer(200, {tag_name: "v0.2.0", html_url: "https://x/r"}))).toEqual({version: "0.2.0", url: "https://x/r"});
    expect(await checkForUpdate("0.2.0", answer(200, {tag_name: "v0.2.0"}))).toBeNull();
    expect(await checkForUpdate("0.1.0", answer(200, {tag_name: "v0.2.0", prerelease: true}))).toBeNull();
    expect(await checkForUpdate("0.1.0", answer(404))).toBeNull();
    await expect(checkForUpdate("0.1.0", answer(500))).rejects.toThrow("500");
  });
});
