import {describe, expect, it} from "vitest";

import {findMatches, splitBlocks} from "./find";

describe("find", () => {
  it("finds matches case-insensitively across blocks", () => {
    const {matches, more} = findMatches(["Content-Type: JSON", "", "a json body: json"], "json");
    expect(more).toBe(false);
    expect(matches).toEqual([
      {block: 0, start: 14, end: 18},
      {block: 2, start: 2, end: 6},
      {block: 2, start: 13, end: 17},
    ]);
  });

  it("stops at the limit and says there are more", () => {
    const {matches, more} = findMatches(["aaaa"], "a", 3);
    expect(matches).toHaveLength(3);
    expect(more).toBe(true);
  });

  it("splits blocks into plain and highlighted pieces", () => {
    const blocks = ["abcabc", "none", ""];
    const {matches} = findMatches(blocks, "b");
    expect(splitBlocks(blocks, matches)).toEqual([
      [{text: "a", match: -1}, {text: "b", match: 0}, {text: "ca", match: -1}, {text: "b", match: 1}, {text: "c", match: -1}],
      [{text: "none", match: -1}],
      [{text: "", match: -1}],
    ]);
  });

  it("an empty term finds nothing", () => {
    expect(findMatches(["abc"], "").matches).toEqual([]);
  });
});
