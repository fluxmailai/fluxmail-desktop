import DOMPurify from "dompurify";
import { emailLinkHref } from "../../shared/external-url";
import { convertEmailToDarkMode, removeSenderDarkModeCSS } from "../email/convert-to-dark-mode";
import {
  clearQuotedHistoryMarkers,
  markQuotedHistory,
  PLAIN_TEXT_QUOTE_CLASS,
  QUOTED_HISTORY_ATTRIBUTE,
  splitQuotedText,
} from "../email/quoted-reply";
import { hasRemoteCssImage } from "../email/css-urls";
import { rewriteRemoteImageUrls } from "../email/remote-images";
import { blockTrackingPixels, type TrackingPixelDetail } from "../email/tracking-pixels";

const EMAIL_SOURCE_ATTRIBUTE = "data-fluxmail-source";
const FIXED_WIDTH_IMAGE_ATTRIBUTE = "data-fluxmail-fixed-width";
const SHOW_QUOTED_ATTRIBUTE = "data-fluxmail-show-quoted";
const LONG_LINK_TEXT_ATTRIBUTE = "data-fluxmail-long-text";
/**
 * A run of characters this long that can't wrap, such as a URL, an address or words joined by
 * non-breaking spaces, lets the link break anywhere rather than widen a table and shrink the whole
 * email. Shorter links break only between words, so a button such as "Buy" in a narrow table cell
 * keeps its word whole. The class lists only HTML's breakable spaces, so U+00A0 counts as part of
 * a run.
 */
const LONG_LINK_WORD = /[^ \t\n\r\f]{15,}/u;

export function buildEmailDocument(
  rawHtml: string,
  cidUrls: Record<string, string>,
  loadImages: boolean,
  darkMode = false,
  relayUrls?: Record<string, string>,
  collapseQuotedHistory = false,
): string {
  return buildEmailContent(rawHtml, cidUrls, loadImages, darkMode, relayUrls, collapseQuotedHistory)
    .source;
}

