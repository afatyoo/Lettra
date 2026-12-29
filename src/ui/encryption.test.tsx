import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { Backend, CryptChoice, EmailKey, Protection } from "../data/backend";
import { Composer, emptyDraft, type Draft } from "./Composer";
import { listDrafts, loadDraft, pushDraft, saveDraft, serverIdOf } from "./draftStore";
import { KeySettings } from "./KeySettings";
import { ProtectionNote } from "./Protection";

const ME = "uji@lettra.test";
const key = (over: Partial<EmailKey> = {}): EmailKey => ({ id: "7A3F09C17A3F09C17A3F09C17A3F09C17A3F09C1", kind: "pgp", name: "Uji", emails: [ME], created: "2026-11-02T03:00:00Z", expires: null, issuer: "", mine: true, revoked: false, expired: false, canEncrypt: true, canSign: true, ...over });
const choice = (over: Partial<CryptChoice> = {}): CryptChoice => ({ method: "pgp", canSign: true, canEncrypt: true, missing: [], ...over });

function fake(over: Partial<Backend> = {}): Backend {
  return {
    account: ME,
    identities: vi.fn(async () => []),
    settings: vi.fn(async () => ({})),
    setSetting: vi.fn(async () => {}),
    saveDraft: vi.fn(async () => "srv1"),
    discardDraft: vi.fn(async () => {}),
    send: vi.fn(async () => 1),
    cryptKeys: vi.fn(async () => []),
    cryptCheck: vi.fn(async () => [choice()]),
    ...over,
  } as unknown as Backend;
}
const compose = (b: Backend, draft: Partial<Draft> = {}) => render(<Composer draft={{ ...emptyDraft, to: "budi@contoh.test", subject: "Halo", html: "<p>isi</p>", ...draft }} backend={b} addresses={[]} onClose={() => {}} />);
const lock = () => screen.findByRole("button", { name: "Enkripsi email ini" });

beforeEach(() => localStorage.clear());

