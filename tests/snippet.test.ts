import { describe, expect, it } from "vitest";
import { decodeSnippet, readableSnippet, withReadableSnippet } from "../src/shared/snippet";

describe("decodeSnippet", () => {
  it("decodes the references Gmail puts in snippets", () => {
    expect(decodeSnippet("We don&#39;t see it &amp; &quot;neither&quot; do &lt;they&gt;")).toBe(
      `We don't see it & "neither" do <they>`,
    );
  });

  it("decodes hexadecimal references and characters outside the BMP", () => {
    expect(decodeSnippet("it&#x27;s &#X1F622; &#128512;")).toBe("it's 😢 😀");
  });

  it("decodes in one pass", () => {
    expect(decodeSnippet("&amp;#39; &amp;amp;")).toBe("&#39; &amp;");
  });

  it("leaves unknown, invalid and unterminated references alone", () => {
    const text = "&copy; &AMP; &#0; &#xD800; &#1114112; &#39 AT&T fish & chips";
    expect(decodeSnippet(text)).toBe(text);
  });

  it("returns text without references unchanged", () => {
    expect(decodeSnippet("Plain preview")).toBe("Plain preview");
    expect(decodeSnippet("")).toBe("");
  });

  it("decodes only Gmail snippets", () => {
    expect(readableSnippet("gmail", "AT&amp;T")).toBe("AT&T");
    expect(readableSnippet("outlook", "AT&amp;T")).toBe("AT&amp;T");
    expect(readableSnippet("imap", "AT&amp;T")).toBe("AT&amp;T");
  });

  it("leaves a message without a snippet as it is", () => {
    const message: { id: string; snippet?: string } = { id: "message" };
    expect(withReadableSnippet("gmail", message)).toBe(message);
    expect(withReadableSnippet("gmail", { snippet: "it&#39;s" })).toEqual({ snippet: "it's" });
  });
});