function buildEmailContent(
  rawHtml: string,
  cidUrls: Record<string, string>,
  loadImages: boolean,
  darkMode = false,
  relayUrls?: Record<string, string>,
  collapseQuotedHistory = false,
): {
  source: string;
  sourceId: string;
  trackingPixels: TrackingPixelDetail[];
  hasQuotedHistory: boolean;
} {
  const clean = sanitizeEmailHtml(rawHtml);
  const themedHtml = darkMode
    ? convertEmailToDarkMode(clean, {
        preserveBrands: true,
        minContrast: 4.5,
        darkBackground: "#28292c",
        lightText: "#eeeeee",
        linkColor: "#9eb7ff",
      })
    : removeSenderDarkModeCSS(clean);
  const document = new DOMParser().parseFromString(themedHtml, "text/html");
  normalizePreformattedText(document);
  const trackingReport = blockTrackingPixels(document);
  // Strip markers a sender wrote so the hiding rule below only applies to Fluxmail's own.
  clearQuotedHistoryMarkers(document.body);
  const hasQuotedHistory = collapseQuotedHistory && markQuotedHistory(document.body);
  for (const image of document.querySelectorAll("img")) {
    markFixedWidthTableImage(image);
    const source = image.getAttribute("src") || "";
    if (source.startsWith("cid:")) {
      const cid = source.slice(4).replace(/^<|>$/g, "");
      if (cidUrls[cid]) image.setAttribute("src", cidUrls[cid]);
      else image.removeAttribute("src");
      continue;
    }
    if (/^https?:/i.test(source) && !loadImages) {
      image.setAttribute("data-remote-src", source);
      image.removeAttribute("src");
      image.removeAttribute("srcset");
    }
  }
  if (loadImages) rewriteRemoteImageUrls(document, relayUrls);
  for (const link of document.querySelectorAll("a")) {
    const href = link.getAttribute("href") || "";
    const kept = emailLinkHref(href);
    if (kept === undefined) link.removeAttribute("href");
    else if (kept !== href) link.setAttribute("href", kept);
    // Set or cleared on every link, so a sender can't set it.
    link.toggleAttribute(LONG_LINK_TEXT_ATTRIBUTE, LONG_LINK_WORD.test(link.textContent ?? ""));
  }
  const relayOrigins = relayUrls
    ? [...new Set(Object.values(relayUrls).map((value) => new URL(value).origin))].join(" ")
    : "";
  const imageSources = loadImages
    ? relayUrls
      ? `data: blob: ${relayOrigins}`.trim()
      : "data: blob: https:"
    : "data: blob:";
  const csp = `default-src 'none'; script-src 'none'; object-src 'none'; frame-src 'none'; base-uri 'none'; form-action 'none'; style-src 'unsafe-inline'; img-src ${imageSources}; font-src data:; connect-src 'none'`;
  const palette = darkMode
    ? {
        background: "#28292c",
        color: "#eeeeee",
        quote: "#555555",
        muted: "#bbbbbb",
        link: "#9eb7ff",
      }
    : {
        background: "#ffffff",
        color: "#2a2a2a",
        quote: "#dddddd",
        muted: "#666666",
        link: "#315ecc",
      };
  const senderStyles = [...document.head.querySelectorAll("style")]
    .map((style) => style.outerHTML)
    .join("");
  const head = `<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta http-equiv="Content-Security-Policy" content="${csp}"><meta name="referrer" content="no-referrer"><meta name="color-scheme" content="${darkMode ? "dark" : "light"}"><style>html,body{width:100%;min-width:0;height:auto!important;margin:0!important;padding:0!important;background:${palette.background};color:${palette.color};font:14px/1.6 Inter,-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif;overflow:hidden!important;overflow-wrap:anywhere;box-sizing:border-box}#email-root{display:flow-root;width:100%;min-width:0;max-width:100%;box-sizing:border-box;transform-origin:top left;overflow-wrap:anywhere}#email-root>:first-child{margin-block-start:0!important}#email-root>:last-child{margin-block-end:0!important}a{color:${palette.link};cursor:pointer}a[${LONG_LINK_TEXT_ATTRIBUTE}]{overflow-wrap:anywhere;word-break:break-word}table{max-width:100%;overflow-wrap:break-word}td{overflow-wrap:break-word}img{border:0;max-width:100%!important;height:auto!important;object-fit:contain!important}img[${FIXED_WIDTH_IMAGE_ATTRIBUTE}]{max-width:100vw!important}blockquote{border-left:2px solid ${palette.quote};margin-left:4px;padding-left:12px;color:${palette.muted}}pre,pre code{max-width:100%;overflow-x:auto;white-space:pre-wrap;overflow-wrap:anywhere}mark[data-fluxmail-find-match]{border-radius:2px;padding:0;background:#f9d65c;color:#191919;box-shadow:0 0 0 1px rgb(132 91 0 / .16)}mark[data-fluxmail-find-match].active{background:#f39a3b;box-shadow:0 0 0 2px rgb(181 90 0 / .4)}#email-root:not([${SHOW_QUOTED_ATTRIBUTE}]) [${QUOTED_HISTORY_ATTRIBUTE}]{display:none!important}</style>${senderStyles}</head>`;
  const body = document.body.innerHTML;
  // Tag the root with a hash of the content so the component can tell this document apart from
  // the one it replaces while the frame is still navigating.
  const sourceId = hashString(`${head}\u0000${body}`);
  return {
    source: `${head}<body><div id="email-root" ${EMAIL_SOURCE_ATTRIBUTE}="${sourceId}">${body}</div></body></html>`,
    sourceId,
    trackingPixels: trackingReport.trackingPixels,
    hasQuotedHistory,
  };
}

function hashString(value: string): string {
  let hash = 0x811c9dc5;
  for (let index = 0; index < value.length; index += 1) {
    hash ^= value.charCodeAt(index);
    hash = Math.imul(hash, 0x01000193);
  }
  return (hash >>> 0).toString(36);
}

