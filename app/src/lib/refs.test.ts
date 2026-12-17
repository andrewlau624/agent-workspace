import { expect, test } from "bun:test";
import { isLinearIdentifier, parseRef, type Ref, refLabel, refsIn, refUrl } from "./refs";

const pr = (repo: string, number: number): Ref => ({ kind: "github_pr", repo, number });
const web = (url: string): Ref => ({ kind: "web", url });

// The same table as crates/core/src/refs.rs: the two parsers agree.
test("urls parse to what they point at", () => {
  const cases: [string, Ref | null][] = [
    ["https://github.com/acme/web/pull/7", pr("acme/web", 7)],
    ["  http://github.com/acme/web/pull/7/files?w=1#diff  ", pr("acme/web", 7)],
    ["https://github.com/acme/web/pull/7#issuecomment-1", pr("acme/web", 7)],
    ["https://github.com/acme/web/issues/12", { kind: "github_issue", repo: "acme/web", number: 12 }],
    ["https://linear.app/acme/issue/eng-12/fix-login?x=1", { kind: "linear", workspace: "acme", identifier: "ENG-12" }],
    ["https://github.com/acme/web/releases/tag/v1", web("https://github.com/acme/web/releases/tag/v1")],
    ["https://github.com/acme/web/pull/new", web("https://github.com/acme/web/pull/new")],
    ["https://github.com//web/pull/7", web("https://github.com//web/pull/7")],
    ["https://linear.app/acme/project/eng-12", web("https://linear.app/acme/project/eng-12")],
    ["https://linear.app/acme/issue/UTF8", web("https://linear.app/acme/issue/UTF8")],
    ["https://example.com/issue/ENG-1", web("https://example.com/issue/ENG-1")],
    ["https://example.com/o/r/pull/3", web("https://example.com/o/r/pull/3")],
    ["https://docs.example.com", web("https://docs.example.com")],
    ["github.com/acme/web/pull/7", null],
    ["ENG-12", null],
    ["https://", null],
    ["", null],
  ];
  for (const [url, want] of cases) expect([url, parseRef(url)]).toEqual([url, want]);
});

test("the canonical url drops slugs, queries and fragments", () => {
  const cases: [string, string][] = [
    ["http://github.com/acme/web/pull/7/files?w=1", "https://github.com/acme/web/pull/7"],
    ["https://github.com/acme/web/issues/12#top", "https://github.com/acme/web/issues/12"],
    ["https://linear.app/acme/issue/eng-12/fix-login", "https://linear.app/acme/issue/ENG-12"],
    [" https://docs.example.com/a?b ", "https://docs.example.com/a?b"],
  ];
  for (const [url, want] of cases) expect(refUrl(parseRef(url)!)).toBe(want);
});

test("linear identifiers are a team key and a number", () => {
  for (const good of ["ENG-1", "AB-1234567", "A2-9"]) expect(isLinearIdentifier(good)).toBe(true);
  for (const bad of ["eng-1", "E-1", "ENG-", "ENG-12345678", "ENG1", "2E-1", "ABCDEFGHIJK-1"]) expect(isLinearIdentifier(bad)).toBe(false);
});

test("urls are found in text without the punctuation after them", () => {
  expect(refsIn("Opened https://github.com/acme/web/pull/7.\nSee (https://linear.app/acme/issue/ENG-3).")).toEqual([pr("acme/web", 7), { kind: "linear", workspace: "acme", identifier: "ENG-3" }]);
  expect(refsIn("no links here")).toEqual([]);
});

test("a link reads as its short name", () => {
  expect(refLabel(pr("acme/web", 7))).toBe("acme/web#7");
  expect(refLabel({ kind: "github_issue", repo: "acme/web", number: 12 })).toBe("acme/web#12");
  expect(refLabel({ kind: "linear", workspace: "acme", identifier: "ENG-12" })).toBe("ENG-12");
  expect(refLabel(web("https://www.notion.so/team/Plan-1?v=2#top"))).toBe("notion.so/team/Plan-1");
  expect(refLabel(web("https://example.com/"))).toBe("example.com");
});
