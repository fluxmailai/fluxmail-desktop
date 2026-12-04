import { useLayoutEffect, useRef, type ReactNode } from "react";

/** How long after the list's order changes a row that moves or appears is animated. */
const CHANGE_WINDOW_MS = 300;
const MOVE_DURATION_MS = 280;
const ENTER_DURATION_MS = 220;
const EASING = "cubic-bezier(0.2, 0, 0, 1)";

/**
 * Remembers where each rendered row of a virtualized list sat, so a row that moves when the list
 * reorders, such as a conversation rising after a reply, slides to its new place instead of
 * jumping there.
 */
export interface ListMotion {
  /** Each rendered row's offset from the top of the list's content. */
  positions: Map<string, number>;
  order: string[];
  /** The order before the latest change, by key. */
  previousIndex: Map<string, number>;
  previousLength: number;
  context: string | undefined;
  changedAt: number;
  scroller: HTMLElement | null;
}

export function useListMotion(
  context: string,
  keys: readonly string[],
  scroller: HTMLElement | null,
): ListMotion {
  const motion = useRef<ListMotion>({
    positions: new Map(),
    order: [],
    previousIndex: new Map(),
    previousLength: 0,
    context: undefined,
    changedAt: -Infinity,
    scroller: null,
  }).current;
  motion.scroller = scroller;
  // This runs during render, so rows know about the change by the time their layout effects run,
  // whichever commit the virtualized list renders the new order in.
  if (context !== motion.context) {
    motion.context = context;
    motion.positions.clear();
    motion.order = [...keys];
    motion.changedAt = -Infinity;
  } else if (!sameOrder(motion.order, keys)) {
    // A first page after an empty list is a load, and emptying a list to load another isn't a
    // change to animate either.
    if (motion.order.length && keys.length) {
      motion.previousIndex = new Map(motion.order.map((key, index) => [key, index]));
      motion.previousLength = motion.order.length;
      motion.changedAt = performance.now();
    }
    motion.order = [...keys];
  }
  return motion;
}

export function ListMotionItem({
  motion,
  itemKey,
  index,
  children,
}: {
  motion: ListMotion;
  itemKey: string;
  index: number;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const element = ref.current;
    // Measure the list's own item box, which this row's animation doesn't move.
    const item = element?.parentElement;
    const scroller = motion.scroller;
    if (!element || !item || !scroller) return;
    const scrollerTop = scroller.getBoundingClientRect().top;
    const top = item.getBoundingClientRect().top - scrollerTop + scroller.scrollTop;
    const previous = motion.positions.get(itemKey);
    motion.positions.set(itemKey, top);
    if (performance.now() - motion.changedAt > CHANGE_WINDOW_MS || !canAnimate(element)) return;
    if (previous !== undefined) {
      if (Math.abs(previous - top) >= 1) slide(element, previous - top, scroller.clientHeight);
      return;
    }
    const previousIndex = motion.previousIndex.get(itemKey);
    if (previousIndex !== undefined) {
      // The row moved from outside the rendered range. Bring it in from the edge it left by.
      const viewTop = scroller.scrollTop;
      const fromBelow = previousIndex > index;
      const edge = fromBelow ? viewTop + scroller.clientHeight : viewTop - item.offsetHeight;
      const offset = fromBelow ? Math.max(0, edge - top) : Math.min(0, edge - top);
      slide(element, offset, scroller.clientHeight);
    } else if (index < motion.previousLength) {
      // Rows added past the old end are a loaded page, so only rows added within the list fade in.
      enter(element);
    }
  });
  useLayoutEffect(
    () => () => {
      motion.positions.delete(itemKey);
    },
    [itemKey, motion],
  );
  return (
    <div ref={ref} className="list-motion-item">
      {children}
    </div>
  );
}

function slide(element: HTMLElement, offset: number, limit: number): void {
  // Continue from where a running animation has the row now.
  const current =
    element.getBoundingClientRect().top - element.parentElement!.getBoundingClientRect().top;
  for (const animation of element.getAnimations()) animation.cancel();
  const from = Math.max(-limit, Math.min(limit, offset + current));
  if (Math.abs(from) < 1) return;
  // A row rising passes over the rows moving down to make room, so it is drawn above them.
  element.classList.toggle("list-motion-rising", from > 0);
  const animation = element.animate(
    [{ transform: `translateY(${from}px)` }, { transform: "translateY(0)" }],
    { duration: MOVE_DURATION_MS, easing: EASING },
  );
  // A canceled slide rejects here, and still drops the class.
  void animation.finished
    .catch(() => undefined)
    .finally(() => element.classList.remove("list-motion-rising"));
}

function enter(element: HTMLElement): void {
  for (const animation of element.getAnimations()) animation.cancel();
  element.classList.remove("list-motion-rising");
  element.animate(
    [
      { opacity: 0, transform: "translateY(-6px)" },
      { opacity: 1, transform: "translateY(0)" },
    ],
    { duration: ENTER_DURATION_MS, easing: EASING },
  );
}

function canAnimate(element: HTMLElement): boolean {
  if (typeof element.animate !== "function" || typeof element.getAnimations !== "function")
    return false;
  return !window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
}

function sameOrder(left: readonly string[], right: readonly string[]): boolean {
  return left.length === right.length && left.every((key, index) => key === right[index]);
}
