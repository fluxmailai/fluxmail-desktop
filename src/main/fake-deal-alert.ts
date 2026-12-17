/**
 * A price alert laid out like a real one that drew badly in the reader: a dark table layout whose
 * `<style>` pins `html` and `body` to the frame's height and fixes every table's layout, banners
 * with no height that grow as they load, and a 44px column holding a "Buy" button that needs a
 * pixel or two more. Fake mail only, with made-up stores and reserved domains.
 */

const SITE = "https://deals.example.com";
const BANNER_CID = "deal-banner@deals.example.com";

interface Deal {
  cut: number;
  price: string;
  store: string;
  voucher?: string;
}

interface Game {
  name: string;
  low: string;
  deals: Deal[];
}

const GAMES: Game[] = [
  {
    name: "Harbor Diver",
    low: "$7.10",
    deals: [
      { cut: 62, price: "$7.59", store: "Pixel Market" },
      { cut: 55, price: "$8.96", store: "Game Depot US" },
      { cut: 55, price: "$9.00", store: "Playhouse", voucher: "FALL" },
      { cut: 55, price: "$9.00", store: "Planet Games", voucher: "HOLIDAYS" },
      { cut: 55, price: "$9.56", store: "Game Depot DE" },
      { cut: 55, price: "$9.56", store: "Game Depot FR" },
      { cut: 55, price: "$9.76", store: "Game Depot UK" },
      { cut: 50, price: "$9.99", store: "Window Store" },
      { cut: 50, price: "$9.99", store: "Win Games" },
      { cut: 50, price: "$9.99", store: "Player Land" },
    ],
  },
  {
    name: "Moth Lantern",
    low: "$7.88",
    deals: [
      { cut: 67, price: "$8.31", store: "Playhouse", voucher: "FALL" },
      { cut: 66, price: "$8.33", store: "Game Depot DE" },
      { cut: 66, price: "$8.45", store: "Game Depot US" },
      { cut: 64, price: "$8.99", store: "Player Land" },
      { cut: 60, price: "$9.99", store: "Pixel Market" },
    ],
  },
  {
    name: "Tango Protocol",
    low: "$4.06",
    deals: [
      { cut: 78, price: "$4.49", store: "Player Land" },
      { cut: 77, price: "$4.50", store: "Playhouse", voucher: "FALL" },
      { cut: 77, price: "$4.50", store: "Gate Games", voucher: "DEALS" },
    ],
  },
  {
    name: "Wasteland Crossing",
    low: "$5.19",
    deals: [{ cut: 70, price: "$11.99", store: "Window Store" }],
  },
  {
    name: "Mana Trials",
    low: "$14.99",
    deals: [{ cut: 70, price: "$14.99", store: "Window Store" }],
  },
];

const HEAD_STYLE =
  ":root{color-scheme:dark;supported-color-schemes:dark}body,html{margin:0 auto !important;padding:0 !important;height:100% !important;width:100% !important}*{-ms-text-size-adjust:100%;-webkit-text-size-adjust:100%}table,td{mso-table-lspace:0 !important;mso-table-rspace:0 !important}table{border-spacing:0 !important;border-collapse:collapse !important;table-layout:fixed !important;margin:0 auto !important}a{text-decoration:none}.button-a-secondary:hover,.button-td-secondary:hover{background:#414458 !important}";

function slug(value: string): string {
  return value.toLowerCase().replace(/[^a-z0-9]+/g, "-");
}

function dealRow(deal: Deal, link: string): string {
  const voucher = deal.voucher
    ? `<p style="color:#f3f3f3;margin:0"> ${deal.voucher} <p style="margin:0;color:#b3b3b3;text-transform:uppercase;font-size:10px"> Voucher `
    : "";
  return (
    `<tr><td valign="middle" align="left" width="70px" style="padding-bottom:1px"><a class="button-a button-a-high" href="${link}" style="display:block;background:#3090ce;font-family:Arial, sans-serif;font-size:18px;line-height:20px;text-decoration:none;text-align:center;padding:8px 10px;color:#f3f3f3"> -${deal.cut}% </a>` +
    `<td valign="middle" align="left" width="130px" style="padding:2px 10px;font-family:Arial, sans-serif;font-size:14px;line-height:15px;color:#f3f3f3"><a href="${link}" style="color:#f3f3f3;text-decoration:none;margin:0;padding:0;font-size:15px;line-height:15px"> ${deal.price}<br><span style="margin:0;color:#b3b3b3;font-size:12px">${deal.store}</span></a>` +
    `<td valign="middle" align="right" style="padding:2px 10px;font-family:Arial, sans-serif;font-size:14px;line-height:13px;color:#f3f3f3">${voucher}` +
    `<td align="right" width="44px"><table align="right" role="presentation" cellspacing="0" cellpadding="0" border="0"><tr><td class="button-td button-td-secondary" style="background:#2b2d3b;border-radius:2px;text-align:center"><a class="button-a button-a-secondary" href="${link}" style="background:#2b2d3b;font-family:Arial, sans-serif;font-size:14px;text-decoration:none;padding:7px 10px;color:#f3f3f3;border:0;border-radius:2px;display:block;text-align:center"> Buy </a></table>`
  );
}

