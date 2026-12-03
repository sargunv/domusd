import type { AgentAttachment } from "./api";

/** Image types the steward accepts. */
export const ATTACHMENT_TYPES: readonly string[] = [
  "image/png",
  "image/jpeg",
  "image/webp",
  "image/gif",
];

export const MAX_ATTACHMENTS = 4;
export const MAX_ATTACHMENT_BYTES = 4 * 1024 * 1024;

/** An image waiting in the composer, with a data URL for its thumbnail. */
export type DraftAttachment = AgentAttachment & {
  id: string;
  name: string;
  url: string;
};

/**
 * Sorts dropped, pasted or picked files into those the composer can take
 * and plain reasons for the rest, given how many are attached already.
 */
export function admitFiles(
  files: readonly { name: string; type: string; size: number }[],
  existing: number,
): { accepted: number[]; rejected: string[] } {
  const accepted: number[] = [];
  const rejected: string[] = [];
  files.forEach((file, index) => {
    const name = file.name || "Pasted image";
    if (!ATTACHMENT_TYPES.includes(file.type)) {
      rejected.push(`${name} isn't a PNG, JPEG, WebP or GIF image.`);
    } else if (file.size > MAX_ATTACHMENT_BYTES) {
      rejected.push(`${name} is larger than 4 MB.`);
    } else if (existing + accepted.length >= MAX_ATTACHMENTS) {
      rejected.push(`${name} wasn't added; a message holds up to 4 images.`);
    } else {
      accepted.push(index);
    }
  });
  return { accepted, rejected };
}

/** Splits a `data:` URL into its media type and raw base64. */
export function splitDataUrl(
  url: string,
): { media_type: string; data_base64: string } | null {
  const match = /^data:([^;,]+);base64,(.*)$/s.exec(url);
  if (match === null) {
    return null;
  }
  const [, mediaType, data] = match;
  return mediaType && data
    ? { media_type: mediaType, data_base64: data }
    : null;
}

/** A thumbnail URL for a stored attachment. */
export function attachmentUrl(attachment: AgentAttachment): string {
  return `data:${attachment.media_type};base64,${attachment.data_base64}`;
}

let counter = 0;

/** Reads an image file into a composer attachment. */
export function readAttachment(file: File): Promise<DraftAttachment> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.addEventListener("load", () => {
      const url = typeof reader.result === "string" ? reader.result : "";
      const parts = splitDataUrl(url);
      if (parts === null) {
        reject(new Error(`Couldn't read ${file.name || "that image"}.`));
        return;
      }
      counter += 1;
      resolve({
        id: `${Date.now()}-${counter}`,
        name: file.name || "Pasted image",
        url,
        ...parts,
      });
    });
    reader.addEventListener("error", () =>
      reject(new Error(`Couldn't read ${file.name || "that image"}.`)),
    );
    reader.readAsDataURL(file);
  });
}

/** What the kernel stores: no thumbnail URL or local id. */
export function toWire(attachment: DraftAttachment): AgentAttachment {
  return {
    name: attachment.name,
    media_type: attachment.media_type,
    data_base64: attachment.data_base64,
  };
}
