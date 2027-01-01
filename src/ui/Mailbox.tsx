import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  IconAddressBook, IconAlertOctagon, IconCalendar, IconArchive, IconBookmark, IconFileText, IconInbox, IconStack2, IconLayoutSidebarLeftCollapse, IconLayoutSidebarLeftExpand, IconLogout, IconLock, IconMail, IconMailOpened,
  IconAdjustmentsHorizontal, IconCheck, IconChecks, IconPaperclip, IconPencil, IconPlus, IconRefresh, IconSearch, IconSend, IconSettings, IconStar, IconTrash, IconX,
  IconArrowLeft, IconSquareCheck, IconNotes, IconClock,
} from "@tabler/icons-react";
import type { AccountInfo, Backend, Capabilities, Email, LabelDef, Opened, Pending, SavedSearch, Snapshot, Status, UnifiedPart, View } from "../data/backend";
import { joinId, mergeInbox, routed, splitId, tagEmails, tagPart } from "../data/unified";
import { Composer, emptyDraft, escapeHtml, type Draft } from "./Composer";
import { Avatar, Reader } from "./Reader";
import { Today } from "./Today";
import { dayText } from "./taskLists";
import { Contacts } from "./Contacts";
import { Tasks } from "./Tasks";
import { Notes } from "./Notes";
import { Calendar, type CalendarRequest } from "./Calendar";
import { FolderRow } from "./FolderRow";
import { Toast } from "./Toast";
import { ConfirmDialog, type Asking } from "./ConfirmDialog";
import { ContextMenu, type MenuItem } from "./ContextMenu";
import { clear as clearSelection, prune, range, selectAll, toggle, type Selection } from "./selection";
import { shortcutAction } from "./shortcuts";
import { parseAddress, splitAddresses } from "./Recipients";
import { LabelMenu } from "./LabelMenu";
import { LabelRow } from "./LabelRow";
import { SnoozeDialog } from "./SnoozeDialog";
import { returnTimes, rowTime, whenText } from "./snooze";
import { AdvancedSearch } from "./AdvancedSearch";
import { chips as searchChips, formatSearch, parseSearch } from "./searchQuery";
import { labelDeletedText, readableTextColor } from "./labels";
import { draftFromMailto, draftFromOutgoing } from "./drafts";
import { draftSettled, dropDraft, loadDraft, newDraftId, saveDraft, type DraftInfo } from "./draftStore";
import { LocalDrafts } from "./LocalDrafts";
import { scheduleLabel } from "./schedule";
import { planOpenEmail } from "./openEmail";
import { SettingsDialog, type SettingsSection } from "./SettingsDialog";
import { CommandPalette } from "./CommandPalette";
import { buildCommands, modKey, type CommandContext } from "./commands";
import { applyTheme } from "./theme";
import { parseLibrary, signatureBlock, signatureFor, type SignatureLibrary } from "./signatures";
import { BETA_CHANGED, checkForUpdate, dueForCheck, type AvailableUpdate } from "../updater";
import { groupLabel, longTime, shortTime } from "./format";
import { LettraMark } from "./LettraMark";
import { AccountSwitcher } from "./AccountSwitcher";
import { t } from "../i18n";
import { errorText, translateRust } from "../locales/errors";
import { noteFromEmail, taskFromEmail } from "./emailPim";

type ListPrefs = { threads: boolean; pane: "right" | "bottom" | "off"; sort: "date" | "from" | "subject" | "size"; dir: "desc" | "asc"; group: "date" | "none"; after: "next" | "list"; listW: number; listH: number };
const DEFAULT_PREFS: ListPrefs = { threads: true, pane: "right", sort: "date", dir: "desc", group: "date", after: "next", listW: 340, listH: 320 };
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

const NARROW = 1060;
const empty: Snapshot = { folders: [], emails: [], outbox: [], addresses: [] };

/** Email dari notifikasi akun lain, dibuka setelah akunnya berganti. */
let openAfterSwitch: { account: string; id: string; mailboxId: string } | { account: string; uid: string } | null = null;

