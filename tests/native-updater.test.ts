import { spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  feedRelease,
  INSTALL_SCRIPT,
  isNewerVersion,
  macosVersion,
  NativeUpdateClient,
  type Runner,
} from "../src/sidecar/native-updater";
import { updateFeedUrl } from "../src/main/updater";

const FEED_URL = updateFeedUrl("arm64");
const ZIP_URL =
  "https://github.com/fluxmailai/fluxmail-desktop/releases/download/v1.3.0/Fluxmail-darwin-arm64-1.3.0.zip";
const REQUIREMENT =
  'identifier "ai.fluxmail.desktop" and anchor apple generic and certificate leaf[subject.OU] = TEAM1234';

function feed(version = "1.3.0", minimumSystemVersion?: string) {
  return {
    currentRelease: version,
    releases: [
      {
        version,
        ...(minimumSystemVersion ? { minimumSystemVersion } : {}),
        updateTo: { version, name: version, url: ZIP_URL },
      },
    ],
  };
}

function response(body: unknown, status = 200): Response {
  return new Response(typeof body === "string" ? body : JSON.stringify(body), { status });
}

describe("native updates", () => {
  let root: string;
  let appPath: string;
  let workDir: string;

  beforeEach(() => {
    root = mkdtempSync(path.join(tmpdir(), "fluxmail-native-update-"));
    appPath = path.join(root, "Applications", "Fluxmail.app");
    mkdirSync(appPath, { recursive: true });
    workDir = path.join(root, "update");
  });

  afterEach(() => {
    rmSync(root, { recursive: true, force: true });
  });

  /** Fetches the feed, then the ZIP. `ditto` unpacks a bundle, and `codesign` reports and checks. */
  function client(options: {
    feedBody?: unknown;
    feedStatus?: number;
    requirement?: string;
    recheckFails?: boolean;
    verifyFails?: boolean;
    version?: string;
    /** The macOS the Mac runs. */
    macos?: string;
  }) {
    const fetch = vi.fn(async (url: string | URL | Request) =>
      String(url) === FEED_URL
        ? response(options.feedBody ?? feed(), options.feedStatus)
        : response("zip bytes"),
    );
    const run = vi.fn<Runner>(async (command, args) => {
      if (command.endsWith("ditto")) {
        mkdirSync(path.join(args[3]!, "Fluxmail.app"), { recursive: true });
        return { stdout: "" };
      }
      if (args[0] === "--display") {
        return { stdout: `# designated => ${options.requirement ?? REQUIREMENT}\n` };
      }
      if (options.verifyFails && args[1]?.startsWith("-R=")) {
        throw new Error("failed to satisfy specified code requirement(s)");
      }
      return { stdout: "" };
    });
    const startInstaller = vi.fn();
    const systemVersion = vi.fn(async () => options.macos ?? "26.2");
    const runSync = vi.fn((_command: string, args: string[]) => {
      if (options.recheckFails && args.some((arg) => arg.startsWith("-R="))) {
        throw new Error("a sealed resource is missing or invalid");
      }
    });
    const updates = new NativeUpdateClient({
      appPath,
      version: options.version ?? "1.2.0",
      workDir,
      shellPid: 4242,
      fetch: fetch as typeof globalThis.fetch,
      run,
      runSync,
      startInstaller,
      systemVersion,
    });
    updates.setFeedURL({ url: FEED_URL });
    const events: string[] = [];
    const errors: string[] = [];
    let downloadedName: unknown;
    updates.on("update-available", () => events.push("available"));
    updates.on("update-not-available", () => events.push("not-available"));
    updates.on("update-unsupported", (version: string, minimum: string) =>
      events.push(`unsupported ${version} on macOS ${minimum}`),
    );
    updates.on("update-downloaded", (_event, _notes, name) => {
      events.push("downloaded");
      downloadedName = name;
    });
    updates.on("error", (error: Error) => errors.push(error.message));
    const settled = () =>
      vi.waitFor(() => {
        if (!events.some((event) => event !== "available") && !errors.length) {
          throw new Error("still checking");
        }
      });
    return {
      updates,
      fetch,
      run,
      runSync,
      startInstaller,
      systemVersion,
      events,
      errors,
      settled,
      name: () => downloadedName,
    };
  }

  it("reads the feed Electron installs also update from", () => {
    expect(FEED_URL).toBe(
      "https://github.com/fluxmailai/fluxmail-desktop/releases/latest/download/RELEASES-darwin-arm64.json",
    );
  });

  it("compares release versions by number", () => {
    expect(isNewerVersion("1.10.0", "1.9.9")).toBe(true);
    expect(isNewerVersion("1.2.0", "1.2.0")).toBe(false);
    expect(isNewerVersion("1.2.0", "1.3.0")).toBe(false);
    expect(isNewerVersion("2.0", "1.99.99")).toBe(true);
    expect(isNewerVersion("1.2.1-beta.1", "1.2.0")).toBe(true);
  });

  it("refuses a feed without an HTTPS download", () => {
    expect(() => feedRelease({ currentRelease: "1.3.0", releases: [] })).toThrow();
    expect(() =>
      feedRelease({
        currentRelease: "1.3.0",
        releases: [{ version: "1.3.0", updateTo: { url: "http://example.com/a.zip" } }],
      }),
    ).toThrow();
    expect(feedRelease(feed())).toEqual({ version: "1.3.0", name: "1.3.0", url: ZIP_URL });
  });

  it("reads the oldest macOS a release opens on, when the feed names one", () => {
    expect(feedRelease(feed("1.3.0", "13.5")).minimumSystemVersion).toBe("13.5");
    // Squirrel.Mac never reads it there, so Electron installs parse the feed as before.
    expect(feed("1.3.0", "13.5").releases[0]!.updateTo).not.toHaveProperty("minimumSystemVersion");
    expect(feedRelease(feed("1.3.0", "macOS 13")).minimumSystemVersion).toBeUndefined();
  });

  it("doesn't download a release that needs a newer macOS", async () => {
    const check = client({ feedBody: feed("1.3.0", "13.10"), macos: "13.5.2" });
    check.updates.checkForUpdates();
    await check.settled();
    expect(check.errors).toEqual([]);
    expect(check.events).toEqual(["unsupported 1.3.0 on macOS 13.10"]);
    expect(check.fetch).toHaveBeenCalledTimes(1);
    expect(check.run).not.toHaveBeenCalled();
  });

  it("downloads a release whose minimum macOS the Mac meets", async () => {
    for (const macos of ["13.5", "13.5.0", "14.0"]) {
      const check = client({ feedBody: feed("1.3.0", "13.5"), macos });
      check.updates.checkForUpdates();
      await check.settled();
      expect(check.events).toEqual(["available", "downloaded"]);
    }
  });

  it("updates as before when the macOS version can't be read", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const check = client({ feedBody: feed("1.3.0", "13.5") });
    check.systemVersion.mockRejectedValueOnce(new Error("sw_vers failed"));
    check.updates.checkForUpdates();
    await check.settled();
    expect(check.errors).toEqual([]);
    expect(check.events).toEqual(["available", "downloaded"]);
  });

  it("reads the real macOS version even when old tools asked for 10.16", async () => {
    vi.stubEnv("SYSTEM_VERSION_COMPAT", "1");
    const read = vi.fn(
      async (_command: string, _args: string[], options: { env: NodeJS.ProcessEnv }) => ({
        stdout: options.env.SYSTEM_VERSION_COMPAT === "1" ? "10.16\n" : "14.6.1\n",
      }),
    );
    await expect(macosVersion(read)).resolves.toBe("14.6.1");
    expect(read).toHaveBeenCalledWith("/usr/bin/sw_vers", ["-productVersion"], expect.anything());
    await expect(macosVersion(async () => ({ stdout: "unknown\n" }))).rejects.toThrow();
  });

  it("only asks for the macOS version when the feed names a minimum", async () => {
    const check = client({});
    check.updates.checkForUpdates();
    await check.settled();
    expect(check.events).toEqual(["available", "downloaded"]);
    expect(check.systemVersion).not.toHaveBeenCalled();
  });

  it("reports no update when the feed's release isn't newer", async () => {
    const check = client({ version: "1.3.0" });
    check.updates.checkForUpdates();
    await check.settled();
    expect(check.events).toEqual(["not-available"]);
    expect(check.fetch).toHaveBeenCalledTimes(1);
  });

  it("reports no update before any release has the feed", async () => {
    const check = client({ feedBody: "Not Found", feedStatus: 404 });
    check.updates.checkForUpdates();
    await check.settled();
    expect(check.events).toEqual(["not-available"]);
  });

  it("downloads a newer release, checks its signature, and installs it after the shell quits", async () => {
    const check = client({});
    check.updates.checkForUpdates();
    await check.settled();
    expect(check.errors).toEqual([]);
    expect(check.events).toEqual(["available", "downloaded"]);
    expect(check.name()).toBe("1.3.0");
    expect(check.fetch).toHaveBeenCalledWith(ZIP_URL, { redirect: "follow" });
    const verify = check.run.mock.calls.filter(([, args]) => args[0] === "--verify");
    expect(verify.map(([, args]) => args.slice(1, -1))).toEqual([
      ["--deep", "--strict"],
      [`-R=${REQUIREMENT}`],
    ]);

    check.updates.quitAndInstall();
    const [script, args] = check.startInstaller.mock.calls[0]!;
    expect(script).toBe(INSTALL_SCRIPT);
    expect(args[0]).toBe("4242");
    expect(args[1]).toBe(appPath);
    expect(args[2]).toMatch(/Fluxmail\.app$/);
    expect(existsSync(args[2])).toBe(true);
    expect(args[3]).toBe(REQUIREMENT);
    // The staged bundle is checked again just before the installer starts.
    expect(check.runSync.mock.calls.map(([, args]) => args.slice(1, -1))).toEqual([
      ["--deep", "--strict"],
      [`-R=${REQUIREMENT}`],
    ]);
  });

  it("refuses to install a staged update that no longer verifies", async () => {
    const check = client({ recheckFails: true });
    check.updates.checkForUpdates();
    await check.settled();
    expect(check.events).toEqual(["available", "downloaded"]);
    expect(() => check.updates.quitAndInstall()).toThrow(
      "The downloaded update is no longer intact.",
    );
    expect(check.startInstaller).not.toHaveBeenCalled();
  });

  it("refuses an update for an ad hoc signed app before downloading it", async () => {
    const check = client({ requirement: 'cdhash H"430e12123872160c1b4f38bb5260fbdd23de5e0e"' });
    check.updates.checkForUpdates();
    await check.settled();
    expect(check.events).toEqual([]);
    expect(check.fetch).toHaveBeenCalledTimes(1);
    expect(check.errors).toEqual([
      "This build isn't signed in a way that lets it install updates.",
    ]);
    expect(() => check.updates.quitAndInstall()).toThrow();
  });

  it("refuses an update signed by someone else", async () => {
    const check = client({ verifyFails: true });
    check.updates.checkForUpdates();
    await check.settled();
    expect(check.errors).toEqual(["failed to satisfy specified code requirement(s)"]);
    expect(() => check.updates.quitAndInstall()).toThrow();
  });

  /** Runs INSTALL_SCRIPT with `open` and `codesign` stubbed on PATH. */
  function install(signatureValid: boolean) {
    const current = appPath;
    writeFileSync(path.join(current, "version"), "old");
    const update = path.join(workDir, "1.3.0-x", "unpacked", "Fluxmail.app");
    mkdirSync(update, { recursive: true });
    writeFileSync(path.join(update, "version"), "new");
    // The test records `open` instead of launching anything, and decides what `codesign` says.
    const bin = path.join(root, "bin");
    mkdirSync(bin);
    const opened = path.join(root, "opened");
    writeFileSync(path.join(bin, "open"), `#!/bin/sh\nprintf '%s' "$1" > "${opened}"\n`);
    writeFileSync(path.join(bin, "codesign"), `#!/bin/sh\nexit ${signatureValid ? 0 : 1}\n`);
    chmodSync(path.join(bin, "open"), 0o755);
    chmodSync(path.join(bin, "codesign"), 0o755);
    // The shell stand-in runs in the background of a shell that exits, so launchd reaps it
    // when it ends, as it reaps the real shell. A child of this test would linger as a zombie.
    const shellPid = spawnSync("/bin/sh", ["-c", "sleep 0.5 >/dev/null 2>&1 & echo $!"], {
      encoding: "utf8",
    }).stdout.trim();

    const result = spawnSync(
      "/bin/sh",
      ["-c", INSTALL_SCRIPT, "fluxmail-update", shellPid, current, update, REQUIREMENT],
      { env: { ...process.env, PATH: `${bin}:${process.env.PATH}` }, encoding: "utf8" },
    );
    return { result, current, update, opened };
  }

  it("swaps the bundles once the shell has quit, then opens the new one", () => {
    const { result, current, update, opened } = install(true);
    expect(result.status).toBe(0);
    expect(readFileSync(path.join(current, "version"), "utf8")).toBe("new");
    expect(existsSync(update)).toBe(false);
    expect(existsSync(path.join(path.dirname(update), "previous.app"))).toBe(false);
    expect(readFileSync(opened, "utf8")).toBe(current);
  });

  it("keeps and reopens the old app when the new one fails its last check", () => {
    const { result, current, update, opened } = install(false);
    expect(result.status).toBe(1);
    expect(readFileSync(path.join(current, "version"), "utf8")).toBe("old");
    expect(existsSync(update)).toBe(true);
    expect(readFileSync(opened, "utf8")).toBe(current);
  });
});
