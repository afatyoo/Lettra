import { useEffect, useMemo, useState } from "react";
import {
  IconAlertOctagon, IconArchive, IconArrowBackUp, IconArrowForwardUp, IconBookmark, IconDots, IconDownload,
  IconFile, IconFileText, IconFolder, IconInbox, IconLayoutSidebarLeftCollapse, IconMail, IconMaximize,
  IconMinus, IconMoodSmile, IconPaperclip, IconPhoto, IconPlus, IconSearch, IconSend, IconSettings,
  IconStar, IconTag, IconTrash, IconX, IconArrowBackUpDouble, IconLogout,
} from "@tabler/icons-react";
import type { Folder, FolderRole, Label, Message } from "../data/sample";
import { MailFrame } from "../MailFrame";
import { avatarColor, initials, longTime, shortTime } from "./format";

const ICONS: Record<NonNullable<FolderRole>, typeof IconInbox> = {
  inbox: IconInbox, drafts: IconFileText, sent: IconSend, archive: IconArchive, junk: IconAlertOctagon, trash: IconTrash,
};

type Draft = { to: string; subject: string; quote?: Message };

function Avatar({ name, size = 32 }: { name: string; size?: number }) {
  return <span className="avatar" style={{ ...avatarColor(name), width: size, height: size }}>{initials(name)}</span>;
}

