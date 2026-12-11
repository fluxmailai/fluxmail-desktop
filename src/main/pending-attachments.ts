import { randomUUID } from "node:crypto";
import { readFile, stat } from "node:fs/promises";
import path from "node:path";
import type { AttachmentInput } from "@fluxmail/core";
import type { ComposeAttachment } from "../shared/contracts";

/** What the store needs from the mail runtime. */
export interface AttachmentSource {
  maxAttachmentBytes(): number;
  attachment(
    accountId: string,
    messageId: string,
    attachmentId: string,
  ): Promise<{ content: Buffer; meta: { filename: string; mimeType: string } }>;
}

interface PendingAttachment {
  path?: string;
  content?: Buffer;
  filename: string;
  mimeType: string;
  sizeBytes: number;
  contentId?: string;
  disposition?: "inline" | "attachment";
}

/**
 * Files the composer holds by token until a message is saved or sent: files the user picked,
 * read from disk when used, and attachments of a saved message, downloaded up front. The
 * renderer only ever sees tokens, so it can't name a file to send.
 */
export class PendingAttachments {
  #generation = 0;
  readonly #pending = new Map<string, PendingAttachment>();

  constructor(private readonly source: () => AttachmentSource) {}

  /** Changes on every reset. A pick that started before a reset adds nothing. */
  get generation(): number {
    return this.#generation;
  }

  /** Adds files the user chose, checking each against the size limit. */
  async addFiles(filePaths: string[], generation = this.#generation): Promise<ComposeAttachment[]> {
    if (filePaths.length > 20) throw new Error("You can attach up to 20 files at a time.");
    const attachments = await Promise.all(
      filePaths.map(async (filePath) => {
        const file = await stat(filePath);
        const maximum = this.source().maxAttachmentBytes();
        if (file.size > maximum)
          throw new Error(
            `This attachment is larger than Fluxmail's ${formatBytes(maximum)} limit.`,
          );
        return {
          path: filePath,
          filename: path.basename(filePath),
          mimeType: mimeTypeFor(filePath),
          sizeBytes: file.size,
        };
      }),
    );
    if (generation !== this.#generation) return [];
    return attachments.map((attachment) => this.#add(attachment));
  }

  /** Downloads a saved message's attachments, so a draft or forward can send them again. */
  async prepare(input: {
    accountId: string;
    messageId: string;
    attachments: Array<{
      id: string;
      contentId?: string;
      disposition?: "inline" | "attachment";
    }>;
  }): Promise<ComposeAttachment[]> {
    const generation = this.#generation;
    const downloaded = await Promise.all(
      input.attachments.map(async (attachment) => {
        const result = await this.source().attachment(
          input.accountId,
          input.messageId,
          attachment.id,
        );
        return {
          content: result.content,
          filename: result.meta.filename,
          mimeType: result.meta.mimeType,
          sizeBytes: result.content.byteLength,
          ...(attachment.contentId ? { contentId: attachment.contentId } : {}),
          ...(attachment.disposition ? { disposition: attachment.disposition } : {}),
        };
      }),
    );
    if (generation !== this.#generation) return [];
    return downloaded.map((pending) => this.#add(pending));
  }

  release(tokens: string[]): void {
    for (const token of tokens) this.#pending.delete(token);
  }

  /** Reads an attachment for the mail runtime to send. */
  async resolve(attachment: ComposeAttachment): Promise<AttachmentInput> {
    const pending = this.#pending.get(attachment.token);
    if (!pending || pending.filename !== attachment.filename)
      throw new Error("One of the attachments is no longer available.");
    const content = pending.content ?? (pending.path ? await readFile(pending.path) : undefined);
    if (!content) throw new Error("One of the attachments is no longer available.");
    if (content.byteLength > this.source().maxAttachmentBytes())
      throw new Error("One of the attachments is now too large to send.");
    return {
      filename: pending.filename,
      mimeType: pending.mimeType,
      content: content.toString("base64"),
      ...(pending.contentId ? { contentId: pending.contentId } : {}),
      ...(pending.disposition ? { disposition: pending.disposition } : {}),
    };
  }

  /** Forgets every token, such as when the window that held them goes away. */
  reset(): void {
    this.#generation += 1;
    this.#pending.clear();
  }

  #add(pending: PendingAttachment): ComposeAttachment {
    const token = randomUUID();
    this.#pending.set(token, pending);
    return {
      token,
      filename: pending.filename,
      mimeType: pending.mimeType,
      sizeBytes: pending.sizeBytes,
      ...(pending.contentId ? { contentId: pending.contentId } : {}),
      ...(pending.disposition ? { disposition: pending.disposition } : {}),
    };
  }
}

function mimeTypeFor(filePath: string): string {
  const extension = path.extname(filePath).toLowerCase();
  const types: Record<string, string> = {
    ".pdf": "application/pdf",
    ".png": "image/png",
    ".jpg": "image/jpeg",
    ".jpeg": "image/jpeg",
    ".gif": "image/gif",
    ".txt": "text/plain",
    ".csv": "text/csv",
    ".html": "text/html",
    ".zip": "application/zip",
    ".docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  };
  return types[extension] ?? "application/octet-stream";
}

function formatBytes(bytes: number): string {
  return bytes >= 1024 * 1024
    ? `${Math.floor(bytes / 1024 / 1024)} MB`
    : `${Math.floor(bytes / 1024)} KB`;
}
