import { useEffect, useMemo, useState } from "react";
import {
  IconArchive, IconArrowBackUp, IconArrowBackUpDouble, IconArrowForwardUp, IconFile, IconFileText,
  IconFlag, IconFolder, IconInbox, IconMail, IconMenu2, IconPaperclip, IconPencil, IconSearch,
  IconSend, IconSettings, IconTrash, IconAlertOctagon, IconDownload, IconX,
} from "@tabler/icons-react";
import type { Folder, FolderRole, Message } from "../data/sample";
import { MailFrame } from "../MailFrame";
import { avatarColor, groupLabel, initials, longTime, shortTime } from "./format";

const ICONS: Record<NonNullable<FolderRole> | "custom", typeof IconInbox> = {
  inbox: IconInbox, drafts: IconFileText, sent: IconSend, archive: IconArchive,
  junk: IconAlertOctagon, trash: IconTrash, custom: IconFolder,
};

type Mode = { kind: "read" } | { kind: "compose"; to: string; subject: string; quote?: Message };

function Avatar({ name, size = 36 }: { name: string; size?: number }) {
  return <span className="avatar" style={{ ...avatarColor(name), width: size, height: size }}>{initials(name)}</span>;
}

export function Mailbox({ account, folders, messages: initial, onLogout }: {
  account: string; folders: Folder[]; messages: Message[]; onLogout: () => void;
}) {
  const [messages, setMessages] = useState(initial);
  const [folderId, setFolderId] = useState("inbox");
  const [tab, setTab] = useState<"all" | "unread">("all");
  const [query, setQuery] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [wide, setWide] = useState(false);
  const [mode, setMode] = useState<Mode>({ kind: "read" });

  const folder = folders.find((f) => f.id === folderId)!;
  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    return messages
      .filter((m) => (q ? true : m.folderId === folderId))
      .filter((m) => (tab === "unread" ? m.unread : true))
      .filter((m) => !q || `${m.from.name} ${m.subject} ${m.preview}`.toLowerCase().includes(q))
      .sort((a, b) => b.date.localeCompare(a.date));
  }, [messages, folderId, tab, query]);
  const selected = messages.find((m) => m.id === selectedId) ?? null;
  const unreadIn = (id: string) => messages.filter((m) => m.folderId === id && m.unread).length;

  function open(m: Message) {
    setSelectedId(m.id);
    setMode({ kind: "read" });
    if (m.unread) setMessages((all) => all.map((x) => (x.id === m.id ? { ...x, unread: false } : x)));
  }
  function moveTo(target: string) {
    if (!selected) return;
    setMessages((all) => all.map((x) => (x.id === selected.id ? { ...x, folderId: target } : x)));
    setSelectedId(null);
  }
  function reply(all: boolean) {
    if (!selected) return;
    setMode({ kind: "compose", to: all ? `${selected.from.email}, ${selected.to}` : selected.from.email, subject: `Re: ${selected.subject}`, quote: selected });
  }
  function forward() {
    if (selected) setMode({ kind: "compose", to: "", subject: `Fwd: ${selected.subject}`, quote: selected });
  }

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      const typing = (e.target as HTMLElement).closest("input, textarea, [contenteditable]");
      const mod = e.metaKey || e.ctrlKey;
      if (mod && e.key.toLowerCase() === "k") { e.preventDefault(); document.getElementById("search")?.focus(); return; }
      if (mod && e.key.toLowerCase() === "n") { e.preventDefault(); setMode({ kind: "compose", to: "", subject: "" }); return; }
      if (typing || mod) return;
      if (e.key === "r") reply(false);
      if (e.key === "e") moveTo("archive");
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  let lastGroup = "";

  return (
    <div className="app">
      <header className="topbar">
        <div className="brand"><IconMail size={20} /> Lettra</div>
        <label className="search">
          <IconSearch size={16} />
          <input id="search" placeholder="Cari email" value={query} onChange={(e) => setQuery(e.target.value)} />
          {query ? <button aria-label="Hapus pencarian" onClick={() => setQuery("")}><IconX size={14} /></button> : <kbd>Ctrl/⌘ K</kbd>}
        </label>
        <div className="top-actions">
          <button className="icon-btn" aria-label="Pengaturan"><IconSettings size={18} /></button>
          <button className="avatar" title={`${account}\nKlik untuk keluar`} onClick={onLogout}>{initials(account.split("@")[0])}</button>
        </div>
      </header>

      <div className="body">
        <nav className={`rail ${wide ? "wide" : ""}`} aria-label="Folder">
          <button className="icon-btn rail-toggle" aria-label={wide ? "Ciutkan folder" : "Lebarkan folder"} onClick={() => setWide(!wide)}><IconMenu2 size={18} /></button>
          {folders.map((f) => {
            const Icon = ICONS[f.role ?? "custom"];
            const n = unreadIn(f.id);
            return (
              <button key={f.id} className={`folder ${f.id === folderId && !query ? "active" : ""}`} title={f.name}
                onClick={() => { setFolderId(f.id); setQuery(""); setSelectedId(null); setMode({ kind: "read" }); }}>
                <Icon size={19} />{wide && <span>{f.name}</span>}{n > 0 && <span className="count">{n}</span>}
              </button>
            );
          })}
        </nav>

        <section className="list" aria-label="Daftar email">
          <div className="list-head">
            <button className="btn-primary" onClick={() => setMode({ kind: "compose", to: "", subject: "" })}><IconPencil size={16} /> Email baru</button>
            <div className="list-title"><h2>{query ? "Hasil pencarian" : folder.name}</h2></div>
            <div className="tabs" role="tablist">
              <button role="tab" aria-selected={tab === "all"} className={`tab ${tab === "all" ? "active" : ""}`} onClick={() => setTab("all")}>Semua</button>
              <button role="tab" aria-selected={tab === "unread"} className={`tab ${tab === "unread" ? "active" : ""}`} onClick={() => setTab("unread")}>Belum dibaca</button>
            </div>
          </div>
          <div className="list-scroll">
            {visible.length === 0 && <div className="empty">{query ? "Tidak ada email yang cocok." : "Folder ini kosong."}</div>}
            {visible.map((m) => {
              const g = groupLabel(m.date);
              const header = g !== lastGroup ? <div className="group">{g}</div> : null;
              lastGroup = g;
              return (
                <div key={m.id}>
                  {header}
                  <button className={`row ${m.unread ? "unread" : ""} ${m.id === selectedId ? "selected" : ""}`} onClick={() => open(m)}>
                    <Avatar name={m.from.name} />
                    <div className="row-main">
                      <div className="row-top"><span className="row-from">{m.from.name}</span><span className="row-time">{shortTime(m.date)}</span></div>
                      <div className="row-subject">
                        <span>{m.subject}</span>
                        {m.attachments.length > 0 && <IconPaperclip size={14} />}
                        {m.flagged && <IconFlag size={14} className="flag" />}
                      </div>
                      <div className="row-preview">{m.preview}</div>
                    </div>
                  </button>
                </div>
              );
            })}
          </div>
        </section>

        <section className="reader" aria-label="Panel baca">
          {mode.kind === "compose" ? (
            <Compose key={mode.subject + mode.to} mode={mode} onClose={() => setMode({ kind: "read" })} />
          ) : selected ? (
            <>
              <div className="toolbar">
                <button className="tool" onClick={() => reply(false)}><IconArrowBackUp size={17} /> Balas</button>
                <button className="tool" onClick={() => reply(true)}><IconArrowBackUpDouble size={17} /> Balas semua</button>
                <button className="tool" onClick={forward}><IconArrowForwardUp size={17} /> Teruskan</button>
                <button className="tool" onClick={() => moveTo("archive")}><IconArchive size={17} /> Arsip</button>
                <button className="tool danger" onClick={() => moveTo("trash")}><IconTrash size={17} /> Hapus</button>
              </div>
              <div className="reader-scroll">
                <h1 className="subject">{selected.subject}</h1>
                <div className="sender">
                  <Avatar name={selected.from.name} size={40} />
                  <div className="sender-main">
                    <div className="sender-name">{selected.from.name} <span className="sender-email">&lt;{selected.from.email}&gt;</span></div>
                    <div className="meta">Kepada: {selected.to}</div>
                  </div>
                  <div className="meta">{longTime(selected.date)}</div>
                </div>
                {selected.attachments.length > 0 && (
                  <div className="attachments">
                    {selected.attachments.map((a) => (
                      <button key={a.name} className="attachment"><IconFile size={22} /><span>{a.name}<small>{a.size}</small></span><IconDownload size={16} style={{ marginLeft: "auto" }} /></button>
                    ))}
                  </div>
                )}
                <MailFrame html={selected.html} allowRemote={false} />
                <div className="reply-row">
                  <button className="btn" onClick={() => reply(false)}><IconArrowBackUp size={16} /> Balas</button>
                  <button className="btn" onClick={forward}><IconArrowForwardUp size={16} /> Teruskan</button>
                </div>
              </div>
            </>
          ) : (
            <div className="placeholder"><div><IconMail size={48} stroke={1.2} /><p>Pilih email untuk dibaca</p></div></div>
          )}
        </section>
      </div>
    </div>
  );
}

