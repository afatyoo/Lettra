import { describe, expect, it } from "vitest";
import { applyDensity, applyTheme } from "./theme";

function root() {
  const el = document.createElement("div");
  return el;
}

describe("theme", () => {
  it("memasang dan melepas tema", () => {
    const el = root();
    applyTheme("dark", el);
    expect(el.getAttribute("data-theme")).toBe("dark");
    applyTheme("light", el);
    expect(el.getAttribute("data-theme")).toBe("light");
    applyTheme("system", el);
    expect(el.hasAttribute("data-theme")).toBe(false);
  });

  it("kepadatan rapi dipasang, nyaman dilepas", () => {
    const el = root();
    applyDensity("compact", el);
    expect(el.getAttribute("data-density")).toBe("compact");
    applyDensity("comfortable", el);
    expect(el.hasAttribute("data-density")).toBe(false);
  });
});
