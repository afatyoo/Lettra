import { useState } from "react";
import { IconFolder, IconDots } from "@tabler/icons-react";
import type { Folder } from "../data/backend";
import { t } from "../i18n";

/**
 * Satu baris folder di sidebar. Folder sistem (punya `role`) tidak bisa diubah
 * atau dihapus, jadi tombol menunya tidak ditampilkan.
 */
export function FolderRow({ folder, active, dropping, dropProps, onOpen, onRename, onDelete }: {
  folder: Folder;
  active: boolean;
  /** Email sedang diseret di atas baris ini. */
  dropping?: boolean;
  dropProps?: Pick<React.HTMLAttributes<HTMLElement>, "onDragOver" | "onDragLeave" | "onDrop">;
  onOpen: () => void;
  onRename: (name: string) => Promise<void>;
  onDelete: () => Promise<void>;
}) {
  const bisaUbah = !folder.role;
  const [mode, setMode] = useState<"idle" | "menu" | "rename" | "confirm">("idle");
  const [draft, setDraft] = useState(folder.name);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function simpanNama() {
    const nama = draft.trim();
    if (!nama) {
      setError(t("Nama folder harus diisi"));
      return;
    }
    setBusy(true);
    setError("");
    try {
      await onRename(nama);
      setMode("idle");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function hapus() {
    setBusy(true);
    setError("");
    try {
      await onDelete();
      setMode("idle");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  if (mode === "rename") {
    return (
      <div className="folder-edit">
        <input
          autoFocus
          aria-label={t("Nama folder")}
          value={draft}
          disabled={busy}
          onChange={(e) => { setDraft(e.target.value); setError(""); }}
          onKeyDown={(e) => {
            if (e.key === "Enter") void simpanNama();
            if (e.key === "Escape") { setMode("idle"); setDraft(folder.name); setError(""); }
          }}
        />
        <div className="folder-edit-actions">
          <button className="link" disabled={busy} onClick={() => void simpanNama()}>{t("Simpan")}</button>
          <button className="link" onClick={() => { setMode("idle"); setDraft(folder.name); setError(""); }}>{t("Batal")}</button>
        </div>
        {error && <p className="error" role="alert">{error}</p>}
      </div>
    );
  }

  return (
    <div className="folder-row">
      <button className={`nav-item ${active ? "active" : ""} ${dropping ? "drop" : ""}`} title={folder.path || folder.name} onClick={onOpen} {...dropProps}
        style={folder.depth ? { "--depth": Math.min(folder.depth, 4) } as React.CSSProperties : undefined}>
        <IconFolder size={17} />
        {/* Pengganti ikon saat sidebar diciutkan, supaya folder bisa dibedakan. */}
        <b className="folder-letter" aria-hidden="true">{[...folder.name.trim()].slice(0, 2).join("")}</b>
        <span>{folder.name}</span>
        {folder.unread > 0 && <span className="count unread">{folder.unread}</span>}
      </button>
      {bisaUbah && (
        <button className="folder-more icon-btn" aria-label={t("Menu {name}", { name: folder.name })}
          onClick={() => setMode(mode === "menu" ? "idle" : "menu")}>
          <IconDots size={15} />
        </button>
      )}
      {bisaUbah && mode === "menu" && (
        <div className="folder-menu">
          <button className="link" onClick={() => { setDraft(folder.name); setMode("rename"); setError(""); }}>{t("Ubah nama")}</button>
          <button className="link" onClick={() => { setMode("confirm"); setError(""); }}>{t("Hapus")}</button>
        </div>
      )}
      {bisaUbah && mode === "confirm" && (
        <div className="folder-menu">
          <span className="note">{t("Hapus folder {name}?", { name: folder.name })}</span>
          {folder.total > 0 && <span className="note">{t("Folder ini berisi {n} email. Hanya folder kosong yang bisa dihapus.", { n: folder.total })}</span>}
          <button className="link danger" disabled={busy} onClick={() => void hapus()}>{t("Ya")}</button>
          <button className="link" onClick={() => setMode("idle")}>{t("Batal")}</button>
          {error && <p className="error" role="alert">{error}</p>}
        </div>
      )}
      {error && mode === "idle" && <p className="error" role="alert">{error}</p>}
    </div>
  );
}
