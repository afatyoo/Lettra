import type { Note, NoteInput, NotesApi } from "./pim";
import { htmlToText } from "../ui/noteEditor";

type Seed = Pick<Note, "uid" | "html" | "labels" | "pinned" | "files"> & { hours: number; readOnly?: boolean };

const encode = (s: string) => {
  const bytes = new TextEncoder().encode(s);
  return { data: btoa(String.fromCharCode(...bytes)), size: bytes.length };
};

function seeds(en: boolean): Seed[] {
  const x = (id: string, english: string) => (en ? english : id);
  const work = x("Kerja", "Work");
  const ideas = x("Ide", "Ideas");
  const home = x("Rumah", "Home");
  const csv = encode(x(
    "Pos,Anggaran\nServer,4500000\nDomain,350000\nCadangan,1200000\n",
    "Item,Budget\nServers,4500000\nDomains,350000\nBackups,1200000\n",
  ));
  return [
    {
      uid: "demo-note-1", pinned: true, labels: [work], hours: 2, files: [],
      html: `<h1>${x("Persiapan rilis versi 2", "Version 2 release checklist")}</h1><div>${x("Target rilis Jumat sore, setelah tim dukungan siap.", "Ship Friday afternoon, once support is ready.")}</div><ul class="checklist"><li data-checked="true">${x("Kunci daftar fitur", "Freeze the feature list")}</li><li data-checked="true">${x("Uji pemulihan cadangan", "Test restoring a backup")}</li><li data-checked="false">${x("Tulis catatan rilis", "Write the release notes")}</li><li data-checked="false">${x("Kabari pelanggan", "Tell customers")}</li></ul>`,
    },
    {
      uid: "demo-note-2", pinned: false, labels: [work], hours: 26,
      files: [{ name: x("anggaran-server.csv", "server-budget.csv"), mime: "text/csv", size: csv.size, cid: null, data: csv.data }],
      html: `<div>${x("Rapat anggaran kuartal depan", "Next quarter budget meeting")}</div><div>${x("Yang disepakati:", "What we agreed:")}</div><ol><li>${x("Biaya server tetap, <b>tanpa</b> tambahan mesin", "Server costs stay flat, with <b>no</b> new machines")}</li><li>${x("Cadangan pindah ke penyimpanan terpisah", "Backups move to separate storage")}</li></ol><div>${x("Rinciannya ada di lampiran.", "Details are in the attachment.")}</div>`,
    },
    {
      uid: "demo-note-3", pinned: false, labels: [ideas], hours: 75, files: [],
      html: `<div>${x("Ide tulisan blog", "Blog post ideas")}</div><ul><li>${x("Cara kerja JMAP dibanding IMAP", "How JMAP compares with IMAP")}</li><li>${x("Menyusun filter email yang mudah dirawat", "Mail filters that stay easy to maintain")}</li></ul><div>${x("Rujukan", "Reference")}: <a href="https://jmap.io">jmap.io</a></div>`,
    },
    {
      uid: "demo-note-4", pinned: false, labels: [home], hours: 170, files: [],
      html: `<div>${x("Belanja akhir pekan", "Weekend shopping")}</div><ul class="checklist"><li data-checked="false">${x("Beras 5 kg", "Rice, 5 kg")}</li><li data-checked="false">${x("Kopi", "Coffee")}</li><li data-checked="true">${x("Lampu dapur", "Kitchen light bulb")}</li></ul>`,
    },
    {
      uid: "demo-note-5", pinned: false, labels: [], hours: 400, files: [], readOnly: true,
      html: `<div>${x("Catatan dari ponsel lama", "Note from an old phone")}</div><div>${x("Nomor loker stasiun: 214", "Station locker number: 214")}</div>`,
    },
  ];
}

/** Catatan contoh di memori, untuk mode demo dan pratinjau di browser. */
export function demoNotes(changed: () => void, en: boolean): NotesApi {
  const build = (s: Pick<Note, "uid" | "html" | "labels" | "pinned" | "files" | "readOnly" | "created" | "updated">): Note => {
    const text = htmlToText(s.html);
    return { ...s, id: s.uid, text, title: text.split("\n").find((l) => l.trim())?.trim() ?? "" };
  };
  let next = 1;
  let list = seeds(en).map(({ hours, ...s }) => {
    const at = new Date(Date.now() - hours * 3600000).toISOString();
    return build({ ...s, readOnly: !!s.readOnly, created: at, updated: at });
  });
  const copy = (n: Note, data: boolean): Note => ({ ...n, labels: [...n.labels], files: n.files.map((f) => ({ ...f, data: data ? f.data : null })) });
  const find = (uid: string) => {
    const n = list.find((v) => v.uid === uid);
    if (!n) throw "Catatan tidak ditemukan";
    return n;
  };
  return {
    async notes() { return list.map((n) => copy(n, false)); },
    async note(uid) { return copy(find(uid), true); },
    async saveNote(input: NoteInput) {
      const old = input.uid ? find(input.uid) : null;
      if (old && input.base && input.base !== old.updated) throw "Catatan ini sudah diubah di perangkat lain. Muat versi terbaru dulu.";
      const now = new Date().toISOString();
      const saved = build({
        uid: old?.uid ?? `demo-note-new-${next++}`, html: input.html, labels: [...input.labels], pinned: input.pinned,
        files: input.files.map((f) => ({ ...f })), readOnly: false, created: old?.created ?? now, updated: now,
      });
      list = [saved, ...list.filter((n) => n.uid !== saved.uid)];
      changed();
      return copy(saved, true);
    },
    async deleteNote(uid) {
      find(uid);
      list = list.filter((n) => n.uid !== uid);
      changed();
    },
    async renameNoteLabel(from, to) {
      list = list.map((n) => (n.labels.includes(from) ? { ...n, labels: [...new Set(n.labels.map((l) => (l === from ? to : l)).filter(Boolean))] } : n));
      changed();
    },
  };
}
