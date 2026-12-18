/**
 * Installs updates for the GPUI shell's app bundle, which has no Squirrel.Mac. It reads the same
 * JSON feed format, downloads the release's ZIP, and checks the new bundle as Squirrel.Mac does:
 * it must pass `codesign --verify --deep --strict` and meet the running app's designated
 * requirement, so only a build signed by the same identity installs. An ad hoc signed app's
 * requirement names its own code hash, so it never accepts an update.
 *
 * Installing starts a detached script that waits for the shell to quit, swaps the bundles, and
 * opens the new one. A release that names a newer minimum macOS than the Mac runs is never
 * downloaded, because macOS won't open it and the old app is gone once the bundles swap.
 */
import { execFile, execFileSync, spawn } from "node:child_process";
import { EventEmitter } from "node:events";
import { constants } from "node:fs";
import { access, mkdir, mkdtemp, readdir, rm, writeFile } from "node:fs/promises";
import path from "node:path";
import { promisify } from "node:util";
import type { UpdateClient } from "../main/updater";

const run = promisify(execFile);

export type Runner = (command: string, args: string[]) => Promise<{ stdout: string }>;
export type SyncRunner = (command: string, args: string[]) => void;

interface NativeUpdateClientOptions {
  /** The running app bundle, which the update replaces. */
  appPath: string;
  version: string;
  /** Where downloads are unpacked. */
  workDir: string;
  /** The shell's process, which the install script waits for. */
  shellPid: number;
  fetch?: typeof fetch;
  run?: Runner;
  /** Checks the staged bundle again just before it installs. Tests replace it. */
  runSync?: SyncRunner;
  /** Starts the install script. Tests replace it. */
  startInstaller?: (script: string, args: string[]) => void;
  /** The macOS version the Mac runs, such as 13.4.1. Tests replace it. */
  systemVersion?: () => Promise<string>;
}

interface FeedRelease {
  version: string;
  name: string;
  url: string;
  /** The oldest macOS the release opens on, when the feed names one. */
  minimumSystemVersion?: string;
}

/**
 * Waits for the shell to quit, checks the new bundle's signature once more, swaps the bundles,
 * and opens the app. If the check or a move fails, the old app stays and opens again.
 */
export const INSTALL_SCRIPT = `
pid="$1"; app="$2"; update="$3"; requirement="$4"
for _ in $(seq 1 600); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
kill -0 "$pid" 2>/dev/null && exit 1
if ! codesign --verify --deep --strict "$update" || ! codesign --verify "-R=$requirement" "$update"; then
  open "$app"; exit 1
fi
backup="$(dirname "$update")/previous.app"
rm -rf "$backup"
mv "$app" "$backup" || { open "$app"; exit 1; }
if ! mv "$update" "$app"; then mv "$backup" "$app"; open "$app"; exit 1; fi
rm -rf "$backup"
open "$app"
`;

/** Compares dotted release versions such as 1.10.2, ignoring any `-beta` style suffix. */
export function isNewerVersion(candidate: string, current: string): boolean {
  const parts = (version: string) =>
    version
      .split("-")[0]!
      .split(".")
      .map((part) => Number.parseInt(part, 10) || 0);
  const [next, now] = [parts(candidate), parts(current)];
  for (let index = 0; index < Math.max(next.length, now.length); index += 1) {
    const difference = (next[index] ?? 0) - (now[index] ?? 0);
    if (difference !== 0) return difference > 0;
  }
  return false;
}

/** The release a Squirrel.Mac JSON feed offers, as `scripts/update-manifests.mjs` writes it. */
export function feedRelease(feed: unknown): FeedRelease {
  const value = feed as {
    currentRelease?: unknown;
    releases?: {
      version?: unknown;
      minimumSystemVersion?: unknown;
      updateTo?: { name?: unknown; url?: unknown };
    }[];
  };
  const current = value?.currentRelease;
  const release = Array.isArray(value?.releases)
    ? value.releases.find((entry) => entry?.version === current)
    : undefined;
  const url = release?.updateTo?.url;
  if (typeof current !== "string" || typeof url !== "string" || !url.startsWith("https://")) {
    throw new Error("The update feed has no release to install.");
  }
  const name = release?.updateTo?.name;
  const minimum = release?.minimumSystemVersion;
  return {
    version: current,
    name: typeof name === "string" ? name : current,
    url,
    // Feeds before Fluxmail 0.14 name no minimum, and those releases open on any supported macOS.
    ...(typeof minimum === "string" && /^\d+(\.\d+){0,2}$/.test(minimum)
      ? { minimumSystemVersion: minimum }
      : {}),
  };
}

export type VersionReader = (
  command: string,
  args: string[],
  options: { env: NodeJS.ProcessEnv },
) => Promise<{ stdout: string }>;

/**
 * The macOS version this Mac runs, as `sw_vers` reports it. With `SYSTEM_VERSION_COMPAT=1`, which
 * some people set for older Python tools, macOS 11 and later report 10.16, so it's left out.
 */
export async function macosVersion(read: VersionReader = run): Promise<string> {
  const env = { ...process.env };
  delete env.SYSTEM_VERSION_COMPAT;
  const { stdout } = await read("/usr/bin/sw_vers", ["-productVersion"], { env });
  const version = stdout.trim();
  if (!/^\d+(\.\d+){0,2}$/.test(version)) throw new Error("macOS didn't report its version.");
  return version;
}

