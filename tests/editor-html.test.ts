/** @vitest-environment jsdom */
import { describe, expect, it } from "vitest";
import { emailHtmlFromEditor } from "../src/renderer/email/editor-html";

const signOff =
  '<p style="margin: 0px;">Best,</p><p style="margin: 0px;"><br></p><p style="margin: 0px;">Richard</p>';

describe("emailHtmlFromEditor", () => {
  it("keeps editor lines together and blank lines visible in mail clients", () => {
    expect(emailHtmlFromEditor("<p>Best,</p><p></p><p>Richard</p>")).toBe(signOff);
  });

  it("leaves formatting and hard breaks alone", () => {
    expect(emailHtmlFromEditor("<p><strong>Hi</strong><br>there</p>")).toBe(
      '<p style="margin: 0px;"><strong>Hi</strong><br>there</p>',
    );
  });
});