function gameRows(game: Game): string {
  const page = `${SITE}/game/${slug(game.name)}/`;
  const deals = game.deals
    .map((deal, index) => dealRow(deal, `${SITE}/go/${slug(game.name)}-${index}/`))
    .join("");
  return (
    `<tr><td><a href="${page}" style="text-decoration:none;border:0"><img src="cid:${BANNER_CID}" width="600" height="" alt="" border="0" style="width:100%;max-width:600px;height:auto;margin:auto;display:block" class="g-img"></a>` +
    `<tr><td valign="top" style="padding:10px 20px 20px 20px"><table role="presentation" border="0" cellpadding="0" cellspacing="0" width="100%"><tr><td style="padding-bottom: 10px"><h2 style="font-family: Arial, sans-serif;font-weight: normal;margin: 0;font-size: 18px;line-height: 20px;color: #f3f3f3"><a href="${page}" style="color:#f3f3f3"> ${game.name} </a></h2><p style="font-family: Arial, sans-serif;font-size: 12px;line-height: 15px;color: #b3b3b3;margin-top: 2px;margin-bottom: 0;"> Historical low: ${game.low} ` +
    `<td align="right" valign="middle" width="120px" style="padding-bottom: 10px"><table align="right" role="presentation" cellspacing="0" cellpadding="0" border="0"><tr><td class="button-td button-td-primary" style="background:#3b4168;border-radius:2px"><a class="button-a button-a-primary" href="${page}" style="background:#3b4168;font-family:Arial, sans-serif;font-size:15px;line-height:15px;text-decoration:none;padding:7px 10px;color:#f3f3f3;border:0;border-radius:2px;display:block"> View deals </a></table></table>` +
    `<table role="presentation" border="0" cellpadding="0" cellspacing="0" width="100%">${deals}</table>` +
    `<tr><td aria-hidden="true" height="40" style="font-size:0;line-height:0;"> &nbsp; `
  );
}

export const DEAL_ALERT_HTML =
  `<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width"><meta name="color-scheme" content="dark"><title>Price alert</title><style>${HEAD_STYLE}</style>` +
  `<body width="100%" style="margin:0;padding:0 !important;background-color:#1a1b23"><center role="article" aria-roledescription="email" lang="en" style="width:100%;background-color: #1a1b23"><div style="max-width:600px;margin:0 auto" class="email-container"><table align="center" role="presentation" cellspacing="0" cellpadding="0" border="0" width="100%" style="background-color:#1c1d26">` +
  `<tr><td align="right" style="padding: 0 20px 15px 0;background-color:#1a1b23"><a href="${SITE}/alerts/" style="font-family:Arial, sans-serif;color:#b3b3b3;text-decoration:none;font-size:10px">View as a Web Page</a>` +
  GAMES.map(gameRows).join("") +
  `<tr><td style="padding:20px;font-family:Arial, sans-serif;font-size:12px;text-align:center;color:#f3f3f3"><p style="margin: 0;color: #b3b3b3"> End of your price alert. </table></div></center>`;

export const DEAL_ALERT_BANNER = {
  contentId: BANNER_CID,
  // A 600×280 PNG of blue and yellow bands.
  base64:
    "iVBORw0KGgoAAAANSUhEUgAAAlgAAAEYCAIAAAAPtB96AAADh0lEQVR42u3VMQ3AMAwAwUIyioAwpszGFCTFURAe2sonHYJf/oosABjrkgAAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwQAIwSA5gjXPgAwlhECYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQAYIQA0B1hZAHAWEYIgBECgBECgBECgBECgBECgBECgBECgBECgBECgBECgBECgBECgBECgBECgBECgBECgBECgBECgBECwMdHeJ8EgLGMEAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBAAjBMAIVQDACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHACAHg5RFGFgCMZYQAGCEAGCEAGCEAGCEAGCEAGCEAGCEAGCEAGCEAGCEAGCEAGCEAGCEAGCEAGCEAGCEAGCEAGCEA/GGEax8AGMsIATBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCADBCAOiOMLIAYCwjBMAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAcAIAaDpAaqQqY6GZjGlAAAAAElFTkSuQmCC",
};
