import type { Capabilities, Email, LabelDef, SavedSearch, View } from "../data/backend";
import { t } from "../i18n";
import type { Command } from "./commandMatch";
import { visibleSections, type SettingsSection } from "./SettingsDialog";

const mac = /mac/i.test(globalThis.navigator?.platform ?? "");
/** Nama pintasan di sistem ini, mis. ⇧⌘P atau Ctrl+Shift+P. */
export const modKey = (key: string, shift = false) => (mac ? `${shift ? "⇧" : ""}⌘${key}` : `Ctrl+${shift ? "Shift+" : ""}${key}`);

export type Screen = "mail" | "contacts" | "calendar" | "tasks" | "notes";
type Place = { id: string; name: string; path?: string };

/** Keadaan layar dan fungsi milik tombol yang sudah ada. Palet tidak punya cara sendiri untuk mengubah email. */
export type CommandContext = {
  /** Email sasaran; kosong bila tidak ada, atau bila jendela tulis sedang menutupinya. */
  mails: Email[];
  /** Sasarannya email yang dicentang, bukan email yang terbuka. */
  picked: boolean;
  /** Jendela tulis terbuka: jangan tawarkan yang menggantinya atau menutupnya. */
  composing: boolean;
  syncing: boolean;
  caps: Capabilities | null;
  account: string;
  accounts: string[];
  /** Akun bisa menampilkan kotak masuk gabungan. */
  unified: boolean;
  folders: (Place & { role: string | null })[];
  labels: LabelDef[];
  saved: SavedSearch[];
  /** Folder tujuan dan label milik akun email sasaran. */
  targets: Place[];
  mailLabels: LabelDef[];
  canMove: (role: "archive" | "junk") => boolean;
  canDelete: boolean;
  canSnooze: boolean;
  go: (view: View) => void;
  show: (screen: Screen) => void;
  search: (query: string) => void;
  reply: (all: boolean, mail: Email) => void;
  forward: (mail: Email) => void;
  moveRole: (role: "archive" | "junk") => void;
  moveTo: (folder: Place) => void;
  remove: () => void;
  flag: (value: boolean) => void;
  seen: (value: boolean) => void;
  label: (slug: string, value: boolean) => void;
  labelMenu: () => void;
  snooze: () => void;
  compose: () => void;
  sync: () => void;
  switchAccount: (email: string) => void;
  settings: (tab: SettingsSection) => void;
  help: () => void;
  theme: (value: "light" | "dark" | "system") => void;
};

export function buildCommands(c: CommandContext, typed: string): Command[] {
  const out: Command[] = [];
  const add = (id: string, label: string, run: () => void, more: Partial<Command> = {}) => { out.push({ id, label, run, ...more }); };
  const { mails } = c;

  if (mails.length > 0 && !c.composing) {
    // Tombol huruf bekerja pada email yang terbuka, jadi hanya disebut bila sasarannya sama.
    const key = (k: string) => (c.picked ? {} : { keys: k });
    const has = (m: Email, slug: string) => (m.keywords ?? []).includes(`$label-${slug}`);
    if (mails.length === 1) {
      add("reply", t("Balas"), () => c.reply(false, mails[0]), key("R"));
      add("reply-all", t("Balas semua"), () => c.reply(true, mails[0]), key("A"));
      add("forward", t("Teruskan"), () => c.forward(mails[0]), key("F"));
    }
    if (c.canMove("archive")) add("archive", t("Arsipkan"), () => c.moveRole("archive"), { keys: "E" });
    if (c.canSnooze) add("snooze", t("Tunda…"), c.snooze, { keys: "Z" });
    if (c.canDelete) add("delete", t("Hapus"), c.remove, { keys: "#" });
    if (mails.some((m) => !m.flagged)) add("star", t("Beri bintang"), () => c.flag(true), key("S"));
    if (mails.some((m) => m.flagged)) add("unstar", t("Hapus bintang"), () => c.flag(false), key("S"));
    if (mails.some((m) => m.unread)) add("read", t("Tandai dibaca"), () => c.seen(true));
    if (mails.some((m) => !m.unread)) add("unread", t("Tandai belum dibaca"), () => c.seen(false), key("U"));
    if (c.canMove("junk")) add("spam", t("Tandai sebagai spam"), () => c.moveRole("junk"));
    if (!c.picked) add("label-menu", t("Atur label…"), c.labelMenu);
    for (const f of c.targets) add(`move:${f.id}`, t("Pindahkan ke {v0}", { v0: f.name }), () => c.moveTo(f), { hint: f.path, deep: true });
    for (const l of c.mailLabels) {
      if (mails.some((m) => !has(m, l.id))) add(`label:${l.id}`, t("Beri label {name}", { name: l.name }), () => c.label(l.id, true), { deep: true });
      if (mails.some((m) => has(m, l.id))) add(`unlabel:${l.id}`, t("Lepas label {name}", { name: l.name }), () => c.label(l.id, false), { deep: true });
    }
  }

  if (!c.composing) add("compose", t("Email baru"), c.compose, { keys: modKey("N") });
  if (!c.syncing) add("sync", t("Sinkronkan"), c.sync);

  if (c.unified && c.accounts.length > 1) add("go:unified", t("Semua kotak masuk"), () => c.go({ mailbox: null, unified: true }), { hint: t("Folder") });
  for (const f of c.folders) add(`folder:${f.id}`, f.name, () => c.go({ mailbox: f.id }), { hint: f.path ?? t("Folder"), keys: f.role === "inbox" ? t("g lalu i") : undefined });
  add("go:starred", t("Berbintang"), () => c.go({ mailbox: null, starred: true }), { hint: t("Folder") });
  for (const l of c.labels) add(`go-label:${l.id}`, l.name, () => c.go({ mailbox: null, label: l.id }), { hint: t("Label") });
  for (const s of c.saved) add(`saved:${s.id}`, s.name, () => c.search(s.query), { hint: t("Pencarian tersimpan") });
  const screen = (id: Screen, name: string) => add(`go:${id}`, name, () => c.show(id), { hint: t("Layar") });
  if (c.caps?.calendars) screen("calendar", t("Kalender"));
  if (c.caps?.contacts) screen("contacts", t("Kontak"));
  screen("tasks", t("Tugas"));
  screen("notes", t("Catatan"));

  // Ganti akun membuang jendela tulis beserta lampirannya.
  if (!c.composing) for (const a of c.accounts) if (a !== c.account) add(`account:${a}`, t("Ganti ke akun {account}", { account: a }), () => c.switchAccount(a));

  add("settings", t("Pengaturan"), () => c.settings("umum"));
  for (const s of visibleSections(c.caps)) add(`settings:${s.id}`, t(s.label), () => c.settings(s.id), { hint: t("Pengaturan"), deep: true });
  add("theme:light", t("Tema terang"), () => c.theme("light"));
  add("theme:dark", t("Tema gelap"), () => c.theme("dark"));
  add("theme:system", t("Tema ikuti sistem"), () => c.theme("system"));
  add("shortcuts", t("Pintasan keyboard"), c.help, { keys: "?" });

  const query = typed.trim();
  if (query) add("search", t("Cari \"{text}\" di email", { text: query }), () => c.search(query), { fallback: true });
  return out;
}