export function Mailbox({ backend: chosen, initialNotice = "", onAccount }: { backend: Backend; initialNotice?: string; onAccount: (next: AccountInfo | null) => void }) {
  const backend = useMemo(() => routed(chosen), [chosen]);
  const [accounts, setAccounts] = useState<{ email: string; unread: number }[]>([]);
  /** Folder dan label tiap akun, terisi selama kotak masuk gabungan dibuka. */
  const [parts, setParts] = useState<UnifiedPart[]>([]);
  const [view, setView] = useState<View>({ mailbox: null });
  const [data, setData] = useState<Snapshot>(empty);
  const [filter, setFilter] = useState<"all" | "unread">("all");
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<Email[] | null>(null);
  /** Pencarian lanjutan di server (akun IMAP dan Exchange) masih berjalan. */
  const [searching, setSearching] = useState(false);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  /** Isi email yang tampil. Pemiliknya dicatat: email bisa berganti (notifikasi, tombol panah) sebelum isi barunya datang. */
  const [content, setContent] = useState<{ id: string; mail: Opened } | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  /** Tanda tangan untuk jendela tulis, bila pengirimnya bukan akun yang dipilih. */
  const [draftLib, setDraftLib] = useState<SignatureLibrary | null>(null);
  const [status, setStatus] = useState<Status>({ offline: false, needLogin: false, message: null });
  const [notice, setNotice] = useState(initialNotice);
  const [signature, setSignature] = useState("");
  const [sigLib, setSigLib] = useState<SignatureLibrary>({ list: [], newId: null, replyId: null });
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState<SettingsSection>("umum");
  /** Jendela sempit menciutkan sidebar sendiri supaya email tetap terbaca. Pilihan pengguna menang sampai lebarnya berubah lagi. */
  const [narrow, setNarrow] = useState(() => window.innerWidth <= NARROW);
  const [sidePick, setCollapsed] = useState<boolean | null>(null);
  const collapsed = sidePick ?? narrow;
  useEffect(() => {
    const check = () => setNarrow(window.innerWidth <= NARROW);
    window.addEventListener("resize", check);
    return () => window.removeEventListener("resize", check);
  }, []);
  useEffect(() => setCollapsed(null), [narrow]);
  const [confirm, setConfirm] = useState<"destroy" | "logout" | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [limit, setLimit] = useState(500);
  const [section, setSection] = useState<"mail" | "contacts" | "calendar" | "tasks" | "notes">("mail");
  // Permintaan dari email ke kalender: lompat ke tanggal, atau buka form acara terisi.
  const rail = useRef<HTMLElement>(null);
  const [railY, setRailY] = useState(0);
  const [calendarRequest, setCalendarRequest] = useState<CalendarRequest | null>(null);
  // Tugas atau catatan yang dibuka saat pindah layar; dibuang begitu layarnya ditinggal.
  const [taskUid, setTaskUid] = useState<string | null>(null);
  const [taskAsk, setTaskAsk] = useState(0);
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
  const [toast, setToastState] = useState<{ text: string; undo?: () => void; seq: number } | null>(null);
  const toastSeq = useRef(0);
  /** Nomor urutnya jadi kunci, supaya pesan yang sama dari tindakan baru mendapat waktu penuh lagi. */
  const setToast = (next: { text: string; undo?: () => void } | null) => setToastState(next && { ...next, seq: ++toastSeq.current });
  // Email yang masih bisa dibatalkan pengirimannya.
  const [held, setHeld] = useState<{ id: number; subject: string; until: number; account?: string }[]>([]);
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const [menu, setMenu] = useState<{ x: number; y: number; email: Email } | null>(null);
  const [folderMenu, setFolderMenu] = useState<{ x: number; y: number; id: string; name: string } | null>(null);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [dropTarget, setDropTarget] = useState<string | null>(null);
  const [labelDefs, setLabelDefs] = useState<LabelDef[]>([]);
  const [saved, setSaved] = useState<SavedSearch[]>([]);
  const [labelMenu, setLabelMenu] = useState(false);
  /** Email yang sedang dipilihkan waktu tundanya. */
  const [snoozing, setSnoozing] = useState<string[] | null>(null);
  const [advOpen, setAdvOpen] = useState(false);
  const [savingSearch, setSavingSearch] = useState(false);
  const [searchName, setSearchName] = useState("");
  const [asking, setAsking] = useState<Asking | null>(null);
  const latestQuery = useRef("");
  latestQuery.current = query;
  const [prefs, setPrefsState] = useState<ListPrefs>(loadPrefs);
  const [update, setUpdate] = useState<AvailableUpdate | null>(null);
  const [updating, setUpdating] = useState<number | null | false>(false);
  useEffect(() => {
    // Cek pembaruan diam-diam beberapa detik setelah dibuka; gagal (offline dsb.) diabaikan.
    if (!dueForCheck()) return;
    const timer = setTimeout(() => { checkForUpdate().then(setUpdate).catch(() => {}); }, 8000);
    return () => clearTimeout(timer);
  }, []);
  useEffect(() => {
    const drop = () => { if (updating === false) setUpdate(null); };
    window.addEventListener(BETA_CHANGED, drop);
    return () => window.removeEventListener(BETA_CHANGED, drop);
  }, [updating]);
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

  const asked = useRef(0);
  const reload = useCallback(() => {
    const v = viewRef.current;
    const seq = ++asked.current;
    Promise.all([backend.snapshot(v, limit), v.unified ? backend.unified!(limit) : null]).then(([s, all]) => {
      // Jawaban lama bisa datang setelah yang baru.
      if (viewRef.current !== v || asked.current !== seq) return;
      const tagged = (all ?? []).map(tagPart);
      setParts(tagged);
      const next = all ? { ...s, emails: mergeInbox(tagged, limit), outbox: tagged.flatMap((p) => p.outbox), waiting: tagged.flatMap((p) => p.waiting ?? []), snoozed: tagged.flatMap((p) => p.snoozed ?? []) } : s;
      setData(v.snoozed ? { ...next, emails: next.waiting ?? [] } : next);
    }).catch((e) => setNotice(String(e)));
  }, [backend, limit]);

  useEffect(() => { reload(); }, [view, reload]);
  useEffect(() => {
    const load = () => { backend.accounts().then(setAccounts).catch(() => {}); };
    load();
    // Akun lain selesai sinkron: daftar gabungan ikut dimuat ulang.
    return backend.subscribeAccounts(() => { load(); if (viewRef.current.unified) reload(); });
  }, [backend, reload]);
  useEffect(() => {
    if (view.unified && accounts.length === 1) setView({ mailbox: null });
  }, [accounts, view]);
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
    // Akun lain dibuka dulu; isinya menyusul setelah layarnya dimuat ulang. Jendela tulis tidak diganggu.
    const switchThenOpen = (target: NonNullable<typeof openAfterSwitch>) => {
      if (draftRef.current) return;
      openAfterSwitch = target;
      backend.switchAccount(target.account).then(onAccount).catch((e) => { openAfterSwitch = null; setToast({ text: errorText(e) }); });
    };
    return bawa.call(backend, {
      onMailto: async (draft) => {
        // Tautan bisa datang sebelum tanda tangan termuat, jadi dibaca di sini.
        const lib = await backend.settings().then((s) => parseLibrary(s, t("Tanda tangan"))).catch(() => sigLib);
        const d = draftFromMailto(draft);
        openDraft({ ...emptyDraft, ...d, html: d.html + signatureHtml("new", lib) });
      },
      onNew: () => composeNow.current(),
      onOpenEmail: (target) => {
        if (target.account !== backend.account) {
          switchThenOpen(target);
          return;
        }
        const rencana = planOpenEmail(data.emails.map((m) => m.id), target);
        if (rencana.action === "select") {
          setSection("mail");
          setQuery("");
          setSelection(clearSelection());
          open(data.emails.find((m) => m.id === target.id)!);
          return;
        }
        go({ mailbox: rencana.mailbox });
        pendingOpen.current = target.id;
      },
      onOpenTask: (target) => {
        if (target.account !== backend.account) { switchThenOpen(target); return; }
        setTaskUid(target.uid);
        setTaskAsk((n) => n + 1);
        setSection("tasks");
      },
    });
  }, [backend, data.emails]);

  useEffect(() => {
    backend.labelList().then(setLabelDefs).catch(() => {});
    backend.savedSearches().then(setSaved).catch(() => {});
  }, [backend, data]);

  /** Pencarian dari kotak masuk gabungan berlaku untuk semua akun. Akun yang gagal tidak menggagalkan yang lain. */
  async function ask(run: (b: Backend) => Promise<Email[] | null>): Promise<Email[]> {
    if (!view.unified) return (await run(backend)) ?? [];
    const done = await Promise.allSettled(accounts.map(async (a) => tagEmails(a.email, (await run(backend.forAccount!(a.email))) ?? [])));
    const failed = done.flatMap((d, i) => (d.status === "rejected" ? [{ email: accounts[i].email, e: d.reason }] : []));
    if (failed.length === done.length && failed.length) throw failed[0].e;
    if (failed.length) setNotice(t("Pencarian di {account} gagal. {e}", { account: failed[0].email, e: errorText(failed[0].e) }));
    return done.flatMap((d) => (d.status === "fulfilled" ? d.value : [])).sort((a, b) => b.receivedAt.localeCompare(a.receivedAt));
  }
  useEffect(() => {
    setSearching(false);
    if (!query.trim()) { setResults(null); return; }
    let live = true;
    let later: ReturnType<typeof setTimeout> | undefined;
    const wanted = parseSearch(query);
    const timer = setTimeout(() => {
      const local = ask((b) => b.searchAdvanced(wanted))
        .then((r) => live && setResults(r))
        .catch((e) => { if (live) { setResults([]); setNotice(t("Pencarian butuh koneksi. {e}", { e })); } });
      if (!backend.searchServer) return;
      // Server ditanya setelah pengguna berhenti mengetik; hasil dari komputer ini sudah tampil lebih dulu.
      setSearching(true);
      later = setTimeout(() => {
        local.then(() => (live ? ask((b) => b.searchServer!(wanted)) : null))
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
  /** Email yang diseret ke baris folder. */
  const dropProps = (f: (typeof folders)[number]) => ({
    onDragOver: (e: React.DragEvent) => { e.preventDefault(); setDropTarget(f.id); },
    onDragLeave: () => setDropTarget(null),
    onDrop: (e: React.DragEvent) => {
      e.preventDefault();
      setDropTarget(null);
      if (f.id === activeId && !query) return;
      try {
        const ids = JSON.parse(e.dataTransfer.getData("application/json")) as string[];
        if (Array.isArray(ids) && ids.length) moveIds(ids, f.id, folderName(f));
      } catch { /* data bukan dari aplikasi ini */ }
    },
  });
  const folderRow = (f: (typeof folders)[number]) => (
    <FolderRow key={f.id} folder={f} active={activeId === f.id && !query} dropping={dropTarget === f.id} dropProps={dropProps(f)}
      onOpen={() => go({ mailbox: f.id })}
      onRename={(name) => backend.renameFolder(f.id, name)}
      onDelete={async () => {
        await backend.deleteFolder(f.id);
        if (activeId === f.id) go({ mailbox: null });
      }} />
  );
  const folderName = (f: { name: string; role: string | null }) => (ROLES[f.role ?? ""] ? t(ROLES[f.role ?? ""].name) : f.name);
  /** Akun pemilik email; kosong bila milik akun yang sedang dipilih. */
  const ownerOf = (id?: string | null) => {
    const { account } = splitId(id ?? "");
    return account && account !== backend.account ? account : undefined;
  };
  const partOf = (id: string) => parts.find((p) => p.account === splitId(id).account);
  /** Folder menurut perannya, di akun pemilik email. */
  const roleFor = (id: string, role: string) => (splitId(id).account ? partOf(id)?.folders.find((f) => f.role === role)?.id : roleId(role));
  /** Folder tujuan untuk email-email ini; kosong bila akunnya bercampur. */
  const foldersFor = (ids: string[]) => {
    const first = ids[0] ?? "";
    if (ids.some((x) => splitId(x).account !== splitId(first).account)) return [];
    const list = splitId(first).account ? partOf(first)?.folders ?? [] : folders;
    return list.filter((f) => (view.unified || view.snoozed ? f.role !== "inbox" : f.id !== activeId));
  };
  const labelsFor = (id?: string) => (id && partOf(id)?.labels) || labelDefs;
  // Menu label milik email atau tampilan tadi, jadi tidak ikut pindah.
  useEffect(() => setLabelMenu(false), [view, selectedId]);
  const activeId = view.starred || view.label || view.unified || view.snoozed ? null : view.mailbox ?? roleId("inbox") ?? null;
  const current = folders.find((f) => f.id === activeId);
  useEffect(() => {
    if (activeId) backend.folderOpened?.(activeId).catch(() => {});
  }, [activeId, backend]);

  const emails = results ?? data.emails;
  // Hanya akun IMAP (calendarInvites terisi) dan Exchange yang mencari dalam dua tahap.
  const searchingServer = searching && (view.unified || caps?.calendarInvites != null || !!backend.server?.startsWith("ews:"));
  const until = useMemo(() => new Map((data.snoozed ?? []).filter((s) => !s.returned).map((s) => [s.id, s.until])), [data.snoozed]);
  const inInbox = !results && !view.snoozed && (!!view.unified || (!!activeId && activeId === roleId("inbox")));
  const returned = useMemo(() => (inInbox ? returnTimes(data.snoozed) : new Map<string, string>()), [data.snoozed, inInbox]);
  // Per percakapan: satu baris per thread, diwakili email terbaru. Per pesan: satu baris per email.
  const rows = useMemo(() => {
    let list: Email[][];
    // Yang kembali dari tunda bisa menyusul di luar urutan, padahal baris diwakili email terbaru.
    const ordered = returned.size || view.snoozed ? [...emails].sort((a, b) => b.receivedAt.localeCompare(a.receivedAt)) : emails;
    if (prefs.threads) {
      const groups = new Map<string, Email[]>();
      for (const m of ordered) groups.set(m.threadId || m.id, [...(groups.get(m.threadId || m.id) ?? []), m]);
      list = [...groups.values()];
    } else {
      list = ordered.map((m) => [m]);
    }
    list = list.filter((g) => filter === "all" || g.some((m) => m.unread));
    // Ditunda: yang paling cepat kembali di atas.
    if (view.snoozed && !results) return list.sort((a, b) => (until.get(a[0].id) ?? "").localeCompare(until.get(b[0].id) ?? ""));
    const time = new Map(list.map((g) => [g, rowTime(g, returned)]));
    const key = (g: Email[], m = g[0]) => prefs.sort === "from" ? (m.fromName || m.fromEmail).toLowerCase() : prefs.sort === "subject" ? m.subject.toLowerCase() : time.get(g)!;
    const sign = prefs.dir === "asc" ? 1 : -1;
    // Percakapan diurutkan menurut email terbesarnya.
    const size = (g: Email[]) => Math.max(...g.map((m) => m.size ?? 0));
    const cmp = prefs.sort === "size" ? (a: Email[], b: Email[]) => size(a) - size(b) : (a: Email[], b: Email[]) => key(a).localeCompare(key(b));
    return list.sort((a, b) => sign * cmp(a, b) || time.get(b)!.localeCompare(time.get(a)!));
  }, [emails, filter, prefs.threads, prefs.sort, prefs.dir, returned, until, view.snoozed, results]);
  /** Tempat terakhir email yang terbuka: dengan filter "belum dibaca" barisnya hilang begitu dibuka. */
  const lastAt = useRef<{ id: string; at: number } | null>(null);
  const openAt = rows.findIndex((g) => g.some((m) => m.id === selectedId));
  if (selectedId && openAt >= 0) lastAt.current = { id: selectedId, at: openAt };
  /** Baris email yang terbuka. `gone`: barisnya sudah hilang, yang menempatinya sekarang adalah baris berikutnya. */
  const openRow = () => (openAt < 0 && selectedId && lastAt.current?.id === selectedId ? { at: lastAt.current.at, gone: true } : { at: openAt, gone: false });
  const dateHeads = prefs.group === "date" && prefs.sort === "date" && !(view.snoozed && !results);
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
  const thread = selected ? (threadMails.length > 1 && threadMails[0].threadId === selected.threadId ? threadMails : emails.filter((m) => m.threadId === selected.threadId)) : [];

  const fail = (e: unknown) => setNotice(String(e));

  // Email yang dibuka lewat keyboard atau otomatis selalu terlihat di daftar.
  useEffect(() => { document.querySelector(".card.selected")?.scrollIntoView?.({ block: "nearest" }); }, [selectedId]);

  // Notifikasi dari akun lain: akunnya baru saja dibuka.
  useEffect(() => {
    const target = openAfterSwitch;
    openAfterSwitch = null;
    if (target?.account !== backend.account) return;
    if ("uid" in target) { setTaskUid(target.uid); setSection("tasks"); return; }
    go({ mailbox: target.mailboxId });
    pendingOpen.current = target.id;
  }, [backend]);

  // Persetujuan hapus hanya berlaku untuk folder dan pilihan saat ditanyakan.
  useEffect(() => {
    setAsking(null);
    setConfirm((old) => (old === "destroy" ? null : old));
  }, [view, selection, selectedId]);

  // Email yang diminta dari notifikasi dibuka setelah folder tujuannya termuat.
  useEffect(() => {
    const target = pendingOpen.current;
    if (!target) return;
    const found = data.emails.find((m) => m.id === target);
    if (found) {
      setSection("mail");
      setSelection(clearSelection());
      open(found);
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
    // Email lain dalam percakapan bisa berada di folder yang tidak termuat (mis. Terkirim).
    if (!emails.some((x) => x.id === m.id)) setLinked(m);
    setSelectedId(m.id);
    setContent((old) => (old?.id === m.id ? old : null));
    setConfirm(null);
    if (m.unread) act("seen", m, true);
  }
  /** Isi email untuk tugas atau catatan: yang sudah terbuka, atau dimuat dulu. */
  async function opened(m: Email): Promise<Opened> {
    if (content?.id === m.id) return content.mail;
    return backend.open(m.id, false);
  }
  async function makeTask(m: Email) {
    try {
      const o = await opened(m);
      const owner = ownerOf(m.id);
      const saved = await (owner ? backend.forAccount!(owner) : backend).saveTask(taskFromEmail(m, o.messageId));
      if (owner) { setToast({ text: t("Tugas disimpan di akun {account}.", { account: owner }) }); return; }
      setTaskUid(saved.uid);
      setSection("tasks");
    } catch (e) {
      setToast({ text: errorText(e) });
    }
  }
  async function makeNote(m: Email) {
    try {
      const o = await opened(m);
      const owner = ownerOf(m.id);
      const saved = await (owner ? backend.forAccount!(owner) : backend).saveNote(noteFromEmail(m, o.text || m.preview));
      if (owner) { setToast({ text: t("Catatan disimpan di akun {account}.", { account: owner }) }); return; }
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
  function go(v: View) { pendingOpen.current = null; setSection("mail"); setView(v); setQuery(""); setSelectedId(null); setNotice(""); }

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
  /** Pindahkan email ke folder dengan peran ini, di akun masing-masing. */
  /** Baris percakapan mewakili semua emailnya di folder yang sama; balasan di folder lain tidak ikut. */
  function wholeRows(ids: string[]) {
    return [...new Set(ids.flatMap((id) => {
      const group = rows.find((g) => g[0].id === id);
      return group ? group.filter((m) => m.id === id || m.mailboxIds.some((x) => group[0].mailboxIds.includes(x))).map((m) => m.id) : [id];
    }))];
  }
  /** Email yang terbuka ikut pergi: buka baris berikutnya (atau sebelumnya) supaya bisa terus membereskan. */
  function advance(gone: string[]) {
    if (!selectedId || !gone.includes(selectedId)) return;
    const stays = (g: Email[]) => g.some((m) => !gone.includes(m.id));
    const { at } = openRow();
    const listed = at >= 0 || emails.some((m) => m.id === selectedId);
    const next = prefs.after === "next" && !selection.ids.size && listed
      ? rows.slice(Math.max(at, 0)).find(stays) ?? rows.slice(0, Math.max(at, 0)).reverse().find(stays) : undefined;
    if (next) open(next.find((m) => !gone.includes(m.id))!); else setSelectedId(null);
  }
  const inTrashNow = (id: string) => {
    const m = emails.find((e) => e.id === id) ?? (selected?.id === id ? selected : null);
    const trash = roleFor(id, "trash");
    return !trash || !!m?.mailboxIds.includes(trash);
  };
  /** Ke Sampah. Yang sudah di Sampah dihapus permanen, dan itu ditanyakan dulu. */
  function trashIds(ids: string[]) {
    if (!ids.length) return;
    const all = wholeRows(ids);
    const gone = all.filter(inTrashNow);
    const rest = all.filter((x) => !gone.includes(x));
    if (!gone.length) { moveRole(ids, "trash", t("Sampah")); return; }
    setAsking({
      title: t("Hapus permanen?"),
      text: rest.length ? t("{n} email di Sampah akan dihapus permanen dan tidak bisa diurungkan. {m} email lain dipindahkan ke Sampah.", { n: gone.length, m: rest.length })
        : t("{n} email akan dihapus permanen dan tidak bisa diurungkan.", { n: gone.length }),
      action: t("Ya, hapus permanen"),
      run: () => { destroyIds(gone); if (rest.length) moveRole(rest, "trash", t("Sampah")); },
    });
  }
  function moveRole(all: string[], role: string, label: string) {
    const ids = all.filter((x) => roleFor(x, role));
    if (all.length && !ids.length && view.unified) setNotice(t("Akun email ini tidak punya folder {label}.", { label }));
    moveEach(ids, (x) => roleFor(x, role)!, label);
  }
  function moveIds(ids: string[], mailbox: string, label: string) {
    if (!mailbox) return;
    if (ids.some((x) => (splitId(x).account ?? backend.account) !== (splitId(mailbox).account ?? backend.account))) {
      setToast({ text: t("Email tidak bisa dipindah ke akun lain.") });
      return;
    }
    moveEach(ids, () => mailbox, label);
  }
  /** Pindahkan beberapa email, lalu tawarkan urungkan selama 6 detik. */
  function moveEach(picked: string[], mailboxOf: (id: string) => string, label: string) {
    if (!picked.length) return;
    const ids = wholeRows(picked);
    // Hasil pencarian dan email dari tugas bisa berada di luar folder yang termuat.
    const before = [...emails, ...(linked && !emails.some((m) => m.id === linked.id) ? [linked] : [])]
      .filter((m) => ids.includes(m.id))
      .map((m) => ({ id: m.id, mailbox: m.mailboxIds[0] ?? roleFor(m.id, "inbox") ?? "" }));
    for (const mailbox of new Set(ids.map(mailboxOf))) {
      backend.actionBulk("move", ids.filter((x) => mailboxOf(x) === mailbox), undefined, mailbox).catch(fail);
    }
    // Hasil pencarian tidak dimuat ulang sendiri, jadi dibuang di sini dan dikembalikan kalau diurungkan.
    const found = (results ?? []).filter((m) => ids.includes(m.id));
    setResults((old) => old && old.filter((m) => !ids.includes(m.id)));
    advance(ids);
    setSelection(clearSelection());
    setToast({
      text: ids.length === 1 ? t("Email dipindahkan ke {label}.", { label }) : t("{length} email dipindahkan ke {label}.", { length: ids.length, label }),
      undo: () => {
        setToast(null);
        if (latestQuery.current === query) setResults((old) => old && [...old, ...found.filter((m) => !old.some((x) => x.id === m.id))]);
        for (const item of before) {
          if (item.mailbox) backend.actionBulk("move", [item.id], undefined, item.mailbox).catch(fail);
        }
      },
    });
  }

  const canArchive = (m: Email) => { const to = roleFor(m.id, "archive"); return !!to && !m.mailboxIds.includes(to); };
  const canSnooze = (ids: string[]) => ids.some((x) => {
    const m = emails.find((e) => e.id === x) ?? (selected?.id === x ? selected : null);
    return !!m && m.mailboxIds.includes(roleFor(x, "inbox") ?? "");
  });
  function askSnooze(ids: string[]) {
    if (!ids.length) return;
    if (canSnooze(ids)) setSnoozing(ids); else setToast({ text: t("Hanya email di Kotak Masuk yang bisa ditunda.") });
  }
  /** Tunda sampai `at`, atau kembalikan sekarang bila kosong. */
  async function snoozeIds(ids: string[], at: string | null) {
    const before = await backend.snooze(ids, at);
    setSelection(clearSelection());
    advance([...ids, ...before.map((b) => b.id)]);
    setToast({
      text: at ? t("Ditunda sampai {time}.", { time: whenText(at) }) : t("Dikembalikan ke Kotak Masuk."),
      undo: () => { setToast(null); backend.snoozeUndo(before).catch(fail); },
    });
  }

  function flagIds(kind: "flag" | "seen", picked: string[], value: boolean) {
    if (!picked.length) return;
    // Baris percakapan baru terlihat sudah dibaca kalau semua emailnya ikut ditandai.
    const ids = kind === "seen" && value ? picked.flatMap((id) => rows.find((g) => g[0].id === id)?.map((m) => m.id) ?? [id]) : picked;
    const done = (m: Email) => (!ids.includes(m.id) ? m : kind === "flag" ? { ...m, flagged: value } : { ...m, unread: !value });
    setResults((old) => old && old.map(done));
    backend.actionBulk(kind, ids, value).catch(fail);
    setSelection(clearSelection());
  }

  function destroyIds(ids: string[]) {
    if (!ids.length) return;
    backend.actionBulk("destroy", ids).catch(fail);
    setResults((old) => old && old.filter((m) => !ids.includes(m.id)));
    advance(ids);
    setSelection(clearSelection());
    setConfirm(null);
  }

  /** Email yang dipilih, atau email pada baris tertentu. */
  function targetIds(email?: Email | null) {
    if (selection.ids.size > 0) return [...selection.ids];
    return email ? [email.id] : [];
  }

  function remove() {
    if (!selected) return;
    const trash = roleFor(selected.id, "trash");
    if (trash && !selected.mailboxIds.includes(trash)) { moveRole([selected.id], "trash", t("Sampah")); return; }
    if (confirm !== "destroy") { setConfirm("destroy"); return; }
    destroyIds([selected.id]);
  }

  function signatureHtml(kind: "new" | "reply" = "new", lib = sigLib) {
    if (lib.list.length) {
      const block = signatureBlock(signatureFor(lib, kind));
      return block ? `<p><br></p>${block}` : "";
    }
    const text = signature.trim();
    if (!text || lib !== sigLib) return "";
    return `<p><br></p><div data-signature>--<br>${escapeHtml(text).replace(/\n/g, "<br>")}</div>`;
  }


  /** Isi jendela tulis diganti; email yang tadi terbuka sudah tersimpan di daftar draft. */
  function openDraft(next: Draft, lib: SignatureLibrary | null = null) {
    setDraftLib(lib);
    setDraft({ ...next, id: next.id ?? newDraftId() });
  }
  function compose() {
    openDraft({ ...emptyDraft, html: signatureHtml() });
  }
  // Baki memanggilnya kapan saja, jadi tanda tangannya harus selalu yang terbaru.
  const composeNow = useRef(compose);
  composeNow.current = compose;
  async function resumeDraft(d: DraftInfo) {
    const account = d.account === backend.account ? undefined : d.account;
    try {
      const lib = await libraryOf(account);
      const stored = loadDraft(d.account, d.id);
      if (stored) openDraft({ ...stored, account }, lib);
    } catch (e) { setToast({ text: errorText(e) }); }
  }
  function discardDraft(d: DraftInfo) {
    const old = dropDraft(mailer(d.account), d.id);
    setToast({ text: t("Draft dibuang."), undo: old ? () => { saveDraft(d.account, d.id, old); setToast(null); } : undefined });
  }
  const dropHeld = (id: number, account?: string) => setHeld((old) => old.filter((h) => h.id !== id || h.account !== account));
  const mailer = (account?: string) => (account && account !== backend.account ? backend.forAccount!(account) : backend);
  /** Hentikan pengiriman, lalu buka lagi emailnya di jendela tulis. `replace`: walau jendela tulis sedang dipakai. */
  async function reopenSend(id: number, from?: string, replace = false) {
    const account = from === backend.account ? undefined : from;
    dropHeld(id, account);
    try {
      const message = await mailer(account).undoSend(id);
      if (draftRef.current && !replace) {
        setToast({ text: t("Email tidak dikirim. Tutup dulu jendela tulis, lalu pilih Ubah di Kotak Keluar.") });
        return;
      }
      const lib = await libraryOf(account);
      const next = { ...draftFromOutgoing(message), account, id: newDraftId(), saved: true };
      saveDraft(account ?? backend.account, next.id, next);
      openDraft(next, lib);
      const kept = await draftSettled(account ?? backend.account, next.id);
      // Baris di Kotak Keluar baru dibuang kalau isinya sudah aman sebagai draft.
      if (kept === "ok") mailer(account).outbox(id, false).catch(fail);
      else setToast({ text: t("Penyimpanan penuh, jadi salinan email ini tetap di Kotak Keluar sampai Anda membuangnya.") });
    } catch (e) {
      setToast({ text: errorText(e) });
    }
  }
  function quoted(m: Email, text: string) {
    return `<p><br></p><p data-quote>${escapeHtml(t("Pada {date}, {name} menulis:", { date: longTime(m.receivedAt), name: m.fromName }))}</p><blockquote>${escapeHtml(text || m.preview).replace(/\n/g, "<br>")}</blockquote>`;
  }
  /** Tanda tangan akun pemilik email, supaya balasan tidak memakai tanda tangan akun lain. */
  async function libraryOf(account?: string): Promise<SignatureLibrary> {
    return account ? parseLibrary(await backend.forAccount!(account).settings(), t("Tanda tangan")) : sigLib;
  }
  /** Kutipan dari email terenkripsi tidak boleh keluar sebagai teks biasa tanpa disengaja. */
  const replyProtection = (o: Opened | null) => (o?.protection?.encrypted && o.protection.opened ? { protect: { method: o.protection.method, sign: true, encrypt: true } } : {});
  async function reply(all: boolean, m = selected) {
    if (!m) return;
    try {
      const account = ownerOf(m.id);
      const lib = account ? await libraryOf(account) : sigLib;
      // Isinya mungkin belum selesai dimuat: tanpa itu balasan kehilangan percakapan dan enkripsinya.
      const o = await opened(m);
      const me = (account ?? backend.account).toLowerCase();
      // Dibalas dari alamat yang menerimanya; tanda tangannya dipasang jendela tulis.
      const got = splitAddresses(`${m.to},${m.cc}`).map((x) => parseAddress(x).email.toLowerCase());
      const ids = await mailer(account).identities().catch(() => []);
      const from = m.fromEmail.toLowerCase();
      const own = ids.find((i) => i.email.toLowerCase() === from);
      const as = own ?? ids.find((i) => got.includes(i.email.toLowerCase()));
      const mine = from === me || !!own;
      const to = mine ? m.to : m.replyTo || m.fromEmail;
      const emailOf = (x: string) => parseAddress(x).email.toLowerCase();
      const taken = new Set([me, ...(as ? [as.email.toLowerCase()] : []), ...splitAddresses(to).map(emailOf)]);
      // Tiap orang cukup sekali, walau alamatnya ada di Kepada dan Cc.
      const rest = splitAddresses(`${mine ? "" : m.to},${m.cc}`).filter((x) => !taken.has(emailOf(x)) && taken.add(emailOf(x)));
      openDraft({
        to,
        cc: all ? rest.join(", ") : "",
        subject: /^re:/i.test(m.subject) ? m.subject : `Re: ${m.subject}`,
        html: signatureHtml("reply", lib) + quoted(m, o?.text ?? ""),
        inReplyTo: o?.messageId || null,
        account,
        ...(as ? { identityId: as.id } : {}),
        ...replyProtection(o),
      }, lib);
    } catch (e) { fail(e); }
  }
  async function forward(m = selected) {
    if (!m) return;
    try {
      const account = ownerOf(m.id);
      const lib = account ? await libraryOf(account) : sigLib;
      const o = await opened(m);
      // Lampiran asli ikut diteruskan. Blob-nya sudah ada di akun yang sama,
      // jadi cukup kirim blobId-nya dan server memakai ulang tanpa upload lagi.
      const files = (o?.attachments ?? []).map((a) => ({ name: a.name, mime: a.mime, data: "", blobId: a.blobId }));
      openDraft({ ...emptyDraft, subject: `Fwd: ${m.subject}`, html: signatureHtml("reply", lib) + quoted(m, o?.text ?? ""), files, account, ...replyProtection(o) }, lib);
    } catch (e) { fail(e); }
  }

  function syncNow() {
    setSyncing(true);
    (view.unified ? Promise.all(accounts.map((a) => mailer(a.email).sync())) : backend.sync()).catch(fail).finally(() => setSyncing(false));
  }
  function applyLabel(slug: string, value: boolean) {
    const ids = targetIds(selected);
    if (ids.some((x) => splitId(x).account !== splitId(ids[0]).account)) { setToast({ text: t("Pilih email dari satu akun untuk memberi label.") }); return; }
    // Seperti `act`: hasil pencarian dan email dari percakapan tidak ikut dimuat ulang.
    const key = `$label-${slug}`;
    const done = (m: Email) => (ids.includes(m.id) ? { ...m, keywords: [...(m.keywords ?? []).filter((k) => k !== key), ...(value ? [key] : [])] } : m);
    setResults((old) => old && old.map(done));
    setLinked((x) => x && done(x));
    backend.labelApply(ids, slug, value).catch(fail);
  }
  /** Email yang dikenai palet: yang dicentang, atau yang terbuka. Di layar lain emailnya tidak terlihat. */
  const paletteMails = section !== "mail" || draft ? [] : selection.ids.size > 0 ? emails.filter((m) => selection.ids.has(m.id)) : selected ? [selected] : [];
  function paletteContext(): CommandContext {
    const mails = paletteMails;
    const ids = mails.map((m) => m.id);
    const picked = selection.ids.size > 0;
    const inTrash = !!selected && (!roleFor(selected.id, "trash") || selected.mailboxIds.includes(roleFor(selected.id, "trash")!));
    const place = (f: (typeof folders)[number]) => ({ id: f.id, name: folderName(f), role: f.role, path: f.path?.includes("/") ? f.path : undefined });
    const oneAccount = new Set(ids.map((x) => splitId(x).account)).size === 1;
    return {
      mails, picked, composing: !!draft, syncing, caps, account: backend.account, accounts: accounts.map((a) => a.email), unified: !!backend.unified,
      folders: folders.map(place), labels: labelDefs, saved, targets: foldersFor(ids).map(place), mailLabels: oneAccount ? labelsFor(ids[0]) : [],
      canMove: (role) => mails.some((m) => { const to = roleFor(m.id, role); return !!to && !m.mailboxIds.includes(to); }),
      canSnooze: canSnooze(ids),
      go,
      show: (next) => { setSection(next); setNotice(""); },
      search: (q) => { setSection("mail"); setNotice(""); setQuery(q); },
      reply: (all, m) => void reply(all, m),
      forward: (m) => void forward(m),
      moveRole: (role) => { moveRole(ids, role, t(ROLES[role].name)); },
      moveTo: (f) => { moveIds(ids, f.id, f.name); },
      // Palet hanya meminta konfirmasi; hapus permanen tetap lewat tombolnya.
      remove: () => {
        if (picked) { trashIds(ids); return; }
        if (inTrash) { setConfirm("destroy"); return; }
        moveRole(ids, "trash", t("Sampah"));
      },
      flag: (value) => (picked ? flagIds("flag", ids, value) : act("flag", mails[0], value)),
      seen: (value) => (picked ? flagIds("seen", ids, value) : act("seen", mails[0], value)),
      label: applyLabel, labelMenu: () => setLabelMenu(true), snooze: () => askSnooze(ids), compose, sync: syncNow,
      switchAccount: (email) => { backend.switchAccount(email).then(onAccount).catch((e) => setToast({ text: errorText(e) })); },
      settings: (tab) => { setSettingsTab(tab); setSettingsOpen(true); },
      help: () => setShortcutsOpen(true),
      theme: (value) => { backend.setSetting("theme", value).then(() => applyTheme(value)).catch((e) => setToast({ text: errorText(e) })); },
    };
  }

  const pendingG = useRef(0);

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      // Dialog yang terbuka memakai tombolnya sendiri. Jendela tulis bukan dialog modal.
      if (document.querySelector('[aria-modal="true"]:not([data-shortcuts])')) return;
      const typing = (e.target as HTMLElement).closest("input:not([type=checkbox]), textarea, select, [contenteditable]");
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
      if (typing || mod || draft || menu || shortcutsOpen || folderMenu || labelMenu || snoozing || asking) return;
      if (e.key === "Escape") { setSelection(clearSelection()); setConfirm(null); if (prefs.pane === "off") setSelectedId(null); return; }
      if (k === "g") { pendingG.current = Date.now(); return; }

      const pending = Date.now() - pendingG.current < 1000;
      if (pending) pendingG.current = 0;
      const action = shortcutAction(e.key, pending);
      // Belum ada yang dibuka: yang dikenai adalah baris yang sedang difokus.
      const row = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>("[data-mail]")?.dataset.mail;
      const current = selected ?? rows.find((g) => g[0].id === row)?.[0] ?? null;
      const ids = targetIds(current);
      switch (action.kind) {
        case "open": {
          const list = rows.map((g) => g[0]);
          const { at, gone } = openRow();
          const index = gone && action.delta > 0 ? at - 1 : at;
          const next = list[Math.min(Math.max(index + action.delta, 0), list.length - 1)];
          if (next) open(next);
          break;
        }
        case "toggle":
          if (current) setSelection(toggle(selection, current.id));
          break;
        case "trash":
          trashIds(ids);
          break;
        case "archive":
          if (ids.length) moveRole(ids, "archive", t("Arsip"));
          break;
        case "reply":
          void reply(action.all);
          break;
        case "forward":
          void forward();
          break;
        case "star":
          if (current) act("flag", current, !current.flagged);
          break;
        case "unread":
          if (current) act("seen", current, false);
          break;
        case "snooze":
          askSnooze(ids);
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
  const inboxes = parts.flatMap((p) => p.folders.filter((f) => f.role === "inbox"));
  const heads = view.snoozed ? [] : view.unified ? inboxes : current ? [current] : [];
  const headTotal = heads.reduce((n, f) => n + f.total, 0);
  const headUnread = heads.reduce((n, f) => n + f.unread, 0);
  // Akun yang dipilih memakai angka foldernya sendiri, karena itu yang paling cepat berubah.
  const allUnread = view.unified && parts.length ? inboxes.reduce((n, f) => n + f.unread, 0)
    : accounts.reduce((n, a) => n + (a.email === backend.account ? folders.find((f) => f.role === "inbox")?.unread ?? 0 : a.unread), 0);
  const inbox = folders.find((f) => f.role === "inbox");
  const today = (hint: string, withTasks = true) => (
    <Today backend={backend} hint={hint} refresh={`${pimTick}-${inbox?.unread}-${inbox?.total}`} inbox={inbox?.id} unread={inbox?.unread ?? 0} calendar={!!caps?.calendars} tasks={withTasks}
      onEmail={(m) => { go({ mailbox: inbox?.id ?? null }); setLinked(m); open(m); }}
      onEvent={(o) => { setCalendarRequest({ date: `${dayText(new Date(o.startUtc))}T00:00:00`, seq: Date.now() }); setSection("calendar"); }}
      onTask={(uid) => { setTaskUid(uid); setSection("tasks"); }} />
  );
  const title = query ? t("Hasil pencarian") : view.starred ? t("Berbintang") : view.label ? labelDefs.find((l) => l.id === view.label)?.name : view.snoozed ? t("Ditunda") : view.unified ? t("Semua kotak masuk") : current ? folderName(current) : t("Kotak Masuk");
  const outboxCount = data.outbox.length;
  /** Yang ikut hilang saat keluar: hanya milik akun ini, walau kotak masuk gabungan menampilkan semuanya. */
  const ownOutbox = data.outbox.filter((o) => !o.account || o.account === backend.account);
  const ownScheduled = ownOutbox.filter((o) => o.sendAt && !o.error).length;
  /** Email terjadwal yang waktunya belum tiba. */
  const waiting = (o: Pending) => !o.error && !!o.sendAt && Date.parse(o.sendAt) > Date.now();
  const waitingCount = new Set((data.waiting ?? []).map((m) => m.threadId || m.id)).size;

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

        {backend.unified && accounts.length > 1 && (
          <button className={`nav-item ${section === "mail" && view.unified && !view.snoozed && !query ? "active" : ""}`} title={t("Semua kotak masuk")} onClick={() => go({ mailbox: null, unified: true })}>
            <IconStack2 size={17} /> <span>{t("Semua kotak masuk")}</span> {allUnread > 0 && <span className="count unread">{allUnread}</span>}
          </button>
        )}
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
              {...dropProps(f)}>
              <Icon size={17} /> <span>{folderName(f)}</span> {n > 0 && <span className={`count ${f.role === "drafts" ? "" : "unread"}`}>{n}</span>}
            </button>
            {folders.filter((c) => parentSys(c) === f.id).map(folderRow)}
            </Fragment>
          );
        })}
        <button className={`nav-item ${section === "mail" && view.starred && !query ? "active" : ""}`} title={t("Berbintang")} onClick={() => go({ mailbox: null, starred: true })}><IconStar size={17} /> <span>{t("Berbintang")}</span></button>
        {(waitingCount > 0 || view.snoozed) && (
          <button className={`nav-item ${section === "mail" && view.snoozed && !query ? "active" : ""}`} title={t("Ditunda")} onClick={() => go({ mailbox: null, snoozed: true, unified: view.unified })}>
            <IconClock size={17} /> <span>{t("Ditunda")}</span> {waitingCount > 0 && <span className="count">{waitingCount}</span>}
          </button>
        )}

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
            onCheck={() => backend.labelUses(l.id)}
            onDelete={async () => {
              const used = await backend.labelDelete(l.id);
              setLabelDefs((old) => old.filter((x) => x.id !== l.id));
              if (view.label === l.id) go({ mailbox: null });
              const text = labelDeletedText(l.name, used);
              // Pemberitahuan di daftar email tidak hilang sendiri, tapi hanya terlihat di layar email.
              if (text) (section === "mail" ? setNotice(text) : setToast({ text }));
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


        <div className="side-foot">
          <LocalDrafts accounts={accounts.map((a) => a.email)} current={backend.account} openId={draft?.id} collapsed={collapsed}
            onExpand={() => setCollapsed(false)} onOpen={(d) => void resumeDraft(d)} onDiscard={discardDraft} />
          {outboxCount > 0 && (
            <div className="outbox">
              <b>{t("Kotak Keluar (")}{outboxCount})</b>
              {data.outbox.map((o) => (
                <div key={`${o.account ?? ""}${o.id}`}>
                  <span title={o.to}>{o.kind === "kontak" ? t("Kontak: ") : o.kind === "acara" ? t("Acara: ") : ""}{(o.kind && o.kind !== "email" ? translateRust(o.subject) : o.subject) || (o.kind && o.kind !== "email" ? t("(tanpa nama)") : t("(tanpa subjek)"))}</span>
                  <small>{o.error ? translateRust(o.error) : waiting(o) ? t("Terjadwal {time}. Lettra harus terbuka.", { time: scheduleLabel(o.sendAt!) }) : t("Menunggu dikirim")}</small>
                  {waiting(o) && <button className="link" onClick={() => mailer(o.account).sendNow(o.id).catch(fail)}>{t("Kirim sekarang")}</button>}
                  {o.error && <button className="link" onClick={() => mailer(o.account).outbox(o.id, true).catch(fail)}>{t("Coba lagi")}</button>}
                  {(o.error || waiting(o)) && o.kind === "email" && <button className="link" onClick={() => void reopenSend(o.id, o.account, true)}>{t("Ubah")}</button>}
                  <button className="link" onClick={() => { dropHeld(o.id, ownerOf(joinId(o.account ?? backend.account, ""))); mailer(o.account).outbox(o.id, false).catch(fail); }}>{t("Buang")}</button>
                </div>
              ))}
            </div>
          )}
          {status.needLogin && /^(imap|pop|ews):/.test(backend.server ?? "") && backend.mailPassword && (
            <PasswordFix onSave={backend.mailPassword} />
          )}
          {status.message && <p className="status" role="status">{status.offline ? t("Offline. ") : ""}{status.message}</p>}
          <button className="nav-item" title={t("Keluar")} onClick={logout}>
            <IconLogout size={17} /> <span>{confirm === "logout" ? (ownScheduled > 0 ? t("Yakin? {n} email terjadwal batal terkirim", { n: ownScheduled }) : ownOutbox.length > 0 ? t("Yakin? Kotak Keluar ikut dihapus") : t("Yakin? Cache dihapus")) : status.needLogin ? t("Masuk lagi") : t("Keluar")}</span>
          </button>
        </div>
      </aside>

      {section === "contacts" ? (
        <Contacts empty={today(t("Pilih kontak untuk dilihat"))} backend={backend} readOnly={!!caps?.contactsReadOnly} onCompose={(email) => { setSection("mail"); openDraft({ ...emptyDraft, to: email, html: signatureHtml() }); }} />
      ) : section === "tasks" ? (
        <Tasks empty={today(t("Pilih tugas untuk dilihat"), false)} backend={backend} refresh={pimTick} initialUid={taskUid} request={taskAsk} onOpenEmail={(id) => void openLinked(id)} accountNote={caps?.pimLocal ? t("Hanya disimpan di komputer ini") : undefined} />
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
            <input id="search" placeholder={t("Cari…")} value={query} onChange={(e) => { setQuery(e.target.value); setNotice(""); }}
              onKeyDown={(e) => { if (e.key !== "Escape" || e.nativeEvent.isComposing) return; if (query) setQuery(""); else e.currentTarget.blur(); }} />
            {query ? <button aria-label={t("Hapus pencarian")} onClick={() => setQuery("")}><IconX size={14} /></button> : <kbd>{modKey("K")}</kbd>}
          </label>
          <button className="icon-btn" aria-label={t("Filter")} title={t("Pencarian lanjutan")} onClick={() => setAdvOpen(true)}>
            <IconFileText size={16} />
          </button>
          <button className="icon-btn" aria-label={t("Sinkronkan")} title={t("Sinkronkan")} disabled={syncing}
            onClick={syncNow}>
            <IconRefresh size={16} className={syncing ? "spin" : ""} />
          </button>
        </div>
        <div className="list-head">
          <div>
            <h2>{title}</h2>
            {!query && heads.length > 0 && <small>{headTotal === 1 ? t("1 pesan ·") : <>{headTotal} {t("pesan ·")}</>}{" "}{headUnread} {" "}{t("belum dibaca")}</small>}
          </div>
          <select className="select" value={filter} onChange={(e) => setFilter(e.target.value as "all" | "unread")} aria-label={t("Filter")}>
            <option value="all">{t("Semua")}</option>
            <option value="unread">{t("Belum dibaca")}</option>
          </select>
          {!query && headUnread > 0 && (
            <button className="icon-btn" aria-label={t("Tandai semua dibaca")} title={t("Tandai semua dibaca")} onClick={() => {
              Promise.all(heads.filter((f) => f.unread > 0).map((f) => backend.markFolderRead(f.id)))
                .then((all) => all.reduce((a, b) => a + b, 0)).then((n) => setNotice(n === 0 ? t("Tidak ada email yang belum dibaca.") : t("{n} email ditandai dibaca.", { n })))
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
                  [t("Setelah arsip atau hapus"), [[t("Buka email berikutnya"), prefs.after === "next", { after: "next" }], [t("Kembali ke daftar"), prefs.after === "list", { after: "list" }]]],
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
        {view.snoozed && !query && <p className="notice">{t("Tunda disimpan di komputer ini saja. Di perangkat lain email ini tetap terlihat di Kotak Masuk.")}</p>}
        {/* Kunci per folder: daftar masuk dari atas dengan halus saat pindah folder, bukan saat isinya berubah. */}
        <div className="list-scroll" key={view.starred ? "starred" : view.snoozed ? "snoozed" : view.label ? `label:${view.label}` : view.unified ? "unified" : activeId ?? ""}>
          {searchingServer && rows.length > 0 && <div className="date-head" role="status">{t("Mencari juga di server…")}</div>}
          {rows.length === 0 && <div className="empty">{query ? <IconSearch size={26} stroke={1.4} /> : view.snoozed ? <IconClock size={26} stroke={1.4} /> : <IconInbox size={26} stroke={1.4} />}{query ? (results && !searchingServer ? t("Tidak ada email yang cocok.") : t("Mencari…")) : view.snoozed ? t("Tidak ada email yang ditunda.") : filter !== "all" && emails.length ? t("Semua sudah dibaca.") : inInbox && !syncing ? t("Kotak Masuk sudah beres.") : t("Tidak ada email di sini.")}</div>}
          {rows.map((group, index) => {
            const m = group[0];
            const unread = group.some((x) => x.unread);
            // Judul kelompok hanya muncul sekali, saat labelnya berubah.
            const at = rowTime(group, returned);
            const label = groupLabel(at);
            const showHead = dateHeads && (index === 0 || groupLabel(rowTime(rows[index - 1], returned)) !== label);
            const wait = until.get(m.id);
            return (
              <div key={m.id} className="card-wrap">
                {showHead && <div className="date-head">{label}</div>}
                <div role="button" tabIndex={0} data-mail={m.id}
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
                    setSelection(clearSelection());
                    open(m);
                  }}
                  onKeyDown={(e) => { if (e.key === "Enter" && e.target === e.currentTarget) { setSelection(clearSelection()); open(m); } }}>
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
                  <span className="card-time">{shortTime(at, dateHeads)}</span>
                  <button className={`star ${m.flagged ? "on" : ""}`} aria-label={m.flagged ? t("Hapus bintang") : t("Beri bintang")}
                    onClick={(e) => { e.stopPropagation(); act("flag", m, !m.flagged); }}>
                    <IconStar size={14} fill={m.flagged ? "currentColor" : "none"} />
                  </button>
                </div>
                <div className="card-quick" onClick={(e) => e.stopPropagation()}>
                  {canArchive(m) && <button aria-label={t("Arsipkan")} title={t("Arsip (E)")} onClick={() => moveRole([m.id], "archive", t("Arsip"))}><IconArchive size={15} /></button>}
                  <button aria-label={t("Hapus")} title={t("Hapus")} onClick={() => trashIds([m.id])}><IconTrash size={15} /></button>
                  <button aria-label={unread ? t("Tandai dibaca") : t("Tandai belum dibaca")} title={unread ? t("Tandai dibaca") : t("Tandai belum dibaca")}
                    onClick={() => (unread ? group.filter((x) => x.unread) : [m]).forEach((x) => act("seen", x, unread))}>{unread ? <IconMailOpened size={15} /> : <IconMail size={15} />}</button>
                  {canSnooze([m.id]) && <button aria-label={t("Tunda")} title={t("Tunda (Z)")} onClick={() => askSnooze([m.id])}><IconClock size={15} /></button>}
                </div>
                <div className="card-subject">{m.subject || t("(tanpa subjek)")}</div>
                <div className="card-preview">{m.encrypted && !m.preview ? <span className="sealed"><IconLock size={12} />{t("Email terenkripsi")}</span> : m.preview}</div>
                {wait && (
                  <div className="card-snooze"><IconClock size={13} /> <span>{t("Kembali {time}", { time: whenText(wait) })}</span>
                    {view.snoozed && <button className="link" onClick={(e) => { e.stopPropagation(); snoozeIds([m.id], null).catch(fail); }} onKeyDown={(e) => e.stopPropagation()}>{t("Kembalikan sekarang")}</button>}
                  </div>
                )}
                {group.some((x) => returned.has(x.id)) && <div className="card-snooze"><IconClock size={13} /> <span>{t("Kembali dari tunda")}</span></div>}
                {view.unified && <div className="card-account">{splitId(m.id).account}</div>}
                {(m.keywords ?? []).some((k) => k.startsWith("$label-")) && (
                  <div className="pills">
                    {(m.keywords ?? []).filter((k) => k.startsWith("$label-")).map((k) => {
                      const slug = k.slice(7);
                      const l = labelsFor(m.id).find((x) => x.id === slug);
                      return <span key={k} className="pill" style={{ background: l?.color ?? "var(--text-3)", color: readableTextColor(l?.color ?? "#9aa0a9") }}>{l?.name ?? slug}</span>;
                    })}
                  </div>
                )}
                </div>
                </div>
              </div>
            );
          })}
          {backend.live && !query && (activeId || (view.unified && !view.snoozed)) && (
            <button className="more" onClick={() => {
              Promise.all((activeId ? [activeId] : inboxes.map((f) => f.id)).map((x) => backend.loadOlder(x)))
                .then((all) => {
                  const n = all.reduce((a, b) => a + b, 0);
                  if (data.emails.length >= limit) setLimit((old) => old + 500);
                  else if (n === 0) setNotice(t("Tidak ada email yang lebih lama."));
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
            <button className="tool" disabled={!selected || !roleFor(selected.id, "archive")} onClick={() => selected && moveRole([selected.id], "archive", t("Arsip"))} title={t("Arsip (E)")}><IconArchive size={16} /> <span>{t("Arsip")}</span></button>
            <button className="tool" disabled={!selected || !roleFor(selected.id, "junk")} onClick={() => selected && moveRole([selected.id], "junk", t("Spam"))} title={t("Spam")}><IconAlertOctagon size={16} /> <span>{t("Spam")}</span></button>
            <span className="sep" />
            <button className="tool" disabled={!selected} onClick={() => selected && (act("seen", selected, false), setSelectedId(null))} title={t("Tandai belum dibaca")}><IconMail size={16} /> <span>{t("Belum dibaca")}</span></button>
            <button className="tool" disabled={!selected || !canSnooze([selected.id])} onClick={() => selected && askSnooze([selected.id])} title={t("Tunda (Z)")}><IconClock size={16} /> <span>{t("Tunda")}</span></button>
            <button className="tool" disabled={!selected} onClick={() => setLabelMenu(true)} title={t("Label")}><IconBookmark size={16} /> <span>{t("Label")}</span></button>
            <select className="select" aria-label={t("Pindah ke folder")} disabled={!selected} value=""
              onChange={(e) => {
                const f = selected && foldersFor([selected.id]).find((x) => x.id === e.target.value);
                if (f) moveIds([selected.id], f.id, folderName(f));
              }}>
              <option value="">{t("Pindah…")}</option>
              {selected && foldersFor([selected.id]).map((f) => <option key={f.id} value={f.id}>{folderName(f)}</option>)}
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
              <button className="btn-line" onClick={() => moveRole([...selection.ids], "archive", t("Arsip"))}>{t("Arsip")}</button>
              <button className="btn-line" onClick={() => trashIds([...selection.ids])}>{t("Hapus")}</button>
              <button className="btn-line" onClick={() => flagIds("seen", [...selection.ids], true)}>{t("Tandai dibaca")}</button>
              <button className="btn-line" onClick={() => flagIds("seen", [...selection.ids], false)}>{t("Tandai belum dibaca")}</button>
              {canSnooze([...selection.ids]) && <button className="btn-line" onClick={() => askSnooze([...selection.ids])}>{t("Tunda")}</button>}
              <button className="btn-line" onClick={() => flagIds("flag", [...selection.ids], true)}>{t("Bintang")}</button>
              <select className="select" aria-label={t("Pindah ke folder")} value=""
                onChange={(e) => {
                  const f = foldersFor([...selection.ids]).find((x) => x.id === e.target.value);
                  if (f) moveIds([...selection.ids], f.id, folderName(f));
                }}>
                <option value="">{t("Pindah…")}</option>
                {foldersFor([...selection.ids]).map((f) => <option key={f.id} value={f.id}>{folderName(f)}</option>)}
              </select>
              <button className="btn-line" onClick={() => setSelection(clearSelection())}>{t("Batal pilih")}</button>
            </div>
          </div>
        ) : selected ? (
          <Reader key={selected.id} backend={mailer(ownerOf(selected.id))} email={selected} thread={thread} onSelect={open} onRead={(m) => act("seen", m, true)}
            onStar={() => act("flag", selected, !selected.flagged)} onLoaded={(mail) => setContent(mail && { id: selected.id, mail })}
            onReply={() => void reply(false)} onReplyAll={() => void reply(true)} onForward={() => void forward()}
            onShowCalendar={!caps?.calendars || ownerOf(selected.id) ? undefined : (dateLocal) => { setCalendarRequest({ date: dateLocal, seq: Date.now() }); setSection("calendar"); }}
            onCreateEvent={readOnly || !caps?.calendars || ownerOf(selected.id) ? undefined : (d) => { setCalendarRequest({ draft: d, seq: Date.now() }); setSection("calendar"); }}
            onCreateTask={() => void makeTask(selected)} onCreateNote={() => void makeNote(selected)} />
        ) : (
          today(t("Pilih email untuk dibaca"))
        )}
          </section>
        </>
      )}

      {labelMenu && (
        <LabelMenu labels={labelsFor(targetIds(selected)[0])} canPick={targetIds(selected).length > 0}
          selected={commonLabels(emails.filter((m) => selection.ids.has(m.id)), selected)}
          onToggle={applyLabel}
          onCreate={(name, color) => {
            const owner = ownerOf(targetIds(selected)[0]);
            return mailer(owner).labelSave(name, color).then((def) => { if (owner) reload(); else setLabelDefs((old) => [...old, def]); });
          }}
          onClose={() => setLabelMenu(false)} />
      )}

      {snoozing && (
        <SnoozeDialog waiting={snoozing.some((x) => until.has(x))} onPick={(at) => snoozeIds(snoozing, at)} onClose={() => setSnoozing(null)} />
      )}

      {advOpen && (
        <AdvancedSearch initial={parseSearch(query)} folders={folders.map((f) => ({ ...f, name: folderName(f) }))} labels={labelDefs}
          onApply={(q) => { setQuery(q); setAdvOpen(false); }} onClose={() => setAdvOpen(false)} />
      )}

      <div className="toasts">
        {held.map((h) => (
          <Toast key={`${h.account ?? ""}${h.id}`} message={t("Mengirim: {subject}", { subject: h.subject || t("(tanpa subjek)") })} until={h.until}
            actionLabel={t("Urungkan")} onAction={() => void reopenSend(h.id, h.account)} onDone={() => dropHeld(h.id, h.account)} />
        ))}
        {toast && <Toast key={toast.seq} message={toast.text} actionLabel={toast.undo ? t("Urungkan") : undefined} onAction={toast.undo} onDone={() => setToast(null)} />}
      </div>

      {menu && (
        <ContextMenu x={menu.x} y={menu.y} onClose={() => setMenu(null)} items={[
          { id: "balas", label: t("Balas"), onSelect: () => { open(menu.email); void reply(false, menu.email); } },
          { id: "balas-semua", label: t("Balas semua"), onSelect: () => { open(menu.email); void reply(true, menu.email); } },
          { id: "teruskan", label: t("Teruskan"), onSelect: () => { open(menu.email); void forward(menu.email); } },
          { id: "tugas", label: t("Buat tugas"), onSelect: () => void makeTask(menu.email) },
          { id: "catatan", label: t("Buat catatan"), onSelect: () => void makeNote(menu.email) },
          { id: "sep-1", separator: true },
          { id: "dibaca", label: t("Tandai dibaca"), onSelect: () => flagIds("seen", targetIds(menu.email), true) },
          { id: "belum", label: t("Tandai belum dibaca"), onSelect: () => flagIds("seen", targetIds(menu.email), false) },
          { id: "bintang", label: menu.email.flagged ? t("Hapus bintang") : t("Beri bintang"), onSelect: () => flagIds("flag", targetIds(menu.email), !menu.email.flagged) },
          ...(canSnooze(targetIds(menu.email)) ? [{ id: "tunda", label: t("Tunda…"), onSelect: () => askSnooze(targetIds(menu.email)) }] : []),
          ...(targetIds(menu.email).some((x) => until.has(x)) ? [{ id: "kembalikan", label: t("Kembalikan sekarang"), onSelect: () => void snoozeIds(targetIds(menu.email), null).catch(fail) }] : []),
          { id: "sep-2", separator: true },
          { id: "arsip", label: t("Arsipkan"), onSelect: () => moveRole(targetIds(menu.email), "archive", t("Arsip")) },
          ...foldersFor(targetIds(menu.email)).map((f) => ({
            id: `pindah-${f.id}`,
            label: t("Pindahkan ke {v0}", { v0: folderName(f) }),
            onSelect: () => moveIds(targetIds(menu.email), f.id, folderName(f)),
          })),
          { id: "sep-3", separator: true },
          { id: "hapus", label: t("Hapus"), danger: true, onSelect: () => trashIds(targetIds(menu.email)) },
        ] as MenuItem[]} />
      )}

      {folderMenu && (
        <ContextMenu x={folderMenu.x} y={folderMenu.y} onClose={() => setFolderMenu(null)} items={[
          { id: "tandai", label: t("Tandai semua dibaca"), onSelect: () => backend.markFolderRead(folderMenu.id).then((n) => setNotice(t("{n} email ditandai dibaca.", { n }))).catch(fail) },
          { id: "kosongkan", label: t("Kosongkan {name}", { name: folderMenu.name }), danger: true, onSelect: () => {
            const { id, name } = folderMenu;
            setAsking({ title: t("Kosongkan {name}?", { name }), text: t("Semua email di folder ini akan dihapus permanen dan tidak bisa diurungkan."), action: t("Ya, hapus permanen"),
              run: () => { backend.emptyFolder(id).then((n) => setToast({ text: t("{n} email dihapus permanen.", { n }) })).catch(fail); } });
          } },
        ] as MenuItem[]} />
      )}

      {asking && <ConfirmDialog {...asking} onClose={() => setAsking(null)} />}

      {shortcutsOpen && (
        <div className="overlay" onClick={() => setShortcutsOpen(false)}>
          <div className="cal-dialog" role="dialog" aria-modal="true" data-shortcuts aria-label={t("Pintasan keyboard")} onClick={(e) => e.stopPropagation()}>
            <h3>{t("Pintasan keyboard")}</h3>
            <dl className="facts">
              <dt>{modKey("N")}</dt><dd>{t("Email baru")}</dd>
              <dt>{modKey("Enter")}</dt><dd>{t("Kirim email")}</dd>
              <dt>{modKey("K")}</dt><dd>{t("Cari email")}</dd>
              <dt>{t("j / ↓")}</dt><dd>{t("Email berikutnya")}</dd>
              <dt>{t("k / ↑")}</dt><dd>{t("Email sebelumnya")}</dd>
              <dt>{t("x")}</dt><dd>{t("Pilih email")}</dd>
              <dt>{t("# atau Delete")}</dt><dd>{t("Pindahkan ke Sampah")}</dd>
              <dt>{t("e")}</dt><dd>{t("Arsipkan")}</dd>
              <dt>{t("r / a / f")}</dt><dd>{t("Balas, balas semua, teruskan")}</dd>
              <dt>{t("s")}</dt><dd>{t("Beri atau hapus bintang")}</dd>
              <dt>{t("u")}</dt><dd>{t("Tandai belum dibaca")}</dd>
              <dt>{t("z")}</dt><dd>{t("Tunda email")}</dd>
              <dt>{t("g lalu i")}</dt><dd>{t("Ke Kotak Masuk")}</dd>
              <dt>{`${modKey("A")} / Esc`}</dt><dd>{t("Pilih semua, batalkan pilihan")}</dd>
              <dt>{modKey("P", true)}</dt><dd>{t("Palet perintah")}</dd>
              <dt>?</dt><dd>{t("Dialog ini")}</dd>
            </dl>
            <div className="cal-dialog-foot">
              <button className="btn-dark" onClick={() => setShortcutsOpen(false)}>{t("Tutup")}</button>
            </div>
          </div>
        </div>
      )}

      <CommandPalette commands={(typed) => buildCommands(paletteContext(), typed)}
        target={draft ? t("Jendela tulis sedang terbuka, jadi tindakan email tidak ditampilkan.")
          : paletteMails.length > 1 ? t("{n} email dipilih", { n: paletteMails.length }) : paletteMails.length ? t("Email: {subject}", { subject: paletteMails[0].subject || t("(tanpa subjek)") }) : undefined}
        onOpen={() => { setMenu(null); setFolderMenu(null); setViewMenu(false); setShortcutsOpen(false); }} />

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
      {draft && <Composer key={draft.id} draft={draft} backend={mailer(draft.account)} library={draft.account && draftLib ? draftLib : sigLib} addresses={data.addresses} keysOpen={settingsOpen} onKeys={() => { setSettingsTab("enkripsi"); setSettingsOpen(true); }} onClose={() => setDraft((now) => (now?.id === draft.id ? null : now))} onHeld={(id, subject, until) => setHeld((old) => [...old, { id, subject, until, account: draft.account }])}
        onScheduled={(id, at) => setToast({ text: t("Email dijadwalkan {time}.", { time: scheduleLabel(at) }), undo: () => { setToast(null); void reopenSend(id, draft.account, true); } })} />}
    </div>
  );
}

/** Label yang dipunyai semua email yang dipilih, atau email yang terbuka. */
function commonLabels(picked: Email[], open: Email | null): string[] {
  const [first, ...rest] = (picked.length ? picked : open ? [open] : []).map((m) => m.keywords ?? []);
  return (first ?? []).filter((k) => k.startsWith("$label-") && rest.every((list) => list.includes(k))).map((k) => k.slice(7));
}

/** Password akun IMAP/POP3/Exchange ditolak: isi yang baru tanpa menghapus akun. */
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
