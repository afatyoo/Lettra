import { StrictMode } from "react";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Note, NoteFile, NoteInput, NotesApi } from "../data/pim";
import { demoNotes } from "../data/demoNotes";
import en from "../locales/en-notes";
import { Notes } from "./Notes";
import { htmlToText, NOTE_MAX_BYTES } from "./noteEditor";

const tauri = vi.hoisted(() => ({ value: false, invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke, isTauri: () => tauri.value }));

const PNG = "iVBORw0KGgo=";

function note(uid: string, html: string, extra: Partial<Note> = {}): Note {
  const text = htmlToText(html);
  return { uid, id: uid, title: text.split("\n")[0], html, text, labels: [], pinned: false, created: "2026-12-01T00:00:00Z", updated: "2026-12-01T00:00:00Z", files: [], readOnly: false, ...extra };
}

/** Server tiruan; simpanan bisa ditahan untuk menguji balapan. */
function server(start: Note[]) {
  let list = start;
  let n = 0;
  const api = {
    get list() { return list; },
    set list(v: Note[]) { list = v; },
    notes: vi.fn(async () => list.map((x) => ({ ...x, files: x.files.map((f) => ({ ...f, data: null })) }))),
    note: vi.fn(async (uid: string) => {
      const found = list.find((x) => x.uid === uid);
      if (!found) throw "Catatan tidak ditemukan";
      return found;
    }),
    saveNote: vi.fn(async (input: NoteInput) => {
      const uid = input.uid ?? `baru-${++n}`;
      const saved = note(uid, input.html, { labels: input.labels, pinned: input.pinned, files: input.files, updated: new Date().toISOString() });
      list = [saved, ...list.filter((x) => x.uid !== uid)];
      return saved;
    }),
    deleteNote: vi.fn(async (uid: string) => { list = list.filter((x) => x.uid !== uid); }),
    renameNoteLabel: vi.fn(async (from: string, to: string) => {
      list = list.map((x) => ({ ...x, labels: x.labels.map((l) => (l === from ? to : l)).filter(Boolean) }));
    }),
  };
  return api satisfies NotesApi;
}

const samples = () => [
  note("a", "<div>Belanja</div><div>beras dan kopi</div>", { labels: ["Rumah"], updated: "2026-12-03T00:00:00Z" }),
  note("b", "<div>Rapat</div><div>anggaran</div>", { labels: ["Kerja"], pinned: true, updated: "2026-12-01T00:00:00Z", files: [{ name: "a.csv", mime: "text/csv", size: 2048, cid: null, data: "YQ==" }] }),
  note("c", "<div>Ide</div>", { updated: "2026-12-04T00:00:00Z" }),
];

const body = () => screen.getByLabelText("Isi catatan");
const titles = () => within(screen.getByRole("group", { name: "Daftar catatan" })).queryAllByRole("button").map((b) => b.querySelector("b")!.textContent);
const tick = (ms = 0) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
function type(html: string) {
  body().innerHTML = html;
  fireEvent.input(body());
}
async function open(title: string) {
  fireEvent.click(within(screen.getByRole("group", { name: "Daftar catatan" })).getByText(title));
  await tick();
}
function cursor(node: Node, offset = 0) {
  const r = document.createRange();
  r.setStart(node, offset);
  window.getSelection()!.removeAllRanges();
  window.getSelection()!.addRange(r);
  fireEvent(document, new Event("selectionchange"));
}
async function show(api: NotesApi, props: { initialUid?: string; accountNote?: string } = {}) {
  const view = render(<Notes backend={api} refresh={0} {...props} />);
  await tick();
  return { ...view, refresh: async (n: number) => { view.rerender(<Notes backend={api} refresh={n} {...props} />); await tick(); } };
}

beforeEach(() => { vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] }); });
afterEach(() => { cleanup(); vi.useRealTimers(); vi.restoreAllMocks(); });

