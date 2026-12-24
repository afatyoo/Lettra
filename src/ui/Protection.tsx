import { useState } from "react";
import { IconAlertTriangle, IconKey, IconLock, IconRosetteDiscountCheck, IconShieldX } from "@tabler/icons-react";
import type { Backend, CryptMethod, Protection } from "../data/backend";
import { t } from "../i18n";

export const methodName = (m: CryptMethod) => (m === "pgp" ? "OpenPGP" : "S/MIME");
/** Sidik jari dalam kelompok empat huruf, supaya mudah dicocokkan lewat telepon. */
export const fingerprintLabel = (id: string) => id.replace(/(.{4})(?=.)/g, "$1 ");

/** Satu kalimat tentang tanda tangan. */
function signatureText(p: Protection): string {
  const signer = p.signer || t("pemilik yang tidak dikenal");
  switch (p.signature) {
    case "valid": return t("Ditandatangani oleh {signer}. Isinya tidak berubah.", { signer });
    case "unverified":
      return p.method === "pgp"
        ? t("Ditandatangani dengan kunci atas nama {signer}, yang belum Anda simpan. Cocokkan dulu sidik jarinya dengan pengirim.", { signer })
        : t("Ditandatangani dengan sertifikat atas nama {signer}, tetapi penerbitnya tidak dikenal komputer ini.", { signer });
    case "unknownKey": return t("Ditandatangani dengan kunci yang tidak ada di Lettra, jadi tidak bisa diperiksa.");
    case "mismatch": return t("Hati-hati: tanda tangannya milik {signer}, bukan milik alamat pengirim ini.", { signer });
    case "invalid": return t("Tanda tangannya tidak cocok. Isi email ini mungkin berubah di jalan.");
    default: return p.encrypted && p.opened ? t("Tidak ditandatangani, jadi pengirimnya tidak bisa dipastikan.") : "";
  }
}

/** Keadaan enkripsi dan tanda tangan email yang sedang dibaca. */
export function ProtectionNote({ backend, emailId, value, onSaved }: { backend: Backend; emailId: string; value: Protection; onSaved: () => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const { offer } = value;
  const closed = value.encrypted && !value.opened;
  const bad = value.signature === "invalid" || value.signature === "mismatch";
  const Icon = closed ? IconLock : bad ? (value.signature === "invalid" ? IconShieldX : IconAlertTriangle) : value.encrypted ? IconLock : value.signature === "valid" ? IconRosetteDiscountCheck : IconKey;
  const text = signatureText(value);

  async function save() {
    setBusy(true);
    setError("");
    try {
      await backend.cryptSaveSender!(emailId, offer!.id);
      onSaved();
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  }

  return (
    <div className={`protect ${bad || closed ? "bad" : value.signature === "valid" ? "ok" : ""}`} role={bad ? "alert" : "status"}>
      <Icon size={18} />
      <div>
        {closed && <p><b>{t("Email ini dienkripsi dan belum bisa dibuka.")}</b></p>}
        {value.encrypted && value.opened && <p><b>{t("Dienkripsi dengan {method}.", { method: methodName(value.method) })}</b></p>}
        {text && <p>{text}</p>}
        {value.problem && <p>{value.problem}</p>}
        {!closed && !text && !value.encrypted && offer && <p>{t("Pengirim menyertakan kunci OpenPGP miliknya.")}</p>}
        {offer && backend.cryptSaveSender && (
          <>
            <p>{t("Sidik jari: {id}", { id: fingerprintLabel(offer.id) })}</p>
            <button className="link" disabled={busy} onClick={() => void save()}>{t("Simpan kunci pengirim")}</button>
          </>
        )}
        {error && <p className="error" role="alert">{error}</p>}
      </div>
    </div>
  );
}
