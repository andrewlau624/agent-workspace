import { expect, test } from "bun:test";
import { prIntents, startIntent } from "./intent";

const pr = { unresolved_threads: null, review_decision: null, checks_failed: 0 };

test("a pull request with nothing unresolved has nothing to address", () => {
  expect(prIntents(pr)).toEqual([]);
  expect(prIntents({ ...pr, unresolved_threads: 0, review_decision: "approved" })).toEqual([]);
});

test("open threads or requested changes ask for the review to be addressed", () => {
  expect(prIntents({ ...pr, unresolved_threads: 2 })).toEqual(["address_review"]);
  expect(prIntents({ ...pr, review_decision: "CHANGES_REQUESTED" })).toEqual(["address_review"]);
});

test("a failed check asks for the checks to be fixed, after the review", () => {
  expect(prIntents({ ...pr, checks_failed: 1 })).toEqual(["fix_checks"]);
  expect(prIntents({ ...pr, unresolved_threads: 1, checks_failed: 3 })).toEqual(["address_review", "fix_checks"]);
});

test("Start reviews what the user was asked to review and explains everything else", () => {
  expect(startIntent("review")).toBe("review");
  expect(startIntent("author")).toBe("explain");
  expect(startIntent(null)).toBe("explain");
});