describe("jendela tulis", () => {
  it("tanpa kunci sendiri, tombol enkripsi tidak muncul", async () => {
    const b = fake({ cryptCheck: vi.fn(async () => [choice({ canSign: false, canEncrypt: false })]) });
    compose(b);
    await waitFor(() => expect(b.cryptCheck).toHaveBeenCalled());
    expect(screen.queryByRole("button", { name: "Enkripsi email ini" })).toBeNull();
  });

  it("enkripsi ikut terkirim bersama tanda tangan", async () => {
    const b = fake();
    compose(b);
    fireEvent.click(await lock());
    expect(await screen.findByText(/Isi dan lampiran dienkripsi dengan OpenPGP/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /^Kirim$/ }));
    await waitFor(() => expect(b.send).toHaveBeenCalled());
    expect(vi.mocked(b.send).mock.calls[0][0].protect).toEqual({ method: "pgp", sign: true, encrypt: true });
  });

  it("penerima tanpa kunci: satu pesan saja, dengan jalan keluarnya, dan tidak dikirim", async () => {
    const b = fake({ cryptCheck: vi.fn(async () => [choice({ missing: ["budi@contoh.test"] })]) });
    const onKeys = vi.fn();
    const props = { draft: { ...emptyDraft, to: "budi@contoh.test", subject: "Halo" }, backend: b, addresses: [], onClose: () => {}, onKeys };
    const ui = render(<Composer {...props} keysOpen={false} />);
    fireEvent.click(await lock());
    await screen.findByText(/Belum ada kunci OpenPGP/);
    expect(screen.queryByRole("alert")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /^Kirim$/ }));
    expect(screen.getByRole("alert").textContent).toContain("Belum ada kunci OpenPGP untuk budi@contoh.test");
    expect(screen.getAllByText(/Belum ada kunci/)).toHaveLength(1);
    expect(b.send).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Buka Pengaturan Enkripsi" }));
    expect(onKeys).toHaveBeenCalled();
    // Kuncinya disimpan di Pengaturan: begitu ditutup, email bisa dikirim.
    vi.mocked(b.cryptCheck!).mockResolvedValue([choice()]);
    ui.rerender(<Composer {...props} keysOpen />);
    ui.rerender(<Composer {...props} keysOpen={false} />);
    await screen.findByText(/dienkripsi dengan OpenPGP/);
    fireEvent.click(screen.getByRole("button", { name: /^Kirim$/ }));
    await waitFor(() => expect(b.send).toHaveBeenCalled());
  });

  it("kunci baru ketahuan hilang saat dikirim: tetap satu pesan", async () => {
    const b = fake({ send: vi.fn(async () => { throw "Belum ada kunci untuk budi@contoh.test"; }) });
    compose(b);
    fireEvent.change(screen.getByLabelText("Subjek"), { target: { value: "Halo" } });
    fireEvent.click(await lock());
    vi.mocked(b.cryptCheck!).mockResolvedValue([choice({ missing: ["budi@contoh.test"] })]);
    fireEvent.click(screen.getByRole("button", { name: /^Kirim$/ }));
    await screen.findByRole("alert");
    expect(screen.getAllByText(/Belum ada kunci/)).toHaveLength(1);
  });

  it("penerima tanpa kunci disebut namanya", async () => {
    compose(fake({ cryptCheck: vi.fn(async () => [choice({ missing: ["budi@contoh.test"] })]) }));
    fireEvent.click(await lock());
    expect(await screen.findByText(/Belum ada kunci OpenPGP untuk budi@contoh.test/)).toBeTruthy();
  });

  it("pesan gagal kirim hilang setelah enkripsi dimatikan", async () => {
    compose(fake({ send: vi.fn(async () => { throw "kunci penerima belum ada"; }) }));
    fireEvent.click(await lock());
    fireEvent.click(screen.getByRole("button", { name: /^Kirim$/ }));
    expect(await screen.findByText("kunci penerima belum ada")).toBeTruthy();
    fireEvent.click(await lock());
    expect(screen.queryByText("kunci penerima belum ada")).toBeNull();
  });

  it("draft terenkripsi tidak disalin ke server, dan salinan lamanya dibuang", async () => {
    const b = fake();
    saveDraft(ME, "d1", { ...emptyDraft, to: "budi@contoh.test", html: "<p>isi</p>" });
    await pushDraft(b, "d1", { to: "", cc: "", bcc: "", subject: "", html: "", text: "", attachments: [] });
    expect(serverIdOf(ME, "d1")).toBe("srv1");
    vi.mocked(b.saveDraft).mockClear();
    const ui = compose(b, { id: "d1", saved: true });
    fireEvent.click(await lock());
    ui.unmount();
    await waitFor(() => expect(b.discardDraft).toHaveBeenCalledWith("srv1"));
    await waitFor(() => expect(serverIdOf(ME, "d1")).toBeNull());
    expect(b.saveDraft).not.toHaveBeenCalled();
    expect(listDrafts([ME])).toHaveLength(1);
    expect(loadDraft(ME, "d1")?.protect).toEqual({ method: "pgp", sign: true, encrypt: true });
  });

  it("mematikan enkripsi pada balasan email terenkripsi memberi peringatan", async () => {
    compose(fake(), { protect: { method: "pgp", sign: true, encrypt: true } });
    fireEvent.click(await lock());
    expect((await screen.findByRole("alert")).textContent).toContain("tadinya dienkripsi");
  });

  it("setelan tanda tangani selalu dipakai untuk email baru", async () => {
    const b = fake({ settings: vi.fn(async () => ({ signAlways: "1" })) });
    compose(b);
    await waitFor(() => expect(b.settings).toHaveBeenCalled());
    await lock();
    fireEvent.click(screen.getByRole("button", { name: /^Kirim$/ }));
    await waitFor(() => expect(b.send).toHaveBeenCalled());
    expect(vi.mocked(b.send).mock.calls[0][0].protect).toEqual({ method: "pgp", sign: true, encrypt: false });
  });
});

