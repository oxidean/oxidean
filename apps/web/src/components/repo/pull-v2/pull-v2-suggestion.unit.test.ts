import { describe, expect, it } from "vitest";
import {
  commentBodySegments,
  suggestionAppliable,
  suggestionAddedLines,
  suggestionBlockCount,
  suggestionRemovedLines,
} from "./pull-v2-suggestion";

const base = {
  id: "c1",
  pull_id: "p1",
  author_id: "u1",
  author_username: "ada",
  body: "",
  commit_sha: "head-sha",
  path: "src/main.rs",
  side: "RIGHT",
  line: 2,
  pending: false,
  resolved: false,
  outdated: false,
  created_at: "2026-03-04T10:00:00Z",
  updated_at: "2026-03-04T10:00:00Z",
};

describe("commentBodySegments", () => {
  it("splits markdown around a single suggestion fence", () => {
    const segs = commentBodySegments("please fix\n```suggestion\nlet x = 1;\n```\nthanks");
    expect(segs).toEqual([
      { kind: "md", text: "please fix" },
      { kind: "suggestion", text: "let x = 1;", index: 0 },
      { kind: "md", text: "thanks" },
    ]);
  });

  it("indexes multiple fences in order and accepts tildes", () => {
    const body =
      "a\n```suggestion\none\n```\nb\n~~~suggestion\ntwo\n~~~\n```rust\nnot a suggestion\n```\n";
    const segs = commentBodySegments(body);
    const sugs = segs.filter((s) => s.kind === "suggestion");
    expect(sugs).toEqual([
      { kind: "suggestion", text: "one", index: 0 },
      { kind: "suggestion", text: "two", index: 1 },
    ]);
    // The plain rust fence stays inside the trailing markdown segment.
    const md = segs.filter((s) => s.kind === "md").map((s) => (s as { text: string }).text);
    expect(md.join("\n")).toContain("```rust\nnot a suggestion\n```");
  });

  it("ignores a suggestion opener nested inside another fence", () => {
    const segs = commentBodySegments("```markdown\n```suggestion\nfake\n```\n```\n");
    expect(segs.every((s) => s.kind === "md")).toBe(true);
    expect(suggestionBlockCount("```markdown\n```suggestion\nfake\n```\n```\n")).toBe(0);
  });

  it("strips the opener's indentation from content lines", () => {
    const segs = commentBodySegments("   ```suggestion\n   foo\n    bar\n   ```");
    expect(segs).toEqual([{ kind: "suggestion", text: "foo\n bar", index: 0 }]);
  });

  it("preserves trailing blank replacement lines while keeping an empty block as delete", () => {
    expect(commentBodySegments("```suggestion\n\n```")).toEqual([
      { kind: "suggestion", text: "\n", index: 0 },
    ]);
    expect(commentBodySegments("```suggestion\nfirst\n\n```")).toEqual([
      { kind: "suggestion", text: "first\n\n", index: 0 },
    ]);
    expect(commentBodySegments("```suggestion\n```")).toEqual([
      { kind: "suggestion", text: "", index: 0 },
    ]);
  });

  it("does not treat a fence indented over three spaces as a closer", () => {
    expect(commentBodySegments("```suggestion\nx\n    ```")).toEqual([
      { kind: "suggestion", text: "x\n    ```", index: 0 },
    ]);
  });

  it("keeps CRLF fence parsing and indices aligned with the server", () => {
    expect(commentBodySegments("```suggestion\r\nx\r\n```\r\n```suggestion\r\ny\r\n```")).toEqual([
      { kind: "suggestion", text: "x", index: 0 },
      { kind: "suggestion", text: "y", index: 1 },
    ]);
  });

  it("matches Rust by not treating a lone carriage return as a line break", () => {
    expect(commentBodySegments("```suggestion\rx\r```").some((s) => s.kind === "suggestion")).toBe(
      false,
    );
  });

  it("ignores backticks in backtick fence info strings", () => {
    expect(commentBodySegments("```lang`\n```suggestion\nreplacement\n```\n")).toEqual([
      { kind: "md", text: "```lang`" },
      { kind: "suggestion", text: "replacement", index: 0 },
    ]);
  });

  it("does not recognize a tab-indented suggestion opener", () => {
    expect(
      commentBodySegments("\t```suggestion\nx\n```").some(
        (segment) => segment.kind === "suggestion",
      ),
    ).toBe(false);
  });

  it("allows trailing spaces on a closing fence", () => {
    expect(commentBodySegments("```suggestion\nx\n```   ")).toEqual([
      { kind: "suggestion", text: "x", index: 0 },
    ]);
  });

  it("does not treat a tab-indented fence as a closer", () => {
    expect(commentBodySegments("```suggestion\nx\n\t``` ")).toEqual([
      { kind: "suggestion", text: "x\n\t``` ", index: 0 },
    ]);
  });

  it("treats EOF as the closer and keeps an empty body as a delete", () => {
    expect(commentBodySegments("```suggestion\nx\ny")).toEqual([
      { kind: "suggestion", text: "x\ny", index: 0 },
    ]);
    expect(commentBodySegments("note\n```suggestion\nx")).toEqual([
      { kind: "md", text: "note" },
      { kind: "suggestion", text: "x", index: 0 },
    ]);
    expect(commentBodySegments("note\n```suggestion\n```")).toEqual([
      { kind: "md", text: "note" },
      { kind: "suggestion", text: "", index: 0 },
    ]);
  });

  it("preserves every markdown line before an unclosed suggestion at EOF", () => {
    expect(
      commentBodySegments("first paragraph\nsecond paragraph\n```suggestion\nreplacement"),
    ).toEqual([
      { kind: "md", text: "first paragraph\nsecond paragraph" },
      { kind: "suggestion", text: "replacement", index: 0 },
    ]);
  });
});