export class NativeUpdateClient extends EventEmitter implements UpdateClient {
  private feedUrl?: string;
  private checking = false;
  private staged?: string;
  private requirement?: string;
  private readonly fetch: typeof fetch;
  private readonly run: Runner;
  private readonly runSync: SyncRunner;
  private readonly systemVersion: () => Promise<string>;

  constructor(private readonly options: NativeUpdateClientOptions) {
    super();
    this.fetch = options.fetch ?? fetch;
    this.run = options.run ?? ((command, args) => run(command, args));
    this.runSync =
      options.runSync ?? ((command, args) => void execFileSync(command, args, { stdio: "ignore" }));
    this.systemVersion = options.systemVersion ?? macosVersion;
  }

  setFeedURL(options: { url: string }): void {
    this.feedUrl = options.url;
  }

  checkForUpdates(): void {
    if (this.checking) return;
    this.checking = true;
    void this.check()
      .catch((error: unknown) =>
        this.emit("error", error instanceof Error ? error : new Error(String(error))),
      )
      .finally(() => {
        this.checking = false;
      });
  }

  quitAndInstall(): void {
    const { staged, requirement } = this;
    if (!staged || !requirement) throw new Error("No update has been downloaded.");
    // The staged bundle sat in a folder the user can write to since it downloaded, so check it
    // again now, as Squirrel.Mac does before it installs. The script checks once more after the
    // shell quits.
    this.verify(staged, requirement);
    const start =
      this.options.startInstaller ??
      ((script: string, args: string[]) =>
        spawn("/bin/sh", ["-c", script, "fluxmail-update", ...args], {
          detached: true,
          stdio: "ignore",
        }).unref());
    start(INSTALL_SCRIPT, [
      String(this.options.shellPid),
      this.options.appPath,
      staged,
      requirement,
    ]);
  }

  private verify(bundle: string, requirement: string): void {
    try {
      this.runSync("/usr/bin/codesign", ["--verify", "--deep", "--strict", bundle]);
      this.runSync("/usr/bin/codesign", ["--verify", `-R=${requirement}`, bundle]);
    } catch {
      this.staged = undefined;
      throw new Error("The downloaded update is no longer intact.");
    }
  }

  /**
   * The running app's designated requirement, which an update must meet. An ad hoc signature's
   * requirement names its own code hash, which no other build meets, so it can't update.
   */
  private async designatedRequirement(): Promise<string> {
    const { stdout } = await this.run("/usr/bin/codesign", [
      "--display",
      "-r-",
      this.options.appPath,
    ]);
    const requirement = /designated => (.+)/.exec(stdout)?.[1]?.trim();
    if (!requirement || requirement.startsWith("cdhash")) {
      throw new Error("This build isn't signed in a way that lets it install updates.");
    }
    return requirement;
  }

  private async check(): Promise<void> {
    if (!this.feedUrl) throw new Error("The update feed isn't set.");
    const response = await this.fetch(this.feedUrl, { redirect: "follow" });
    // GitHub answers 404 until a release has this feed.
    if (response.status === 404) {
      this.emit("update-not-available");
      return;
    }
    if (!response.ok) throw new Error(`The update feed answered ${response.status}.`);
    const release = feedRelease(await response.json());
    if (!isNewerVersion(release.version, this.options.version)) {
      this.emit("update-not-available");
      return;
    }
    const minimum = release.minimumSystemVersion;
    if (minimum) {
      // A Mac whose version can't be read updates as it did before releases named a minimum,
      // rather than never updating again.
      const system = await this.systemVersion().catch((error: unknown) => {
        console.warn(`Fluxmail couldn't read the macOS version: ${String(error)}`);
        return undefined;
      });
      if (system && isNewerVersion(minimum, system)) {
        this.emit("update-unsupported", release.version, minimum);
        return;
      }
    }
    // Checked before anything downloads, so a build that can't update never fetches one.
    const requirement = await this.designatedRequirement();
    // The app's folder must take the new bundle, as Squirrel.Mac requires.
    await access(path.dirname(this.options.appPath), constants.W_OK);
    this.emit("update-available");
    this.staged = await this.download(release, requirement);
    this.requirement = requirement;
    this.emit("update-downloaded", {}, "", release.name);
  }

  /** Downloads and unpacks the release, checks its signature, and returns the new bundle. */
  private async download(release: FeedRelease, requirement: string): Promise<string> {
    await mkdir(this.options.workDir, { recursive: true });
    for (const entry of await readdir(this.options.workDir)) {
      await rm(path.join(this.options.workDir, entry), { recursive: true, force: true });
    }
    const folder = await mkdtemp(path.join(this.options.workDir, `${release.version}-`));
    const response = await this.fetch(release.url, { redirect: "follow" });
    if (!response.ok) throw new Error(`The update download answered ${response.status}.`);
    const zip = path.join(folder, "update.zip");
    await writeFile(zip, Buffer.from(await response.arrayBuffer()));
    const unpacked = path.join(folder, "unpacked");
    await this.run("/usr/bin/ditto", ["-x", "-k", zip, unpacked]);
    await rm(zip, { force: true });
    const apps = (await readdir(unpacked)).filter((entry) => entry.endsWith(".app"));
    if (apps.length !== 1) throw new Error("The update doesn't hold one app.");
    const update = path.join(unpacked, apps[0]!);

    await this.run("/usr/bin/codesign", ["--verify", "--deep", "--strict", update]);
    await this.run("/usr/bin/codesign", ["--verify", `-R=${requirement}`, update]);
    return update;
  }
}
