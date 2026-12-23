import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  IconAddressBook, IconAlertOctagon, IconCalendar, IconArchive, IconBookmark, IconFileText, IconInbox, IconLayoutSidebarLeftCollapse, IconLayoutSidebarLeftExpand, IconLogout, IconMail, IconMailOpened,
  IconAdjustmentsHorizontal, IconCheck, IconChecks, IconPaperclip, IconPencil, IconPlus, IconRefresh, IconSearch, IconSend, IconSettings, IconStar, IconTrash, IconX,
  IconArrowLeft, IconSquareCheck, IconNotes,
} from "@tabler/icons-react";
import type { AccountInfo, Backend, Capabilities, Email, LabelDef, Opened, SavedSearch, Snapshot, Status, View } from "../data/backend";
import { Composer, draftKey, draftServerKey, emptyDraft, escapeHtml, type Draft } from "./Composer";
import { Avatar, Reader } from "./Reader";
import { Today } from "./Today";
import { dayText } from "./taskLists";
import { Contacts } from "./Contacts";
import { Tasks } from "./Tasks";
import { Notes } from "./Notes";
import { Calendar, type CalendarRequest } from "./Calendar";
import { FolderRow } from "./FolderRow";
import { Toast } from "./Toast";
import { ContextMenu, type MenuItem } from "./ContextMenu";
import { clear as clearSelection, prune, range, selectAll, toggle, type Selection } from "./selection";
import { shortcutAction } from "./shortcuts";
import { LabelMenu } from "./LabelMenu";
import { LabelRow } from "./LabelRow";
import { AdvancedSearch } from "./AdvancedSearch";
import { chips as searchChips, formatSearch, parseSearch } from "./searchQuery";
import { readableTextColor } from "./labels";
import { draftFromMailto, draftFromOutgoing } from "./drafts";
import { planOpenEmail } from "./openEmail";
import { SettingsDialog } from "./SettingsDialog";
import { parseLibrary, signatureBlock, signatureFor, type SignatureLibrary } from "./signatures";
import { checkForUpdate, dueForCheck, type AvailableUpdate } from "../updater";
import { groupLabel, longTime, shortTime } from "./format";
import { LettraMark } from "./LettraMark";
import { AccountSwitcher } from "./AccountSwitcher";
import { t } from "../i18n";
import { errorText, translateRust } from "../locales/errors";
import { noteFromEmail, taskFromEmail } from "./emailPim";

type ListPrefs = { threads: boolean; pane: "right" | "bottom" | "off"; sort: "date" | "from" | "subject" | "size"; dir: "desc" | "asc"; group: "date" | "none"; listW: number; listH: number };
const DEFAULT_PREFS: ListPrefs = { threads: true, pane: "right", sort: "date", dir: "desc", group: "date", listW: 340, listH: 320 };
function loadPrefs(): ListPrefs {
  try { return { ...DEFAULT_PREFS, ...JSON.parse(localStorage.getItem("lettra.listView") ?? "{}") }; } catch { return DEFAULT_PREFS; }
}

const ROLES: Record<string, { name: string; icon: typeof IconInbox; order: number }> = {
  inbox: { name: "Kotak Masuk", icon: IconInbox, order: 0 },
  drafts: { name: "Draft", icon: IconFileText, order: 1 },
  sent: { name: "Terkirim", icon: IconSend, order: 2 },
  archive: { name: "Arsip", icon: IconArchive, order: 3 },
  junk: { name: "Junk", icon: IconAlertOctagon, order: 4 },
  trash: { name: "Sampah", icon: IconTrash, order: 5 },
};

const empty: Snapshot = { folders: [], emails: [], outbox: [], addresses: [] };

