import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

const root = process.cwd();

/** A shell page's Content Security Policy, directive by directive. */
function policy(shell: string): Map<string, string[]> {
  const html = readFileSync(path.join(root, shell), "utf8");
  const content = /http-equiv="Content-Security-Policy"\s+content="([^"]*)"/.exec(html)?.[1];
  if (!content) throw new Error(`${shell} has no Content Security Policy`);
  return new Map(
    content
      .split(";")
      .map((directive) => directive.trim().split(/\s+/))
      .filter(([name]) => name)
      .map(([name, ...sources]) => [name, sources]),
  );
}

// A clicked link in a message frame navigates the frame, which WebKit checks against the shell
// page's frame-src before the web view's navigation delegate sees it. The delegate cancels every
// navigation that isn't to an `about:` page and hands web and mailto links to the shell, so
// frame-src has to let those through for links to work at all.
describe("native shell link policy", () => {
  for (const shell of ["src/reader/shell.html", "src/editor/shell.html"]) {
    it(`lets clicked web and mailto links in ${shell} reach the navigation delegate`, () => {
      const directives = policy(shell);
      expect(directives.get("frame-src")).toEqual(["about:", "http:", "https:", "mailto:"]);
      expect(directives.get("script-src")).toEqual(["'none'"]);
      expect(directives.get("default-src")).toEqual(["'none'"]);
    });
  }

  it("sandboxes the composer's quoted message as the reader sandboxes messages", () => {
    const editor = readFileSync(path.join(root, "src/editor/main.ts"), "utf8");
    expect(editor).toContain(
      'frame.setAttribute("sandbox", "allow-same-origin allow-top-navigation-to-custom-protocols");',
    );
  });
});
