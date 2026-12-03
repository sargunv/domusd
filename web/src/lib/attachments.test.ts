import { describe, expect, test } from "vite-plus/test";

import { validateAgentSearch } from "../routes/agent-search";
import { admitFiles, MAX_ATTACHMENT_BYTES, splitDataUrl } from "./attachments";

describe("admitFiles", () => {
  const png = { name: "a.png", type: "image/png", size: 1000 };

  test("takes supported images up to the limit", () => {
    const result = admitFiles([png, png, png], 2);
    expect(result.accepted).toEqual([0, 1]);
    expect(result.rejected).toHaveLength(1);
  });

  test("turns away other types and oversized images", () => {
    const result = admitFiles(
      [
        { name: "notes.pdf", type: "application/pdf", size: 10 },
        {
          name: "huge.jpg",
          type: "image/jpeg",
          size: MAX_ATTACHMENT_BYTES + 1,
        },
        { name: "", type: "image/webp", size: 10 },
      ],
      0,
    );
    expect(result.accepted).toEqual([2]);
    expect(result.rejected).toEqual([
      "notes.pdf isn't a PNG, JPEG, WebP or GIF image.",
      "huge.jpg is larger than 4 MB.",
    ]);
  });
});

describe("splitDataUrl", () => {
  test("strips the data URL prefix", () => {
    expect(splitDataUrl("data:image/png;base64,iVBORw0K")).toEqual({
      media_type: "image/png",
      data_base64: "iVBORw0K",
    });
    expect(splitDataUrl("not a data url")).toBeNull();
  });
});

describe("validateAgentSearch", () => {
  test("reads a session and an explicit new chat", () => {
    expect(validateAgentSearch({ session: "abc" })).toEqual({
      session: "abc",
      new: undefined,
    });
    expect(validateAgentSearch({ new: 1 }).new).toBe(true);
    expect(validateAgentSearch({ new: true }).new).toBe(true);
    expect(validateAgentSearch({}).new).toBeUndefined();
  });
});