describe("tampilan baca", () => {
  const p = (over: Partial<Protection>): Protection => ({ method: "pgp", encrypted: false, opened: false, signature: "none", signer: "Budi <budi@contoh.test>", fingerprint: "", problem: null, offer: null, ...over });
  const show = (v: Protection, b = fake(), onSaved = () => {}) => render(<ProtectionNote backend={b} emailId="m1" value={v} onSaved={onSaved} />);

  it("tanda tangan yang tidak cocok atau milik orang lain tampil sebagai peringatan", () => {
    show(p({ signature: "invalid" }));
    expect(screen.getByRole("alert").textContent).toContain("tidak cocok");
  });
  it("tanda tangan yang sah cukup satu baris, sidik jarinya di rincian", () => {
    show(p({ signature: "valid", fingerprint: "7A3F09C17A3F09C1" }));
    expect(screen.getByRole("status").textContent).toBe("Ditandatangani Budi");
    fireEvent.click(screen.getByRole("button", { name: /Ditandatangani Budi/ }));
    expect(screen.getByText(/7A3F 09C1/)).toBeTruthy();
    expect(screen.getByText(/budi@contoh.test/)).toBeTruthy();
  });
  it("tanda tangan milik alamat lain disebut pemiliknya", () => {
    show(p({ signature: "mismatch" }));
    expect(screen.getByRole("alert").textContent).toContain("Budi <budi@contoh.test>");
  });
  it("email terenkripsi tanpa tanda tangan tidak mengaku pengirimnya pasti", () => {
    show(p({ encrypted: true, opened: true }));
    expect(screen.getByRole("status").textContent).toBe("Terenkripsi, tidak ditandatangani");
    fireEvent.click(screen.getByRole("button"));
    expect(screen.getByRole("status").textContent).toContain("tidak bisa dipastikan");
  });
  it("kunci pengirim disimpan dengan sidik jari yang terlihat", async () => {
    const offer = key({ id: "E51B8D20E51B8D20E51B8D20E51B8D20E51B8D20", mine: false });
    const b = fake({ cryptSaveSender: vi.fn(async () => offer) });
    const saved = vi.fn();
    show(p({ signature: "unverified", offer }), b, saved);
    expect(screen.queryByText(/E51B 8D20/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Tanda tangan Budi belum bisa dipastikan/ }));
    expect(screen.getByText(/E51B 8D20 E51B/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Simpan kunci pengirim" }));
    await waitFor(() => expect(saved).toHaveBeenCalled());
    expect(b.cryptSaveSender).toHaveBeenCalledWith("m1", offer.id);
  });
});

describe("pengaturan kunci", () => {
  it("kunci post-quantum dibuat kalau dicentang, dan terlihat di daftar", async () => {
    const made = key({ postQuantum: true });
    const cryptKeys = vi.fn(async () => [] as EmailKey[]);
    const b = fake({ cryptKeys, cryptGenerate: vi.fn(async () => { cryptKeys.mockResolvedValue([made]); return made; }) });
    render(<KeySettings backend={b} />);
    fireEvent.click(await screen.findByRole("button", { name: "Buat kunci OpenPGP" }));
    fireEvent.click(screen.getByLabelText("Tambah perlindungan post-quantum"));
    fireEvent.click(screen.getByRole("button", { name: "Buat kunci" }));
    expect(await screen.findByText(/OpenPGP \+ post-quantum/)).toBeTruthy();
    expect(b.cryptGenerate).toHaveBeenCalledWith("", ME, true);
  });

  it("setelah membuat kunci langsung menawarkan cadangan, dan kata sandinya harus sama", async () => {
    const made = key();
    const cryptKeys = vi.fn(async () => [] as EmailKey[]);
    const b = fake({ cryptKeys, cryptGenerate: vi.fn(async () => { cryptKeys.mockResolvedValue([made]); return made; }), cryptExport: vi.fn(async () => "/Unduhan/x.asc") });
    render(<KeySettings backend={b} />);
    fireEvent.click(await screen.findByRole("button", { name: "Buat kunci OpenPGP" }));
    fireEvent.click(screen.getByRole("button", { name: "Buat kunci" }));
    const pw = await screen.findByLabelText("Kata sandi cadangan");
    expect(b.cryptGenerate).toHaveBeenCalledWith("", ME, false);
    fireEvent.change(pw, { target: { value: "sandi-panjang" } });
    fireEvent.change(screen.getByLabelText("Ulangi kata sandi"), { target: { value: "beda" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan cadangan" }));
    expect((await screen.findByRole("alert")).textContent).toContain("tidak sama");
    expect(b.cryptExport).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText("Ulangi kata sandi"), { target: { value: "sandi-panjang" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan cadangan" }));
    await waitFor(() => expect(b.cryptExport).toHaveBeenCalledWith(made.id, "sandi-panjang"));
  });

  it("berkas berkata sandi menanyakan kata sandinya", async () => {
    const cryptImport = vi.fn(async (_d: string, pw: string) => { if (!pw) throw "Berkas ini dilindungi kata sandi"; return [key({ kind: "smime" })]; });
    render(<KeySettings backend={fake({ cryptImport })} />);
    fireEvent.change(await screen.findByLabelText("Impor dari berkas"), { target: { files: [new File(["x"], "saya.p12")] } });
    fireEvent.change(await screen.findByLabelText("Kata sandi saya.p12"), { target: { value: "rahasia" } });
    fireEvent.click(screen.getByRole("button", { name: "Impor" }));
    expect(await screen.findByText(`Tersimpan: ${ME}`)).toBeTruthy();
    expect(cryptImport).toHaveBeenLastCalledWith(expect.any(String), "rahasia");
  });

  it("menghapus kunci butuh konfirmasi", async () => {
    const b = fake({ cryptKeys: vi.fn(async () => [key()]), cryptDelete: vi.fn(async () => {}) });
    render(<KeySettings backend={b} />);
    fireEvent.click(await screen.findByRole("button", { name: "Hapus" }));
    expect(b.cryptDelete).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Ya, hapus" }));
    await waitFor(() => expect(b.cryptDelete).toHaveBeenCalledWith(key().id));
  });
});
