const EXTERNAL_PROTOCOLS = new Set(["http:", "https:", "mailto:"]);

/**
 * An address with no scheme: a host, then an optional port, path, query or fragment. The host
 * holds nothing that would make a URL parser read part of it as a user name or a path.
 */
const BARE_ADDRESS = /^[^\s/\\?#@:]+(?::\d{1,5})?(?:[/?#]\S*)?$/;

/**
 * Generic top-level domains that a bare website address in mail uses. A relative file link such
 * as `invoice.zip` or `report.docx` looks like a host name too, so a last label outside this list
 * and the country codes isn't taken for a website.
 */
const GENERIC_TOP_LEVEL_DOMAINS = new Set(
  (
    "academy agency app art asia bank biz blog build business cafe care church city cloud club " +
    "codes com company consulting coop dental design dev digital education email energy estate " +
    "edu events family finance fitness foundation fund global gov group health homes house info " +
    "insurance int jobs law legal life live llc ltd management market media menu mil mobi money " +
    "museum name net network news nyc one online org page partners photography pro properties " +
    "property realty rentals restaurant school services shop site software solutions space " +
    "store studio support systems team tech tel today travel university vip website works " +
    "world xyz"
  ).split(" "),
);

/**
 * Two-letter country codes that are also common file types, as in `README.md` or `setup.sh`,
 * which a relative link names more often than a website.
 */
const FILE_LIKE_COUNTRY_CODES = new Set(["md", "ps", "py", "sh"]);

function isWebsiteTopLevelDomain(label: string): boolean {
  if (/^[a-z]{2}$/.test(label)) return !FILE_LIKE_COUNTRY_CODES.has(label);
  // An internationalized one, such as `рф`, in the form a URL parser gives it.
  return GENERIC_TOP_LEVEL_DOMAINS.has(label) || label.startsWith("xn--");
}

export function parseExternalUrl(rawUrl: string): URL | undefined {
  try {
    const url = new URL(rawUrl);
    return EXTERNAL_PROTOCOLS.has(url.protocol) ? url : undefined;
  } catch {
    return undefined;
  }
}

/**
 * The `href` a link in an email keeps: its own when it is a web or email address, a website's
 * address with `http://` added when it has no scheme, as in `href="example.com"`, or `undefined`
 * when it opens neither. Some mail tools write a site's address with no scheme, and other mail
 * apps open it as a website over HTTP, which the site or the browser can move to HTTPS.
 */
export function emailLinkHref(href: string): string | undefined {
  if (parseExternalUrl(href)) return href;
  const address = href.trim();
  if (!BARE_ADDRESS.test(address)) return undefined;
  const url = parseExternalUrl(`http://${address}`);
  // The parsed host: lowercase, internationalized labels encoded, and any trailing dot kept.
  const labels = url?.hostname.replace(/\.$/, "").split(".") ?? [];
  const topLevelDomain = labels.at(-1);
  if (labels.length < 2 || !topLevelDomain || !isWebsiteTopLevelDomain(topLevelDomain))
    return undefined;
  return url?.toString();
}
