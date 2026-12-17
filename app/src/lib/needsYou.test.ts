// "Go to what needs you" and next / previous (App.tsx): which place each key leads to. `bun test`.
import { expect, test } from "bun:test";
import type { AttentionItem, Subject } from "../types";
import { needsYouPlaces, stepPlace } from "./needsYou";

const item = (key: string, subject: Subject): AttentionItem => ({ key, kind: "question", subject, title: key, reason: "", severity: "blocking", created_at: "2026-12-11T00:00:00Z", seen_at: null, needs_you: true, from_chat: true, inbox_item_id: null, remedy: null });
const s1: Subject = { kind: "session", id: "s1" };
const p1: Subject = { kind: "project", id: "p1" };
const app: Subject = { kind: "app" };
// The feed's order; s1 has two items.
const feed = [item("a", s1), item("b", p1), item("c", s1), item("d", app)];

test("each place is listed once, in the order of its first item", () => {
  expect(needsYouPlaces(feed)).toEqual([s1, p1, app]);
});

test("top is the feed's first place, wherever the window is", () => {
  const places = needsYouPlaces(feed);
  expect(stepPlace(places, null, "top")).toEqual(s1);
  expect(stepPlace(places, app, "top")).toEqual(s1);
});

test("next and previous move one place at a time and wrap around", () => {
  const places = needsYouPlaces(feed);
  expect(stepPlace(places, s1, "next")).toEqual(p1);
  expect(stepPlace(places, p1, "next")).toEqual(app);
  expect(stepPlace(places, app, "next")).toEqual(s1);
  expect(stepPlace(places, s1, "previous")).toEqual(app);
  expect(stepPlace(places, p1, "previous")).toEqual(s1);
});

test("from a place with nothing for the user, next is the first and previous the last", () => {
  const places = needsYouPlaces(feed);
  const elsewhere: Subject = { kind: "automation", name: "nightly" };
  expect(stepPlace(places, elsewhere, "next")).toEqual(s1);
  expect(stepPlace(places, null, "previous")).toEqual(app);
});

test("nothing needing the user leads nowhere", () => {
  expect(stepPlace([], s1, "next")).toBeNull();
  expect(stepPlace([], null, "top")).toBeNull();
});
