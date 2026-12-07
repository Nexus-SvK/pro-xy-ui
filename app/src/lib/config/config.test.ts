import {readFileSync} from "node:fs";
import path from "node:path";
import {fileURLToPath} from "node:url";

import {describe, expect, it} from "vitest";

import type {Exchange} from "../traffic/store.svelte";
import {autoResponseFor, cannotSave, escapeRegExp, fileNameFor} from "./autoResponse";
import {AUTO_RESPONDER_LIST, DELAY_LIST, URL_REPLACE_LIST, fromForm, toForm} from "./forms";
import {
  AUTO_RESPONDER,
  DELAY,
  RECOMMENDED_PLUGINS,
  URL_REPLACE,
  addEmptySection,
  addItem,
  moveItem,
  pluginsMatch,
  readSection,
  regexError,
  removeItem,
  replaceItem,
  setItemDisabled,
  setSectionDisabled,
} from "./sections";

const here = path.dirname(fileURLToPath(import.meta.url));

const config = () => ({
  port: 8000,
  plugins: ["pro-xy-url-replace", "pro-xy-ws-api"],
  "pro-xy-url-replace": {disabled: false, replaces: [{name: "a", pattern: "x", replacement: "y"}, {name: "b", pattern: "p", replacement: "q", disabled: true}], replaceBackHeaders: ["location"]},
});

describe("config sections", () => {
  it("reads a section, its items and whether its plugin is loaded", () => {
    const view = readSection(config(), URL_REPLACE);
    expect(view).toMatchObject({missing: false, disabled: false, notLoaded: false});
    expect(view.items.map((i) => i.name)).toEqual(["a", "b"]);
    expect(readSection(config(), DELAY)).toEqual({missing: true, disabled: false, items: [], notLoaded: true});
    expect(readSection(null, DELAY).notLoaded).toBe(false);
  });

  it("edits return a new config and leave the input and other keys alone", () => {
    const before = config();
    const snapshot = structuredClone(before);
    const after = setItemDisabled(before, URL_REPLACE, 1, false);
    expect(before).toEqual(snapshot);
    expect((after["pro-xy-url-replace"] as {replaces: {disabled: boolean}[]}).replaces[1].disabled).toBe(false);
    expect((after["pro-xy-url-replace"] as {replaceBackHeaders: string[]}).replaceBackHeaders).toEqual(["location"]);
    expect(after.port).toBe(8000);
  });

  it("adds, replaces, moves and removes items, and switches sections", () => {
    let c = addItem(config(), URL_REPLACE, {name: "c", pattern: "z", replacement: ""});
    c = moveItem(c, URL_REPLACE, 2, -1);
    expect(readSection(c, URL_REPLACE).items.map((i) => i.name)).toEqual(["a", "c", "b"]);
    c = moveItem(c, URL_REPLACE, 0, -1); // already first: no change
    c = replaceItem(c, URL_REPLACE, 0, {name: "A", pattern: "x", replacement: "y"});
    c = removeItem(c, URL_REPLACE, 2);
    expect(readSection(c, URL_REPLACE).items.map((i) => i.name)).toEqual(["A", "c"]);
    expect(readSection(setSectionDisabled(c, URL_REPLACE, true), URL_REPLACE).disabled).toBe(true);
  });

  it("creates a missing section on the first edit", () => {
    const c = addEmptySection(config(), DELAY);
    expect(c["pro-xy-delay"]).toEqual({disabled: false, rules: []});
    const d = addItem(config(), AUTO_RESPONDER, {urlPattern: "x", target: "f"});
    expect(readSection(d, AUTO_RESPONDER).items).toHaveLength(1);
  });

  it("compares plugins with the recommended list, which matches the Rust default config", () => {
    expect(pluginsMatch({plugins: [...RECOMMENDED_PLUGINS]})).toBe(true);
    expect(pluginsMatch({plugins: [...RECOMMENDED_PLUGINS].reverse()})).toBe(false);
    expect(pluginsMatch(config())).toBe(false);
    const rust = readFileSync(path.join(here, "../../../core/src/config.rs"), "utf8");
    const block = /"plugins": \[([\s\S]*?)\]/.exec(rust)![1];
    const names = [...block.matchAll(/"([^"]+)"|WS_API_PLUGIN/g)].map((m) => m[1] ?? "pro-xy-ws-api");
    expect(names).toEqual(RECOMMENDED_PLUGINS);
  });

  it("explains invalid regular expressions", () => {
    expect(regexError("a(b")).toMatch(/Unterminated group|missing \)/i);
    expect(regexError("")).toBe("Required");
    expect(regexError("^a$")).toBeNull();
  });
});

