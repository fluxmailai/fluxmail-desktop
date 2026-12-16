import { describe, expect, it } from "vitest";
import { calculateScrollThumb } from "../src/renderer/scroll-thumb";

describe("overlay scrollbar thumb", () => {
  it("maps scroll position onto an overlaid thumb", () => {
    expect(calculateScrollThumb(500, 2_000, 0)).toEqual({
      visible: true,
      top: 0,
      height: 125,
    });
    expect(calculateScrollThumb(500, 2_000, 750)).toEqual({
      visible: true,
      top: 187.5,
      height: 125,
    });
    expect(calculateScrollThumb(500, 2_000, 1_500)).toEqual({
      visible: true,
      top: 375,
      height: 125,
    });
  });

  it("hides the thumb when the list fits", () => {
    expect(calculateScrollThumb(500, 500, 0)).toEqual({
      visible: false,
      top: 0,
      height: 0,
    });
  });
});