describe("daftar catatan", () => {
  it("urut: disematkan dulu lalu terbaru, dengan hitungan label", async () => {
    await show(server(samples()), { accountNote: "Disimpan di komputer ini" });
    expect(titles()).toEqual(["Rapat", "Ide", "Belanja"]);
    const side = within(screen.getByRole("navigation"));
    expect(side.getByText("Semua catatan").parentElement!.textContent).toContain("3");
    expect(side.getByText("Disematkan").parentElement!.textContent).toContain("1");
    expect(side.getByText("Disimpan di komputer ini")).toBeTruthy();
    expect(screen.getByRole("img", { name: "Ada lampiran" })).toBeTruthy();
    fireEvent.click(side.getByText("Rumah"));
    expect(titles()).toEqual(["Belanja"]);
  });

  it("mencari di judul dan isi", async () => {
    await show(server(samples()));
    fireEvent.change(screen.getByLabelText("Cari catatan"), { target: { value: "KOPI" } });
    expect(titles()).toEqual(["Belanja"]);
    fireEvent.change(screen.getByLabelText("Cari catatan"), { target: { value: "zzz" } });
    expect(screen.getByText("Tidak ada yang cocok.")).toBeTruthy();
  });

  it("gagal memuat bisa dicoba lagi", async () => {
    const api = server(samples());
    api.notes.mockRejectedValueOnce("Server menolak");
    await show(api);
    expect(screen.getByRole("alert").textContent).toContain("Server menolak");
    fireEvent.click(screen.getByText("Coba lagi"));
    await tick();
    expect(titles()).toHaveLength(3);
  });

  it("initialUid langsung membuka catatannya", async () => {
    await show(server(samples()), { initialUid: "b" });
    expect(body().textContent).toBe("Rapatanggaran");
  });
});

