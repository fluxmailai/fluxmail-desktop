import { it } from "vitest";
it("waits for leftovers", async () => { await new Promise((r) => setTimeout(r, 300)); });
