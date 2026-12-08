import { expect, test } from "bun:test";
import { Vault, mask, maskLine, redactMessage, reveal } from "./secrets.ts";

// Fake keys, built from parts so that secret scanners do not flag this file.
const STRIPE = ["sk", "test", "fake", "1234567890abcdef1234567890abcdef"].join("_");
const OPENAI = ["sk", "proj", "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789"].join("-");
const GITHUB = ["ghp", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8"].join("_");
const PEM = ["-----BEGIN PRIVATE", 'KEY-----\nMIIEv"QIBADANBg\n-----END PRIVATE', "KEY-----"].join(" ");

test("known key formats are swapped for placeholders, and the agent is told how to use them", () => {
  const vault = new Vault();
  const { text, names } = redactMessage(`use ${STRIPE} for payments and ${OPENAI} for chat`, vault);
  expect(names).toEqual(["STRIPE_KEY", "OPENAI_API_KEY"]);
  expect(text.startsWith("use {{secret:STRIPE_KEY}} for payments and {{secret:OPENAI_API_KEY}} for chat\n\n[Agent Workspace: 2 secrets")).toBe(true);
  expect(text).not.toContain(STRIPE);
  expect(text).not.toContain(OPENAI);
  expect(vault.get("STRIPE_KEY")).toBe(STRIPE);
});

test("a pasted .env line is named by its variable", () => {
  const vault = new Vault();
  const { text, names } = redactMessage(`STRIPE_SECRET_KEY=${STRIPE}\nGH_TOKEN="${GITHUB}"`, vault);
  expect(names).toEqual(["STRIPE_SECRET_KEY", "GH_TOKEN"]);
  expect(text.split("\n\n")[0]).toBe('STRIPE_SECRET_KEY={{secret:STRIPE_SECRET_KEY}}\nGH_TOKEN="{{secret:GH_TOKEN}}"');
});

test("ordinary text and code are left alone", () => {
  for (const text of [
    "the password: true flag, token: none",
    "const client = new OpenAI({ apiKey: process.env.OPENAI_API_KEY })",
    "see https://example.com/reset?token=abc",
    "sk-ant is the prefix, desk-chair-something",
    "{{secret:STRIPE_KEY}} again",
  ]) {
    expect(redactMessage(text, new Vault())).toEqual({ text, names: [] });
  }
});

test("the same value keeps one name; another value of the same kind gets a suffix", () => {
  const vault = new Vault();
  const other = ["sk", "live", "Z".repeat(10) + "9".repeat(14)].join("_");
  expect(redactMessage(`${STRIPE} ${STRIPE} ${other}`, vault).names).toEqual(["STRIPE_KEY", "STRIPE_KEY_2"]);
});

test("placeholders in a tool call get their values back; unknown ones are reported", () => {
  const vault = new Vault();
  redactMessage(STRIPE, vault);
  const input = { command: "curl -u {{secret:STRIPE_KEY}}: https://api.stripe.com/v1/charges", nested: ["{{secret:STRIPE_KEY}}"] };
  expect(reveal(input, vault)).toEqual({ input: { command: `curl -u ${STRIPE}: https://api.stripe.com/v1/charges`, nested: [STRIPE] }, changed: true, missing: [] });
  expect(reveal({ command: "echo {{secret:NOPE}}" }, vault)).toEqual({ input: { command: "echo {{secret:NOPE}}" }, changed: false, missing: ["NOPE"] });
});

test("tool output and lines to the app are masked, including JSON-escaped values", () => {
  const vault = new Vault();
  redactMessage(STRIPE, vault);
  expect(mask({ stdout: `key is ${STRIPE}\n`, code: 0 }, [vault])).toEqual({ value: { stdout: "key is {{secret:STRIPE_KEY}}\n", code: 0 }, changed: true });
  expect(mask({ stdout: "nothing here" }, [vault]).changed).toBe(false);
  expect(redactMessage(PEM, vault).names).toEqual(["PRIVATE_KEY"]);
  const line = JSON.stringify({ a: STRIPE, b: `x ${PEM} y` });
  expect(maskLine(line, [vault])).toBe(JSON.stringify({ a: "{{secret:STRIPE_KEY}}", b: "x {{secret:PRIVATE_KEY}} y" }));
});
