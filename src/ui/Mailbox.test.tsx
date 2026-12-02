import { describe, expect, it } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { demoBackend } from "../data/backend";
import { Mailbox } from "./Mailbox";

async function buka() {
  render(<Mailbox backend={demoBackend()} onLogout={() => {}} />);
  await screen.findByText("Penawaran proyek migrasi email");
}

describe("Mailbox, pintasan keyboard", () => {
  it("? membuka bantuan pintasan dan Esc menutupnya", async () => {
    await buka();
    fireEvent.keyDown(document.body, { key: "?" });
    expect(await screen.findByRole("dialog", { name: "Pintasan keyboard" })).toBeTruthy();
    fireEvent.keyDown(document.body, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Pintasan keyboard" })).toBeNull());
  });

  it("j membuka email berikutnya setelah bantuan ditutup", async () => {
    await buka();
    fireEvent.keyDown(document.body, { key: "?" });
    fireEvent.keyDown(document.body, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Pintasan keyboard" })).toBeNull());
    fireEvent.keyDown(document.body, { key: "j" });
    await waitFor(() => expect(document.querySelector(".card.selected")).not.toBeNull());
  });
});
