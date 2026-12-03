import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  IconAddressBook, IconAlertOctagon, IconCalendar, IconArchive, IconArrowBackUp, IconArrowBackUpDouble, IconArrowForwardUp, IconBookmark, IconFileText, IconInbox, IconLayoutSidebarLeftCollapse, IconLayoutSidebarLeftExpand, IconLogout, IconMail, IconMailOpened,
  IconPaperclip, IconPlus, IconRefresh, IconSearch, IconSend, IconSettings, IconStar, IconTrash, IconX,
} from "@tabler/icons-react";
import type { AccountInfo, Backend, Capabilities, Email, LabelDef, Opened, SavedSearch, Snapshot, Status, View } from "../data/backend";
import { Composer, draftKey, emptyDraft, escapeHtml, type Draft } from "./Composer";
import { Avatar, Reader } from "./Reader";
import { Contacts } from "./Contacts";
import { Calendar, type CalendarRequest } from "./Calendar";
import { FolderRow } from "./FolderRow";
import { Toast } from "./Toast";
import { ContextMenu, type MenuItem } from "./ContextMenu";
import { clear as clearSelection, prune, range, selectAll, toggle, type Selection } from "./selection";
import { shortcutAction } from "./shortcuts";
import { LabelMenu } from "./LabelMenu";
import { AdvancedSearch } from "./AdvancedSearch";
import { chips as searchChips, formatSearch, parseSearch } from "./searchQuery";
import { readableTextColor } from "./labels";
import { draftFromMailto } from "./drafts";
import { planOpenEmail } from "./openEmail";
import { SettingsDialog } from "./SettingsDialog";
import { groupLabel, longTime, shortTime } from "./format";
import { LettraMark } from "./LettraMark";
import { AccountSwitcher } from "./AccountSwitcher";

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
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [content, setContent] = useState<Opened | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [status, setStatus] = useState<Status>({ offline: false, needLogin: false, message: null });
  const [notice, setNotice] = useState("");
  const [signature, setSignature] = useState("");
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState<"umum" | "akun">("umum");
  const [collapsed, setCollapsed] = useState(false);
  const [confirm, setConfirm] = useState<"destroy" | "destroyBulk" | "logout" | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [limit, setLimit] = useState(500);
  const [section, setSection] = useState<"mail" | "contacts" | "calendar">("mail");
  // Permintaan dari email ke kalender: lompat ke tanggal, atau buka form acara terisi.
  const [calendarRequest, setCalendarRequest] = useState<CalendarRequest | null>(null);
  const [caps, setCaps] = useState<Capabilities | null>(null);
  const [creatingFolder, setCreatingFolder] = useState(false);
  const [newFolder, setNewFolder] = useState("");
  const [folderError, setFolderError] = useState("");
  const [selection, setSelection] = useState<Selection>(clearSelection());
  const [toast, setToast] = useState<{ text: string; undo?: () => void } | null>(null);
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
  const pendingOpen = useRef<string | null>(null);
  const viewRef = useRef(view);
  viewRef.current = view;

  const reload = useCallback(() => {
    const v = viewRef.current;
    backend.snapshot(v, limit).then((s) => { if (viewRef.current === v) setData(s); }).catch((e) => setNotice(String(e)));
  }, [backend, limit]);

  useEffect(() => { reload(); }, [view, reload]);
  useEffect(() => backend.subscribe(reload, setStatus), [backend, reload]);
  useEffect(() => {
    backend.settings().then((s) => setSignature(s.signature ?? "")).catch(() => {});
  }, [backend]);
  useEffect(() => {
    backend.capabilities().then(setCaps).catch(() => {});
  }, [backend]);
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
    });
  }, [backend, data.emails]);

  useEffect(() => {
    backend.labelList().then(setLabelDefs).catch(() => {});
    backend.savedSearches().then(setSaved).catch(() => {});
  }, [backend, data]);

  useEffect(() => {
    if (!query.trim()) { setResults(null); return; }
    let live = true;
    const t = setTimeout(() => {
      backend.searchAdvanced(parseSearch(query))
        .then((r) => live && setResults(r))
        .catch((e) => { if (live) { setResults([]); setNotice(`Pencarian butuh koneksi. ${e}`); } });
    }, 300);
    return () => { live = false; clearTimeout(t); };
  }, [backend, query]);

  const folders = useMemo(() => [...data.folders].sort((a, b) => (ROLES[a.role ?? ""]?.order ?? 9) - (ROLES[b.role ?? ""]?.order ?? 9)), [data.folders]);
  const roleId = (role: string) => folders.find((f) => f.role === role)?.id;
  const folderName = (f: { name: string; role: string | null }) => ROLES[f.role ?? ""]?.name ?? f.name;
  const activeId = view.starred || view.label ? null : view.mailbox ?? roleId("inbox") ?? null;
  const current = folders.find((f) => f.id === activeId);

  const emails = results ?? data.emails;
  // Satu baris per percakapan, diwakili email terbaru.
  const rows = useMemo(() => {
    const groups = new Map<string, Email[]>();
    for (const m of emails) groups.set(m.threadId || m.id, [...(groups.get(m.threadId || m.id) ?? []), m]);
    return [...groups.values()].filter((g) => filter === "all" || g.some((m) => m.unread));
  }, [emails, filter]);
  const selected = emails.find((m) => m.id === selectedId) ?? null;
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
    backend.action(kind, m.id, value, mailbox).catch(fail);
  }
  function open(m: Email) {
    setSelectedId(m.id);
    setContent(null);
    setConfirm(null);
    if (m.unread) act("seen", m, true);
  }
  function go(v: View) { setSection("mail"); setView(v); setQuery(""); setSelectedId(null); setNotice(""); }

  async function simpanFolderBaru() {
    const nama = newFolder.trim();
    if (!nama) { setFolderError("Nama folder harus diisi"); return; }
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
      text: ids.length === 1 ? `Email dipindahkan ke ${label}.` : `${ids.length} email dipindahkan ke ${label}.`,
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

  function signatureHtml() {
    const text = signature.trim();
    if (!text) return "";
    return `<p><br></p><div data-signature style="color:#6b7280">--<br>${escapeHtml(text).replace(/\n/g, "<br>")}</div>`;
  }

  function compose() {
    const saved = localStorage.getItem(draftKey(backend.account));
    setDraft(saved ? JSON.parse(saved) : { ...emptyDraft, html: signatureHtml() });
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
      html: signatureHtml() + quoted(selected),
      inReplyTo: content?.messageId || null,
    });
  }
  function forward() {
    if (!selected) return;
    // Lampiran asli ikut diteruskan. Blob-nya sudah ada di akun yang sama,
    // jadi cukup kirim blobId-nya dan server memakai ulang tanpa upload lagi.
    const files = (content?.attachments ?? []).map((a) => ({ name: a.name, mime: a.mime, data: "", blobId: a.blobId }));
    setDraft({ ...emptyDraft, subject: `Fwd: ${selected.subject}`, html: signatureHtml() + quoted(selected), files });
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
      if (typing || mod || draft || menu || shortcutsOpen || folderMenu) return;
      if (e.key === "Escape") { setSelection(clearSelection()); setConfirm(null); return; }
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
          if (ids.length) moveIds(ids, roleId("trash") ?? "", "Sampah");
          break;
        case "archive":
          if (ids.length) moveIds(ids, roleId("archive") ?? "", "Arsip");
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
  const title = query ? "Hasil pencarian" : view.starred ? "Berbintang" : view.label ? backend.labels.find((l) => l.id === view.label)?.name : current ? folderName(current) : "Kotak Masuk";
  const outboxCount = data.outbox.length;

  return (
    <div className={`app ${collapsed ? "collapsed" : ""}`}>
      <aside className="side" aria-label="Navigasi">
        <div className="brand">
          <span className="brand-mark"><LettraMark size={14} /></span>
          <span className="brand-name">Lettra</span>
          <button className="icon-btn" aria-label={collapsed ? "Lebarkan sidebar" : "Ciutkan sidebar"} onClick={() => setCollapsed(!collapsed)}>
            {collapsed ? <IconLayoutSidebarLeftExpand size={18} /> : <IconLayoutSidebarLeftCollapse size={18} />}
          </button>
        </div>
        <AccountSwitcher backend={backend} collapsed={collapsed} onAccount={onAccount}
          onManage={() => { setSettingsTab("akun"); setSettingsOpen(true); }} />
        <button className="compose-btn" onClick={compose} title="Tulis email">{collapsed ? <IconMail size={16} /> : "Tulis"}</button>

        {folders.filter((f) => f.role && ROLES[f.role]).map((f) => {
          const Icon = ROLES[f.role!].icon;
          const n = f.role === "drafts" ? f.total : f.role === "inbox" || f.role === "junk" ? f.unread : 0;
          return (
            <button key={f.id} draggable={false}
              className={`nav-item ${activeId === f.id && !query ? "active" : ""} ${dropTarget === f.id ? "drop" : ""}`}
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
              <Icon size={17} /> <span>{folderName(f)}</span> {n > 0 && <span className="count">{n}</span>}
            </button>
          );
        })}
        <button className={`nav-item ${view.starred && !query ? "active" : ""}`} title="Berbintang" onClick={() => go({ mailbox: null, starred: true })}><IconStar size={17} /> <span>Berbintang</span></button>
        {caps?.contacts && (
          <button className={`nav-item ${section === "contacts" ? "active" : ""}`} title="Kontak" onClick={() => { setSection("contacts"); setNotice(""); }}>
            <IconAddressBook size={17} /> <span>Kontak</span>
          </button>
        )}
        {caps?.calendars && (
          <button className={`nav-item ${section === "calendar" ? "active" : ""}`} title="Kalender" onClick={() => { setSection("calendar"); setNotice(""); }}>
            <IconCalendar size={17} /> <span>Kalender</span>
          </button>
        )}

        <div className="section section-row">
          <span>Folder</span>
          <button className="icon-btn" aria-label="Folder baru"
            onClick={() => { setCreatingFolder(true); setNewFolder(""); setFolderError(""); }}>
            <IconPlus size={14} />
          </button>
        </div>
        {creatingFolder && (
          <div className="folder-edit">
            <input autoFocus aria-label="Nama folder" value={newFolder} placeholder="Nama folder"
              onChange={(e) => { setNewFolder(e.target.value); setFolderError(""); }}
              onKeyDown={(e) => {
                if (e.key === "Enter") void simpanFolderBaru();
                if (e.key === "Escape") { setCreatingFolder(false); setNewFolder(""); setFolderError(""); }
              }} />
            <div className="folder-edit-actions">
              <button className="link" onClick={() => void simpanFolderBaru()}>Simpan</button>
              <button className="link" onClick={() => { setCreatingFolder(false); setNewFolder(""); setFolderError(""); }}>Batal</button>
            </div>
            {folderError && <p className="error" role="alert">{folderError}</p>}
          </div>
        )}
        {folders.filter((f) => !f.role || !ROLES[f.role]).map((f) => (
          <FolderRow key={f.id} folder={f} active={activeId === f.id && !query}
            onOpen={() => go({ mailbox: f.id })}
            onRename={(name) => backend.renameFolder(f.id, name)}
            onDelete={async () => {
              await backend.deleteFolder(f.id);
              if (activeId === f.id) go({ mailbox: null });
            }} />
        ))}

        <div className="section section-row">
          <span>Label</span>
          <button className="icon-btn" aria-label="Label baru" onClick={() => setLabelMenu(true)}><IconPlus size={14} /></button>
        </div>
        {labelDefs.map((l) => (
          <div key={l.id} className="saved-search">
            <button className={`nav-item ${view.label === l.id && !query ? "active" : ""}`} title={l.name}
              onClick={() => go({ mailbox: null, label: l.id })}>
              <IconBookmark size={17} style={{ color: l.color }} /> <span>{l.name}</span>
            </button>
            <button className="icon-btn" aria-label={`Hapus label ${l.name}`}
              onClick={() => backend.labelDelete(l.id).then(() => setLabelDefs((old) => old.filter((x) => x.id !== l.id))).catch(fail)}>×</button>
          </div>
        ))}
        {saved.length > 0 && <div className="section">Pencarian tersimpan</div>}
        {saved.map((item) => (
          <div key={item.id} className="saved-search">
            <button className="nav-item" title={item.query} onClick={() => setQuery(item.query)}>
              <IconSearch size={17} /> <span>{item.name}</span>
            </button>
            <button className="icon-btn" aria-label={`Hapus pencarian ${item.name}`}
              onClick={() => backend.deleteSearch(item.id).then(() => setSaved((old) => old.filter((x) => x.id !== item.id))).catch(fail)}>×</button>
          </div>
        ))}

        {false && <>
          <div className="section">Label</div>
          {backend.labels.map((l) => (
            <button key={l.id} className={`nav-item ${view.label === l.id && !query ? "active" : ""}`} title={l.name} onClick={() => go({ mailbox: null, label: l.id })}>
              <IconBookmark size={17} style={{ color: l.color }} /> <span>{l.name}</span>
            </button>
          ))}
        </>}

        <div className="side-foot">
          {outboxCount > 0 && (
            <div className="outbox">
              <b>Kotak Keluar ({outboxCount})</b>
              {data.outbox.map((o) => (
                <div key={o.id}>
                  <span title={o.to}>{o.kind === "kontak" ? "Kontak: " : o.kind === "acara" ? "Acara: " : ""}{o.subject || (o.kind && o.kind !== "email" ? "(tanpa nama)" : "(tanpa subjek)")}</span>
                  <small>{o.error ?? "Menunggu dikirim"}</small>
                  {o.error && <button className="link" onClick={() => backend.outbox(o.id, true).catch(fail)}>Coba lagi</button>}
                  <button className="link" onClick={() => backend.outbox(o.id, false).catch(fail)}>Buang</button>
                </div>
              ))}
            </div>
          )}
          {status.message && <p className="status" role="status">{status.offline ? "Offline. " : ""}{status.message}</p>}
          <button className="nav-item" title="Pengaturan" onClick={() => { setSettingsTab("umum"); setSettingsOpen(true); }}>
            <IconSettings size={17} /> <span>Pengaturan</span>
          </button>
          <button className="nav-item" title="Keluar" onClick={logout}>
            <IconLogout size={17} /> <span>{confirm === "logout" ? "Yakin? Cache dihapus" : status.needLogin ? "Masuk lagi" : "Keluar"}</span>
          </button>
        </div>
      </aside>

      {section === "contacts" ? (
        <Contacts backend={backend} onCompose={(email) => { setSection("mail"); setDraft({ ...emptyDraft, to: email, html: signatureHtml() }); }} />
      ) : section === "calendar" ? (
        <Calendar backend={backend} request={calendarRequest} />
      ) : (
        <>
          <section className="list" aria-label="Daftar email">
        <div className="bar">
          <label className="search">
            <IconSearch size={16} />
            <input id="search" placeholder="Cari…" value={query} onChange={(e) => { setQuery(e.target.value); setNotice(""); }} />
            {query ? <button aria-label="Hapus pencarian" onClick={() => setQuery("")}><IconX size={14} /></button> : <kbd>⌘K</kbd>}
          </label>
          <button className="icon-btn" aria-label="Filter" title="Pencarian lanjutan" onClick={() => setAdvOpen(true)}>
            <IconFileText size={16} />
          </button>
          <button className="icon-btn" aria-label="Sinkronkan" title="Sinkronkan" disabled={syncing}
            onClick={() => { setSyncing(true); backend.sync().catch(fail).finally(() => setSyncing(false)); }}>
            <IconRefresh size={16} className={syncing ? "spin" : ""} />
          </button>
        </div>
        <div className="list-head">
          <div>
            <h2>{title}</h2>
            {!query && current && <small>{current.total} pesan · {current.unread} belum dibaca</small>}
          </div>
          <select className="select" value={filter} onChange={(e) => setFilter(e.target.value as "all" | "unread")} aria-label="Filter">
            <option value="all">Semua pesan</option>
            <option value="unread">Belum dibaca</option>
          </select>
        </div>
        {current && current.unread > 0 && (
          <button className="link mark-read" onClick={() => {
            const id = activeId ?? "";
            backend.markFolderRead(id)
              .then((n) => setNotice(n === 0 ? "Tidak ada email yang belum dibaca." : `${n} email ditandai dibaca.`))
              .catch(fail);
          }}>Tandai semua dibaca</button>
        )}
        {notice && <p className="notice" role="alert">{notice} <button aria-label="Tutup" onClick={() => setNotice("")}><IconX size={12} /></button></p>}
        <div className="list-scroll">
          {rows.length === 0 && <div className="empty">{query ? (results ? "Tidak ada email yang cocok." : "Mencari…") : "Tidak ada email di sini."}</div>}
          {rows.map((group, index) => {
            const m = group[0];
            const unread = group.some((x) => x.unread);
            // Judul kelompok hanya muncul sekali, saat labelnya berubah.
            const label = groupLabel(m.receivedAt);
            const showHead = index === 0 || groupLabel(rows[index - 1][0].receivedAt) !== label;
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
                <div className="card-top">
                  <label className="pick" onClick={(e) => e.stopPropagation()}>
                    <input type="checkbox" checked={selection.ids.has(m.id)} aria-label={`Pilih ${m.subject || "(tanpa subjek)"}`}
                      onChange={() => setSelection(toggle(selection, m.id))} />
                  </label>
                  {unread && <span className="dot" aria-label="Belum dibaca" />}
                  <span className="card-from">{m.fromName}{group.length > 1 && ` (${group.length})`}</span>
                  {m.hasAttachment && <IconPaperclip size={13} />}
                  <span className="card-time">{shortTime(m.receivedAt)}</span>
                  <button className={`star ${m.flagged ? "on" : ""}`} aria-label={m.flagged ? "Hapus bintang" : "Beri bintang"}
                    onClick={(e) => { e.stopPropagation(); act("flag", m, !m.flagged); }}>
                    <IconStar size={14} fill={m.flagged ? "currentColor" : "none"} />
                  </button>
                </div>
                <div className="card-subject">{m.subject || "(tanpa subjek)"}</div>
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
            );
          })}
          {backend.live && !query && activeId && (
            <button className="more" onClick={() => {
              backend.loadOlder(activeId)
                .then((n) => {
                  if (data.emails.length >= limit) setLimit((old) => old + 500);
                  if (n === 0) setNotice("Tidak ada email yang lebih lama.");
                })
                .catch(fail);
            }}>Muat email lama</button>
          )}
        </div>
      </section>

      <section className="reader" aria-label="Panel baca">
        <div className="bar">
          <div className="tools">
            <button className="tool primary" disabled={!selected} onClick={() => reply(false)} title="Balas (R)"><IconArrowBackUp size={16} /> <span>Balas</span></button>
            <button className="tool" disabled={!selected} onClick={() => reply(true)} title="Balas semua"><IconArrowBackUpDouble size={16} /> <span>Balas semua</span></button>
            <button className="tool" disabled={!selected} onClick={forward} title="Teruskan"><IconArrowForwardUp size={16} /> <span>Teruskan</span></button>
            <button className="tool" disabled={!selected} onClick={() => setLabelMenu(true)} title="Label">Label</button>
            <span className="sep" />
            <button className="tool" disabled={!selected} onClick={() => selected && (act("seen", selected, false), setSelectedId(null))} title="Tandai belum dibaca"><IconMailOpened size={16} /></button>
            <button className="tool" disabled={!selected || !roleId("junk")} onClick={() => moveTo(roleId("junk"))} title="Spam"><IconAlertOctagon size={16} /></button>
            <button className="tool" disabled={!selected || !roleId("archive")} onClick={() => moveTo(roleId("archive"))} title="Arsip (E)"><IconArchive size={16} /></button>
            <button className="tool" disabled={!selected} onClick={remove} title="Hapus"><IconTrash size={16} />{confirm === "destroy" && <span>Hapus permanen?</span>}</button>
            <select className="select" aria-label="Pindah ke folder" disabled={!selected} value="" onChange={(e) => moveTo(e.target.value)}>
              <option value="">Pindah…</option>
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
            <h2>{selection.ids.size} dipilih</h2>
            <div className="selection-actions">
              <button className="btn-line" onClick={() => moveIds([...selection.ids], roleId("archive") ?? "", "Arsip")}>Arsip</button>
              <button className="btn-line" onClick={() => {
                if (activeId === roleId("trash")) { setConfirm("destroyBulk"); return; }
                moveIds([...selection.ids], roleId("trash") ?? "", "Sampah");
              }}>Hapus</button>
              <button className="btn-line" onClick={() => flagIds("seen", [...selection.ids], true)}>Tandai dibaca</button>
              <button className="btn-line" onClick={() => flagIds("seen", [...selection.ids], false)}>Tandai belum dibaca</button>
              <button className="btn-line" onClick={() => flagIds("flag", [...selection.ids], true)}>Bintang</button>
              <select className="select" aria-label="Pindah ke folder" value=""
                onChange={(e) => {
                  const f = folders.find((x) => x.id === e.target.value);
                  if (f) moveIds([...selection.ids], f.id, folderName(f));
                }}>
                <option value="">Pindah…</option>
                {folders.filter((f) => f.id !== activeId).map((f) => <option key={f.id} value={f.id}>{folderName(f)}</option>)}
              </select>
              <button className="btn-line" onClick={() => setSelection(clearSelection())}>Batal pilih</button>
            </div>
            {confirm === "destroyBulk" && (
              <div className="confirm-row">
                <p className="note">Email di Sampah akan dihapus permanen dan tidak bisa diurungkan.</p>
                <button className="btn-danger" onClick={() => destroyIds([...selection.ids])}>Ya, hapus permanen</button>
                <button className="btn-line" onClick={() => setConfirm(null)}>Batal</button>
              </div>
            )}
          </div>
        ) : selected ? (
          <Reader key={selected.id} backend={backend} email={selected} thread={thread} onSelect={open}
            onStar={() => act("flag", selected, !selected.flagged)} onLoaded={setContent}
            onShowCalendar={(dateLocal) => { setCalendarRequest({ date: dateLocal, seq: Date.now() }); setSection("calendar"); }}
            onCreateEvent={(d) => { setCalendarRequest({ draft: d, seq: Date.now() }); setSection("calendar"); }} />
        ) : (
          <div className="placeholder"><div><IconMail size={44} stroke={1.2} /><p>Pilih email untuk dibaca</p></div></div>
        )}
          </section>
        </>
      )}

      {query && (
        <div className="search-chips">
          {searchChips(parseSearch(query)).map((chip) => (
            <span key={chip.key} className="search-chip">
              {chip.text}
              <button aria-label={`Hapus filter ${chip.text}`} onClick={() => {
                const next = parseSearch(query);
                delete (next as Record<string, unknown>)[chip.key];
                setQuery(formatSearch(next));
              }}>×</button>
            </span>
          ))}
          {savingSearch ? (
            <>
              <input autoFocus aria-label="Nama pencarian" value={searchName} onChange={(e) => setSearchName(e.target.value)} />
              <button className="link" onClick={() => {
                backend.saveSearch(searchName, query).then((item) => { setSaved((old) => [...old, item]); setSavingSearch(false); setSearchName(""); }).catch(fail);
              }}>Simpan</button>
              <button className="link" onClick={() => setSavingSearch(false)}>Batal</button>
            </>
          ) : (
            <button className="link" onClick={() => setSavingSearch(true)}>Simpan pencarian</button>
          )}
        </div>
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

      {toast && <Toast message={toast.text} actionLabel={toast.undo ? "Urungkan" : undefined} onAction={toast.undo} onDone={() => setToast(null)} />}

      {menu && (
        <ContextMenu x={menu.x} y={menu.y} onClose={() => setMenu(null)} items={[
          { id: "balas", label: "Balas", onSelect: () => { setSelectedId(menu.email.id); reply(false); } },
          { id: "balas-semua", label: "Balas semua", onSelect: () => { setSelectedId(menu.email.id); reply(true); } },
          { id: "teruskan", label: "Teruskan", onSelect: () => { setSelectedId(menu.email.id); forward(); } },
          { id: "sep-1", separator: true },
          { id: "dibaca", label: "Tandai dibaca", onSelect: () => backend.actionBulk("seen", targetIds(menu.email), true).catch(fail) },
          { id: "belum", label: "Tandai belum dibaca", onSelect: () => backend.actionBulk("seen", targetIds(menu.email), false).catch(fail) },
          { id: "bintang", label: menu.email.flagged ? "Hapus bintang" : "Beri bintang", onSelect: () => backend.actionBulk("flag", targetIds(menu.email), !menu.email.flagged).catch(fail) },
          { id: "sep-2", separator: true },
          { id: "arsip", label: "Arsipkan", onSelect: () => moveIds(targetIds(menu.email), roleId("archive") ?? "", "Arsip") },
          ...folders.filter((f) => f.id !== activeId).map((f) => ({
            id: `pindah-${f.id}`,
            label: `Pindahkan ke ${folderName(f)}`,
            onSelect: () => moveIds(targetIds(menu.email), f.id, folderName(f)),
          })),
          { id: "sep-3", separator: true },
          { id: "hapus", label: "Hapus", danger: true, onSelect: () => moveIds(targetIds(menu.email), roleId("trash") ?? "", "Sampah") },
        ] as MenuItem[]} />
      )}

      {folderMenu && (
        <ContextMenu x={folderMenu.x} y={folderMenu.y} onClose={() => setFolderMenu(null)} items={[
          { id: "tandai", label: "Tandai semua dibaca", onSelect: () => backend.markFolderRead(folderMenu.id).then((n) => setNotice(`${n} email ditandai dibaca.`)).catch(fail) },
          { id: "kosongkan", label: `Kosongkan ${folderMenu.name}`, danger: true, onSelect: () => {
            backend.emptyFolder(folderMenu.id).then((n) => setToast({ text: `${n} email dihapus permanen.` })).catch(fail);
          } },
        ] as MenuItem[]} />
      )}

      {shortcutsOpen && (
        <div className="overlay" onClick={() => setShortcutsOpen(false)}>
          <div className="cal-dialog" role="dialog" aria-modal="true" aria-label="Pintasan keyboard" onClick={(e) => e.stopPropagation()}>
            <h3>Pintasan keyboard</h3>
            <dl className="facts">
              <dt>j / ↓</dt><dd>Email berikutnya</dd>
              <dt>k / ↑</dt><dd>Email sebelumnya</dd>
              <dt>x</dt><dd>Pilih email</dd>
              <dt># atau Delete</dt><dd>Pindahkan ke Sampah</dd>
              <dt>e</dt><dd>Arsipkan</dd>
              <dt>r / a / f</dt><dd>Balas, balas semua, teruskan</dd>
              <dt>s</dt><dd>Beri atau hapus bintang</dd>
              <dt>u</dt><dd>Tandai belum dibaca</dd>
              <dt>g lalu i</dt><dd>Ke Kotak Masuk</dd>
              <dt>⌘A / Esc</dt><dd>Pilih semua, batalkan pilihan</dd>
              <dt>?</dt><dd>Dialog ini</dd>
            </dl>
            <div className="cal-dialog-foot">
              <button className="btn-dark" onClick={() => setShortcutsOpen(false)}>Tutup</button>
            </div>
          </div>
        </div>
      )}

      {settingsOpen && (
        <SettingsDialog backend={backend} signature={signature} initialSection={settingsTab} onClose={() => setSettingsOpen(false)}
          onSignatureSaved={(v) => { setSignature(v); setNotice("Tanda tangan disimpan"); }}
          onAccount={onAccount} />
      )}

      {draft && <Composer key={draft.subject + draft.to + draft.inReplyTo} draft={draft} backend={backend} addresses={data.addresses} onClose={() => setDraft(null)} />}
    </div>
  );
}
