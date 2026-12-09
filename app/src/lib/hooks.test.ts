import { expect, test } from "bun:test";
import { loadOnce } from "./hooks";

test("a key loads once at a time; changes during a load make one more load, not one each", async () => {
  let started = 0;
  const gates: (() => void)[] = [];
  const load = () => {
    started++;
    return new Promise<void>((done) => gates.push(done));
  };
  loadOnce("k", load);
  loadOnce("k", load);
  loadOnce("k", load);
  loadOnce("k", load);
  expect(started).toBe(1);
  gates.shift()!();
  await new Promise((r) => setTimeout(r, 0));
  expect(started).toBe(2);
  gates.shift()!();
  await new Promise((r) => setTimeout(r, 0));
  expect(started).toBe(2);
  // Another key is independent.
  loadOnce("other", load);
  expect(started).toBe(3);
});