describe("simpan otomatis", () => {
  it("1,5 detik setelah perubahan terakhir", async () => {
    const api = server(samples());
    await show(api);
    await open("Ide");
    type("<div>Ide satu</div>");
    await tick(1000);
    type("<div>Ide dua</div>");
    await tick(1400);
    expect(api.saveNote).not.toHaveBeenCalled();
    await tick(200);
    expect(api.saveNote).toHaveBeenCalledTimes(1);
    expect(api.saveNote.mock.calls[0][0]).toMatchObject({ uid: "c", html: "<div>Ide dua</div>" });
    expect(screen.getByText("Tersimpan")).toBeTruthy();
    expect(titles()).toContain("Ide dua");
  });

  it("langsung menyimpan saat pindah catatan dan saat layar ditutup", async () => {
    const api = server(samples());
    const view = await show(api);
    await open("Ide");
    type("<div>Ide pindah</div>");
    await open("Belanja");
    expect(api.saveNote.mock.calls[0][0]).toMatchObject({ uid: "c", html: "<div>Ide pindah</div>" });
    expect(body().textContent).toContain("beras");
    type("<div>Belanja tutup</div>");
    view.unmount();
    await tick();
    expect(api.saveNote.mock.calls[1][0]).toMatchObject({ uid: "a", html: "<div>Belanja tutup</div>" });
  });

  it("catatan baru yang kosong tidak disimpan", async () => {
    const api = server(samples());
    await show(api);
    fireEvent.click(screen.getByText("Catatan baru"));
    await tick();
    expect(document.activeElement).toBe(body());
    type("<div><br></div>");
    await tick(2000);
    await open("Ide");
    await tick(2000);
    expect(api.saveNote).not.toHaveBeenCalled();
  });

  it("mengetik selama simpanan pertama tidak membuat catatan ganda", async () => {
    const api = server([]);
    let release!: () => void;
    const real = api.saveNote.getMockImplementation()!;
    api.saveNote.mockImplementationOnce(async (input) => { await new Promise<void>((r) => { release = r; }); return real(input); });
    await show(api);
    fireEvent.click(screen.getByText("Catatan baru"));
    await tick();
    type("<div>satu</div>");
    await tick(1500);
    type("<div>satu dua</div>");
    await tick(1500);
    type("<div>satu dua tiga</div>");
    await tick(1500);
    expect(api.saveNote).toHaveBeenCalledTimes(1);
    await act(async () => { release(); await vi.advanceTimersByTimeAsync(0); });
    await tick(0);
    expect(api.saveNote).toHaveBeenCalledTimes(2);
    expect(api.saveNote.mock.calls[1][0]).toMatchObject({ uid: "baru-1", html: "<div>satu dua tiga</div>" });
    expect(api.list.map((n) => n.title)).toEqual(["satu dua tiga"]);
    expect(body().textContent).toBe("satu dua tiga");
  });

  it("gagal simpan: ketikan bertahan, pesan tampil, bisa dicoba lagi walau layar ditutup", async () => {
    const api = server(samples());
    api.saveNote.mockRejectedValue("Server menolak");
    const view = await show(api);
    await open("Ide");
    type("<div>Ide penting</div>");
    await tick(1500);
    expect(screen.getByRole("alert").textContent).toContain("Server menolak");
    expect(body().textContent).toBe("Ide penting");
    view.unmount();
    await tick();
    await show(api);
    expect(screen.getByText("Belum tersimpan")).toBeTruthy();
    await open("Ide");
    expect(body().textContent).toBe("Ide penting");
    api.saveNote.mockReset();
    api.saveNote.mockImplementation(async (input) => note(input.uid!, input.html));
    fireEvent.click(screen.getByText("Coba lagi"));
    await tick();
    expect(api.saveNote.mock.calls[0][0].html).toBe("<div>Ide penting</div>");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("jalan di StrictMode", async () => {
    const api = server(samples());
    render(<StrictMode><Notes backend={api} refresh={0} /></StrictMode>);
    await tick();
    fireEvent.click(screen.getByText("Catatan baru"));
    await tick();
    type("<div>halo</div>");
    await tick(1500);
    expect(api.saveNote).toHaveBeenCalledTimes(1);
    expect(titles()).toContain("halo");
  });
});

describe("bentrok versi", () => {
  it("base dikirim; versi basi minta pilihan, Simpan versi saya memakai base baru", async () => {
    const api = server(samples());
    await show(api);
    await open("Ide");
    api.saveNote.mockRejectedValueOnce("Catatan ini sudah diubah di perangkat lain. Muat versi terbaru dulu.");
    type("<div>Ide saya</div>");
    await tick(1500);
    expect(api.saveNote.mock.calls[0][0].base).toBe("2026-12-04T00:00:00Z");
    expect(screen.getByText("Simpan versi saya")).toBeTruthy();
    expect(body().textContent).toBe("Ide saya");
    api.list = [note("c", "<div>Ide ponsel</div>", { updated: "2026-12-06T00:00:00Z" })];
    type("<div>Ide saya lagi</div>");
    await tick(3000);
    expect(api.saveNote).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByText("Simpan versi saya"));
    await tick();
    expect(api.saveNote.mock.calls[1][0]).toMatchObject({ base: "2026-12-06T00:00:00Z", html: "<div>Ide saya lagi</div>" });
  });

  /** Seperti pim_sync.rs: base basi ditolak, dan mengganti nama label menaikkan waktu ubah. */
  function strict() {
    const api = server(samples());
    let clock = Date.parse("2026-12-20T00:00:00Z");
    const stamp = () => new Date((clock += 1000)).toISOString();
    const save = api.saveNote.getMockImplementation()!;
    api.saveNote.mockImplementation(async (input) => {
      const old = api.list.find((x) => x.uid === input.uid);
      if (old && input.base && input.base !== old.updated) throw "Catatan ini sudah diubah di perangkat lain. Muat versi terbaru dulu.";
      const saved = { ...(await save(input)), updated: stamp() };
      api.list = api.list.map((x) => (x.uid === saved.uid ? saved : x));
      return saved;
    });
    api.renameNoteLabel.mockImplementation(async (from, to) => {
      api.list = api.list.map((x) => (x.labels.includes(from) ? { ...x, labels: x.labels.map((l) => (l === from ? to : l)).filter(Boolean), updated: stamp() } : x));
    });
    return { api, stamp };
  }

  it("mengganti nama label catatan yang terbuka tidak dianggap diubah di perangkat lain", async () => {
    const { api } = strict();
    await show(api);
    await open("Belanja");
    fireEvent.click(screen.getByLabelText("Menu Rumah"));
    fireEvent.click(screen.getByText("Ubah nama"));
    fireEvent.change(screen.getByLabelText("Nama label"), { target: { value: "Dapur" } });
    fireEvent.click(screen.getByText("Simpan"));
    await tick();
    type("<div>Belanja beras</div>");
    await tick(1500);
    expect(screen.queryByText(/sudah diubah di perangkat lain/)).toBeNull();
    expect(api.list.find((x) => x.uid === "a")).toMatchObject({ html: "<div>Belanja beras</div>", labels: ["Dapur"] });
  });

  it("bentrok saat catatan ditinggal terlihat di daftar, dan ketikannya masih ada", async () => {
    const { api, stamp } = strict();
    await show(api);
    await open("Ide");
    api.list = api.list.map((x) => (x.uid === "c" ? note("c", "<div>Ide</div><div>ponsel</div>", { updated: stamp() }) : x));
    type("<div>Ide laptop</div>");
    await open("Belanja");
    expect(screen.getByText("Belum tersimpan").closest("button")!.textContent).toContain("Ide");
    await open("Ide");
    expect(body().textContent).toBe("Ide laptop");
    expect(screen.getByText("Simpan versi saya")).toBeTruthy();
  });

  it("muat versi terbaru membuang ketikan", async () => {
    const api = server(samples());
    await show(api);
    await open("Ide");
    api.saveNote.mockRejectedValueOnce("Catatan ini sudah diubah di perangkat lain. Muat versi terbaru dulu.");
    type("<div>Ide saya</div>");
    await tick(1500);
    api.list = [note("c", "<div>Ide ponsel</div>", { updated: "2026-12-06T00:00:00Z" })];
    fireEvent.click(screen.getByText("Muat versi terbaru (buang ketikan saya)"));
    await tick(3000);
    expect(body().textContent).toBe("Ide ponsel");
    expect(api.saveNote).toHaveBeenCalledTimes(1);
  });

  it("catatan yang dihapus di tempat lain disimpan sebagai catatan baru", async () => {
    const api = server(samples());
    await show(api);
    await open("Ide");
    api.saveNote.mockRejectedValueOnce("Catatan tidak ditemukan");
    type("<div>Ide sisa</div>");
    await tick(1500);
    await tick();
    expect(api.saveNote.mock.calls[1][0]).toMatchObject({ uid: null, base: null, html: "<div>Ide sisa</div>" });
    expect(screen.getByRole("alert").textContent).toContain("disimpan sebagai catatan baru");
  });

  it("nama label paling banyak 50 karakter, tanpa baris baru", async () => {
    await show(server(samples()));
    const side = within(screen.getByRole("navigation"));
    fireEvent.click(side.getByLabelText("Label baru"));
    fireEvent.change(side.getByLabelText("Nama label baru"), { target: { value: "x".repeat(51) } });
    fireEvent.click(side.getByText("Simpan"));
    await tick();
    expect(side.getByRole("alert").textContent).toBe("Nama label paling banyak 50 karakter");
  });
});

describe("muat ulang", () => {
  const remote = () => note("c", "<div>Ide dari ponsel</div>", { updated: "2026-12-05T00:00:00Z" });

  it("tidak menimpa ketikan yang belum tersimpan", async () => {
    const api = server(samples());
    const view = await show(api);
    await open("Ide");
    type("<div>ketikan saya</div>");
    api.list = [remote()];
    await view.refresh(1);
    expect(body().textContent).toBe("ketikan saya");
  });

  it("menunda versi baru selama kursor ada di catatan", async () => {
    const api = server(samples());
    const view = await show(api);
    await open("Ide");
    act(() => body().focus());
    const line = body().firstChild;
    api.list = [remote()];
    await view.refresh(1);
    expect(body().firstChild).toBe(line);
    expect(screen.getByText("Catatan ini berubah di perangkat lain.")).toBeTruthy();
    fireEvent.click(screen.getByText("Muat versi terbaru"));
    await tick();
    expect(body().textContent).toBe("Ide dari ponsel");
  });

  it("memperbarui catatan yang terbuka kalau kursor tidak di situ", async () => {
    const api = server(samples());
    const view = await show(api);
    await open("Ide");
    api.list = [remote()];
    await view.refresh(1);
    await tick();
    expect(body().textContent).toBe("Ide dari ponsel");
  });

  it("jawaban daftar yang lama tidak menimpa simpanan yang lebih baru", async () => {
    const api = server(samples());
    const view = await show(api);
    await open("Ide");
    const old = await api.notes();
    let release!: () => void;
    api.notes.mockImplementationOnce(async () => { await new Promise<void>((r) => { release = r; }); return old; });
    await view.refresh(1);
    type("<div>Ide baru</div>");
    await tick(1500);
    await act(async () => { release(); await vi.advanceTimersByTimeAsync(0); });
    expect(titles()).toContain("Ide baru");
  });
});

describe("editor", () => {
  it("klik kotak mencentang, klik teks tidak, Ctrl+Enter juga mencentang", async () => {
    const api = server([note("x", `<div>T</div><ul class="checklist"><li data-checked="false">susu</li></ul>`)]);
    await show(api);
    await open("T");
    const li = body().querySelector("li")!;
    fireEvent.click(li, { clientX: 100 });
    expect(li.dataset.checked).toBe("false");
    fireEvent.click(li, { clientX: 5 });
    expect(li.dataset.checked).toBe("true");
    cursor(li.firstChild!, 1);
    fireEvent.keyDown(body(), { key: "Enter", ctrlKey: true });
    expect(li.dataset.checked).toBe("false");
    fireEvent.click(li, { clientX: 5 });
    await tick(1500);
    expect(api.saveNote.mock.calls[0][0].html).toBe(`<div>T</div><ul class="checklist"><li data-checked="true">susu</li></ul>`);
  });

  it("Enter menambah butir, Enter di butir kosong keluar dari daftar", async () => {
    await show(server([note("x", `<div>T</div><ul class="checklist"><li data-checked="true">susu</li></ul>`)]));
    await open("T");
    cursor(body().querySelector("li")!.firstChild!, 4);
    fireEvent.keyDown(body(), { key: "Enter" });
    expect(body().querySelectorAll("li")).toHaveLength(2);
    fireEvent.keyDown(body(), { key: "Enter" });
    expect(body().querySelectorAll("li")).toHaveLength(1);
    expect(body().lastElementChild!.nodeName).toBe("DIV");
  });

  it("gambar tempelan jadi berkas cid, html tersimpan tanpa data URL", async () => {
    const api = server(samples());
    await show(api);
    await open("Ide");
    const file = new File([Uint8Array.from(atob(PNG), (c) => c.charCodeAt(0))], "foto.png", { type: "image/png" });
    fireEvent.paste(body(), { clipboardData: { files: [file], getData: () => "" } });
    vi.useRealTimers();
    await waitFor(() => expect(body().querySelector("img")?.getAttribute("src")).toBe(`data:image/png;base64,${PNG}`));
    fireEvent.click(within(screen.getByRole("group", { name: "Daftar catatan" })).getByText("Belanja"));
    await waitFor(() => expect(api.saveNote).toHaveBeenCalled());
    const sent = api.saveNote.mock.calls[0][0];
    expect(sent.html).not.toContain("data:");
    expect(sent.files).toHaveLength(1);
    expect(sent.html).toContain(`data-cid="${sent.files[0].cid}"`);
    expect(sent.files[0]).toMatchObject({ name: "foto.png", mime: "image/png", data: PNG });
  });

  it("tempelan HTML dibersihkan", async () => {
    await show(server(samples()));
    await open("Ide");
    fireEvent.paste(body(), { clipboardData: { files: [], getData: (k: string) => (k === "text/html" ? `<p onclick="x()">aman<img src="https://x.test/a.gif"><script>x()</script></p>` : "aman") } });
    expect(body().textContent).toContain("aman");
    expect(body().innerHTML).not.toMatch(/onclick|script|x\.test/);
  });

  it("lampiran di aplikasi disimpan ke Unduhan dan lokasinya ditampilkan", async () => {
    tauri.value = true;
    tauri.invoke.mockResolvedValue("/Unduhan/a.csv");
    try {
      await show(server(samples()));
      await open("Rapat");
      fireEvent.click(screen.getByLabelText("Unduh a.csv"));
      await tick();
      expect(tauri.invoke).toHaveBeenCalledWith("save_file", { name: "a.csv", dataBase64: "YQ==" });
      expect(screen.getByText("Disimpan di /Unduhan/a.csv")).toBeTruthy();
    } finally {
      tauri.value = false;
    }
  });

  it("lampiran: tampil dengan ukuran, bisa dihapus, batas 25 MB", async () => {
    const big: NoteFile = { name: "besar.zip", mime: "application/zip", size: NOTE_MAX_BYTES - 10, cid: null, data: "YQ==" };
    const api = server([note("x", "<div>T</div>", { files: [big] })]);
    await show(api);
    await open("T");
    expect(screen.getByText("25.0 MB")).toBeTruthy();
    fireEvent.change(screen.getByTestId("note-attachment"), { target: { files: [new File(["x".repeat(20)], "lagi.txt")] } });
    await tick();
    expect(screen.getByRole("alert").textContent).toContain("paling besar 25 MB. lagi.txt tidak ditambahkan");
    fireEvent.click(screen.getByLabelText("Hapus besar.zip"));
    await tick(1500);
    expect(api.saveNote.mock.calls[0][0].files).toEqual([]);
  });

  it("cid yang tidak dipakai di isi tetap tampil dan tersimpan", async () => {
    const api = server([note("x", "<div>T</div>", { files: [{ name: "lepas.png", mime: "image/png", size: 8, cid: "z", data: PNG }] })]);
    await show(api);
    await open("T");
    expect(screen.getByText("lepas.png")).toBeTruthy();
    type("<div>T2</div>");
    await tick(1500);
    expect(api.saveNote.mock.calls[0][0].files).toHaveLength(1);
  });

  it("tautan ditahan; yang mencurigakan minta kepastian", async () => {
    const win = vi.spyOn(window, "open").mockReturnValue(null);
    await show(server([note("x", `<div>T <a href="https://jahat.test">bank.test</a> <a href="https://aman.test">aman</a></div>`)]));
    await open("T bank.test aman");
    const [bad, good] = body().querySelectorAll("a");
    expect(fireEvent.click(bad)).toBe(false);
    fireEvent.click(screen.getByLabelText("Buka tautan"));
    expect(win).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText("Ya, buka"));
    expect(win).toHaveBeenCalledWith("https://jahat.test", "_blank", "noopener,noreferrer");
    fireEvent.click(good);
    fireEvent.click(screen.getByLabelText("Buka tautan"));
    expect(win).toHaveBeenLastCalledWith("https://aman.test", "_blank", "noopener,noreferrer");
  });

  it("catatan baca saja tidak bisa diubah", async () => {
    await show(server([note("x", `<div>T</div><ul class="checklist"><li data-checked="false">a</li></ul>`, { readOnly: true })]));
    await open("T");
    expect(body().getAttribute("contenteditable")).toBe("false");
    expect(screen.getByText(/hanya bisa dibaca/)).toBeTruthy();
    expect(screen.queryByRole("toolbar")).toBeNull();
    expect(screen.queryByLabelText("Hapus catatan")).toBeNull();
    fireEvent.click(body().querySelector("li")!, { clientX: 5 });
    expect(body().querySelector("li")!.dataset.checked).toBe("false");
  });
});

