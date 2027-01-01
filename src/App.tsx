import { useEffect, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import "./styles.css";
import "./ui/motion.css";
import { demoBackend, liveBackend, type AccountInfo, type Backend } from "./data/backend";
import { nextAfterLogout } from "./ui/accountFlow";
import { Login } from "./ui/Login";
import { Mailbox } from "./ui/Mailbox";
import { setVault } from "./ui/draftStore";
import { Splash } from "./ui/Splash";
import { watchModals } from "./ui/modalFocus";
import { applyDensity, applyTheme } from "./ui/theme";
import { t, useLang } from "./i18n";
import { errorText } from "./locales/errors";

export default function App() {
  const lang = useLang();
  useEffect(() => {
    document.documentElement.lang = lang;
    if (isTauri()) invoke("set_lang", { lang }).catch(() => {});
  }, [lang]);
  useEffect(() => watchModals(), []);
  useEffect(() => {
    if (isTauri()) void setVault({ seal: (text) => invoke("draft_seal", { text }), open: (sealed) => invoke("draft_open", { sealed }) });
  }, []);
  // Di browser tidak ada server yang bisa dihubungi, jadi langsung buka data contoh (demo di landing page).
  const [backend, setBackend] = useState<Backend | null>(() => (isTauri() ? null : demoBackend()));
  const [checking, setChecking] = useState(isTauri());
  const [error, setError] = useState("");
  // Layar pembuka tampil minimal sampai animasinya selesai, supaya tidak berkedip.
  const [intro, setIntro] = useState(isTauri());
  useEffect(() => {
    if (!intro) return;
    const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    const timer = setTimeout(() => setIntro(false), reduce ? 300 : 1500);
    return () => clearTimeout(timer);
  }, [intro]);

  useEffect(() => {
    if (!isTauri()) return;
    invoke<AccountInfo | null>("restore")
      .then((a) => { if (a) { setError(a.problem ? errorText(a.problem) : ""); setBackend(liveBackend(a.email, a.server)); } })
      .catch((e) => setError(errorText(e)))
      .finally(() => setChecking(false));
  }, []);

  useEffect(() => {
    if (!backend) return;
    backend.settings()
      .then((s) => {
        applyTheme(s.theme ?? "system");
        applyDensity(s.density ?? "comfortable");
      })
      .catch(() => {});
  }, [backend]);

  if (checking || intro) return <Splash />;
  if (!backend) {
    return (
      <Login
        initialError={error}
        onMailAdded={(a) => { setError(""); setBackend(liveBackend(a.email, a.server)); }}
        onLogin={async (email, server) => {
          if (!isTauri()) {
            throw t("Login hanya bisa dari aplikasi Lettra.");
          }
          setError("");
          const a = await invoke<AccountInfo>("login", { email, server }).catch((e: unknown) => { throw errorText(e); });
          setBackend(liveBackend(a.email, a.server));
        }}
      />
    );
  }
  return (
    <Mailbox key={backend.account + backend.live} backend={backend} initialNotice={error}
      onAccount={(next) => { setError(""); setBackend(nextAfterLogout(next, backend.live)); }} />
  );
}
