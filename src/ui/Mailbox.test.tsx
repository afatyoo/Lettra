import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { demoBackend, type Email } from "../data/backend";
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

describe("Mailbox, pencarian akun IMAP", () => {
  async function cari(searchServer: () => Promise<Email[] | null>) {
    const backend = demoBackend();
    const caps = await backend.capabilities();
    backend.capabilities = async () => ({ ...caps, calendarInvites: false });
    backend.searchServer = vi.fn(searchServer);
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    await screen.findByText("Penawaran proyek migrasi email");
    const contoh = (await backend.searchAdvanced({ text: "penawaran" }))[0];
    fireEvent.change(document.querySelector("#search")!, { target: { value: "penawaran" } });
    return { backend, contoh };
  }

  it("menambahkan email lama dari server tanpa menggandakan yang sudah tampil", async () => {
    let jawab: (list: Email[]) => void = () => {};
    const { contoh, backend } = await cari(() => new Promise((ok) => { jawab = ok; }));
    await screen.findByText("Mencari juga di server…");
    await waitFor(() => expect(backend.searchServer).toHaveBeenCalledTimes(1));
    jawab([contoh, { ...contoh, id: "lama", threadId: "lama", subject: "Arsip tahun 2020", receivedAt: "2020-01-01T00:00:00Z" }]);
    await screen.findByText("Arsip tahun 2020");
    expect(screen.queryByText("Mencari juga di server…")).toBeNull();
    expect(document.querySelectorAll(".list-scroll .card")).toHaveLength(2);
  });

  it("server gagal: hasil dari komputer ini tetap tampil dengan penjelasan", async () => {
    await cari(async () => { throw "Tidak tersambung"; });
    await screen.findByText(/Pencarian di server gagal/);
    expect(screen.getByText("Penawaran proyek migrasi email")).toBeTruthy();
    expect(screen.queryByText("Mencari juga di server…")).toBeNull();
  });
});

describe("Mailbox, pencarian akun Exchange, JMAP, dan POP3", () => {
  it.each([["ews://mail.contoh.test:443", true], ["https://mail.contoh.test", false], ["pop://mail.contoh.test:995", false]])("%s: keterangan pencarian server tampil: %s", async (server, tampil) => {
    const backend = { ...demoBackend(), server };
    backend.searchServer = vi.fn(() => new Promise<Email[] | null>(() => {}));
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    await screen.findByText("Penawaran proyek migrasi email");
    fireEvent.change(document.querySelector("#search")!, { target: { value: "penawaran" } });
    await waitFor(() => expect(backend.searchServer).toHaveBeenCalledTimes(1));
    expect(screen.queryByText("Mencari juga di server…") !== null).toBe(tampil);
  });
});

describe("Mailbox, subfolder folder sistem", () => {
  it("menaruh Inbox/Billing di bawah Inbox, bukan di daftar Folder", async () => {
    const backend = demoBackend();
    const asli = backend.snapshot.bind(backend);
    backend.snapshot = async (...args: Parameters<typeof asli>) => {
      const s = await asli(...args);
      const inbox = s.folders.find((f) => f.role === "inbox")!;
      return { ...s, folders: [...s.folders, { id: "bill", name: "TagihanX", role: null, unread: 0, total: 0, depth: 1, path: `${inbox.path || inbox.name}/TagihanX` }, { id: "imp", name: "Impor backup", role: null, unread: 0, total: 0 }] };
    };
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    const billing = (await screen.findAllByText("TagihanX"))[0];
    const rows = [...document.querySelectorAll(".side .nav-item")].map((b) => b.textContent ?? "");
    const iInbox = rows.findIndex((r) => r.trim().startsWith("Kotak Masuk"));
    const iBill = rows.findIndex((r) => r.includes("TagihanX"));
    const iImpor = rows.findIndex((r) => r.includes("Impor backup"));
    expect(billing).toBeTruthy();
    expect(iBill).toBe(iInbox + 1);
    expect(iImpor).toBeGreaterThan(iBill);
  });
});
