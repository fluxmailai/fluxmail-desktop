/** @vitest-environment jsdom */
import { describe, expect, it } from "vitest";
import { linkMessage } from "../src/renderer/email/link-message";

describe("linkMessage", () => {
  it("opens web links in the browser", () => {
    expect(linkMessage("https://example.com/a?b=1")).toEqual({
      type: "open",
      url: "https://example.com/a?b=1",
    });
  });

  it("opens mailto links in the composer with the body as editor HTML", () => {
    expect(
      linkMessage("mailto:grace@example.com?cc=ada@example.com&subject=Hi%20there&body=a%3Cb%0Ac"),
    ).toEqual({
      type: "mailto",
      to: "grace@example.com",
      cc: "ada@example.com",
      bcc: "",
      subject: "Hi there",
      html: "<p>a&lt;b<br>c</p>",
    });
  });

  it("starts a mailto message without a body empty", () => {
    expect(linkMessage("MAILTO:grace@example.com")).toMatchObject({ type: "mailto", html: "" });
  });
});