export function Mailbox({ account, folders, labels, messages: initial, onLogout }: {
  account: string; folders: Folder[]; labels: Label[]; messages: Message[]; onLogout: () => void;
}) {
  const [messages, setMessages] = useState(initial);
  const [view, setView] = useState<{ folder?: string; label?: string; starred?: boolean }>({ folder: "inbox" });
  const [filter, setFilter] = useState<"all" | "unread">("all");
  const [query, setQuery] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(initial[0]?.id ?? null);
  const [draft, setDraft] = useState<Draft | null>(null);

  const system = folders.filter((f) => f.role);
  const custom = folders.filter((f) => !f.role);
  const labelOf = (id: string) => labels.find((l) => l.id === id);
  const title = query ? "Hasil pencarian" : view.starred ? "Berbintang" : view.label ? labelOf(view.label)?.name : folders.find((f) => f.id === view.folder)?.name;

  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    return messages
      .filter((m) => q ? `${m.from.name} ${m.subject} ${m.preview}`.toLowerCase().includes(q)
        : view.starred ? m.flagged : view.label ? m.labels?.includes(view.label) : m.folderId === view.folder)
      .filter((m) => filter === "all" || m.unread)
      .sort((a, b) => b.date.localeCompare(a.date));
  }, [messages, view, filter, query]);
  const selected = messages.find((m) => m.id === selectedId) ?? null;
  const count = (id: string) => messages.filter((m) => m.folderId === id && m.unread).length;
  const inFolder = messages.filter((m) => m.folderId === view.folder);

  const update = (id: string, patch: Partial<Message>) => setMessages((all) => all.map((m) => (m.id === id ? { ...m, ...patch } : m)));
  function open(m: Message) { setSelectedId(m.id); if (m.unread) update(m.id, { unread: false }); }
  function go(v: typeof view) { setView(v); setQuery(""); setSelectedId(null); }
  function moveTo(folder: string) { if (selected) { update(selected.id, { folderId: folder }); setSelectedId(null); } }
  function reply(all = false) {
    if (selected) setDraft({ to: all ? `${selected.from.email}, ${selected.to}` : selected.from.email, subject: `Re: ${selected.subject}`, quote: selected });
  }
  function forward() { if (selected) setDraft({ to: "", subject: `Fwd: ${selected.subject}`, quote: selected }); }

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      const typing = (e.target as HTMLElement).closest("input, textarea, select, [contenteditable]");
      const mod = e.metaKey || e.ctrlKey;
      const k = e.key.toLowerCase();
      if (mod && k === "k") { e.preventDefault(); document.getElementById("search")?.focus(); return; }
      if (mod && k === "n") { e.preventDefault(); setDraft({ to: "", subject: "" }); return; }
      if (e.key === "Escape") setDraft(null);
      if (typing || mod) return;
      if (k === "r") reply();
      if (k === "e") moveTo("archive");
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const name = account.split("@")[0].replace(/^\w/, (c) => c.toUpperCase());

  return (
    <div className="app">
      <aside className="side" aria-label="Navigasi">
        <div className="brand">
          <span className="brand-mark"><IconMail size={16} /></span>
          <span className="brand-name">Lettra</span>
          <button className="icon-btn" aria-label="Ciutkan sidebar"><IconLayoutSidebarLeftCollapse size={18} /></button>
        </div>
        <button className="compose-btn" onClick={() => setDraft({ to: "", subject: "" })}>Tulis</button>

        {system.map((f) => {
          const Icon = ICONS[f.role!];
          const n = f.role === "inbox" ? count(f.id) : f.role === "drafts" ? messages.filter((m) => m.folderId === f.id).length : 0;
          return (
            <button key={f.id} className={`nav-item ${view.folder === f.id && !query ? "active" : ""}`} onClick={() => go({ folder: f.id })}>
              <Icon size={17} /> {f.name} {n > 0 && <span className="count">{n}</span>}
            </button>
          );
        })}
        <button className={`nav-item ${view.starred && !query ? "active" : ""}`} onClick={() => go({ starred: true })}><IconStar size={17} /> Berbintang</button>

        <div className="section">Folder <button aria-label="Folder baru"><IconPlus size={15} /></button></div>
        {custom.map((f) => (
          <button key={f.id} className={`nav-item ${view.folder === f.id && !query ? "active" : ""}`} onClick={() => go({ folder: f.id })}>
            <IconFolder size={17} /> {f.name}
          </button>
        ))}

        {labels.length > 0 && <>
          <div className="section">Label <button aria-label="Label baru"><IconPlus size={15} /></button></div>
          {labels.map((l) => (
            <button key={l.id} className={`nav-item ${view.label === l.id && !query ? "active" : ""}`} onClick={() => go({ label: l.id })}>
              <IconBookmark size={17} style={{ color: l.color }} /> {l.name}
            </button>
          ))}
        </>}

        <div className="side-foot">
          <button className="nav-item"><IconSettings size={17} /> Pengaturan</button>
          <button className="nav-item" onClick={onLogout}><IconLogout size={17} /> Keluar</button>
        </div>
      </aside>

      <section className="list" aria-label="Daftar email">
        <div className="bar">
          <label className="search">
            <IconSearch size={16} />
            <input id="search" placeholder="Cari…" value={query} onChange={(e) => setQuery(e.target.value)} />
            {query ? <button aria-label="Hapus pencarian" onClick={() => setQuery("")}><IconX size={14} /></button> : <kbd>⌘K</kbd>}
          </label>
        </div>
        <div className="list-head">
          <div>
            <h2>{title}</h2>
            {!query && view.folder && <small>{inFolder.length} pesan · {count(view.folder)} belum dibaca</small>}
          </div>
          <select className="select" value={filter} onChange={(e) => setFilter(e.target.value as "all" | "unread")} aria-label="Filter">
            <option value="all">Semua pesan</option>
            <option value="unread">Belum dibaca</option>
          </select>
        </div>
        <div className="list-scroll">
          {visible.length === 0 && <div className="empty">{query ? "Tidak ada email yang cocok." : "Tidak ada email di sini."}</div>}
          {visible.map((m) => (
            <div key={m.id} role="button" tabIndex={0} className={`card ${m.unread ? "unread" : ""} ${m.id === selectedId ? "selected" : ""}`}
              onClick={() => open(m)} onKeyDown={(e) => e.key === "Enter" && open(m)}>
              <div className="card-top">
                {m.unread && <span className="dot" aria-label="Belum dibaca" />}
                <span className="card-from">{m.from.name}</span>
                {m.attachments.length > 0 && <IconPaperclip size={13} />}
                <span className="card-time">{shortTime(m.date)}</span>
                <button className={`star ${m.flagged ? "on" : ""}`} aria-label={m.flagged ? "Hapus bintang" : "Beri bintang"}
                  onClick={(e) => { e.stopPropagation(); update(m.id, { flagged: !m.flagged }); }}>
                  <IconStar size={14} fill={m.flagged ? "currentColor" : "none"} />
                </button>
              </div>
              <div className="card-subject">{m.subject}</div>
              <div className="card-preview">{m.preview}</div>
              {m.labels && m.labels.length > 0 && (
                <div className="pills">{m.labels.map((id) => { const l = labelOf(id); return l && <span key={id} className="pill" style={{ background: l.color, color: l.color === "#1d1f23" ? "#fff" : "#111" }}>{l.name}</span>; })}</div>
              )}
            </div>
          ))}
        </div>
      </section>

      <section className="reader" aria-label="Panel baca">
        <div className="bar">
          <div className="tools">
            <button className="tool primary" disabled={!selected} onClick={() => reply()}><IconArrowBackUp size={16} /> Balas</button>
            <button className="tool" disabled={!selected} onClick={() => reply(true)}><IconArrowBackUpDouble size={16} /> Balas semua</button>
            <button className="tool" disabled={!selected} onClick={forward}><IconArrowForwardUp size={16} /> Teruskan</button>
            <span className="sep" />
            <button className="tool" disabled={!selected} onClick={() => moveTo("junk")}><IconAlertOctagon size={16} /> Spam</button>
            <button className="tool" disabled={!selected}><IconTag size={16} /> Label</button>
            <button className="tool" disabled={!selected} onClick={() => moveTo("trash")}><IconTrash size={16} /> Hapus</button>
            <button className="tool" disabled={!selected} onClick={() => moveTo("archive")}><IconArchive size={16} /> Arsip</button>
          </div>
          <div className="me">
            <Avatar name={name} size={32} />
            <div><b>{name}</b><small>{account}</small></div>
          </div>
        </div>
        {selected ? (
          <div className="reader-scroll">
            <div className="sender">
              <Avatar name={selected.from.name} size={38} />
              <div className="sender-main">
                <b>{selected.from.name}</b>
                <div>Kepada: {selected.to} · {selected.from.email}</div>
              </div>
              <div className="sender-side">
                {longTime(selected.date)}
                <button className={`star ${selected.flagged ? "on" : ""}`} aria-label="Bintang" onClick={() => update(selected.id, { flagged: !selected.flagged })}>
                  <IconStar size={17} fill={selected.flagged ? "currentColor" : "none"} />
                </button>
              </div>
            </div>
            <h1 className="subject">{selected.subject}</h1>
            {selected.attachments.length > 0 && (
              <div className="attachments">
                {selected.attachments.map((a) => (
                  <button key={a.name} className="attachment"><IconFile size={20} /><span>{a.name}<small>{a.size}</small></span><IconDownload size={15} /></button>
                ))}
              </div>
            )}
            <MailFrame html={selected.html} allowRemote={false} />
          </div>
        ) : (
          <div className="placeholder"><div><IconMail size={44} stroke={1.2} /><p>Pilih email untuk dibaca</p></div></div>
        )}
      </section>

      {draft && <Composer key={draft.subject + draft.to} draft={draft} from={account} onClose={() => setDraft(null)} />}
    </div>
  );
}