export const FIND_MATCH_ATTRIBUTE = "data-fluxmail-find-match";
const FIND_TEXT_BOUNDARY = "\u0000";
const BLOCK_TEXT_ELEMENTS = new Set([
  "ADDRESS",
  "ARTICLE",
  "ASIDE",
  "BLOCKQUOTE",
  "BODY",
  "DD",
  "DIV",
  "DL",
  "DT",
  "FIELDSET",
  "FIGCAPTION",
  "FIGURE",
  "FOOTER",
  "FORM",
  "H1",
  "H2",
  "H3",
  "H4",
  "H5",
  "H6",
  "HEADER",
  "HR",
  "LI",
  "MAIN",
  "NAV",
  "OL",
  "P",
  "PRE",
  "SECTION",
  "TABLE",
  "TBODY",
  "TD",
  "TFOOT",
  "TH",
  "THEAD",
  "TR",
  "UL",
]);

interface FindTextSegment {
  node: Text;
  start: number;
  end: number;
}

interface FindNodeRange {
  start: number;
  end: number;
  matchIndex: number;
}

export function highlightEmailMatches(document: Document, query: string): HTMLElement[] {
  clearEmailFindHighlights(document);
  if (!query) return [];
  const root = document.getElementById("email-root") ?? document.body;
  const segments: FindTextSegment[] = [];
  let searchableText = "";
  let previousNode: Text | undefined;
  let previousBlock: Element | undefined;
  const walker = document.createTreeWalker(root, document.defaultView?.NodeFilter.SHOW_TEXT ?? 4);
  let current = walker.nextNode();
  while (current) {
    const node = current as Text;
    if (node.data && isVisibleFindText(node, root)) {
      const block = findTextBlock(node, root);
      if (
        segments.length &&
        (block !== previousBlock || (previousNode && hasLineBreakBetween(previousNode, node, root)))
      )
        searchableText += FIND_TEXT_BOUNDARY;
      const start = searchableText.length;
      searchableText += node.data;
      segments.push({ node, start, end: searchableText.length });
      previousNode = node;
      previousBlock = block;
    }
    current = walker.nextNode();
  }

  const pattern = new RegExp(escapeRegularExpression(query), "giu");
  const nodeRanges = new Map<Text, FindNodeRange[]>();
  const logicalMatches = [...searchableText.matchAll(pattern)];
  let firstSegment = 0;
  logicalMatches.forEach((match, matchIndex) => {
    const matchStart = match.index;
    const matchEnd = matchStart + match[0].length;
    while (firstSegment < segments.length && segments[firstSegment].end <= matchStart)
      firstSegment += 1;
    for (
      let segmentIndex = firstSegment;
      segmentIndex < segments.length && segments[segmentIndex].start < matchEnd;
      segmentIndex += 1
    ) {
      const segment = segments[segmentIndex];
      const start = Math.max(matchStart, segment.start) - segment.start;
      const end = Math.min(matchEnd, segment.end) - segment.start;
      if (start >= end) continue;
      const ranges = nodeRanges.get(segment.node) ?? [];
      ranges.push({ start, end, matchIndex });
      nodeRanges.set(segment.node, ranges);
    }
  });

  const matches: Array<HTMLElement | undefined> = Array.from({
    length: logicalMatches.length,
  });
  for (const { node } of segments) {
    const ranges = nodeRanges.get(node);
    if (!ranges?.length) continue;
    const fragment = document.createDocumentFragment();
    let offset = 0;
    for (const range of ranges) {
      if (range.start > offset) fragment.append(node.data.slice(offset, range.start));
      const mark = document.createElement("mark");
      mark.setAttribute(FIND_MATCH_ATTRIBUTE, String(range.matchIndex));
      mark.textContent = node.data.slice(range.start, range.end);
      fragment.append(mark);
      matches[range.matchIndex] ??= mark;
      offset = range.end;
    }
    if (offset < node.data.length) fragment.append(node.data.slice(offset));
    node.replaceWith(fragment);
  }
  return matches.filter((match): match is HTMLElement => Boolean(match));
}

