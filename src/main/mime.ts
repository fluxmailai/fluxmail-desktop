/** A MIME type that is safe to put in a data URL, or `application/octet-stream`. */
export function safeMimeType(value: string): string {
  return /^[a-z0-9.+-]+\/[a-z0-9.+-]+$/i.test(value) ? value : "application/octet-stream";
}
