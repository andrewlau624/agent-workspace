// The slice of `bun:test` the app's `*.test.ts` files use (bun runs them; tsc only needs the names).
declare module "bun:test" {
  export function test(name: string, fn: () => void | Promise<void>): void;
  export function expect(actual: unknown): { toEqual(expected: unknown): void; toBe(expected: unknown): void };
}
