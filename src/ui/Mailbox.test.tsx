import { describe, expect, it } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { demoBackend } from "../data/backend";
import { Mailbox } from "./Mailbox";

async function buka() {
  render(<Mailbox backend={demoBackend()} onAccount={() => {}} />);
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

  it("compose-new dari tray membuka jendela tulis", async () => {
    const backend = demoBackend();
    const tangkap: { onNew?: () => void } = {};
    const asli = backend.subscribeDesktop;
    backend.subscribeDesktop = (h) => {
      tangkap.onNew = h.onNew;
      return asli ? asli.call(backend, h) : () => {};
    };
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    await screen.findByText("Penawaran proyek migrasi email");
    tangkap.onNew?.();
    expect(await screen.findByRole("dialog", { name: "Email baru" })).toBeTruthy();
  });

  it("mailto dari OS mengisi alamat, subjek, dan isi", async () => {
    const backend = demoBackend();
    const tangkap: { onMailto?: (d: { to: string; cc: string; bcc: string; subject: string; body: string }) => void } = {};
    const asli = backend.subscribeDesktop;
    backend.subscribeDesktop = (h) => {
      tangkap.onMailto = h.onMailto;
      return asli ? asli.call(backend, h) : () => {};
    };
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    await screen.findByText("Penawaran proyek migrasi email");
    tangkap.onMailto?.({ to: "a@b.test", cc: "", bcc: "", subject: "Halo", body: "baris satu\nbaris dua" });
    const dialog = await screen.findByRole("dialog", { name: "Email baru" });
    await waitFor(() => expect(dialog.querySelector(".editor")?.innerHTML).toContain("baris satu<br>baris dua"));
    expect((screen.getByLabelText("Kepada") as HTMLInputElement).value).toBe("a@b.test");
  });
});
