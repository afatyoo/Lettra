import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { Backend, CryptChoice, EmailKey, KeyFound } from "../data/backend";
import { Composer, emptyDraft } from "./Composer";
import { KeySettings } from "./KeySettings";

const BUDI = "budi@contoh.test";
const key: EmailKey = { id: "C41E08B7C41E08B7C41E08B7C41E08B7C41E08B7", kind: "pgp", name: "Budi", emails: [BUDI], created: "2026-11-02T03:00:00Z", expires: null, issuer: "", mine: false, revoked: false, expired: false, canEncrypt: true, canSign: true };
const hit = (over: Partial<KeyFound> = {}): KeyFound => ({ email: BUDI, key, changed: false, problem: null, ...over });

function fake(settings: Record<string, string>, over: Partial<Backend> = {}) {
  let saved = false;
  const backend = {
    account: "uji@lettra.test",
    identities: vi.fn(async () => []),
    settings: vi.fn(async () => settings),
    setSetting: vi.fn(async () => {}),
    saveDraft: vi.fn(async () => "srv1"),
    discardDraft: vi.fn(async () => {}),
    send: vi.fn(async () => 1),
    cryptKeys: vi.fn(async () => []),
    cryptCheck: vi.fn(async (_id: string | null, to: string): Promise<CryptChoice[]> => {
      const list = to.split(",").map((a) => a.trim()).filter((a) => a.includes("@"));
      return [{ method: "pgp", canSign: true, canEncrypt: true, missing: list.filter((a) => !(saved && a === BUDI)) }];
    }),
    cryptLookup: vi.fn(async (emails: string[]) => emails.map((email) => (email === BUDI ? hit() : hit({ email, key: null })))),
    cryptLookupSave: vi.fn(async () => { saved = true; return key; }),
    ...over,
  };
  return backend as unknown as Backend & typeof backend;
}
const compose = (b: Backend, to = BUDI) => render(<Composer draft={{ ...emptyDraft, to, subject: "Halo", html: "<p>isi</p>" }} backend={b} addresses={[]} onClose={() => {}} />);
const lock = async () => fireEvent.click(await screen.findByRole("button", { name: "Enkripsi email ini" }));
const pause = (ms: number) => new Promise((r) => setTimeout(r, ms));

beforeEach(() => localStorage.clear());

describe("cari kunci di domain penerima", () => {
  it("mati dari awal: tidak ada domain yang ditanya", async () => {
    const b = fake({});
    compose(b);
    await lock();
    await screen.findByText(/Belum ada kunci OpenPGP/);
    await pause(600);
    expect(b.cryptLookup).not.toHaveBeenCalled();
  });

  it("menyala tetapi email tidak dienkripsi: juga tidak bertanya", async () => {
    const b = fake({ keyLookup: "1" });
    compose(b);
    await screen.findByRole("button", { name: "Enkripsi email ini" });
    await pause(600);
    expect(b.cryptLookup).not.toHaveBeenCalled();
  });

  it("kunci ditampilkan dulu, baru dipakai setelah disimpan", async () => {
    const b = fake({ keyLookup: "1" });
    compose(b);
    await lock();
    expect(await screen.findByText(`Ada kunci untuk ${BUDI}`)).toBeTruthy();
    expect(screen.getByText("C41E 08B7 C41E 08B7 C41E 08B7 C41E 08B7 C41E 08B7")).toBeTruthy();
    expect(b.cryptLookupSave).not.toHaveBeenCalled();
    expect(screen.getByText(/Belum ada kunci OpenPGP/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: `Simpan dan pakai kunci ${BUDI}` }));
    expect(await screen.findByText(/Isi dan lampiran dienkripsi dengan OpenPGP/)).toBeTruthy();
    expect(b.cryptLookupSave).toHaveBeenCalledWith(BUDI, key.id);
    expect(screen.queryByText(`Ada kunci untuk ${BUDI}`)).toBeNull();
    expect(b.cryptLookup).toHaveBeenCalledTimes(1);
  });

  it("kunci yang berbeda dari sebelumnya diberi peringatan", async () => {
    compose(fake({ keyLookup: "1" }, { cryptLookup: async () => [hit({ changed: true })] }));
    await lock();
    expect(await screen.findByText(/kunci ini berbeda dari yang pernah Anda simpan/)).toBeTruthy();
  });

  it("alamat yang masih diketik belum ditanyakan", async () => {
    const b = fake({ keyLookup: "1" });
    compose(b, "");
    await lock();
    const box = screen.getByRole("combobox", { name: "Kepada" });
    fireEvent.change(box, { target: { value: "budi@contoh.te" } });
    await waitFor(() => expect(b.cryptCheck).toHaveBeenLastCalledWith(null, "budi@contoh.te,"));
    await pause(600);
    expect(b.cryptLookup).not.toHaveBeenCalled();
    fireEvent.change(box, { target: { value: `${BUDI},` } });
    await waitFor(() => expect(b.cryptLookup).toHaveBeenCalledWith([BUDI]));
  });

  it("tidak ketemu dan gagal dibedakan, yang gagal bisa dicoba lagi", async () => {
    const cryptLookup = vi.fn(async (emails: string[]) => emails.map((email) => hit({ email, key: null, problem: email.startsWith("sari") && cryptLookup.mock.calls.length === 1 ? "Domain penerima tidak bisa dihubungi" : null })));
    compose(fake({ keyLookup: "1" }, { cryptLookup }), "tono@contoh.test, sari@lain.test");
    await lock();
    expect(await screen.findByText("Domain penerima tidak punya kunci untuk tono@contoh.test.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Coba lagi" }));
    expect(await screen.findByText("Domain penerima tidak punya kunci untuk tono@contoh.test, sari@lain.test.")).toBeTruthy();
    expect(cryptLookup).toHaveBeenLastCalledWith(["sari@lain.test"]);
  });
});

describe("Pengaturan Enkripsi", () => {
  it("pilihan disimpan, dan kembali kalau gagal", async () => {
    const setSetting = vi.fn(async () => {});
    render(<KeySettings backend={fake({}, { setSetting })} />);
    const box = screen.getByRole("checkbox", { name: "Cari kunci OpenPGP penerima di domain emailnya" }) as HTMLInputElement;
    expect(box.checked).toBe(false);
    fireEvent.click(box);
    expect(setSetting).toHaveBeenCalledWith("keyLookup", "1");
    expect(box.checked).toBe(true);
    setSetting.mockRejectedValueOnce("Setelan tidak dikenal");
    fireEvent.click(box);
    await waitFor(() => expect(box.checked).toBe(true));
    expect(screen.getByRole("alert")).toBeTruthy();
  });
});