export function Mailbox({ backend, onAccount }: { backend: Backend; onAccount: (next: AccountInfo | null) => void }) {
  const [view, setView] = useState<View>({ mailbox: null });
  const [data, setData] = useState<Snapshot>(empty);
  const [filter, setFilter] = useState<"all" | "unread">("all");
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<Email[] | null>(null);
  /** Pencarian lanjutan di server (akun IMAP dan Exchange) masih berjalan. */
  const [searching, setSearching] = useState(false);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [content, setContent] = useState<Opened | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [status, setStatus] = useState<Status>({ offline: false, needLogin: false, message: null });
  const [notice, setNotice] = useState("");
  const [signature, setSignature] = useState("");
  const [sigLib, setSigLib] = useState<SignatureLibrary>({ list: [], newId: null, replyId: null });
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState<"umum" | "akun">("umum");
  const [collapsed, setCollapsed] = useState(false);
  const [confirm, setConfirm] = useState<"destroy" | "destroyBulk" | "logout" | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [limit, setLimit] = useState(500);
  const [section, setSection] = useState<"mail" | "contacts" | "calendar" | "tasks" | "notes">("mail");
  // Permintaan dari email ke kalender: lompat ke tanggal, atau buka form acara terisi.
  const rail = useRef<HTMLElement>(null);
  const [railY, setRailY] = useState(0);
  const [calendarRequest, setCalendarRequest] = useState<CalendarRequest | null>(null);
  // Tugas atau catatan yang dibuka saat pindah layar; dibuang begitu layarnya ditinggal.
  const [taskUid, setTaskUid] = useState<string | null>(null);
  const [noteUid, setNoteUid] = useState<string | null>(null);
  // Email yang dibuka dari tugas, walau tidak ada di daftar folder yang termuat.
  const [linked, setLinked] = useState<Email | null>(null);
  const sectionRef = useRef(section);
  sectionRef.current = section;
  useEffect(() => {
    if (section !== "tasks") setTaskUid(null);
    if (section !== "notes") setNoteUid(null);
  }, [section]);
  const [caps, setCaps] = useState<Capabilities | null>(null);
  const [creatingFolder, setCreatingFolder] = useState(false);
  const [newFolder, setNewFolder] = useState("");
  const [folderError, setFolderError] = useState("");
  const [selection, setSelection] = useState<Selection>(clearSelection());
  const [toast, setToast] = useState<{ text: string; undo?: () => void } | null>(null);
  // Email yang masih bisa dibatalkan pengirimannya.
  const [held, setHeld] = useState<{ id: number; subject: string; until: number }[]>([]);
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const [menu, setMenu] = useState<{ x: number; y: number; email: Email } | null>(null);
  const [folderMenu, setFolderMenu] = useState<{ x: number; y: number; id: string; name: string } | null>(null);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [dropTarget, setDropTarget] = useState<string | null>(null);
  const [labelDefs, setLabelDefs] = useState<LabelDef[]>([]);
  const [saved, setSaved] = useState<SavedSearch[]>([]);
  const [labelMenu, setLabelMenu] = useState(false);
  const [advOpen, setAdvOpen] = useState(false);
  const [savingSearch, setSavingSearch] = useState(false);
  const [searchName, setSearchName] = useState("");
  const [prefs, setPrefsState] = useState<ListPrefs>(loadPrefs);
  const [update, setUpdate] = useState<AvailableUpdate | null>(null);
  const [updating, setUpdating] = useState<number | null | false>(false);
  useEffect(() => {
    // Cek pembaruan diam-diam beberapa detik setelah dibuka; gagal (offline dsb.) diabaikan.
    if (!dueForCheck()) return;
    const timer = setTimeout(() => { checkForUpdate().then(setUpdate).catch(() => {}); }, 8000);
    return () => clearTimeout(timer);
  }, []);
  const [viewMenu, setViewMenu] = useState(false);
  /** Geser garis antara daftar dan panel baca. Lebar/tinggi baru disimpan saat dilepas. */
  function startResize(e: React.PointerEvent<HTMLDivElement>) {
    e.preventDefault();
    const bottom = prefs.pane === "bottom";
    const list = (e.currentTarget.parentElement as HTMLElement).getBoundingClientRect();
    const app = (e.currentTarget.closest(".app") as HTMLElement).getBoundingClientRect();
    let last = bottom ? prefs.listH : prefs.listW;
    const move = (ev: PointerEvent) => {
      last = bottom
        ? Math.round(Math.min(Math.max(ev.clientY - list.top, 140), app.height - 200))
        : Math.round(Math.min(Math.max(ev.clientX - list.left, 260), app.right - list.left - 360));
      setPrefsState((old) => ({ ...old, [bottom ? "listH" : "listW"]: last }));
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      document.body.classList.remove("resizing");
      setPrefs({ [bottom ? "listH" : "listW"]: last });
    };
    document.body.classList.add("resizing");
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  }
  const setPrefs = (patch: Partial<ListPrefs>) => setPrefsState((old) => {
    const next = { ...old, ...patch };
    localStorage.setItem("lettra.listView", JSON.stringify(next));
    return next;
  });
  const pendingOpen = useRef<string | null>(null);
  const viewRef = useRef(view);
  viewRef.current = view;

  const reload = useCallback(() => {
    const v = viewRef.current;
    backend.snapshot(v, limit).then((s) => { if (viewRef.current === v) setData(s); }).catch((e) => setNotice(String(e)));
  }, [backend, limit]);

  useEffect(() => { reload(); }, [view, reload]);
  // Naik tiap data berubah, supaya Tugas dan Catatan memuat ulang daftarnya.
  const [pimTick, setPimTick] = useState(0);
  useEffect(() => backend.subscribe(() => { reload(); setPimTick((n) => n + 1); }, setStatus), [backend, reload]);
  useEffect(() => {
    loadSignatures();
  }, [backend]); // eslint-disable-line react-hooks/exhaustive-deps
  function loadSignatures() {
    backend.settings().then((s) => { setSignature(s.signature ?? ""); setSigLib(parseLibrary(s, t("Tanda tangan"))); }).catch(() => {});
  }
  useEffect(() => {
    backend.capabilities().then(setCaps).catch(() => {});
  }, [backend]);
  // Server kalender dan kontak akun IMAP ditemukan di latar, jadi menunya bisa baru muncul setelah sinkron.
  const readOnly = !!caps?.calendarReadOnly;
  useEffect(() => {
    if ((readOnly || caps?.calendarInvites === false) && pimTick) backend.capabilities().then(setCaps).catch(() => {});
  }, [backend, readOnly, caps?.calendarInvites, pimTick]);
  useEffect(() => {
    const bawa = backend.subscribeDesktop;
    if (!bawa) return;
    return bawa.call(backend, {
      onMailto: (draft) => { const d = draftFromMailto(draft); setDraft({ ...emptyDraft, ...d }); },
      onNew: () => compose(),
      onOpenEmail: (target) => {
        const rencana = planOpenEmail(data.emails.map((m) => m.id), target);
        if (rencana.action === "select") {
          setSection("mail");
          setSelectedId(target.id);
          return;
        }
        pendingOpen.current = target.id;
        go({ mailbox: rencana.mailbox });
      },
      onOpenTask: (target) => {
        if (target.account !== backend.account) return;
        setTaskUid(target.uid);
        setSection("tasks");
      },
    });
  }, [backend, data.emails]);

  useEffect(() => {
    backend.labelList().then(setLabelDefs).catch(() => {});
    backend.savedSearches().then(setSaved).catch(() => {});
  }, [backend, data]);

  useEffect(() => {
    setSearching(false);
    if (!query.trim()) { setResults(null); return; }
    let live = true;
    let later: ReturnType<typeof setTimeout> | undefined;
    const wanted = parseSearch(query);
    const timer = setTimeout(() => {
      const local = backend.searchAdvanced(wanted)
        .then((r) => live && setResults(r))
        .catch((e) => { if (live) { setResults([]); setNotice(t("Pencarian butuh koneksi. {e}", { e })); } });
      if (!backend.searchServer) return;
      // Server ditanya setelah pengguna berhenti mengetik; hasil dari komputer ini sudah tampil lebih dulu.
      setSearching(true);
      later = setTimeout(() => {
        local.then(() => (live ? backend.searchServer!(wanted) : null))
          .then((more) => {
            if (!live || !more) return;
            setResults((old) => {
              const have = new Set((old ?? []).map((m) => m.id));
              return [...(old ?? []), ...more.filter((m) => !have.has(m.id))];
            });
          })
          .catch((e) => { if (live) setNotice(t("Pencarian di server gagal, yang tampil hanya email di komputer ini. {e}", { e: errorText(e) })); })
          .finally(() => { if (live) setSearching(false); });
      }, 400);
    }, 300);
    return () => { live = false; clearTimeout(timer); clearTimeout(later); };
  }, [backend, query]);

  const folders = useMemo(() => [...data.folders].sort((a, b) => (ROLES[a.role ?? ""]?.order ?? 9) - (ROLES[b.role ?? ""]?.order ?? 9)), [data.folders]);
  const roleId = (role: string) => folders.find((f) => f.role === role)?.id;
  /** Subfolder dari folder sistem (mis. Inbox/Billing) tampil di bawah folder sistemnya, bukan di daftar Folder. */
  const sysPrefixes = useMemo(() => folders.filter((f) => f.role && ROLES[f.role]).map((f) => ({ id: f.id, prefix: `${(f.path || f.name).toLowerCase()}/` })), [folders]);
  const parentSys = (f: { path?: string; role: string | null }) => (!f.role || !ROLES[f.role]) && f.path ? sysPrefixes.find((p) => f.path!.toLowerCase().startsWith(p.prefix))?.id : undefined;
  const folderRow = (f: (typeof folders)[number]) => (
    <FolderRow key={f.id} folder={f} active={activeId === f.id && !query}
      onOpen={() => go({ mailbox: f.id })}
      onRename={(name) => backend.renameFolder(f.id, name)}
      onDelete={async () => {
        await backend.deleteFolder(f.id);
        if (activeId === f.id) go({ mailbox: null });
      }} />
  );
  const folderName = (f: { name: string; role: string | null }) => (ROLES[f.role ?? ""] ? t(ROLES[f.role ?? ""].name) : f.name);
  const activeId = view.starred || view.label ? null : view.mailbox ?? roleId("inbox") ?? null;
  const current = folders.find((f) => f.id === activeId);
  useEffect(() => {
    if (activeId) backend.folderOpened?.(activeId).catch(() => {});
  }, [activeId, backend]);

  const emails = results ?? data.emails;
  // Hanya akun IMAP (calendarInvites terisi) dan Exchange yang mencari dalam dua tahap.
  const searchingServer = searching && (caps?.calendarInvites != null || !!backend.server?.startsWith("ews:"));
  // Per percakapan: satu baris per thread, diwakili email terbaru. Per pesan: satu baris per email.
  const rows = useMemo(() => {
    let list: Email[][];
    if (prefs.threads) {
      const groups = new Map<string, Email[]>();
      for (const m of emails) groups.set(m.threadId || m.id, [...(groups.get(m.threadId || m.id) ?? []), m]);
      list = [...groups.values()];
    } else {
      list = emails.map((m) => [m]);
    }
    list = list.filter((g) => filter === "all" || g.some((m) => m.unread));
    const key = (m: Email) => prefs.sort === "from" ? (m.fromName || m.fromEmail).toLowerCase() : prefs.sort === "subject" ? m.subject.toLowerCase() : m.receivedAt;
    const sign = prefs.dir === "asc" ? 1 : -1;
    // Percakapan diurutkan menurut email terbesarnya.
    const size = (g: Email[]) => Math.max(...g.map((m) => m.size ?? 0));
    const cmp = prefs.sort === "size" ? (a: Email[], b: Email[]) => size(a) - size(b) : (a: Email[], b: Email[]) => key(a[0]).localeCompare(key(b[0]));
    return list.sort((a, b) => sign * cmp(a, b) || b[0].receivedAt.localeCompare(a[0].receivedAt));
  }, [emails, filter, prefs.threads, prefs.sort, prefs.dir]);
  const dateHeads = prefs.group === "date" && prefs.sort === "date";
  const selected = emails.find((m) => m.id === selectedId) ?? (linked && linked.id === selectedId ? linked : null);
  const [threadMails, setThreadMails] = useState<Email[]>([]);
  const threadId = selected?.threadId;
  useEffect(() => {
    if (!threadId || !selectedId) { setThreadMails([]); return; }
    let live = true;
    // Percakapan diambil dari server supaya balasan di folder lain ikut tampil.
    backend.thread(threadId).then((list) => { if (live) setThreadMails(list); }).catch(() => {});
    return () => { live = false; };
  }, [backend, threadId, selectedId]);
  const thread = selected ? (threadMails.length > 1 ? threadMails : emails.filter((m) => m.threadId === selected.threadId)) : [];

  const fail = (e: unknown) => setNotice(String(e));

  // Email yang diminta dari notifikasi dibuka setelah folder tujuannya termuat.
  useEffect(() => {
    const target = pendingOpen.current;
    if (!target) return;
    if (data.emails.some((m) => m.id === target)) {
      setSection("mail");
      setSelectedId(target);
      pendingOpen.current = null;
    }
  }, [data.emails]);

  // Pilihan dibuang kalau emailnya sudah tidak ada di daftar (mis. habis dipindah).
  useEffect(() => {
    setSelection((old) => {
      const sisa = prune(old, rows.map((g) => g[0].id));
      return sisa.ids.size === old.ids.size ? old : sisa;
    });
  }, [rows]);
  function act(kind: Parameters<Backend["action"]>[0], m: Email, value?: boolean, mailbox?: string) {
    // Hasil pencarian tidak ikut dimuat ulang, jadi diperbarui di sini.
    setResults((r) => r && r.map((x) => x.id !== m.id ? x : kind === "flag" ? { ...x, flagged: !!value } : kind === "seen" ? { ...x, unread: !value } : x));
    setLinked((x) => x && x.id === m.id ? (kind === "flag" ? { ...x, flagged: !!value } : kind === "seen" ? { ...x, unread: !value } : x) : x);
    backend.action(kind, m.id, value, mailbox).catch(fail);
  }
  function open(m: Email) {
    setSelectedId(m.id);
    setContent(null);
    setConfirm(null);
    if (m.unread) act("seen", m, true);
  }
  /** Isi email untuk tugas atau catatan: yang sudah terbuka, atau dimuat dulu. */
  async function opened(m: Email): Promise<Opened> {
    if (selected?.id === m.id && content) return content;
    return backend.open(m.id, false);
  }
  async function makeTask(m: Email) {
    try {
      const o = await opened(m);
      const saved = await backend.saveTask(taskFromEmail(m, o.messageId));
      setTaskUid(saved.uid);
      setSection("tasks");
    } catch (e) {
      setToast({ text: errorText(e) });
    }
  }
  async function makeNote(m: Email) {
    try {
      const o = await opened(m);
      const saved = await backend.saveNote(noteFromEmail(m, o.text || m.preview));
      setNoteUid(saved.uid);
      setSection("notes");
    } catch (e) {
      setToast({ text: errorText(e) });
    }
  }
  /** "Buka email" dari tugas: cari menurut Message-ID, lalu tampilkan lewat jalur buka email biasa. */
  async function openLinked(messageId: string) {
    setToast({ text: t("Mencari email…") });
    try {
      const m = await backend.openByMessageId(messageId);
      // Pengguna sudah pindah layar selama pencarian: jangan ditarik ke Email.
      if (sectionRef.current !== "tasks") { setToast(null); return; }
      setToast(null);
      setLinked(m);
      setSelection(clearSelection());
      const plan = planOpenEmail(data.emails.map((x) => x.id), { id: m.id, mailboxId: m.mailboxIds[0] ?? "" });
      if (plan.action === "switch" && plan.mailbox) go({ mailbox: plan.mailbox });
      else { setSection("mail"); setQuery(""); }
      open(m);
    } catch (e) {
      setToast({ text: errorText(e) });
    }
  }
  function go(v: View) { setSection("mail"); setView(v); setQuery(""); setSelectedId(null); setNotice(""); }

  async function simpanFolderBaru() {
    const nama = newFolder.trim();
    if (!nama) { setFolderError(t("Nama folder harus diisi")); return; }
    try {
      await backend.createFolder(nama);
      setCreatingFolder(false);
      setNewFolder("");
      setFolderError("");
    } catch (e) {
      setFolderError(String(e));
    }
  }
  /** Pindahkan beberapa email, lalu tawarkan urungkan selama 6 detik. */
  function moveIds(ids: string[], mailbox: string, label: string) {
    if (!ids.length || !mailbox) return;
    const before = data.emails
      .filter((m) => ids.includes(m.id))
      .map((m) => ({ id: m.id, mailbox: m.mailboxIds[0] ?? roleId("inbox") ?? "" }));
    backend.actionBulk("move", ids, undefined, mailbox).catch(fail);
    setSelection(clearSelection());
    setToast({
      text: ids.length === 1 ? t("Email dipindahkan ke {label}.", { label }) : t("{length} email dipindahkan ke {label}.", { length: ids.length, label }),
      undo: () => {
        for (const item of before) {
          if (item.mailbox) backend.actionBulk("move", [item.id], undefined, item.mailbox).catch(fail);
        }
      },
    });
  }

  function flagIds(kind: "flag" | "seen", ids: string[], value: boolean) {
    if (!ids.length) return;
    backend.actionBulk(kind, ids, value).catch(fail);
    setSelection(clearSelection());
  }

  function destroyIds(ids: string[]) {
    if (!ids.length) return;
    backend.actionBulk("destroy", ids).catch(fail);
    setSelection(clearSelection());
    setConfirm(null);
  }

  /** Email yang dipilih, atau email pada baris tertentu. */
  function targetIds(email?: Email | null) {
    if (selection.ids.size > 0) return [...selection.ids];
    return email ? [email.id] : [];
  }

  function moveTo(mailbox: string | undefined) {
    if (!selected || !mailbox) return;
    act("move", selected, undefined, mailbox);
    setResults((r) => r && r.filter((x) => x.id !== selected.id));
    setSelectedId(null);
  }
  function remove() {
    if (!selected) return;
    const trash = roleId("trash");
    if (trash && !selected.mailboxIds.includes(trash)) { moveTo(trash); return; }
    if (confirm !== "destroy") { setConfirm("destroy"); return; }
    act("destroy", selected);
    setResults((r) => r && r.filter((x) => x.id !== selected.id));
    setSelectedId(null);
    setConfirm(null);
  }

  function signatureHtml(kind: "new" | "reply" = "new") {
    if (sigLib.list.length) {
      const block = signatureBlock(signatureFor(sigLib, kind));
      return block ? `<p><br></p>${block}` : "";
    }
    const text = signature.trim();
    if (!text) return "";
    return `<p><br></p><div data-signature>--<br>${escapeHtml(text).replace(/\n/g, "<br>")}</div>`;
  }


  function compose() {
    const saved = localStorage.getItem(draftKey(backend.account));
    setDraft(saved ? JSON.parse(saved) : { ...emptyDraft, html: signatureHtml() });
  }
  const dropHeld = (id: number) => setHeld((old) => old.filter((h) => h.id !== id));
  /** Hentikan pengiriman, lalu buka lagi emailnya di jendela tulis. */
  async function reopenSend(id: number) {
    dropHeld(id);
    try {
      const message = await backend.undoSend(id);
      if (draftRef.current) {
        setToast({ text: t("Email tidak dikirim. Tutup dulu jendela tulis, lalu pilih Ubah di Kotak Keluar.") });
        return;
      }
      // Draft lain yang tersimpan di server tidak boleh tertimpa email ini.
      localStorage.removeItem(draftServerKey(backend.account));
      setDraft(draftFromOutgoing(message));
      backend.outbox(id, false).catch(fail);
    } catch (e) {
      setToast({ text: errorText(e) });
    }
  }
  function quoted(m: Email) {
    const text = content?.text || m.preview;
    return `<p><br></p><p>Pada ${escapeHtml(longTime(m.receivedAt))}, ${escapeHtml(m.fromName)} menulis:</p><blockquote>${escapeHtml(text).replace(/\n/g, "<br>")}</blockquote>`;
  }
  function reply(all: boolean) {
    if (!selected) return;
    const me = backend.account.toLowerCase();
    const notMe = (s: string) => s.split(",").map((x) => x.trim()).filter((x) => x && !x.toLowerCase().includes(me));
    const mine = selected.fromEmail.toLowerCase() === me;
    const to = mine ? selected.to : selected.replyTo || selected.fromEmail;
    setDraft({
      to,
      cc: all ? [...(mine ? [] : notMe(selected.to)), ...notMe(selected.cc)].join(", ") : "",
      subject: /^re:/i.test(selected.subject) ? selected.subject : `Re: ${selected.subject}`,
      html: signatureHtml("reply") + quoted(selected),
      inReplyTo: content?.messageId || null,
    });
  }
  function forward() {
    if (!selected) return;
    // Lampiran asli ikut diteruskan. Blob-nya sudah ada di akun yang sama,
    // jadi cukup kirim blobId-nya dan server memakai ulang tanpa upload lagi.
    const files = (content?.attachments ?? []).map((a) => ({ name: a.name, mime: a.mime, data: "", blobId: a.blobId }));
    setDraft({ ...emptyDraft, subject: `Fwd: ${selected.subject}`, html: signatureHtml("reply") + quoted(selected), files });
  }

  const pendingG = useRef(0);

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      const typing = (e.target as HTMLElement).closest("input, textarea, select, [contenteditable]");
      const mod = e.metaKey || e.ctrlKey;
      const k = e.key.toLowerCase();
      if (mod && k === "k") { e.preventDefault(); document.getElementById("search")?.focus(); return; }
      if (mod && k === "n") { e.preventDefault(); compose(); return; }
      if (mod && k === "a" && section === "mail" && !typing) {
        e.preventDefault();
        setSelection(selectAll(rows.map((g) => g[0].id)));
        return;
      }
      if (e.key === "Escape" && shortcutsOpen) { setShortcutsOpen(false); return; }
      // Pintasan email tidak boleh menghapus atau memindahkan email dari layar lain.
      if (section !== "mail") return;
      if (typing || mod || draft || menu || shortcutsOpen || folderMenu) return;
      if (e.key === "Escape") { setSelection(clearSelection()); setConfirm(null); if (prefs.pane === "off") setSelectedId(null); return; }
      if (k === "g") { pendingG.current = Date.now(); return; }

      const pending = Date.now() - pendingG.current < 1000;
      if (pending) pendingG.current = 0;
      const action = shortcutAction(e.key, pending);
      const ids = targetIds(selected);
      switch (action.kind) {
        case "open": {
          const list = rows.map((g) => g[0]);
          const index = selected ? list.findIndex((m) => m.id === selected.id) : -1;
          const next = list[Math.min(Math.max(index + action.delta, 0), list.length - 1)];
          if (next) open(next);
          break;
        }
        case "toggle":
          if (selected) setSelection(toggle(selection, selected.id));
          break;
        case "trash":
          if (ids.length) moveIds(ids, roleId("trash") ?? "", t("Sampah"));
          break;
        case "archive":
          if (ids.length) moveIds(ids, roleId("archive") ?? "", t("Arsip"));
          break;
        case "reply":
          reply(action.all);
          break;
        case "forward":
          forward();
          break;
        case "star":
          if (selected) act("flag", selected, !selected.flagged);
          break;
        case "unread":
          if (selected) act("seen", selected, false);
          break;
        case "inbox":
          go({ mailbox: null });
          break;
        case "shortcuts":
          setShortcutsOpen(true);
          break;
        default:
          return;
      }
      e.preventDefault();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  async function logout() {
    if (backend.live && confirm !== "logout") { setConfirm("logout"); return; }
    try {
      onAccount(await backend.logout());
    } catch (e) { fail(e); }
  }

  const name = backend.account.split("@")[0].replace(/^\w/, (c) => c.toUpperCase());
  const searched = parseSearch(query);
  const inbox = folders.find((f) => f.role === "inbox");
  const today = (hint: string, withTasks = true) => (
    <Today backend={backend} hint={hint} refresh={`${pimTick}-${inbox?.unread}-${inbox?.total}`} inbox={inbox?.id} unread={inbox?.unread ?? 0} calendar={!!caps?.calendars} tasks={withTasks}
      onEmail={(m) => { go({ mailbox: inbox?.id ?? null }); setLinked(m); open(m); }}
      onEvent={(o) => { setCalendarRequest({ date: `${dayText(new Date(o.startUtc))}T00:00:00`, seq: Date.now() }); setSection("calendar"); }}
      onTask={(uid) => { setTaskUid(uid); setSection("tasks"); }} />
  );
  const title = query ? t("Hasil pencarian") : view.starred ? t("Berbintang") : view.label ? labelDefs.find((l) => l.id === view.label)?.name : current ? folderName(current) : t("Kotak Masuk");
  const outboxCount = data.outbox.length;

  // Penanda rel mengikuti tombol yang aktif. Kalender dan Kontak bisa muncul belakangan dan menggeser yang di bawahnya.
  useLayoutEffect(() => {
    const on = rail.current?.querySelector<HTMLElement>(".rail-btn.on");
    if (on) setRailY(on.offsetTop + (on.offsetHeight - 20) / 2);
  }, [section, caps?.calendars, caps?.contacts]);

  return (
    <div className={`app ${collapsed ? "collapsed" : ""} ${section !== "mail" ? "app-wide" : ""} ${section === "mail" && prefs.pane === "bottom" ? "pane-bottom" : ""} ${section === "mail" && prefs.pane === "off" ? `pane-off ${selectedId && selection.ids.size === 0 ? "reading" : ""}` : ""}`}
      style={{ "--list-w": `${prefs.listW}px`, "--list-h": `${prefs.listH}px` } as React.CSSProperties}>
      <nav className="rail" ref={rail} aria-label={t("Aplikasi")}>
        <span className="rail-ind" aria-hidden="true" style={{ transform: `translateY(${railY}px)` }} />
        <span className="rail-mark" aria-hidden="true"><LettraMark size={16} /></span>
        <button className={`rail-btn ${section === "mail" ? "on" : ""}`} aria-current={section === "mail" ? "page" : undefined} title={t("Email")} aria-label={t("Email")}
          onClick={() => { setSection("mail"); setNotice(""); }}><IconMail size={20} /></button>
        {caps?.calendars && (
          <button className={`rail-btn ${section === "calendar" ? "on" : ""}`} aria-current={section === "calendar" ? "page" : undefined} title={t("Kalender")} aria-label={t("Kalender")}
            onClick={() => { setSection("calendar"); setNotice(""); }}><IconCalendar size={20} /></button>
        )}
        {caps?.contacts && (
          <button className={`rail-btn ${section === "contacts" ? "on" : ""}`} aria-current={section === "contacts" ? "page" : undefined} title={t("Kontak")} aria-label={t("Kontak")}
            onClick={() => { setSection("contacts"); setNotice(""); }}><IconAddressBook size={20} /></button>
        )}
        <button className={`rail-btn ${section === "tasks" ? "on" : ""}`} aria-current={section === "tasks" ? "page" : undefined} title={t("Tugas")} aria-label={t("Tugas")}
          onClick={() => { setSection("tasks"); setNotice(""); }}><IconSquareCheck size={20} /></button>
        <button className={`rail-btn ${section === "notes" ? "on" : ""}`} aria-current={section === "notes" ? "page" : undefined} title={t("Catatan")} aria-label={t("Catatan")}
          onClick={() => { setSection("notes"); setNotice(""); }}><IconNotes size={20} /></button>
        <span className="rail-grow" />
        <button className="rail-btn" title={t("Pengaturan")} aria-label={t("Pengaturan")} onClick={() => { setSettingsTab("umum"); setSettingsOpen(true); }}><IconSettings size={20} /></button>
      </nav>
      <aside className="side" aria-label={t("Navigasi")}>
        <div className="brand">
          <span className="brand-mark"><LettraMark size={14} /></span>
          <span className="brand-name">{t("Lettra")}</span>
          <button className="icon-btn" aria-label={collapsed ? t("Lebarkan sidebar") : t("Ciutkan sidebar")} onClick={() => setCollapsed(!collapsed)}>
            {collapsed ? <IconLayoutSidebarLeftExpand size={18} /> : <IconLayoutSidebarLeftCollapse size={18} />}
          </button>
        </div>
        <AccountSwitcher backend={backend} collapsed={collapsed} onAccount={onAccount}
          onManage={() => { setSettingsTab("akun"); setSettingsOpen(true); }} />
        <button className="compose-btn" onClick={compose} title={t("Tulis email")}><IconPencil size={16} />{!collapsed && <span>{t("Email baru")}</span>}</button>

        {folders.filter((f) => f.role && ROLES[f.role]).map((f) => {
          const Icon = ROLES[f.role!].icon;
          const n = f.role === "drafts" ? f.total : f.role === "inbox" || f.role === "junk" ? f.unread : 0;
          return (
            <Fragment key={f.id}>
            <button draggable={false}
              className={`nav-item ${section === "mail" && activeId === f.id && !query ? "active" : ""} ${dropTarget === f.id ? "drop" : ""}`}
              title={folderName(f)} onClick={() => go({ mailbox: f.id })}
              onContextMenu={(e) => {
                if (!["trash", "junk"].includes(f.role ?? "")) return;
                e.preventDefault();
                setFolderMenu({ x: e.clientX, y: e.clientY, id: f.id, name: folderName(f) });
              }}
              onDragOver={(e) => { e.preventDefault(); setDropTarget(f.id); }}
              onDragLeave={() => setDropTarget(null)}
              onDrop={(e) => {
                e.preventDefault();
                setDropTarget(null);
                try {
                  const ids = JSON.parse(e.dataTransfer.getData("application/json")) as string[];
                  if (Array.isArray(ids) && ids.length) moveIds(ids, f.id, folderName(f));
                } catch { /* data bukan dari aplikasi ini */ }
              }}>
              <Icon size={17} /> <span>{folderName(f)}</span> {n > 0 && <span className={`count ${f.role === "drafts" ? "" : "unread"}`}>{n}</span>}
            </button>
            {folders.filter((c) => parentSys(c) === f.id).map(folderRow)}
            </Fragment>
          );
        })}
        <button className={`nav-item ${section === "mail" && view.starred && !query ? "active" : ""}`} title={t("Berbintang")} onClick={() => go({ mailbox: null, starred: true })}><IconStar size={17} /> <span>{t("Berbintang")}</span></button>

        <div className="section section-row">
          <span>{t("Folder")}</span>
          <button className="icon-btn" aria-label={t("Folder baru")}
            onClick={() => { setCreatingFolder(true); setNewFolder(""); setFolderError(""); }}>
            <IconPlus size={14} />
          </button>
        </div>
        {creatingFolder && (
          <div className="folder-edit">
            <input autoFocus aria-label={t("Nama folder")} value={newFolder} placeholder={t("Nama folder")}
              onChange={(e) => { setNewFolder(e.target.value); setFolderError(""); }}
              onKeyDown={(e) => {
                if (e.key === "Enter") void simpanFolderBaru();
                if (e.key === "Escape") { setCreatingFolder(false); setNewFolder(""); setFolderError(""); }
              }} />
            <div className="folder-edit-actions">
              <button className="link" onClick={() => void simpanFolderBaru()}>{t("Simpan")}</button>
              <button className="link" onClick={() => { setCreatingFolder(false); setNewFolder(""); setFolderError(""); }}>{t("Batal")}</button>
            </div>
            {folderError && <p className="error" role="alert">{folderError}</p>}
          </div>
        )}
        {folders.filter((f) => (!f.role || !ROLES[f.role]) && !parentSys(f)).map(folderRow)}

        <div className="section section-row">
          <span>{t("Label")}</span>
          <button className="icon-btn" aria-label={t("Label baru")} onClick={() => setLabelMenu(true)}><IconPlus size={14} /></button>
        </div>
        {labelDefs.map((l) => (
          <LabelRow key={l.id} label={l} active={section === "mail" && view.label === l.id && !query}
            onOpen={() => go({ mailbox: null, label: l.id })}
            onSave={async (name, color) => {
              const saved = await backend.labelRename(l.id, name, color);
              setLabelDefs((old) => old.map((x) => (x.id === l.id ? saved : x)));
            }}
            onDelete={async () => {
              await backend.labelDelete(l.id);
              setLabelDefs((old) => old.filter((x) => x.id !== l.id));
              if (view.label === l.id) go({ mailbox: null });
            }} />
        ))}
        {saved.length > 0 && <div className="section">{t("Pencarian tersimpan")}</div>}
        {saved.map((item) => (
          <div key={item.id} className="saved-search">
            <button className="nav-item" title={item.query} onClick={() => setQuery(item.query)}>
              <IconSearch size={17} /> <span>{item.name}</span>
            </button>
            <button className="icon-btn" aria-label={t("Hapus pencarian {name}", { name: item.name })}
              onClick={() => backend.deleteSearch(item.id).then(() => setSaved((old) => old.filter((x) => x.id !== item.id))).catch(fail)}>×</button>
          </div>
        ))}

        {false && <>
          <div className="section">{t("Label")}</div>
          {backend.labels.map((l) => (
            <button key={l.id} className={`nav-item ${section === "mail" && view.label === l.id && !query ? "active" : ""}`} title={l.name} onClick={() => go({ mailbox: null, label: l.id })}>
              <IconBookmark size={17} style={{ color: l.color }} /> <span>{l.name}</span>
            </button>
          ))}
        </>}

        <div className="side-foot">
          {outboxCount > 0 && (
            <div className="outbox">
              <b>{t("Kotak Keluar (")}{outboxCount})</b>
              {data.outbox.map((o) => (
                <div key={o.id}>
                  <span title={o.to}>{o.kind === "kontak" ? t("Kontak: ") : o.kind === "acara" ? t("Acara: ") : ""}{(o.kind && o.kind !== "email" ? translateRust(o.subject) : o.subject) || (o.kind && o.kind !== "email" ? t("(tanpa nama)") : t("(tanpa subjek)"))}</span>
                  <small>{o.error ? translateRust(o.error) : t("Menunggu dikirim")}</small>
                  {o.error && <button className="link" onClick={() => backend.outbox(o.id, true).catch(fail)}>{t("Coba lagi")}</button>}
                  {o.error && o.kind === "email" && <button className="link" onClick={() => void reopenSend(o.id)}>{t("Ubah")}</button>}
                  <button className="link" onClick={() => { dropHeld(o.id); backend.outbox(o.id, false).catch(fail); }}>{t("Buang")}</button>
                </div>
              ))}
            </div>
          )}
          {status.needLogin && /^(imap|pop):/.test(backend.server ?? "") && backend.mailPassword && (
            <PasswordFix onSave={backend.mailPassword} />
          )}
          {status.message && <p className="status" role="status">{status.offline ? t("Offline. ") : ""}{status.message}</p>}
          <button className="nav-item" title={t("Keluar")} onClick={logout}>
            <IconLogout size={17} /> <span>{confirm === "logout" ? t("Yakin? Cache dihapus") : status.needLogin ? t("Masuk lagi") : t("Keluar")}</span>
          </button>
        </div>
      </aside>

      {section === "contacts" ? (
        <Contacts empty={today(t("Pilih kontak untuk dilihat"))} backend={backend} readOnly={!!caps?.contactsReadOnly} onCompose={(email) => { setSection("mail"); setDraft({ ...emptyDraft, to: email, html: signatureHtml() }); }} />
      ) : section === "tasks" ? (
        <Tasks empty={today(t("Pilih tugas untuk dilihat"), false)} backend={backend} refresh={pimTick} initialUid={taskUid} onOpenEmail={(id) => void openLinked(id)} accountNote={caps?.pimLocal ? t("Hanya disimpan di komputer ini") : undefined} />
      ) : section === "notes" ? (
        <Notes empty={today(t("Pilih catatan untuk dibuka"))} backend={backend} refresh={pimTick} initialUid={noteUid} accountNote={caps?.pimLocal ? t("Hanya disimpan di komputer ini") : undefined} />
      ) : section === "calendar" ? (
        <Calendar backend={backend} readOnly={readOnly} invites={caps?.calendarInvites ?? null} request={calendarRequest} onOpenTask={(uid) => { setTaskUid(uid); setSection("tasks"); }} />
      ) : (
        <>
          <section className={`list ${prefs.pane === "bottom" ? "compact" : ""}`} aria-label={t("Daftar email")}>
            <div className="pane-resizer" role="separator" aria-orientation={prefs.pane === "bottom" ? "horizontal" : "vertical"} aria-label={t("Ubah ukuran panel")} onPointerDown={startResize}
              onDoubleClick={() => setPrefs(prefs.pane === "bottom" ? { listH: DEFAULT_PREFS.listH } : { listW: DEFAULT_PREFS.listW })} />
        <div className="bar">
          <label className="search">
            <IconSearch size={16} />
            <input id="search" placeholder={t("Cari…")} value={query} onChange={(e) => { setQuery(e.target.value); setNotice(""); }} />
            {query ? <button aria-label={t("Hapus pencarian")} onClick={() => setQuery("")}><IconX size={14} /></button> : <kbd>{t("⌘K")}</kbd>}
          </label>
          <button className="icon-btn" aria-label={t("Filter")} title={t("Pencarian lanjutan")} onClick={() => setAdvOpen(true)}>
            <IconFileText size={16} />
          </button>
          <button className="icon-btn" aria-label={t("Sinkronkan")} title={t("Sinkronkan")} disabled={syncing}
            onClick={() => { setSyncing(true); backend.sync().catch(fail).finally(() => setSyncing(false)); }}>
            <IconRefresh size={16} className={syncing ? "spin" : ""} />
          </button>
        </div>
        <div className="list-head">
          <div>
            <h2>{title}</h2>
            {!query && current && <small>{current.total} {" "}{t("pesan ·")}{" "}{current.unread} {" "}{t("belum dibaca")}</small>}
          </div>
          <select className="select" value={filter} onChange={(e) => setFilter(e.target.value as "all" | "unread")} aria-label={t("Filter")}>
            <option value="all">{t("Semua")}</option>
            <option value="unread">{t("Belum dibaca")}</option>
          </select>
          {!query && current && current.unread > 0 && (
            <button className="icon-btn" aria-label={t("Tandai semua dibaca")} title={t("Tandai semua dibaca")} onClick={() => {
              backend.markFolderRead(activeId ?? "")
                .then((n) => setNotice(n === 0 ? t("Tidak ada email yang belum dibaca.") : t("{n} email ditandai dibaca.", { n })))
                .catch(fail);
            }}><IconChecks size={17} /></button>
          )}
          <button className={`icon-btn ${viewMenu ? "on" : ""}`} aria-label={t("Opsi tampilan")} title={t("Opsi tampilan")} aria-expanded={viewMenu} onClick={() => setViewMenu(!viewMenu)}>
            <IconAdjustmentsHorizontal size={17} />
          </button>
          {viewMenu && (
            <>
              <div className="view-menu-backdrop" onClick={() => setViewMenu(false)} />
              <div className="view-menu" role="menu" aria-label={t("Opsi tampilan")}>
                {([
                  [t("Tampilkan"), [[t("Per percakapan"), prefs.threads, { threads: true }], [t("Per pesan"), !prefs.threads, { threads: false }]]],
                  [t("Panel baca"), [[t("Di kanan"), prefs.pane === "right", { pane: "right" }], [t("Di bawah"), prefs.pane === "bottom", { pane: "bottom" }], [t("Mati"), prefs.pane === "off", { pane: "off" }]]],
                  [t("Urutkan"), [[t("Tanggal"), prefs.sort === "date", { sort: "date", dir: "desc" }], [t("Pengirim"), prefs.sort === "from", { sort: "from", dir: "asc" }], [t("Subjek"), prefs.sort === "subject", { sort: "subject", dir: "asc" }], [t("Ukuran"), prefs.sort === "size", { sort: "size", dir: "desc" }]]],
                  ["", prefs.sort === "size"
                    ? [[t("Terbesar dulu"), prefs.dir === "desc", { dir: "desc" }], [t("Terkecil dulu"), prefs.dir === "asc", { dir: "asc" }]]
                    : [[t("Terbaru dulu / Z ke A"), prefs.dir === "desc", { dir: "desc" }], [t("Terlama dulu / A ke Z"), prefs.dir === "asc", { dir: "asc" }]]],
                  [t("Kelompokkan"), [[t("Per tanggal"), prefs.group === "date", { group: "date" }], [t("Tanpa kelompok"), prefs.group === "none", { group: "none" }]]],
                ] as [string, [string, boolean, Partial<ListPrefs>][]][]).map(([head, items], i) => (
                  <div key={i} className="view-menu-group">
                    {head && <div className="view-menu-head">{head}</div>}
                    {items.map(([text, on, patch]) => (
                      <button key={text} role="menuitemradio" aria-checked={on} className={on ? "on" : ""} onClick={() => setPrefs(patch)}>
                        <span className="view-menu-check">{on && <IconCheck size={14} />}</span>{text}
                      </button>
                    ))}
                  </div>
                ))}
              </div>
            </>
          )}
        </div>
        {query && (
          <div className="search-chips">
            {searchChips({ ...searched, label: labelDefs.find((l) => l.id === searched.label)?.name ?? searched.label }).map((chip) => (
              <span key={chip.key} className="search-chip">
                {chip.text}
                <button aria-label={t("Hapus filter {text}", { text: chip.text })} onClick={() => {
                  const next = parseSearch(query);
                  delete (next as Record<string, unknown>)[chip.key];
                  setQuery(formatSearch(next));
                }}>×</button>
              </span>
            ))}
            {savingSearch ? (
              <>
                <input autoFocus aria-label={t("Nama pencarian")} value={searchName} onChange={(e) => setSearchName(e.target.value)} />
                <button className="link" onClick={() => {
                  backend.saveSearch(searchName, query).then((item) => { setSaved((old) => [...old, item]); setSavingSearch(false); setSearchName(""); }).catch(fail);
                }}>{t("Simpan")}</button>
                <button className="link" onClick={() => setSavingSearch(false)}>{t("Batal")}</button>
              </>
            ) : (
              <button className="link" onClick={() => setSavingSearch(true)}>{t("Simpan pencarian")}</button>
            )}
          </div>
        )}
        {notice && <p className="notice" role="status">{notice} <button aria-label={t("Tutup pemberitahuan")} onClick={() => setNotice("")}><IconX size={12} /></button></p>}
        {/* Kunci per folder: daftar masuk dari atas dengan halus saat pindah folder, bukan saat isinya berubah. */}
        <div className="list-scroll" key={view.starred ? "starred" : view.label ? `label:${view.label}` : activeId ?? ""}>
          {searchingServer && rows.length > 0 && <div className="date-head" role="status">{t("Mencari juga di server…")}</div>}
          {rows.length === 0 && <div className="empty">{query ? (results && !searchingServer ? t("Tidak ada email yang cocok.") : t("Mencari…")) : t("Tidak ada email di sini.")}</div>}
          {rows.map((group, index) => {
            const m = group[0];
            const unread = group.some((x) => x.unread);
            // Judul kelompok hanya muncul sekali, saat labelnya berubah.
            const label = groupLabel(m.receivedAt);
            const showHead = dateHeads && (index === 0 || groupLabel(rows[index - 1][0].receivedAt) !== label);
            return (
              <div key={m.id} className="card-wrap">
                {showHead && <div className="date-head">{label}</div>}
                <div role="button" tabIndex={0}
                  draggable
                  onDragStart={(e) => {
                    const ids = selection.ids.has(m.id) ? [...selection.ids] : [m.id];
                    e.dataTransfer.setData("application/json", JSON.stringify(ids));
                    e.dataTransfer.effectAllowed = "move";
                  }}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    if (!selection.ids.has(m.id)) setSelection({ ids: new Set([m.id]), anchor: m.id });
                    setMenu({ x: e.clientX, y: e.clientY, email: m });
                  }}
                  className={`card ${unread ? "unread" : ""} ${group.some((x) => x.id === selectedId) ? "selected" : ""} ${selection.ids.has(m.id) ? "checked" : ""}`}
                  onClick={(e) => {
                    if (e.shiftKey) { setSelection(range(selection, rows.map((g) => g[0].id), m.id)); return; }
                    if (e.metaKey || e.ctrlKey) { setSelection(toggle(selection, m.id)); return; }
                    open(m);
                  }}
                  onKeyDown={(e) => e.key === "Enter" && open(m)}>
                <div className="card-lead">
                  <Avatar name={m.fromName || m.fromEmail} size={34} />
                  <label className="pick" onClick={(e) => e.stopPropagation()}>
                    <input type="checkbox" checked={selection.ids.has(m.id)} aria-label={t("Pilih {v0}", { v0: m.subject || t("(tanpa subjek)") })}
                      onChange={() => setSelection(toggle(selection, m.id))} />
                  </label>
                </div>
                <div className="card-body">
                <div className="card-top">
                  {unread && <span className="dot" aria-label={t("Belum dibaca")} />}
                  <span className="card-from">{m.fromName}{group.length > 1 && ` (${group.length})`}</span>
                  {m.hasAttachment && <IconPaperclip size={13} />}
                  <span className="card-time">{shortTime(m.receivedAt, dateHeads)}</span>
                  <button className={`star ${m.flagged ? "on" : ""}`} aria-label={m.flagged ? t("Hapus bintang") : t("Beri bintang")}
                    onClick={(e) => { e.stopPropagation(); act("flag", m, !m.flagged); }}>
                    <IconStar size={14} fill={m.flagged ? "currentColor" : "none"} />
                  </button>
                </div>
                <div className="card-subject">{m.subject || t("(tanpa subjek)")}</div>
                <div className="card-preview">{m.preview}</div>
                {(m.keywords ?? []).some((k) => k.startsWith("$label-")) && (
                  <div className="pills">
                    {(m.keywords ?? []).filter((k) => k.startsWith("$label-")).map((k) => {
                      const slug = k.slice(7);
                      const l = labelDefs.find((x) => x.id === slug);
                      return <span key={k} className="pill" style={{ background: l?.color ?? "var(--text-3)", color: readableTextColor(l?.color ?? "#9aa0a9") }}>{l?.name ?? slug}</span>;
                    })}
                  </div>
                )}
                </div>
                </div>
              </div>
            );
          })}
          {backend.live && !query && activeId && (
            <button className="more" onClick={() => {
              backend.loadOlder(activeId)
                .then((n) => {
                  if (data.emails.length >= limit) setLimit((old) => old + 500);
                  if (n === 0) setNotice(t("Tidak ada email yang lebih lama."));
                })
                .catch(fail);
            }}>{t("Muat email lama")}</button>
          )}
        </div>
      </section>

      <section className="reader" aria-label={t("Panel baca")}>
        <div className="bar">
          <div className="tools">
            {prefs.pane === "off" && <button className="tool pane-back" onClick={() => setSelectedId(null)} title={t("Kembali ke daftar (Esc)")}><IconArrowLeft size={16} /> <span>{t("Kembali")}</span></button>}
            <button className="tool" disabled={!selected} onClick={remove} title={t("Hapus")}><IconTrash size={16} /> <span>{confirm === "destroy" ? t("Hapus permanen?") : t("Hapus")}</span></button>
            <button className="tool" disabled={!selected || !roleId("archive")} onClick={() => moveTo(roleId("archive"))} title={t("Arsip (E)")}><IconArchive size={16} /> <span>{t("Arsip")}</span></button>
            <button className="tool" disabled={!selected || !roleId("junk")} onClick={() => moveTo(roleId("junk"))} title={t("Spam")}><IconAlertOctagon size={16} /> <span>{t("Spam")}</span></button>
            <span className="sep" />
            <button className="tool" disabled={!selected} onClick={() => selected && (act("seen", selected, false), setSelectedId(null))} title={t("Tandai belum dibaca")}><IconMailOpened size={16} /> <span>{t("Belum dibaca")}</span></button>
            <button className="tool" disabled={!selected} onClick={() => setLabelMenu(true)} title={t("Label")}><IconBookmark size={16} /> <span>{t("Label")}</span></button>
            <select className="select" aria-label={t("Pindah ke folder")} disabled={!selected} value="" onChange={(e) => moveTo(e.target.value)}>
              <option value="">{t("Pindah…")}</option>
              {folders.filter((f) => f.id !== activeId).map((f) => <option key={f.id} value={f.id}>{folderName(f)}</option>)}
            </select>
          </div>
          <div className="me">
            <Avatar name={name} size={32} />
            <div><b>{name}</b><small>{backend.account}</small></div>
          </div>
        </div>
        {selection.ids.size > 0 ? (
          <div className="selection-panel">
            <h2>{selection.ids.size} {" "}{t("dipilih")}</h2>
            <div className="selection-actions">
              <button className="btn-line" onClick={() => moveIds([...selection.ids], roleId("archive") ?? "", t("Arsip"))}>{t("Arsip")}</button>
              <button className="btn-line" onClick={() => {
                if (activeId === roleId("trash")) { setConfirm("destroyBulk"); return; }
                moveIds([...selection.ids], roleId("trash") ?? "", t("Sampah"));
              }}>{t("Hapus")}</button>
              <button className="btn-line" onClick={() => flagIds("seen", [...selection.ids], true)}>{t("Tandai dibaca")}</button>
              <button className="btn-line" onClick={() => flagIds("seen", [...selection.ids], false)}>{t("Tandai belum dibaca")}</button>
              <button className="btn-line" onClick={() => flagIds("flag", [...selection.ids], true)}>{t("Bintang")}</button>
              <select className="select" aria-label={t("Pindah ke folder")} value=""
                onChange={(e) => {
                  const f = folders.find((x) => x.id === e.target.value);
                  if (f) moveIds([...selection.ids], f.id, folderName(f));
                }}>
                <option value="">{t("Pindah…")}</option>
                {folders.filter((f) => f.id !== activeId).map((f) => <option key={f.id} value={f.id}>{folderName(f)}</option>)}
              </select>
              <button className="btn-line" onClick={() => setSelection(clearSelection())}>{t("Batal pilih")}</button>
            </div>
            {confirm === "destroyBulk" && (
              <div className="confirm-row">
                <p className="note">{t("Email di Sampah akan dihapus permanen dan tidak bisa diurungkan.")}</p>
                <button className="btn-danger" onClick={() => destroyIds([...selection.ids])}>{t("Ya, hapus permanen")}</button>
                <button className="btn-line" onClick={() => setConfirm(null)}>{t("Batal")}</button>
              </div>
            )}
          </div>
        ) : selected ? (
          <Reader key={selected.id} backend={backend} email={selected} thread={thread} onSelect={open} onRead={(m) => act("seen", m, true)}
            onStar={() => act("flag", selected, !selected.flagged)} onLoaded={setContent}
            onReply={() => reply(false)} onReplyAll={() => reply(true)} onForward={forward}
            onShowCalendar={!caps?.calendars ? undefined : (dateLocal) => { setCalendarRequest({ date: dateLocal, seq: Date.now() }); setSection("calendar"); }}
            onCreateEvent={readOnly || !caps?.calendars ? undefined : (d) => { setCalendarRequest({ draft: d, seq: Date.now() }); setSection("calendar"); }}
            onCreateTask={() => void makeTask(selected)} onCreateNote={() => void makeNote(selected)} />
        ) : (
          today(t("Pilih email untuk dibaca"))
        )}
          </section>
        </>
      )}

      {labelMenu && (
        <LabelMenu labels={labelDefs} selected={(selected ? selected.keywords ?? [] : []).filter((k) => k.startsWith("$label-")).map((k) => k.slice(7))}
          onToggle={(slug, value) => {
            const ids = targetIds(selected);
            backend.labelApply(ids, slug, value).catch(fail);
          }}
          onCreate={(name, color) => backend.labelSave(name, color).then((def) => { setLabelDefs((old) => [...old, def]); })}
          onClose={() => setLabelMenu(false)} />
      )}

      {advOpen && (
        <AdvancedSearch initial={parseSearch(query)} folders={folders} labels={labelDefs}
          onApply={(q) => { setQuery(q); setAdvOpen(false); }} onClose={() => setAdvOpen(false)} />
      )}

      <div className="toasts">
        {held.map((h) => (
          <Toast key={h.id} message={t("Mengirim: {subject}", { subject: h.subject || t("(tanpa subjek)") })} until={h.until}
            actionLabel={t("Urungkan")} onAction={() => void reopenSend(h.id)} onDone={() => dropHeld(h.id)} />
        ))}
        {toast && <Toast message={toast.text} actionLabel={toast.undo ? t("Urungkan") : undefined} onAction={toast.undo} onDone={() => setToast(null)} />}
      </div>

      {menu && (
        <ContextMenu x={menu.x} y={menu.y} onClose={() => setMenu(null)} items={[
          { id: "balas", label: t("Balas"), onSelect: () => { setSelectedId(menu.email.id); reply(false); } },
          { id: "balas-semua", label: t("Balas semua"), onSelect: () => { setSelectedId(menu.email.id); reply(true); } },
          { id: "teruskan", label: t("Teruskan"), onSelect: () => { setSelectedId(menu.email.id); forward(); } },
          { id: "tugas", label: t("Buat tugas"), onSelect: () => void makeTask(menu.email) },
          { id: "catatan", label: t("Buat catatan"), onSelect: () => void makeNote(menu.email) },
          { id: "sep-1", separator: true },
          { id: "dibaca", label: t("Tandai dibaca"), onSelect: () => backend.actionBulk("seen", targetIds(menu.email), true).catch(fail) },
          { id: "belum", label: t("Tandai belum dibaca"), onSelect: () => backend.actionBulk("seen", targetIds(menu.email), false).catch(fail) },
          { id: "bintang", label: menu.email.flagged ? t("Hapus bintang") : t("Beri bintang"), onSelect: () => backend.actionBulk("flag", targetIds(menu.email), !menu.email.flagged).catch(fail) },
          { id: "sep-2", separator: true },
          { id: "arsip", label: t("Arsipkan"), onSelect: () => moveIds(targetIds(menu.email), roleId("archive") ?? "", t("Arsip")) },
          ...folders.filter((f) => f.id !== activeId).map((f) => ({
            id: `pindah-${f.id}`,
            label: t("Pindahkan ke {v0}", { v0: folderName(f) }),
            onSelect: () => moveIds(targetIds(menu.email), f.id, folderName(f)),
          })),
          { id: "sep-3", separator: true },
          { id: "hapus", label: t("Hapus"), danger: true, onSelect: () => moveIds(targetIds(menu.email), roleId("trash") ?? "", t("Sampah")) },
        ] as MenuItem[]} />
      )}

      {folderMenu && (
        <ContextMenu x={folderMenu.x} y={folderMenu.y} onClose={() => setFolderMenu(null)} items={[
          { id: "tandai", label: t("Tandai semua dibaca"), onSelect: () => backend.markFolderRead(folderMenu.id).then((n) => setNotice(t("{n} email ditandai dibaca.", { n }))).catch(fail) },
          { id: "kosongkan", label: t("Kosongkan {name}", { name: folderMenu.name }), danger: true, onSelect: () => {
            backend.emptyFolder(folderMenu.id).then((n) => setToast({ text: t("{n} email dihapus permanen.", { n }) })).catch(fail);
          } },
        ] as MenuItem[]} />
      )}

      {shortcutsOpen && (
        <div className="overlay" onClick={() => setShortcutsOpen(false)}>
          <div className="cal-dialog" role="dialog" aria-modal="true" aria-label={t("Pintasan keyboard")} onClick={(e) => e.stopPropagation()}>
            <h3>{t("Pintasan keyboard")}</h3>
            <dl className="facts">
              <dt>{t("j / ↓")}</dt><dd>{t("Email berikutnya")}</dd>
              <dt>{t("k / ↑")}</dt><dd>{t("Email sebelumnya")}</dd>
              <dt>{t("x")}</dt><dd>{t("Pilih email")}</dd>
              <dt>{t("# atau Delete")}</dt><dd>{t("Pindahkan ke Sampah")}</dd>
              <dt>{t("e")}</dt><dd>{t("Arsipkan")}</dd>
              <dt>{t("r / a / f")}</dt><dd>{t("Balas, balas semua, teruskan")}</dd>
              <dt>{t("s")}</dt><dd>{t("Beri atau hapus bintang")}</dd>
              <dt>{t("u")}</dt><dd>{t("Tandai belum dibaca")}</dd>
              <dt>{t("g lalu i")}</dt><dd>{t("Ke Kotak Masuk")}</dd>
              <dt>{t("⌘A / Esc")}</dt><dd>{t("Pilih semua, batalkan pilihan")}</dd>
              <dt>?</dt><dd>{t("Dialog ini")}</dd>
            </dl>
            <div className="cal-dialog-foot">
              <button className="btn-dark" onClick={() => setShortcutsOpen(false)}>{t("Tutup")}</button>
            </div>
          </div>
        </div>
      )}

      {settingsOpen && (
        <SettingsDialog backend={backend} signature={signature} initialSection={settingsTab} onClose={() => setSettingsOpen(false)}
          onSignatureSaved={(v) => { setSignature(v); loadSignatures(); setNotice(t("Tanda tangan disimpan")); }}
          onAccount={onAccount} />
      )}

      {update && (
        <div className="update-banner" role="status">
          <span>{updating === false ? t("Lettra {v} tersedia.", { v: update.version }) : t("Mengunduh pembaruan…") + (typeof updating === "number" ? ` ${Math.round(updating * 100)}%` : "")}</span>
          {updating === false && (
            <>
              <button className="btn-dark inline" onClick={() => {
                setUpdating(0);
                update.install((p) => setUpdating(p)).catch((e) => { setUpdating(false); setNotice(t("Gagal memeriksa pembaruan: {m}", { m: String(e) })); });
              }}>{t("Perbarui dan mulai ulang")}</button>
              <button className="icon-btn" aria-label={t("Nanti saja")} title={t("Nanti saja")} onClick={() => setUpdate(null)}><IconX size={14} /></button>
            </>
          )}
        </div>
      )}
      {draft && <Composer key={draft.subject + draft.to + draft.inReplyTo} draft={draft} backend={backend} library={sigLib} addresses={data.addresses} onClose={() => setDraft(null)} onHeld={(id, subject, until) => setHeld((old) => [...old, { id, subject, until }])} />}
    </div>
  );
}

/** Password akun IMAP/POP3 ditolak: isi yang baru tanpa menghapus akun. */
function PasswordFix({ onSave }: { onSave: (password: string) => Promise<void> }) {
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  return (
    <form className="password-fix" onSubmit={(e) => {
      e.preventDefault();
      if (!password) return;
      setBusy(true); setError("");
      onSave(password).then(() => setPassword("")).catch((err) => setError(translateRust(String(err)))).finally(() => setBusy(false));
    }}>
      <label><span>{t("Password ditolak server. Masukkan password baru:")}</span>
        <input type="password" value={password} autoComplete="current-password" onChange={(e) => setPassword(e.target.value)} />
      </label>
      <button className="btn-dark" disabled={busy || !password}>{busy ? t("Mengetes koneksi…") : t("Simpan")}</button>
      {error && <p className="error" role="alert">{error}</p>}
    </form>
  );
}