function Composer({ draft, from, onClose }: { draft: Draft; from: string; onClose: () => void }) {
  const [to, setTo] = useState(draft.to);
  const [subject, setSubject] = useState(draft.subject);
  const [body, setBody] = useState(draft.quote ? `\n\n\nPada ${longTime(draft.quote.date)}, ${draft.quote.from.name} menulis:\n> ${draft.quote.preview}` : "");
  return (
    <div className="composer" role="dialog" aria-label="Email baru">
      <div className="composer-head">
        <b>Email baru<small>dari {from}</small></b>
        <button className="icon-btn" aria-label="Kecilkan"><IconMinus size={16} /></button>
        <button className="icon-btn" aria-label="Perbesar"><IconMaximize size={15} /></button>
        <button className="icon-btn" aria-label="Tutup" onClick={onClose}><IconX size={16} /></button>
      </div>
      <div className="field"><label htmlFor="to">Kepada</label><input id="to" value={to} onChange={(e) => setTo(e.target.value)} autoFocus={!to} /><span>Cc Bcc</span></div>
      <div className="field"><label htmlFor="subj">Subjek</label><input id="subj" value={subject} onChange={(e) => setSubject(e.target.value)} /></div>
      <textarea aria-label="Isi email" value={body} onChange={(e) => setBody(e.target.value)} autoFocus={!!to} placeholder="Tulis pesan" />
      <div className="composer-foot">
        <button className="send" onClick={onClose}>Kirim <IconSend size={15} /></button>
        <button className="icon-btn" aria-label="Lampirkan berkas"><IconPaperclip size={17} /></button>
        <button className="icon-btn" aria-label="Sisipkan gambar"><IconPhoto size={17} /></button>
        <button className="icon-btn" aria-label="Emoji"><IconMoodSmile size={17} /></button>
        <button className="icon-btn" aria-label="Lainnya"><IconDots size={17} /></button>
        <span className="grow" />
        <button className="icon-btn" aria-label="Buang draft" onClick={onClose}><IconTrash size={17} /></button>
      </div>
    </div>
  );
}
