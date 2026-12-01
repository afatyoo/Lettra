import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { MailFrame } from "./MailFrame";

type Folder = { id: string; name: string; role: string | null; unread: number };

const SAMPLE = `<p style="color:#0a5">Halo dari <b>email uji</b></p><script>document.body.innerHTML="BOCOR"</script><img src="https://picsum.photos/80" alt="gambar luar"><p><a href="https://example.com">tautan</a></p>`;

export default function App() {
  const [email, setEmail] = useState("uji@lettra.test");
  const [server, setServer] = useState("http://127.0.0.1:8080");
  const [folders, setFolders] = useState<Folder[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [html, setHtml] = useState("");
  const [remote, setRemote] = useState(false);

  async function login() {
    setBusy(true);
    setError("");
    try {
      setFolders(await invoke<Folder[]>("login", { email, server }));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function preview(allowRemote: boolean) {
    setRemote(allowRemote);
    setHtml(await invoke<string>("preview_html", { html: SAMPLE, allowRemote }));
  }

  return (
    <main style={{ padding: 24, fontFamily: "system-ui" }}>
      <h1>Lettra</h1>
      <input value={email} onChange={(e) => setEmail(e.target.value)} aria-label="Email" />
      <input value={server} onChange={(e) => setServer(e.target.value)} aria-label="Server" />
      <button onClick={login} disabled={busy}>{busy ? "Menunggu login di browser" : "Masuk"}</button>
      {error && <p role="alert">{error}</p>}
      <ul>{folders.map((f) => <li key={f.id}>{f.name} ({f.unread})</li>)}</ul>
      <button onClick={() => preview(false)}>Tampilkan email uji</button>
      <button onClick={() => preview(true)}>Izinkan gambar luar</button>
      {html && <MailFrame html={html} allowRemote={remote} />}
    </main>
  );
}
