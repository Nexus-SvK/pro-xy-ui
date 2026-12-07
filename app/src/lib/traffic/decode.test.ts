import {gzipSync} from "node:zlib";

import {describe, expect, it, vi} from "vitest";

import {decodeBody, stableStringify, type DecodeInput} from "./decode";

const enc = new TextEncoder();

function input(bytes: Uint8Array | string, extra: Partial<DecodeInput> = {}): DecodeInput {
  return {
    bytes: typeof bytes === "string" ? enc.encode(bytes) : bytes,
    mediaType: "text/plain",
    maxChars: 1024 * 1024,
    partial: false,
    ...extra,
  };
}

describe("decodeBody", () => {
  it("formats JSON with sorted keys, like the legacy app", async () => {
    const d = await decodeBody(input('{"b":1,"a":{"d":[3,{"z":0,"y":1}],"c":null}}', {mediaType: "application/json"}));
    expect(d.text).toBe(stableStringify({a: {c: null, d: [3, {y: 1, z: 0}]}, b: 1}));
    expect(d.text?.split("\n")[1]).toBe('  "a": {');
    expect(d.flags).toEqual(["[JSON formatted & sorted]"]);
  });

  it("also formats +json types and flags broken JSON", async () => {
    expect((await decodeBody(input('{"x":1}', {mediaType: "application/problem+json"}))).flags).toEqual(["[JSON formatted & sorted]"]);
    const broken = await decodeBody(input('{"x":', {mediaType: "application/json"}));
    expect(broken.text).toBe('{"x":');
    expect(broken.flags).toEqual(["[UNPARSABLE JSON]"]);
  });

  it("gunzips, then formats", async () => {
    const d = await decodeBody(input(gzipSync('{"b":2,"a":1}'), {mediaType: "application/json", encoding: "gzip"}));
    expect(d.flags).toEqual(["[GZIP decoded]", "[JSON formatted & sorted]"]);
    expect(JSON.parse(d.text!)).toEqual({a: 1, b: 2});
  });

  it("shows the start of a cut-off gzip stream and doesn't try to format it", async () => {
    const full = gzipSync(JSON.stringify(Array.from({length: 5000}, (_, i) => ({i, name: `item ${i}`}))));
    const d = await decodeBody(input(full.subarray(0, full.length / 2), {mediaType: "application/json", encoding: "gzip", partial: true}));
    expect(d.flags).toEqual(["[GZIP partly decoded]", "[JSON not formatted: body incomplete]"]);
    expect(d.text?.startsWith('[{"i":0,"name":"item 0"}')).toBe(true);
  });

  it("decodes the charset from content-type", async () => {
    const latin1 = new Uint8Array([0x63, 0x61, 0x66, 0xe9]); // "café" in ISO-8859-1
    expect((await decodeBody(input(latin1, {charset: "iso-8859-1"}))).text).toBe("café");
    expect((await decodeBody(input(latin1, {charset: "no-such-charset"}))).text).toBe("caf�");
  });

  it("reports binary bodies instead of showing them", async () => {
    const png = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0, 0, 1, 2]);
    expect(await decodeBody(input(png, {mediaType: "image/png"}))).toEqual({text: null, flags: ["[binary, 8 bytes]"], decodedBytes: 8});
    // Unlabelled, but has NUL bytes.
    expect((await decodeBody(input(png, {mediaType: ""}))).text).toBeNull();
    // A vendor JSON type is text.
    expect((await decodeBody(input("{}", {mediaType: "application/vnd.api+json"}))).text).toBe("{}");
  });

  it("leaves unsupported encodings undecoded", async () => {
    const d = await decodeBody(input(new Uint8Array([1, 2, 3]), {encoding: "br"}));
    expect(d.text).toBeNull();
    expect(d.flags).toEqual(["[br not decoded]", "[binary, 3 bytes]"]);
  });

  it("says so when the webview can't decompress", async () => {
    vi.stubGlobal("DecompressionStream", undefined);
    try {
      const d = await decodeBody(input(gzipSync("x"), {encoding: "gzip"}));
      expect(d.text).toBeNull();
      expect(d.flags[0]).toBe("[gzip not decoded: this system's WebKit can't decompress]");
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("cuts text at maxChars", async () => {
    const d = await decodeBody(input("x".repeat(5000), {maxChars: 1000}));
    expect(d.text).toHaveLength(1000);
    expect(d.flags).toEqual(["[text cut at 1,000 characters]"]);
  });
});