export function clearEmailFindHighlights(document: Document): void {
  const parents = new Set<Node>();
  for (const mark of document.querySelectorAll<HTMLElement>(`mark[${FIND_MATCH_ATTRIBUTE}]`)) {
    const parent = mark.parentNode;
    if (parent) parents.add(parent);
    mark.replaceWith(...mark.childNodes);
  }
  for (const parent of parents) parent.normalize();
}

function isVisibleFindText(node: Text, root: Element): boolean {
  let element = node.parentElement;
  while (element) {
    if (
      element.matches(`style, script, noscript, template, mark[${FIND_MATCH_ATTRIBUTE}]`) ||
      element.hasAttribute("hidden")
    )
      return false;
    const inlineStyle = (element as HTMLElement).style;
    if (
      inlineStyle.display === "none" ||
      inlineStyle.visibility === "hidden" ||
      inlineStyle.visibility === "collapse" ||
      inlineStyle.contentVisibility === "hidden"
    )
      return false;
    const computedStyle = element.ownerDocument.defaultView?.getComputedStyle(element);
    if (
      computedStyle?.display === "none" ||
      computedStyle?.visibility === "hidden" ||
      computedStyle?.visibility === "collapse" ||
      computedStyle?.contentVisibility === "hidden"
    )
      return false;
    if (element === root) break;
    element = element.parentElement;
  }
  const parent = node.parentElement;
  if (parent && typeof parent.checkVisibility === "function") {
    try {
      return parent.checkVisibility({
        checkOpacity: true,
        checkVisibilityCSS: true,
      });
    } catch {
      // Older Chromium versions may expose checkVisibility without supporting its options.
      return parent.checkVisibility();
    }
  }
  return true;
}

function findTextBlock(node: Text, root: Element): Element {
  let element = node.parentElement;
  while (element && element !== root) {
    const display =
      element.ownerDocument.defaultView?.getComputedStyle(element).display ||
      (element as HTMLElement).style.display;
    if (
      display
        ? display !== "contents" && !display.startsWith("inline")
        : BLOCK_TEXT_ELEMENTS.has(element.tagName)
    )
      return element;
    element = element.parentElement;
  }
  return root;
}

function hasLineBreakBetween(left: Text, right: Text, root: Element): boolean {
  let current: Node | null = left;
  while ((current = nextNode(current, root))) {
    if (current === right) return false;
    if (current.nodeType === 1 && (current as Element).tagName === "BR") return true;
  }
  return false;
}

function nextNode(node: Node, root: Element): Node | null {
  if (node.firstChild) return node.firstChild;
  let current: Node | null = node;
  while (current && current !== root) {
    if (current.nextSibling) return current.nextSibling;
    current = current.parentNode;
  }
  return null;
}

