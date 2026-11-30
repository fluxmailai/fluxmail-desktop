import { describe, expect, it } from "vitest";
import { WindowCloseState } from "../src/main/window-close";

type FakeWindow = { name: string };

function openWindow(state: WindowCloseState<FakeWindow>, name: string): FakeWindow {
  const window = { name };
  state.open(window);
  return window;
}

describe("WindowCloseState", () => {
  it("holds a close until the renderer confirms it", () => {
    const state = new WindowCloseState<FakeWindow>();
    const window = openWindow(state, "first");
    state.rendererLoaded(window);

    expect(state.holdClose(window)).toBe(true);
    expect(state.confirmClose()).toBe(window);
    expect(state.holdClose(window)).toBe(false);
  });

  it("lets a close through before the renderer has loaded", () => {
    const state = new WindowCloseState<FakeWindow>();
    const window = openWindow(state, "first");

    expect(state.holdClose(window)).toBe(false);
  });

  it("ignores a confirmation after the close was canceled", () => {
    const state = new WindowCloseState<FakeWindow>();
    const window = openWindow(state, "first");
    state.rendererLoaded(window);

    expect(state.holdClose(window)).toBe(true);
    state.cancelClose();

    expect(state.confirmClose()).toBeUndefined();
    expect(state.holdClose(window)).toBe(true);
  });

  it("lets every close through after allowClose", () => {
    const state = new WindowCloseState<FakeWindow>();
    const window = openWindow(state, "first");
    state.rendererLoaded(window);
    state.allowClose();

    expect(state.holdClose(window)).toBe(false);
  });

  it("keeps the next window closable when the old window reports closed after it opens", () => {
    const state = new WindowCloseState<FakeWindow>();
    const first = openWindow(state, "first");
    state.rendererLoaded(first);
    expect(state.holdClose(first)).toBe(true);
    expect(state.confirmClose()).toBe(first);

    const second = openWindow(state, "second");
    expect(state.closed(first)).toBe(false);
    state.rendererLoaded(second);

    expect(state.holdClose(second)).toBe(true);
    expect(state.confirmClose()).toBe(second);
  });

  it("still holds the next window's close when the old window reports closed after it loads", () => {
    const state = new WindowCloseState<FakeWindow>();
    const first = openWindow(state, "first");
    state.rendererLoaded(first);
    expect(state.holdClose(first)).toBe(true);
    expect(state.confirmClose()).toBe(first);

    const second = openWindow(state, "second");
    state.rendererLoaded(second);
    expect(state.closed(first)).toBe(false);

    expect(state.holdClose(second)).toBe(true);
    expect(state.confirmClose()).toBe(second);
  });

  it("ignores renderer events from a replaced window", () => {
    const state = new WindowCloseState<FakeWindow>();
    const first = openWindow(state, "first");
    const second = openWindow(state, "second");
    state.rendererLoaded(first);
    expect(state.holdClose(second)).toBe(false);

    state.rendererLoaded(second);
    expect(state.rendererGone(first)).toBe(false);
    expect(state.holdClose(second)).toBe(true);
  });

  it("forgets the window once it has closed", () => {
    const state = new WindowCloseState<FakeWindow>();
    const window = openWindow(state, "first");
    state.rendererLoaded(window);
    expect(state.holdClose(window)).toBe(true);

    expect(state.closed(window)).toBe(true);
    expect(state.confirmClose()).toBeUndefined();
  });
});
