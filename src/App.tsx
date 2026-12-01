import { useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import "./styles.css";
import { folders as sampleFolders, labels as sampleLabels, messages as sampleMessages, type Folder, type FolderRole } from "./data/sample";
import { Login } from "./ui/Login";
import { Mailbox } from "./ui/Mailbox";

type RemoteFolder = { id: string; name: string; role: string | null; unread: number };
type Session = { account: string; folders: Folder[] };

const ROLE_ORDER = ["inbox", "drafts", "sent", "archive", "junk", "trash"];

function toFolders(remote: RemoteFolder[]): Folder[] {
  // Email asli disambungkan di rencana 2. Sementara folder server ditampilkan dengan id peran.
  return remote
    .map((f) => ({ id: f.role && ROLE_ORDER.includes(f.role) ? f.role : f.id, name: f.name, role: (ROLE_ORDER.includes(f.role ?? "") ? f.role : null) as FolderRole, unread: f.unread }))
    .sort((a, b) => (ROLE_ORDER.indexOf(a.role ?? "") + 99) % 99 - (ROLE_ORDER.indexOf(b.role ?? "") + 99) % 99);
}

export default function App() {
  const [session, setSession] = useState<Session | null>(null);
  const [demo, setDemo] = useState(false);

  if (!session) {
    return (
      <Login
        onDemo={() => { setDemo(true); setSession({ account: "uji@lettra.test", folders: sampleFolders }); }}
        onLogin={async (email, server) => {
          if (!isTauri()) {
            throw "Login hanya bisa dari aplikasi Lettra. Jalankan pnpm tauri dev, atau pakai data contoh di browser.";
          }
          const remote = await invoke<RemoteFolder[]>("login", { email, server });
          setDemo(false);
          setSession({ account: email, folders: toFolders(remote) });
        }}
      />
    );
  }

  return (
    <Mailbox
      account={session.account}
      folders={session.folders.some((f) => f.id === "inbox") ? session.folders : sampleFolders}
      labels={demo ? sampleLabels : []}
      messages={demo ? sampleMessages : []}
      onLogout={() => setSession(null)}
    />
  );
}
