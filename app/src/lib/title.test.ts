import {describe, expect, it} from "vitest";

import {activeReplaces, titleFor} from "./title";

describe("window title", () => {
  it("is plain without config or active replaces", () => {
    expect(titleFor(null)).toBe("PRO-XY UI");
    expect(titleFor({})).toBe("PRO-XY UI");
    expect(titleFor({"pro-xy-url-replace": {replaces: [{name: "a", disabled: true}]}})).toBe("PRO-XY UI");
  });

  it("lists active URL replaces in order", () => {
    const config = {
      "pro-xy-url-replace": {
        replaces: [{name: "dev-api"}, {name: "off", disabled: true}, {name: "staging", disabled: false}],
      },
    };
    expect(titleFor(config)).toBe("PRO-XY UI (dev-api, staging)");
  });

  it("shows nothing when the whole plugin is switched off", () => {
    expect(activeReplaces({"pro-xy-url-replace": {disabled: true, replaces: [{name: "a"}]}})).toEqual([]);
  });

  it("falls back to the pattern for unnamed rules", () => {
    expect(activeReplaces({"pro-xy-url-replace": {replaces: [{pattern: "//old/"}, {}]}})).toEqual(["//old/", "unnamed"]);
  });
});
