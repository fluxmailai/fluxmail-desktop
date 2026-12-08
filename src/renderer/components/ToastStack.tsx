import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";

/** Matches `toast-out` in styles.css. */
export const TOAST_EXIT_MS = 180;
const MOVE_DURATION_MS = 260;
const MOVE_EASING = "cubic-bezier(0.2, 0, 0, 1)";

export interface Toast {
  /** Stays the same while the toast is on screen, even when its message changes. */
  key: string;
  /** Changes whenever the toast shows something new, such as a later action's message. */
  version: string | number;
  role: "alert" | "status";
  content: ReactNode;
}

interface ExitingToast {
  toast: Toast;
  /** The toast it sat below, so it leaves from where it was. */
  after?: string;
}

/**
 * Toasts in the corner of the window. A new toast rises in, a dismissed one fades out before it is
 * removed, and the others slide to their new places instead of jumping.
 */
export function ToastStack({ toasts }: { toasts: Toast[] }) {
  // The toasts as last drawn, so one that leaves fades out showing what it last said.
  const drawn = useRef(toasts);
  useLayoutEffect(() => {
    drawn.current = toasts;
  });
  // The parent passes a new list on every render, so only a change in which toasts are up counts.
  const keys = toasts.map((toast) => toast.key).join("\u0000");
  const [previousKeys, setPreviousKeys] = useState(keys);
  const [exiting, setExiting] = useState<ExitingToast[]>([]);
  if (previousKeys !== keys) {
    const present = new Set(toasts.map((toast) => toast.key));
    const removed: ExitingToast[] = [];
    let after: string | undefined;
    for (const toast of drawn.current) {
      if (present.has(toast.key)) after = toast.key;
      else removed.push({ toast, after });
    }
    // A toast that comes back while it is leaving, such as the next action's notice, stays.
    const staying = exiting.filter((entry) => !present.has(entry.toast.key));
    setPreviousKeys(keys);
    if (removed.length || staying.length !== exiting.length) setExiting([...staying, ...removed]);
  }

  const slots = placeLeavingToasts(toasts, exiting);
  const layout = slots
    .map(({ toast, exiting: leaving }) => `${toast.key}:${toast.version}:${leaving ? 1 : 0}`)
    .join("\u0000");

  const stackRef = useRef<HTMLDivElement>(null);
  // Each slot's offset from the bottom of the stack, which is pinned to the bottom of the window,
  // so resizing the window doesn't count as a move.
  const positions = useRef(new Map<string, number>());
  useLayoutEffect(() => {
    const stack = stackRef.current;
    const next = new Map<string, number>();
    if (!stack) {
      positions.current = next;
      return;
    }
    const animate = !prefersReducedMotion();
    for (const element of stack.querySelectorAll<HTMLElement>(":scope > .toast-slot")) {
      const key = element.dataset.toastKey!;
      // Where the slot sits without any slide in progress.
      const top = element.offsetTop - stack.offsetHeight;
      next.set(key, top);
      const before = positions.current.get(key);
      // Nothing around it changed, so a slide in progress carries on.
      if (before === undefined || Math.abs(before - top) < 0.5) continue;
      if (!animate || typeof element.animate !== "function") continue;
      // Continue from where a slide in progress has it on screen now.
      const offset =
        element.getBoundingClientRect().top -
        (stack.getBoundingClientRect().top + element.offsetTop);
      const delta = before + offset - top;
      if (Math.abs(delta) < 0.5) continue;
      for (const running of element.getAnimations()) running.cancel();
      element.animate([{ transform: `translateY(${delta}px)` }, { transform: "none" }], {
        duration: MOVE_DURATION_MS,
        easing: MOVE_EASING,
      });
    }
    positions.current = next;
  }, [layout]);

  if (!slots.length) return null;
  return (
    <div className="toast-stack" ref={stackRef}>
      {slots.map(({ toast, exiting: leaving }) => (
        <ToastSlot
          key={toast.key}
          toast={toast}
          exiting={leaving}
          onExited={() =>
            setExiting((current) => current.filter((entry) => entry.toast.key !== toast.key))
          }
        />
      ))}
    </div>
  );
}

function ToastSlot({
  toast,
  exiting,
  onExited,
}: {
  toast: Toast;
  exiting: boolean;
  onExited(): void;
}) {
  const [firstVersion] = useState(toast.version);
  // A toast that comes back while it is fading out, such as when a second action replaces the
  // first one's notice, settles back in from where it was instead of entering again from nothing.
  const [returned, setReturned] = useState(false);
  const [wasExiting, setWasExiting] = useState(exiting);
  if (wasExiting !== exiting) {
    setWasExiting(exiting);
    if (!exiting) setReturned(true);
  }
  const onExitedRef = useRef(onExited);
  onExitedRef.current = onExited;
  useEffect(() => {
    if (!exiting) return;
    const timer = window.setTimeout(() => onExitedRef.current(), TOAST_EXIT_MS);
    return () => window.clearTimeout(timer);
  }, [exiting]);
  let motion = "";
  if (exiting) motion = "toast-exiting";
  else if (returned) motion = "toast-returned";
  return (
    // A leaving toast is only a picture of what was there: it can't be read out or clicked.
    <div
      className="toast-slot"
      data-toast-key={toast.key}
      aria-hidden={exiting || undefined}
      inert={exiting}
    >
      <div className={`toast ${motion}`} role={exiting ? undefined : toast.role}>
        <div
          key={toast.version}
          className={`toast-body ${toast.version !== firstVersion ? "toast-body-changed" : ""}`}
        >
          {toast.content}
        </div>
      </div>
    </div>
  );
}

/** Puts each leaving toast back where it was: below the toast it sat under, in the same order. */
function placeLeavingToasts(
  toasts: Toast[],
  exiting: ExitingToast[],
): Array<{ toast: Toast; exiting: boolean }> {
  const slots = toasts.map((toast) => ({ toast, exiting: false }));
  let waiting = exiting;
  while (waiting.length) {
    const unplaced: ExitingToast[] = [];
    for (const entry of waiting) {
      const below = entry.after ? slots.findIndex((slot) => slot.toast.key === entry.after) : -1;
      // It sat under a toast that is leaving too and isn't placed yet.
      if (entry.after && below === -1 && waiting.some((other) => other.toast.key === entry.after)) {
        unplaced.push(entry);
        continue;
      }
      let index = below + 1;
      // Toasts that left together keep their order.
      while (slots[index]?.exiting) index += 1;
      slots.splice(index, 0, { toast: entry.toast, exiting: true });
    }
    // A loop can't happen, since each toast sits under one above it, but don't spin if it did.
    if (unplaced.length === waiting.length) {
      for (const entry of unplaced) slots.push({ toast: entry.toast, exiting: true });
      break;
    }
    waiting = unplaced;
  }
  return slots;
}

function prefersReducedMotion(): boolean {
  return window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false;
}
