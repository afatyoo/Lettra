import { describe, expect, it } from "vitest";
import { readableTextColor } from "./labels";

describe("readableTextColor", () => {
  it("memakai teks gelap di latar terang", () => {
    expect(readableTextColor("#ffffff")).toBe("#000000");
    expect(readableTextColor("#fff1c9")).toBe("#000000");
  });

  it("memakai teks terang di latar gelap", () => {
    expect(readableTextColor("#000000")).toBe("#ffffff");
    expect(readableTextColor("#4f6bed")).toBe("#ffffff");
    expect(readableTextColor("#7c4dff")).toBe("#ffffff");
  });

  it("aman untuk masukan aneh", () => {
    expect(readableTextColor("xyz")).toBe("#000000");
  });
});
