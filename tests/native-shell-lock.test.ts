import { spawn, type ChildProcess } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { NATIVE_SHELL_LOCK_FILE, nativeShellHoldsProfile } from "../src/main/native-shell-lock";

const directories: string[] = [];
const holders: ChildProcess[] = [];

function profile(): string {
  const directory = mkdtempSync(path.join(tmpdir(), "fluxmail-native-lock-"));
  directories.push(directory);
  return directory;
}

/** Holds the lock file the way the shell does, with an exclusive flock, until killed. */
async function holdLock(directory: string): Promise<void> {
  const lockFile = path.join(directory, NATIVE_SHELL_LOCK_FILE);
  writeFileSync(lockFile, "");
  const holder = spawn("/usr/bin/lockf", ["-k", lockFile, "/bin/sleep", "30"], { stdio: "ignore" });
  holders.push(holder);
  await new Promise<void>((resolve, reject) => {
    holder.once("spawn", resolve);
    holder.once("error", reject);
  });
  for (let attempt = 0; attempt < 50 && !nativeShellHoldsProfile(directory); attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
}

afterEach(() => {
  for (const holder of holders.splice(0)) holder.kill();
  for (const directory of directories.splice(0))
    rmSync(directory, { recursive: true, force: true });
});

describe.skipIf(process.platform !== "darwin")("nativeShellHoldsProfile", () => {
  it("is false without a lock file", () => {
    expect(nativeShellHoldsProfile(profile())).toBe(false);
  });

  it("is false for a lock file nobody holds, and keeps the file", () => {
    const directory = profile();
    writeFileSync(path.join(directory, NATIVE_SHELL_LOCK_FILE), "");
    expect(nativeShellHoldsProfile(directory)).toBe(false);
    expect(nativeShellHoldsProfile(directory)).toBe(false);
  });

  it("is true while another process holds the lock", async () => {
    const directory = profile();
    await holdLock(directory);
    expect(nativeShellHoldsProfile(directory)).toBe(true);
  });
});

describe("nativeShellHoldsProfile off macOS", () => {
  it("is always false", () => {
    expect(nativeShellHoldsProfile(profile(), "linux")).toBe(false);
  });
});
