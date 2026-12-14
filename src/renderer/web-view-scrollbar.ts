/**
 * The overlay scrollbar of the native app's web views (the reading pane and the compose editor),
 * drawn and sized like the one GPUI draws over the conversation list and like the Electron app's
 * `OverlayScrollbar`: a thin thumb over the right edge of a scrolling element that shows while the
 * pointer is over the element or drags the thumb, and that can be dragged to scroll. WebKit's own
 * scrollbar is hidden.
 *
 * The page needs a `--muted` color.
 */
import { calculateScrollThumb } from "./scroll-thumb";

const WIDTH = 8;
const STYLE_ID = "fluxmail-overlay-scrollbar-style";
const SCROLLED = "fluxmail-overlay-scrolled";
const BAR = "fluxmail-overlay-scrollbar";

// The bar is a direct child of the element it scrolls, so `:hover` there shows it, also over a
// message frame, where the page's scripts get no pointer events. Fixed, it stays put while the
// element scrolls.
const STYLE = `
.${SCROLLED} { scrollbar-width: none; }
.${SCROLLED}::-webkit-scrollbar { display: none; }
.${BAR} {
  position: fixed;
  z-index: 2147483647;
  width: ${WIDTH}px;
  display: none;
  pointer-events: none;
  -webkit-user-select: none;
  user-select: none;
}
.${SCROLLED}:hover > .${BAR}.scrollable,
.${BAR}.scrollable.dragging {
  display: block;
}
.${BAR} > span {
  position: absolute;
  top: 0;
  right: 0;
  width: ${WIDTH}px;
  pointer-events: auto;
  cursor: default;
}
/* The drawn part, inside a clear border. A child rather than the span's own clipped background:
   WebKit can hand a moved box with only a background color to Core Animation as a plain color
   layer, and the window then drew the ends square. */
.${BAR} > span::after {
  content: "";
  position: absolute;
  inset: 2px;
  border-radius: 2px;
  background: color-mix(in srgb, var(--muted) 30%, transparent);
}
.${BAR} > span:hover::after,
.${BAR}.dragging > span::after {
  background: color-mix(in srgb, var(--muted) 48%, transparent);
}
`;

/** Puts the scrollbar on `scroller`, the document's scrolling element or one inside it. */
export function attachOverlayScrollbar(scroller: HTMLElement): void {
  const page = scroller.ownerDocument;
  if (!page.getElementById(STYLE_ID)) {
    const style = page.createElement("style");
    style.id = STYLE_ID;
    style.textContent = STYLE;
    page.head.append(style);
  }
  const isViewport = scroller === page.scrollingElement;
  scroller.classList.add(SCROLLED);
  const bar = page.createElement("div");
  bar.className = BAR;
  bar.setAttribute("aria-hidden", "true");
  const thumb = page.createElement("span");
  bar.append(thumb);
  scroller.append(bar);

  let drag: { pointerId: number; startY: number; startScrollTop: number } | undefined;
  let frame = 0;
  const update = () => {
    frame = 0;
    // A render can replace what the element holds, so the bar goes back if it was taken out.
    if (bar.parentElement !== scroller) scroller.append(bar);
    const viewport = scroller.clientHeight;
    const metrics = calculateScrollThumb(viewport, scroller.scrollHeight, scroller.scrollTop);
    bar.classList.toggle("scrollable", metrics.visible);
    if (!metrics.visible) return;
    const box = isViewport ? undefined : scroller.getBoundingClientRect();
    const top = box ? box.top + scroller.clientTop : 0;
    const right = box
      ? box.left + scroller.clientLeft + scroller.clientWidth
      : scroller.clientWidth;
    bar.style.top = `${top}px`;
    bar.style.height = `${viewport}px`;
    bar.style.left = `${right - WIDTH}px`;
    thumb.style.height = `${metrics.height}px`;
    thumb.style.top = `${metrics.top}px`;
  };
  const schedule = () => {
    if (!frame) frame = requestAnimationFrame(update);
  };

  // Scrolling anywhere can move the element, so every scroll in the page updates the bar.
  page.addEventListener("scroll", schedule, { capture: true, passive: true });
  page.defaultView?.addEventListener("resize", schedule);
  const resizes = new ResizeObserver(schedule);
  const observeChildren = () => {
    resizes.disconnect();
    resizes.observe(scroller);
    for (const child of scroller.children) if (child !== bar) resizes.observe(child);
  };
  observeChildren();
  // Content can grow without changing the size of what the element holds, such as text typed
  // into the editor, whose body keeps the viewport's height.
  new MutationObserver((records) => {
    if (records.some((record) => record.target === scroller && record.type === "childList")) {
      observeChildren();
    }
    // The bar's own updates don't count.
    if (records.some((record) => !bar.contains(record.target))) schedule();
  }).observe(scroller, { childList: true, subtree: true, characterData: true, attributes: true });

  const endDrag = (event: PointerEvent) => {
    if (thumb.hasPointerCapture(event.pointerId)) thumb.releasePointerCapture(event.pointerId);
    drag = undefined;
    bar.classList.remove("dragging");
  };
  thumb.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    thumb.setPointerCapture(event.pointerId);
    drag = {
      pointerId: event.pointerId,
      startY: event.clientY,
      startScrollTop: scroller.scrollTop,
    };
    bar.classList.add("dragging");
  });
  thumb.addEventListener("pointermove", (event) => {
    if (!drag || drag.pointerId !== event.pointerId) return;
    // The button came up where the page didn't see it, such as in another app.
    if ((event.buttons & 1) === 0) {
      endDrag(event);
      return;
    }
    const maximumScroll = scroller.scrollHeight - scroller.clientHeight;
    const maximumTravel = scroller.clientHeight - thumb.offsetHeight;
    if (maximumScroll <= 0 || maximumTravel <= 0) return;
    scroller.scrollTop = Math.max(
      0,
      Math.min(
        maximumScroll,
        drag.startScrollTop + ((event.clientY - drag.startY) * maximumScroll) / maximumTravel,
      ),
    );
  });
  thumb.addEventListener("pointerup", endDrag);
  thumb.addEventListener("pointercancel", endDrag);
  thumb.addEventListener("lostpointercapture", endDrag);
  // Keeps a press on the thumb from reaching the page, such as the editor's focus on click.
  for (const type of ["mousedown", "click"] as const) {
    thumb.addEventListener(type, (event) => event.stopPropagation());
  }
  update();
}
