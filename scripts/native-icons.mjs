// Writes the Lucide icons that the GPUI shell in native/ draws as SVG files. GPUI draws an SVG as
// a mask in the element's text color, so the files keep Lucide's stroke and drop its color.
import { writeFileSync } from "node:fs";
import path from "node:path";
import * as lucide from "lucide";

const ICONS = [
  "archive",
  "bold",
  "check",
  "chevron-down",
  "chevrons-up-down",
  "clock-3",
  "download",
  "ellipsis",
  "external-link",
  "file-text",
  "forward",
  "image",
  "inbox",
  "italic",
  "link",
  "list",
  "list-ordered",
  "mail",
  "mail-open",
  "minus",
  "monitor",
  "moon",
  "panel-left",
  "paperclip",
  "pencil",
  "redo-2",
  "refresh-cw",
  "reply",
  "reply-all",
  "search",
  "send",
  "settings",
  "shield-exclamation-point",
  "star",
  "sun",
  "tag",
  "trash",
  "underline",
  "undo-2",
  "x",
];
const outDir = path.resolve("native/assets/icons");

function attributes(values) {
  return Object.entries(values)
    .filter(([name]) => name !== "key")
    .map(([name, value]) => `${name}="${value}"`)
    .join(" ");
}

const icons = new Map(Object.entries(lucide));

// Lucide exports each icon under its PascalCase name, and keeps renamed icons under their old
// names, such as `Bold` for `LetterB`.
function iconNode(name) {
  const exportName = name.replace(/(^|-)(\w)/g, (_, _dash, letter) => letter.toUpperCase());
  const node = icons.get(exportName);
  // A missing name, not a value of the wrong type.
  // oxlint-disable-next-line unicorn/prefer-type-error
  if (!Array.isArray(node)) throw new Error(`Lucide has no icon named ${name}.`);
  return node;
}

for (const name of ICONS) {
  const children = iconNode(name).map(([tag, values]) => `<${tag} ${attributes(values)}/>`);
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${children.join("")}</svg>\n`;
  writeFileSync(path.join(outDir, `${name}.svg`), svg);
}
