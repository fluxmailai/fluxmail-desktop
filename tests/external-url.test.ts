import { describe, expect, it } from "vitest";
import { emailLinkHref, parseExternalUrl } from "../src/shared/external-url";

describe("external URLs", () => {
  it.each(["http://example.com/path", "https://example.com/path", "mailto:person@example.com"])(
    "allows %s",
    (url) => {
      expect(parseExternalUrl(url)?.toString()).toBe(url);
    },
  );

  it.each([
    "javascript:alert(1)",
    "data:text/html,hello",
    "file:///tmp/message.html",
    "app://fluxmail/index.html",
    "/relative/path",
    "not a URL",
  ])("rejects %s", (url) => {
    expect(parseExternalUrl(url)).toBeUndefined();
  });

  describe("in an email", () => {
    it.each([
      "https://example.com/path?a=b",
      "http://r.example.com/mk/cl/f/sh/WCPzyXJTZ7fg2XUId0vTYhksBEGnwkHR",
      "mailto:person@example.com",
    ])("keeps %s as written", (href) => {
      expect(emailLinkHref(href)).toBe(href);
    });

    it.each([
      ["ParkviewHomes.example.com", "http://parkviewhomes.example.com/"],
      ["www.example.com", "http://www.example.com/"],
      [" example.co.uk/contact?from=mail#hours ", "http://example.co.uk/contact?from=mail#hours"],
      ["shop.example.com:8443/cart", "http://shop.example.com:8443/cart"],
      ["www.example.com.", "http://www.example.com./"],
      ["bücher.de", "http://xn--bcher-kva.de/"],
      ["例え.jp", "http://xn--r8jz45g.jp/"],
      ["пример.рф", "http://xn--e1afmkfd.xn--p1ai/"],
    ])("opens the website %s as %s", (href, expected) => {
      expect(emailLinkHref(href)).toBe(expected);
    });

    it.each([
      "javascript:alert(1)",
      "index.html",
      "files/report.pdf",
      "invoice.zip",
      "report.docx",
      "meeting.ics",
      "README.md",
      "setup.sh",
      "/relative/path",
      "#section",
      "localhost",
      "192.168.1.1",
      "person@example.com",
      "user@evil.example.com/path",
      "example.com\\@evil.example.net",
      "example.com:evil",
      "not a URL",
      "",
    ])("opens nothing for %s", (href) => {
      expect(emailLinkHref(href)).toBeUndefined();
    });
  });
});
