import { expect, test } from "bun:test";
import { withoutTitle } from "./wikiPage";

test("a leading heading that repeats the page title is dropped; any other is kept", () => {
  expect(withoutTitle("# Overview\n\nThe repo.", "Overview")).toBe("The repo.");
  expect(withoutTitle("# Overview\n\nThe repo.", "Architecture")).toBe("# Overview\n\nThe repo.");
  expect(withoutTitle("Intro\n\n# Overview", "Overview")).toBe("Intro\n\n# Overview");
});
