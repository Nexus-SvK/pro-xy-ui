import {describe, expect, it} from "vitest";

import {DEFAULT_SETTINGS, parseSettings} from "./settings.svelte";

describe("parseSettings", () => {
  it("uses the defaults for missing or broken settings", () => {
    expect(parseSettings(null)).toEqual(DEFAULT_SETTINGS);
    expect(parseSettings("not json")).toEqual(DEFAULT_SETTINGS);
    expect(parseSettings("[1,2]").maxRows).toBe(1000);
  });

  it("keeps saved values from earlier versions and fills in the new ones", () => {
    // Settings saved by the Phase 2 app: no traffic settings yet.
    const s = parseSettings('{"proxyPath":"/opt/pro-xy","logLines":250}');
    expect(s.proxyPath).toBe("/opt/pro-xy");
    expect(s.logLines).toBe(250);
    expect(s.maxRows).toBe(1000);
    expect(s.columns.method).toBe(true);
  });

  it("merges column choices and drops invalid ones", () => {
    const s = parseSettings(
      JSON.stringify({columns: {size: true, method: "yes", bogus: true}, columnWidths: {path: 500, host: 5, status: "x"}, splitFraction: 3, rightView: "nope"}),
    );
    expect(s.columns.size).toBe(true);
    expect(s.columns.method).toBe(true);
    expect("bogus" in s.columns).toBe(false);
    expect(s.columnWidths.path).toBe(500);
    expect(s.columnWidths.host).toBe(DEFAULT_SETTINGS.columnWidths.host);
    expect(s.splitFraction).toBe(0.5);
    expect(s.rightView).toBe("inspector");
  });
});