function escapeRegularExpression(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/**
 * Adds the scheme to a link written as a bare website address, such as `href="example.com/menu"`,
 * before DOMPurify checks it: its URI pattern would drop one with a port, path or digit.
 */
function schemeBareLink(node: Element, data: { attrName: string; attrValue: string }): void {
  if (node.nodeName !== "A" || data.attrName !== "href") return;
  const kept = emailLinkHref(data.attrValue);
  if (kept !== undefined) data.attrValue = kept;
}

function sanitizeEmailHtml(rawHtml: string): string {
  DOMPurify.addHook("uponSanitizeAttribute", schemeBareLink);
  try {
    return sanitizeWithHooks(rawHtml);
  } finally {
    DOMPurify.removeHook("uponSanitizeAttribute", schemeBareLink);
  }
}

function sanitizeWithHooks(rawHtml: string): string {
  return DOMPurify.sanitize(rawHtml, {
    WHOLE_DOCUMENT: true,
    USE_PROFILES: { html: true },
    FORBID_TAGS: [
      "script",
      "iframe",
      "object",
      "embed",
      "form",
      "input",
      "button",
      "video",
      "audio",
    ],
    FORBID_ATTR: ["srcdoc"],
    ALLOWED_URI_REGEXP:
      /^(?:(?:https?|mailto|tel|cid|data|blob):|[^a-z]|[a-z+.-]+(?:[^a-z+.-:]|$))/i,
  });
}

export function applyContentScaling(document: Document, containerWidth: number): number {
  const root = document.getElementById("email-root");
  if (!root || containerWidth <= 0) return 1;
  root.style.transform = "none";
  // Reading offsetWidth makes the browser lay out the untransformed email before it's measured.
  // oxlint-disable-next-line typescript/no-meaningless-void-operator
  void root.offsetWidth;
  const naturalWidth = root.scrollWidth;
  if (naturalWidth <= containerWidth) return 1;
  const scale = containerWidth / naturalWidth;
  root.style.transform = `scale(${scale})`;
  return scale;
}

// Chromium lets a percentage max-width shrink an image in an auto-sized table cell to almost
// nothing, so images with a pixel width get a viewport cap instead. Sender stylesheets can still
// resize them.
function markFixedWidthTableImage(image: HTMLImageElement): void {
  if (!image.closest("td, th")) return;
  const width = (image.style.width || image.getAttribute("width") || "")
    .trim()
    .match(/^(\d+(?:\.\d+)?)(?:px)?$/i)?.[1];
  if (width && Number(width) > 0) image.setAttribute(FIXED_WIDTH_IMAGE_ATTRIBUTE, "");
}

function normalizePreformattedText(document: Document): void {
  for (const element of document.querySelectorAll<HTMLElement>("[style]")) {
    if (element.closest("pre, code")) continue;
    // Only a declaration that names white-space, or spells it with escapes, can make it `pre`, so
    // the rest skip CSS parsing.
    if (!/white-space|\\/i.test(element.getAttribute("style") ?? "")) continue;
    const whiteSpace = element.style.whiteSpace.toLowerCase();
    if (whiteSpace === "pre") element.style.whiteSpace = "pre-wrap";
  }
}

export function setQuotedHistoryVisibility(document: Document, visible: boolean): void {
  document.getElementById("email-root")?.toggleAttribute(SHOW_QUOTED_ATTRIBUTE, visible);
}

/** Converts a plain-text body, wrapping its quoted history when `quotes` asks for it. */
export function textToHtml(value: string, quotes?: { reply: boolean }): string {
  const split = quotes && splitQuotedText(value, quotes);
  if (!split) return preformatted(value);
  // A line break between the parts keeps a blank line around the quote once it is open, without
  // starting the message with an empty line while it is hidden.
  return (
    (split.body ? preformatted(split.body) : "") +
    `<div class="${PLAIN_TEXT_QUOTE_CLASS}" style="white-space:pre-wrap">${split.body ? "\n" : ""}${escapeHtml(split.quoted)}${!split.body && split.after ? "\n" : ""}</div>` +
    (split.after ? preformatted(split.body ? `\n${split.after}` : split.after) : "")
  );
}

function preformatted(value: string): string {
  return `<div style="white-space:pre-wrap">${escapeHtml(value)}</div>`;
}

function escapeHtml(value: string): string {
  return value.replace(
    /[&<>]/g,
    (character) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[character]!,
  );
}

export function hasRemoteImages(value: string): boolean {
  const document = new DOMParser().parseFromString(sanitizeEmailHtml(value), "text/html");
  blockTrackingPixels(document);
  const imageAttributes = [...document.querySelectorAll("img, source, svg image, [background]")]
    .flatMap((element) => [
      element.getAttribute("src"),
      element.getAttribute("srcset"),
      element.getAttribute("href"),
      element.getAttribute("xlink:href"),
      element.getAttribute("background"),
    ])
    .filter((source): source is string => Boolean(source));
  const css = [
    ...[...document.querySelectorAll("[style]")].map(
      (element) => element.getAttribute("style") ?? "",
    ),
    ...[...document.querySelectorAll("style")].map((style) => style.textContent || ""),
  ];
  return imageAttributes.some((source) => /https?:\/\//i.test(source)) || hasRemoteCssImage(css);
}
