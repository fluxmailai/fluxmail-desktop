import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { PendingAttachments, type AttachmentSource } from "../src/main/pending-attachments";

let directory: string;
let maximum = 1024;
const source: AttachmentSource = {
  maxAttachmentBytes: () => maximum,
  attachment: async (_accountId, _messageId, attachmentId) => ({
    content: Buffer.from(`content of ${attachmentId}`),
    meta: { filename: `${attachmentId}.txt`, mimeType: "text/plain" },
  }),
};

beforeEach(async () => {
  directory = await mkdtemp(path.join(tmpdir(), "fluxmail-attachments-"));
  maximum = 1024;
});

afterEach(async () => {
  await rm(directory, { recursive: true, force: true });
});

async function file(name: string, content: string): Promise<string> {
  const filePath = path.join(directory, name);
  await writeFile(filePath, content);
  return filePath;
}

describe("PendingAttachments", () => {
  it("holds a picked file by token and reads it when sent", async () => {
    const store = new PendingAttachments(() => source);
    const [attachment] = await store.addFiles([await file("notes.pdf", "hello")]);
    expect(attachment).toMatchObject({
      filename: "notes.pdf",
      mimeType: "application/pdf",
      sizeBytes: 5,
    });
    await expect(store.resolve(attachment!)).resolves.toEqual({
      filename: "notes.pdf",
      mimeType: "application/pdf",
      content: Buffer.from("hello").toString("base64"),
    });
  });

  it("refuses a file over the size limit", async () => {
    maximum = 2048;
    const store = new PendingAttachments(() => source);
    await expect(store.addFiles([await file("big.bin", "x".repeat(4096))])).rejects.toThrow(
      "This attachment is larger than Fluxmail's 2 KB limit.",
    );
  });

  it("refuses more than 20 files at a time", async () => {
    const store = new PendingAttachments(() => source);
    const paths = Array.from({ length: 21 }, (_, index) => path.join(directory, `${index}`));
    await expect(store.addFiles(paths)).rejects.toThrow("You can attach up to 20 files at a time.");
  });

  it("downloads a saved message's attachments with their inline details", async () => {
    const store = new PendingAttachments(() => source);
    const [attachment] = await store.prepare({
      accountId: "account",
      messageId: "message",
      attachments: [{ id: "logo", contentId: "logo@example", disposition: "inline" }],
    });
    await expect(store.resolve(attachment!)).resolves.toEqual({
      filename: "logo.txt",
      mimeType: "text/plain",
      content: Buffer.from("content of logo").toString("base64"),
      contentId: "logo@example",
      disposition: "inline",
    });
  });

  it("forgets released tokens, renamed tokens and everything after a reset", async () => {
    const store = new PendingAttachments(() => source);
    const [first, second, third] = await store.addFiles([
      await file("a.txt", "a"),
      await file("b.txt", "b"),
      await file("c.txt", "c"),
    ]);
    store.release([first!.token]);
    await expect(store.resolve(first!)).rejects.toThrow("no longer available");
    await expect(store.resolve({ ...second!, filename: "other.txt" })).rejects.toThrow(
      "no longer available",
    );
    store.reset();
    await expect(store.resolve(third!)).rejects.toThrow("no longer available");
  });

  it("adds nothing for a pick that started before a reset", async () => {
    const store = new PendingAttachments(() => source);
    const generation = store.generation;
    store.reset();
    await expect(store.addFiles([await file("late.txt", "late")], generation)).resolves.toEqual([]);
  });
});
