/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { createElement } from "react";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TOAST_EXIT_MS, ToastStack, type Toast } from "../src/renderer/components/ToastStack";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

function toast(key: string, message: string, version: string | number = message): Toast {
  return { key, version, role: "status", content: createElement("span", null, message) };
}

describe("ToastStack", () => {
  it("keeps a dismissed toast on screen, hidden and inert, until it has faded out", () => {
    vi.useFakeTimers();
    const view = render(createElement(ToastStack, { toasts: [toast("a", "Archived")] }));
    expect(screen.getByRole("status")).toHaveTextContent("Archived");

    view.rerender(createElement(ToastStack, { toasts: [] }));
    expect(screen.queryByRole("status")).toBeNull();
    const leaving = view.container.querySelector(".toast-slot")!;
    expect(leaving).toHaveAttribute("aria-hidden", "true");
    expect(leaving).toHaveAttribute("inert");
    expect(leaving.querySelector(".toast")).toHaveClass("toast-exiting");

    act(() => vi.advanceTimersByTime(TOAST_EXIT_MS));
    expect(view.container.querySelector(".toast-stack")).toBeNull();
  });

  it("leaves a toast in its place while the ones around it stay", () => {
    vi.useFakeTimers();
    const view = render(
      createElement(ToastStack, {
        toasts: [toast("a", "First"), toast("b", "Second"), toast("c", "Third")],
      }),
    );
    view.rerender(
      createElement(ToastStack, { toasts: [toast("a", "First"), toast("c", "Third")] }),
    );
    const slots = [...view.container.querySelectorAll(".toast-slot")];
    expect(slots.map((slot) => slot.textContent)).toEqual(["First", "Second", "Third"]);
    expect(slots[1]).toHaveAttribute("aria-hidden", "true");
    expect(screen.getAllByRole("status")).toHaveLength(2);
  });

  it("keeps toasts that leave one after the other in their places", () => {
    vi.useFakeTimers();
    const view = render(
      createElement(ToastStack, {
        toasts: [toast("error", "Failed"), toast("action", "Archived")],
      }),
    );
    view.rerender(createElement(ToastStack, { toasts: [toast("error", "Failed")] }));
    view.rerender(createElement(ToastStack, { toasts: [] }));
    const slots = [...view.container.querySelectorAll(".toast-slot")];
    expect(slots.map((slot) => slot.textContent)).toEqual(["Failed", "Archived"]);
  });

  it("fades out a toast showing what it last said", () => {
    vi.useFakeTimers();
    const view = render(createElement(ToastStack, { toasts: [toast("send", "Message sent.")] }));
    view.rerender(createElement(ToastStack, { toasts: [toast("send", "Sending canceled.")] }));
    view.rerender(createElement(ToastStack, { toasts: [] }));
    expect(view.container.querySelector(".toast-slot")).toHaveTextContent("Sending canceled.");
  });

  it("shows a newer message in the same toast instead of stacking another", () => {
    const view = render(createElement(ToastStack, { toasts: [toast("action", "Archived", 1)] }));
    expect(view.container.querySelector(".toast-body")).not.toHaveClass("toast-body-changed");
    view.rerender(createElement(ToastStack, { toasts: [toast("action", "Archived", 2)] }));
    expect(view.container.querySelectorAll(".toast")).toHaveLength(1);
    expect(view.container.querySelector(".toast-body")).toHaveClass("toast-body-changed");
  });

  it("brings back a toast that returns while it is leaving", () => {
    vi.useFakeTimers();
    const view = render(createElement(ToastStack, { toasts: [toast("action", "Archived", 1)] }));
    view.rerender(createElement(ToastStack, { toasts: [] }));
    view.rerender(createElement(ToastStack, { toasts: [toast("action", "Action undone", 2)] }));
    act(() => vi.advanceTimersByTime(TOAST_EXIT_MS));
    expect(screen.getByRole("status")).toHaveTextContent("Action undone");
    expect(view.container.querySelector(".toast")).not.toHaveClass("toast-exiting");
    // It settles back from where it was, instead of entering again from nothing.
    expect(view.container.querySelector(".toast")).toHaveClass("toast-returned");
    expect(view.container.querySelector(".toast-body")).toHaveClass("toast-body-changed");
  });
});
