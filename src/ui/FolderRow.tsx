import { useState } from "react";
import { IconFolder, IconMoreHoriz } from "@tabler/icons-react";
import type { Folder } from "../data/backend";

/**
 * Satu baris folder di sidebar. Folder sistem (punya `role`) tidak bisa diubah
 * atau dihapus, jadi tombol menunya tidak ditampilkan.
 */
export function FolderRow({ folder, active, onOpen, onRename, onDelete }: {
  folder: Folder;
  active: boolean;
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
      setError("Nama folder harus diisi");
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
          aria-label="Nama folder"
          value={draft}
          disabled={busy}
          onChange={(e) => { setDraft(e.target.value); setError(""); }}
          onKeyDown={(e) => {
            if (e.key === "Enter") void simpanNama();
            if (e.key === "Escape") { setMode("idle"); setDraft(folder.name); setError(""); }
          }}
        />
        <div className="folder-edit-actions">
          <button className="link" disabled={busy} onClick={() => void simpanNama()}>Simpan</button>
          <button className="link" onClick={() => { setMode("idle"); setDraft(folder.name); setError(""); }}>Batal</button>
        </div>
        {error && <p className="error" role="alert">{error}</p>}
      </div>
    );
  }

  return (
    <div className="folder-row">
      <button className={`nav-item ${active ? "active" : ""}`} title={folder.name} onClick={onOpen}>
        <IconFolder size={17} /> <span>{folder.name}</span>
        {folder.unread > 0 && <span className="count">{folder.unread}</span>}
      </button>
      {bisaUbah && (
        <button className="folder-more icon-btn" aria-label={`Menu ${folder.name}`}
          onClick={() => setMode(mode === "menu" ? "idle" : "menu")}>
          <IconMoreHoriz size={15} />
        </button>
      )}
      {bisaUbah && mode === "menu" && (
        <div className="folder-menu">
          <button className="link" onClick={() => { setDraft(folder.name); setMode("rename"); setError(""); }}>Ubah nama</button>
          <button className="link" onClick={() => { setMode("confirm"); setError(""); }}>Hapus</button>
        </div>
      )}
      {bisaUbah && mode === "confirm" && (
        <div className="folder-menu">
          <span className="note">Hapus?</span>
          <button className="link danger" disabled={busy} onClick={() => void hapus()}>Ya</button>
          <button className="link" onClick={() => setMode("idle")}>Batal</button>
          {error && <p className="error" role="alert">{error}</p>}
        </div>
      )}
      {error && mode === "idle" && <p className="error" role="alert">{error}</p>}
    </div>
  );
}