describe("config forms", () => {
  it("round-trips an item and keeps keys the form doesn't edit", () => {
    const item = {urlPattern: "^x$", method: "get", status: 201, target: "f.json", headers: {a: "b"}, contentType: "text/plain", disabled: true};
    const values = toForm(item, AUTO_RESPONDER_LIST);
    expect(values.headers).toBe('{\n  "a": "b"\n}');
    const {item: back, errors} = fromForm(values, AUTO_RESPONDER_LIST, item);
    expect(errors).toEqual({});
    expect(back).toEqual({...item, method: "GET"});
  });

  it("reports required, invalid regex, number and JSON errors", () => {
    const {errors} = fromForm({urlPattern: "(", status: "abc", target: "", headers: "[1]"}, AUTO_RESPONDER_LIST, {});
    expect(Object.keys(errors).sort()).toEqual(["headers", "status", "target", "urlPattern"]);
    expect(fromForm({urlPattern: ".*", delay: "-5"}, DELAY_LIST, {}).errors.delay).toBeTruthy();
  });

  it("drops empty optional fields and keeps replacements exactly as typed", () => {
    const {item, errors} = fromForm({name: "", pattern: "//a/", replacement: " //b/ "}, URL_REPLACE_LIST, {name: "old"});
    expect(errors).toEqual({});
    expect(item).toEqual({pattern: "//a/", replacement: " //b/ ", disabled: false});
  });
});

function exchange(over: Partial<Exchange> = {}): Exchange {
  const body = {state: "done" as const, bytes: 13, cutByApp: false, cutByProxy: false, aborted: false, text: '{"ok": true}', flags: []};
  return {
    key: 1, id: 1, method: "GET", url: "https://api.example.com/v1/users/42?x=1", host: "api.example.com", path: "/v1/users/42?x=1",
    reqHeaders: {}, status: 200, contentType: "application/json",
    resHeaders: {"content-type": "application/json", "content-encoding": "gzip", "content-length": "40", "set-cookie": ["a=1", "b=2"], date: "x"},
    req: {...body, text: ""}, res: body, startedAt: 0, ...over,
  };
}

describe("save as auto response", () => {
  it("builds a rule that matches exactly this URL and method, with the content headers", () => {
    const {rule, fileName, body} = autoResponseFor(exchange(), new Date(2026, 11, 7, 14, 30, 5));
    expect(fileName).toBe("users_42_20261207_143005.json");
    expect(rule).toEqual({
      urlPattern: "^https://api\\.example\\.com/v1/users/42\\?x=1$",
      method: "GET",
      status: 200,
      headers: {"content-type": "application/json", "set-cookie": ["a=1", "b=2"]},
      target: fileName,
      disabled: false,
    });
    expect(new RegExp(rule.urlPattern).test("https://api.example.com/v1/users/42?x=1")).toBe(true);
    expect(new RegExp(rule.urlPattern).test("https://api.example.com/v1/users/42?x=12")).toBe(false);
    expect(body).toBe('{"ok": true}');
  });

  it("refuses bodies it doesn't have in full", () => {
    expect(cannotSave(exchange())).toBeNull();
    expect(cannotSave(exchange({res: {...exchange().res, text: null}}))).toMatch(/binary/);
    expect(cannotSave(exchange({res: {...exchange().res, cutByApp: true}}))).toMatch(/body limit/);
    expect(cannotSave(exchange({res: {...exchange().res, state: "decoding"}}))).toMatch(/finished/);
  });

  it("names files safely", () => {
    expect(fileNameFor("http://h/", "text/html", new Date(2026, 0, 2, 3, 4, 5))).toBe("root_20260102_030405.html");
    expect(fileNameFor("http://h/a b/c:d", "", new Date(2026, 0, 2, 3, 4, 5))).toBe("a_20b_c_d_20260102_030405.txt");
    expect(escapeRegExp("a.b*c")).toBe("a\\.b\\*c");
  });
});

import {changesBetween, diffConfigs, foldDiff, formatConfig, parseConfig} from "./raw";

describe("raw config", () => {
  it("parses objects and explains errors with a line and column", () => {
    expect(parseConfig('{"port": 8000}')).toEqual({ok: true, config: {port: 8000}});
    const bad = parseConfig('{\n  "port": 8000,\n}');
    expect(bad.ok).toBe(false);
    expect(!bad.ok && bad.error).toMatch(/Invalid JSON: .*line 3/);
    expect(parseConfig("[1]")).toEqual({ok: false, error: "The config must be a JSON object ({ … })."});
  });

  it("diffs configs line by line, ignoring formatting", () => {
    const lines = diffConfigs({port: 8000, a: [1, 2]}, JSON.parse('{"port":8001,"a":[1,2]}'));
    expect(lines.filter((l) => l.kind !== "same")).toEqual([
      {kind: "removed", text: '  "port": 8000,'},
      {kind: "added", text: '  "port": 8001,'},
    ]);
  });

  it("folds unchanged lines away from changes", () => {
    const before = Object.fromEntries(Array.from({length: 30}, (_, i) => [`k${i}`, i]));
    const folded = foldDiff(diffConfigs(before, {...before, k15: "x"}), 2);
    expect(folded.filter((l) => l.kind === "fold")).toHaveLength(2);
    expect(folded.filter((l) => l.kind !== "fold" && l.kind !== "same")).toHaveLength(2);
  });

  it("notices plugin and port changes", () => {
    const a = {port: 8000, plugins: ["x"]};
    expect(changesBetween(a, {...a})).toEqual({any: false, plugins: false, port: false});
    expect(changesBetween(a, {...a, plugins: ["x", "y"]})).toEqual({any: true, plugins: true, port: false});
    expect(changesBetween(a, {...a, port: 9000})).toMatchObject({port: true, plugins: false});
    expect(formatConfig({a: 1})).toBe('{\n  "a": 1\n}');
  });
});
