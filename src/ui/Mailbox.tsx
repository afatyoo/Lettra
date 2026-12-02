import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  IconAddressBook, IconAlertOctagon, IconCalendar, IconArchive, IconArrowBackUp, IconArrowBackUpDouble, IconArrowForwardUp, IconBookmark, IconFileText,
  IconFolder, IconInbox, IconLayoutSidebarLeftCollapse, IconLayoutSidebarLeftExpand, IconLogout, IconMail, IconMailOpened,
  IconPaperclip, IconPlus, IconRefresh, IconSearch, IconSend, IconSettings, IconStar, IconTrash, IconX,
} from "@tabler/icons-react";
import type { Backend, Capabilities, Email, Opened, Snapshot, Status, View } from "../data/backend";
import { Composer, draftKey, emptyDraft, escapeHtml, type Draft } from "./Composer";
import { Avatar, Reader } from "./Reader";
import { Contacts } from "./Contacts";
import { Calendar } from "./Calendar";
import { FolderRow } from "./FolderRow";
import { SettingsDialog } from "./SettingsDialog";
import { groupLabel, longTime, shortTime } from "./format";

const ROLES: Record<string, { name: string; icon: typeof IconInbox; order: number }> = {
  inbox: { name: "Kotak Masuk", icon: IconInbox, order: 0 },
  drafts: { name: "Draft", icon: IconFileText, order: 1 },
  sent: { name: "Terkirim", icon: IconSend, order: 2 },
  archive: { name: "Arsip", icon: IconArchive, order: 3 },
  junk: { name: "Junk", icon: IconAlertOctagon, order: 4 },
  trash: { name: "Sampah", icon: IconTrash, order: 5 },
};

const empty: Snapshot = { folders: [], emails: [], outbox: [], addresses: [] };

export function Mailbox({ backend, onLogout }: { backend: Backend; onLogout: () => void }) {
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
  const [collapsed, setCollapsed] = useState(false);
  const [confirm, setConfirm] = useState<"destroy" | "logout" | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [limit, setLimit] = useState(500);
  const [section, setSection] = useState<"mail" | "contacts" | "calendar">("mail");
  const [caps, setCaps] = useState<Capabilities | null>(null);
  const [creatingFolder, setCreatingFolder] = useState(false);
  const [newFolder, setNewFolder] = useState("");
  const [folderError, setFolderError] = useState("");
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
    if (!query.trim()) { setResults(null); return; }
    let live = true;
    const t = setTimeout(() => {
      backend.search(query.trim())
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
    return `<p><br></p><div style="color:#6b7280">--<br>${escapeHtml(text).replace(/\n/g, "<br>")}</div>`;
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

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      const typing = (e.target as HTMLElement).closest("input, textarea, select, [contenteditable]");
      const mod = e.metaKey || e.ctrlKey;
      const k = e.key.toLowerCase();
      if (mod && k === "k") { e.preventDefault(); document.getElementById("search")?.focus(); return; }
      if (mod && k === "n") { e.preventDefault(); compose(); return; }
      if (typing || mod || draft) return;
      if (k === "r") { e.preventDefault(); reply(false); }
      if (k === "e") moveTo(roleId("archive"));
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  async function logout() {
    if (backend.live && confirm !== "logout") { setConfirm("logout"); return; }
    try {
      await backend.logout();
      onLogout();
    } catch (e) { fail(e); }
  }

  const name = backend.account.split("@")[0].replace(/^\w/, (c) => c.toUpperCase());
  const title = query ? "Hasil pencarian" : view.starred ? "Berbintang" : view.label ? backend.labels.find((l) => l.id === view.label)?.name : current ? folderName(current) : "Kotak Masuk";
  const outboxCount = data.outbox.length;

  return (
    <div className={`app ${collapsed ? "collapsed" : ""}`}>
      <aside className="side" aria-label="Navigasi">
        <div className="brand">
          <span className="brand-mark"><IconMail size={16} /></span>
          <span className="brand-name">Lettra</span>
          <button className="icon-btn" aria-label={collapsed ? "Lebarkan sidebar" : "Ciutkan sidebar"} onClick={() => setCollapsed(!collapsed)}>
            {collapsed ? <IconLayoutSidebarLeftExpand size={18} /> : <IconLayoutSidebarLeftCollapse size={18} />}
          </button>
        </div>
        <button className="compose-btn" onClick={compose} title="Tulis email">{collapsed ? <IconMail size={16} /> : "Tulis"}</button>

        {folders.filter((f) => f.role && ROLES[f.role]).map((f) => {
          const Icon = ROLES[f.role!].icon;
          const n = f.role === "drafts" ? f.total : f.role === "inbox" || f.role === "junk" ? f.unread : 0;
          return (
            <button key={f.id} className={`nav-item ${activeId === f.id && !query ? "active" : ""}`} title={folderName(f)} onClick={() => go({ mailbox: f.id })}>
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

        {backend.labels.length > 0 && <>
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
                  <span title={o.to}>{o.subject || "(tanpa subjek)"}</span>
                  <small>{o.error ?? "Menunggu dikirim"}</small>
                  {o.error && <button className="link" onClick={() => backend.outbox(o.id, true).catch(fail)}>Coba lagi</button>}
                  <button className="link" onClick={() => backend.outbox(o.id, false).catch(fail)}>Buang</button>
                </div>
              ))}
            </div>
          )}
          {status.message && <p className="status" role="status">{status.offline ? "Offline. " : ""}{status.message}</p>}
          <button className="nav-item" title="Pengaturan" onClick={() => setSettingsOpen(true)}>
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
        <Calendar backend={backend} />
      ) : (
        <>
          <section className="list" aria-label="Daftar email">
        <div className="bar">
          <label className="search">
            <IconSearch size={16} />
            <input id="search" placeholder="Cari…" value={query} onChange={(e) => { setQuery(e.target.value); setNotice(""); }} />
            {query ? <button aria-label="Hapus pencarian" onClick={() => setQuery("")}><IconX size={14} /></button> : <kbd>⌘K</kbd>}
          </label>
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
                <div role="button" tabIndex={0} className={`card ${unread ? "unread" : ""} ${group.some((x) => x.id === selectedId) ? "selected" : ""}`}
                  onClick={() => open(m)} onKeyDown={(e) => e.key === "Enter" && open(m)}>
                <div className="card-top">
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
                {m.labels && m.labels.length > 0 && (
                  <div className="pills">{m.labels.map((id) => { const l = backend.labels.find((x) => x.id === id); return l && <span key={id} className="pill" style={{ background: l.color, color: l.color === "#1d1f23" ? "#fff" : "#111" }}>{l.name}</span>; })}</div>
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
        {selected ? (
          <Reader key={selected.id} backend={backend} email={selected} thread={thread} onSelect={open}
            onStar={() => act("flag", selected, !selected.flagged)} onLoaded={setContent} />
        ) : (
          <div className="placeholder"><div><IconMail size={44} stroke={1.2} /><p>Pilih email untuk dibaca</p></div></div>
        )}
          </section>
        </>
      )}

      {settingsOpen && (
        <SettingsDialog backend={backend} signature={signature} onClose={() => setSettingsOpen(false)}
          onSignatureSaved={(v) => { setSignature(v); setNotice("Tanda tangan disimpan"); }}
          onLogout={() => backend.logout().then(onLogout).catch(fail)} />
      )}

      {draft && <Composer key={draft.subject + draft.to + draft.inReplyTo} draft={draft} backend={backend} addresses={data.addresses} onClose={() => setDraft(null)} />}
    </div>
  );
}
