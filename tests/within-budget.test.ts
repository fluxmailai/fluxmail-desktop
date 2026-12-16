import { spawnSync } from "node:child_process";
import { expect, test } from "vitest";

function run(...args: string[]) {
  const result = spawnSync("scripts/within-budget.sh", args, { encoding: "utf8" });
  return { status: result.status, output: result.stdout + result.stderr };
}

test("passes a command that finishes within its budget", () => {
  const { status, output } = run("5", "Nothing", "true");
  expect(status).toBe(0);
  expect(output).toMatch(/^Nothing took [\d.]+s of its 5s budget\.$/m);
});

test("fails a command that takes longer than its budget", () => {
  const { status, output } = run("0.01", "Sleep", "sleep", "0.2");
  expect(status).toBe(1);
  expect(output).toMatch(/^::error::Sleep took [\d.]+s, over its 0\.01s budget\.$/m);
});

test("keeps a failing command's exit status", () => {
  expect(run("5", "Exit", "sh", "-c", "exit 3").status).toBe(3);
  expect(run("0.01", "Exit", "sh", "-c", "sleep 0.2; exit 3").status).toBe(3);
});
