import { expect, test } from "bun:test";
import { overCap, singleFlight } from "./limits.ts";

test("callers that ask while a probe runs share it; the next one after it starts anew", async () => {
  const flights = singleFlight();
  let started = 0;
  let finish: (value: string) => void = () => {};
  const probe = () => (started++, new Promise<string>((resolve) => (finish = resolve)));
  const waiting = [flights.run("models", probe), flights.run("models", probe), flights.run("models", probe)];
  const other = flights.run("commands\n/work", async () => "other");
  expect([started, flights.size()]).toEqual([1, 2]);
  finish("answer");
  expect(await Promise.all(waiting)).toEqual(["answer", "answer", "answer"]);
  expect(await other).toBe("other");
  expect(flights.size()).toBe(0);
  void flights.run("models", probe);
  expect(started).toBe(2);
});

test("a failed probe is not remembered", async () => {
  const flights = singleFlight();
  await expect(flights.run("models", async () => Promise.reject(new Error("no answer")))).rejects.toThrow("no answer");
  expect(await flights.run("models", async () => "ok")).toBe("ok");
});

const s = (sessionId: string, idle: boolean, idleSince: number) => ({ sessionId, idle, idleSince });

test("under or at the cap nothing is hibernated", () => {
  expect(overCap([s("a", true, 1), s("b", true, 2)], 2)).toEqual([]);
  expect(overCap([s("a", true, 1)], 4)).toEqual([]);
});

test("the sessions idle longest go first, only as many as are over", () => {
  expect(overCap([s("new", true, 30), s("old", true, 10), s("mid", true, 20), s("busy", false, 0)], 2)).toEqual(["old", "mid"]);
});

test("busy sessions are never hibernated, even over the cap", () => {
  expect(overCap([s("a", false, 1), s("b", false, 2), s("c", true, 3)], 1)).toEqual(["c"]);
  expect(overCap([s("a", false, 1), s("b", false, 2)], 1)).toEqual([]);
});

test("0 means no cap", () => {
  expect(overCap([s("a", true, 1), s("b", true, 2)], 0)).toEqual([]);
});
