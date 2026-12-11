import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import path from "node:path";

/** The file the GPUI shell in `native/` keeps an exclusive `flock` on while it uses a profile. */
export const NATIVE_SHELL_LOCK_FILE = "fluxmail-native.lock";

const LOCKF_TIMED_OUT = 75;

/**
 * Whether the GPUI shell is running on this profile. Electron's single-instance lock doesn't know
 * about the shell, so without this check both could write the same mail cache. Call it after
 * taking the single-instance lock: the shell takes its lock before checking Electron's, so at
 * most one of the two runs even when they start together.
 */
export function nativeShellHoldsProfile(
  userDataDir: string,
  platform: NodeJS.Platform = process.platform,
): boolean {
  if (platform !== "darwin") return false;
  const lockFile = path.join(userDataDir, NATIVE_SHELL_LOCK_FILE);
  if (!existsSync(lockFile)) return false;
  try {
    // -k keeps the file, -s stays quiet, and -t 0 fails at once if another process holds it.
    execFileSync("/usr/bin/lockf", ["-k", "-s", "-t", "0", lockFile, "/usr/bin/true"], {
      stdio: "ignore",
    });
    return false;
  } catch (error) {
    return (error as { status?: number }).status === LOCKF_TIMED_OUT;
  }
}