describe("suggestionAddedLines", () => {
  it("does not count a trailing newline as another added row", () => {
    expect(suggestionAddedLines("first\n\n")).toEqual(["first", ""]);
    expect(suggestionAddedLines("\n")).toEqual([""]);
    expect(suggestionAddedLines("")).toEqual([]);
  });
});

describe("suggestionRemovedLines", () => {
  it("uses anchored content when a scoped diff displays another revision", () => {
    expect(
      suggestionRemovedLines({
        side: "RIGHT",
        line: 2,
        startLine: null,
        commentSha: "current-head",
        displayedHeadSha: "scoped-head",
        displayedLines: new Map([[2, "different scoped line"]]),
        anchoredContent: "first line\ncomment anchor\nthird line\n",
      }),
    ).toEqual(["comment anchor"]);
  });

  it("uses displayed rows when their head matches the comment anchor", () => {
    expect(
      suggestionRemovedLines({
        side: "RIGHT",
        line: 2,
        startLine: null,
        commentSha: "matching-head",
        displayedHeadSha: "matching-head",
        displayedLines: new Map([[2, "displayed anchor"]]),
        anchoredContent: "first line\nother line\n",
      }),
    ).toEqual(["displayed anchor"]);
  });
});

describe("suggestionAppliable", () => {
  const withBody = (over: Record<string, unknown>) => ({
    ...base,
    body: "```suggestion\nnew()\n```",
    ...over,
  });

  it("accepts a submitted RIGHT-side line comment with a fence", () => {
    expect(suggestionAppliable(withBody({}), "head-sha")).toBe(true);
    // Range anchors apply too.
    expect(suggestionAppliable(withBody({ start_line: 1 }), "head-sha")).toBe(true);
  });

  it("rejects pending, outdated, unanchored, and LEFT-side comments", () => {
    expect(suggestionAppliable(withBody({ pending: true }), "head-sha")).toBe(false);
    expect(suggestionAppliable(withBody({ outdated: true }), "head-sha")).toBe(false);
    expect(suggestionAppliable(withBody({ line: null }), "head-sha")).toBe(false);
    expect(suggestionAppliable(withBody({ path: null }), "head-sha")).toBe(false);
    expect(suggestionAppliable(withBody({ side: "LEFT" }), "head-sha")).toBe(false);
    expect(suggestionAppliable(withBody({ side: null }), "head-sha")).toBe(false);
    expect(suggestionAppliable({ ...base, body: "plain note" }, "head-sha")).toBe(false);
  });

  it("rejects a suggestion anchored to a commit other than the current pull head", () => {
    expect(suggestionAppliable(withBody({ commit_sha: "old-head" }), "head-sha")).toBe(false);
    expect(suggestionAppliable(withBody({}), null)).toBe(false);
  });
});
