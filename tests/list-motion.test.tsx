// @vitest-environment jsdom
import { cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ListMotionItem, useListMotion } from "../src/renderer/components/ListMotion";

const ROW_HEIGHT = 88;
let animate: ReturnType<typeof vi.fn>;
let scroller: HTMLDivElement;

beforeEach(() => {
  animate = vi.fn(() => ({ finished: Promise.resolve(), cancel: vi.fn() }));
  Object.assign(HTMLElement.prototype, {
    animate,
    getAnimations: () => [],
  });
  // Rows stack by their place in the list, as the virtualized list lays them out.
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (
    this: HTMLElement,
  ) {
    const row = this.closest<HTMLElement>(".row");
    const top = row ? [...row.parentElement!.children].indexOf(row) * ROW_HEIGHT : 0;
    return { top, bottom: top + ROW_HEIGHT, height: ROW_HEIGHT } as DOMRect;
  });
  scroller = document.createElement("div");
  Object.defineProperty(scroller, "clientHeight", { value: 400 });
  document.body.append(scroller);
});

afterEach(() => {
  cleanup();
  scroller.remove();
  vi.restoreAllMocks();
  const prototype = HTMLElement.prototype as unknown as Record<string, unknown>;
  delete prototype.animate;
  delete prototype.getAnimations;
});

function List({
  context = "inbox",
  order,
  rendered = order,
}: {
  context?: string;
  order: string[];
  rendered?: string[];
}) {
  const motion = useListMotion(context, order, scroller);
  return rendered.map((key) => (
    <div className="row" key={key}>
      <ListMotionItem motion={motion} itemKey={key} index={order.indexOf(key)}>
        {key}
      </ListMotionItem>
    </div>
  ));
}

function renderList(props: Parameters<typeof List>[0]) {
  const result = render(<List {...props} />, { container: scroller });
  return (next: Parameters<typeof List>[0]) => result.rerender(<List {...next} />);
}

function animationsFor(key: string) {
  return animate.mock.calls
    .filter((_call, index) => animate.mock.contexts[index]?.textContent === key)
    .map(([keyframes]) => keyframes as Keyframe[]);
}

describe("list motion", () => {
  it("slides rows to their new places when the list reorders", () => {
    const rerender = renderList({ order: ["a", "b", "c"] });
    expect(animate).not.toHaveBeenCalled();

    rerender({ order: ["c", "a", "b"] });

    expect(animationsFor("c")).toEqual([
      [{ transform: "translateY(176px)" }, { transform: "translateY(0)" }],
    ]);
    expect(animationsFor("a")).toEqual([
      [{ transform: "translateY(-88px)" }, { transform: "translateY(0)" }],
    ]);
    expect(animationsFor("b")).toEqual([
      [{ transform: "translateY(-88px)" }, { transform: "translateY(0)" }],
    ]);
    expect(scroller.querySelector(".list-motion-rising")?.textContent).toBe("c");
  });

  it("brings in a row that rises from below the rendered rows", () => {
    const rerender = renderList({ order: ["a", "b", "c", "d"], rendered: ["a", "b", "c"] });

    rerender({ order: ["d", "a", "b", "c"], rendered: ["d", "a", "b"] });

    expect(animationsFor("d")).toEqual([
      [{ transform: "translateY(400px)" }, { transform: "translateY(0)" }],
    ]);
  });

  it("fades in rows added within the list but not rows from a loaded page", () => {
    const rerender = renderList({ order: ["a", "b"] });

    rerender({ order: ["new", "a", "b", "older"] });

    expect(animationsFor("new")).toEqual([
      [
        { opacity: 0, transform: "translateY(-6px)" },
        { opacity: 1, transform: "translateY(0)" },
      ],
    ]);
    expect(animationsFor("older")).toEqual([]);
  });

  it("doesn't animate a first load, a mailbox switch, or a refresh in the same order", () => {
    const rerender = renderList({ order: [] });
    rerender({ order: ["a", "b"] });
    rerender({ context: "sent", order: ["b", "a"] });
    rerender({ context: "sent", order: ["b", "a"] });

    expect(animate).not.toHaveBeenCalled();
  });

  it("doesn't animate a list that empties and refills, as when switching accounts", () => {
    const rerender = renderList({ order: ["a", "b"] });
    rerender({ order: [] });
    rerender({ order: ["b", "c"] });

    expect(animate).not.toHaveBeenCalled();
  });

  it("stops drawing a row above the others when its slide is canceled", async () => {
    let reject!: (error: Error) => void;
    animate.mockImplementationOnce(() => ({
      finished: new Promise((_resolve, rejectFinished) => {
        reject = rejectFinished;
      }),
      cancel: vi.fn(),
    }));
    const rerender = renderList({ order: ["a", "b"] });
    rerender({ order: ["b", "a"] });
    const rising = scroller.querySelector(".list-motion-rising");
    expect(rising?.textContent).toBe("b");

    reject(new DOMException("canceled", "AbortError"));
    await Promise.resolve();
    await Promise.resolve();

    expect(rising?.classList.contains("list-motion-rising")).toBe(false);
  });

  it("leaves rows in place when reduced motion is preferred", () => {
    vi.stubGlobal("matchMedia", (query: string) => ({ matches: query.includes("reduce") }));
    const rerender = renderList({ order: ["a", "b"] });

    rerender({ order: ["b", "a"] });

    expect(animate).not.toHaveBeenCalled();
    vi.unstubAllGlobals();
  });
});