describe("sematan, label, hapus", () => {
  it("menyematkan dan memberi label", async () => {
    const api = server(samples());
    await show(api);
    await open("Ide");
    fireEvent.click(screen.getByLabelText("Sematkan"));
    fireEvent.click(screen.getByLabelText("Label catatan"));
    fireEvent.click(within(screen.getByRole("dialog")).getByLabelText("Kerja"));
    await tick(1500);
    expect(api.saveNote.mock.calls[0][0]).toMatchObject({ uid: "c", pinned: true, labels: ["Kerja"] });
  });

  it("menambah, mengganti nama, dan menghapus label", async () => {
    const api = server(samples());
    await show(api);
    const side = within(screen.getByRole("navigation"));
    fireEvent.click(side.getByLabelText("Label baru"));
    fireEvent.change(side.getByLabelText("Nama label baru"), { target: { value: "Kerja" } });
    fireEvent.click(side.getByText("Simpan"));
    await tick();
    expect(side.getByRole("alert").textContent).toBe("Label ini sudah ada");
    fireEvent.change(side.getByLabelText("Nama label baru"), { target: { value: "Resep" } });
    fireEvent.click(side.getByText("Simpan"));
    await tick();
    expect(side.getByText("Resep")).toBeTruthy();

    fireEvent.click(side.getByLabelText("Menu Kerja"));
    fireEvent.click(side.getByText("Ubah nama"));
    fireEvent.change(side.getByLabelText("Nama label"), { target: { value: "Kantor" } });
    fireEvent.click(side.getByText("Simpan"));
    await tick();
    expect(api.renameNoteLabel).toHaveBeenCalledWith("Kerja", "Kantor");

    fireEvent.click(side.getByLabelText("Menu Rumah"));
    fireEvent.click(side.getByText("Hapus"));
    fireEvent.click(side.getByText("Ya, hapus"));
    await tick();
    expect(api.renameNoteLabel).toHaveBeenCalledWith("Rumah", "");
    expect(side.queryByText("Rumah")).toBeNull();
    expect(titles()).toHaveLength(0);
    fireEvent.click(side.getByText("Semua catatan"));
    expect(titles()).toHaveLength(3);
  });

  it("label baru yang belum dipakai diingat per akun", async () => {
    localStorage.setItem("lettra.noteLabels:sari@contoh.test", '["Resep"]');
    await show(Object.assign(server(samples()), { account: "sari@contoh.test" }));
    const side = within(screen.getByRole("navigation"));
    expect(side.getByText("Resep")).toBeTruthy();
    fireEvent.click(side.getByLabelText("Label baru"));
    fireEvent.change(side.getByLabelText("Nama label baru"), { target: { value: "Ide" } });
    fireEvent.click(side.getByText("Simpan"));
    await tick();
    fireEvent.click(side.getByLabelText("Menu Resep"));
    fireEvent.click(side.getByText("Hapus"));
    fireEvent.click(side.getByText("Ya, hapus"));
    await tick();
    expect(localStorage.getItem("lettra.noteLabels:sari@contoh.test")).toBe('["Ide"]');
    localStorage.removeItem("lettra.noteLabels:sari@contoh.test");
  });

  it("hapus minta kepastian dan menampilkan kegagalan", async () => {
    const api = server(samples());
    await show(api);
    await open("Ide");
    fireEvent.click(screen.getByLabelText("Hapus catatan"));
    expect(api.deleteNote).not.toHaveBeenCalled();
    api.deleteNote.mockRejectedValueOnce("Server menolak");
    fireEvent.click(screen.getByText("Ya, hapus"));
    await tick();
    expect(screen.getByRole("alert").textContent).toBe("Server menolak");
    fireEvent.click(screen.getByText("Ya, hapus"));
    await tick();
    expect(titles()).toEqual(["Rapat", "Belanja"]);
    expect(screen.getByText("Pilih catatan untuk dibuka")).toBeTruthy();
  });

  it("menghapus selama simpanan pertama berjalan tidak meninggalkan catatan", async () => {
    const api = server([]);
    const real = api.saveNote.getMockImplementation()!;
    let release!: () => void;
    api.saveNote.mockImplementationOnce(async (input) => { await new Promise<void>((r) => { release = r; }); return real(input); });
    await show(api);
    fireEvent.click(screen.getByText("Catatan baru"));
    await tick();
    type("<div>salah</div>");
    await tick(1500);
    fireEvent.click(screen.getByLabelText("Hapus catatan"));
    fireEvent.click(screen.getByText("Ya, hapus"));
    await act(async () => { release(); await vi.advanceTimersByTimeAsync(0); });
    await tick();
    expect(api.deleteNote).toHaveBeenCalledWith("baru-1");
    expect(titles()).toEqual([]);
  });
});

describe("contoh dan terjemahan", () => {
  it("catatan contoh lengkap dan bisa diubah", async () => {
    const changed = vi.fn();
    const api = demoNotes(changed, false);
    const list = await api.notes();
    expect(list.some((n) => n.pinned) && list.some((n) => n.labels.length) && list.some((n) => n.html.includes("checklist")) && list.some((n) => n.readOnly)).toBe(true);
    const file = list.find((n) => n.files.length)!;
    expect(file.files[0].data).toBeNull();
    expect((await api.note(file.uid)).files[0].data).toBeTruthy();
    const saved = await api.saveNote({ html: "<div>Baru</div>", labels: [], pinned: false, files: [] });
    expect(saved.title).toBe("Baru");
    await api.deleteNote(saved.uid);
    expect(changed).toHaveBeenCalledTimes(2);
    expect((await demoNotes(() => {}, true).notes())[0].title).toBe("Version 2 release checklist");
  });

  it("placeholder terjemahan sama", () => {
    const names = (s: string) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
    for (const [id, text] of Object.entries(en)) expect(names(text), id).toEqual(names(id));
  });
});