function Compose({ mode, onClose }: { mode: Extract<Mode, { kind: "compose" }>; onClose: () => void }) {
  const [to, setTo] = useState(mode.to);
  const [subject, setSubject] = useState(mode.subject);
  const quote = mode.quote
    ? `\n\n\n----- Pada ${longTime(mode.quote.date)}, ${mode.quote.from.name} menulis -----\n${mode.quote.preview}`
    : "";
  const [body, setBody] = useState(quote);
  return (
    <div className="compose">
      <div className="toolbar">
        <button className="tool" onClick={onClose}><IconX size={17} /> Buang</button>
      </div>
      <div className="compose-field"><label htmlFor="to">Kepada</label><input id="to" value={to} onChange={(e) => setTo(e.target.value)} autoFocus={!to} /></div>
      <div className="compose-field"><label htmlFor="subj">Subjek</label><input id="subj" value={subject} onChange={(e) => setSubject(e.target.value)} /></div>
      <textarea aria-label="Isi email" value={body} onChange={(e) => setBody(e.target.value)} autoFocus={!!to} placeholder="Tulis pesan" />
      <div className="compose-actions">
        <button className="btn-primary" onClick={onClose}><IconSend size={16} /> Kirim</button>
        <button className="btn"><IconPaperclip size={16} /> Lampirkan</button>
      </div>
    </div>
  );
}
