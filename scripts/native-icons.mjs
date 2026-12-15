// Writes the Lucide icons that the GPUI shell in native/ draws as SVG files. GPUI draws an SVG as
// a mask in the element's text color, so the files keep Lucide's stroke and drop its color.
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const ICONS = [
  "archive",
  "bold",
  "check",
  "chevron-down",
  "chevrons-up-down",
  "clock-3",
  "ellipsis",
  "external-link",
  "file-text",
  "forward",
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

const iconsDir = path.resolve("node_modules/lucide-react/dist/esm/icons");

// Lucide keeps renamed icons as modules that re-export the new one, such as `bold` for `letter-b`.
async function iconData(name) {
  const file = path.join(iconsDir, `${name}.mjs`);
  const module = await import(pathToFileURL(file).href);
  if (module.__iconData) return module.__iconData;
  const alias = readFileSync(file, "utf8").match(/export \{ default \} from '\.\/([\w-]+)\.mjs'/);
  if (!alias) throw new Error(`Lucide has no icon named ${name}.`);
  return iconData(alias[1]);
}

for (const name of ICONS) {
  const __iconData = await iconData(name);
  const children = __iconData.node.map(([tag, values]) => `<${tag} ${attributes(values)}/>`);
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${children.join("")}</svg>\n`;
  writeFileSync(path.join(outDir, `${name}.svg`), svg);
}
