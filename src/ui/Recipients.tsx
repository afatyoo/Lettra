import { useRef, useState } from "react";
import { IconX } from "@tabler/icons-react";
import { t } from "../i18n";

/** Daftar alamat dipisah koma atau titik koma, sama dengan `parse_addresses` di Rust. Koma di dalam kutip milik nama. */
export function splitAddresses(list: string): string[] {
  return (list.match(/(?:"[^"]*"|[^,;\n"]|")+/g) ?? [])
    .map((part) => part.replace(/"([^"]*)"/g, (_, name: string) => name.replace(/[,;<>]/g, " ")).replace(/\s+/g, " ").trim())
    .filter(Boolean);
}

/** Nama dan alamat dari satu penerima: `Budi <budi@contoh.test>`. */
export function parseAddress(part: string): { name: string; email: string } {
  const m = /^(.*)<([^<>]*)>?$/.exec(part);
  return m ? { name: m[1].trim(), email: m[2].trim() } : { name: "", email: part.trim() };
}

export function validAddress(part: string): boolean {
  const { email } = parseAddress(part);
  return /^[^\s@<>,;"]+@[^\s@<>,;"]+$/.test(email) && !/@[.-]|\.\.|\.$|@.*[.-]$/.test(email);
}

/** Penerima yang alamatnya belum benar dari beberapa kolom sekaligus. */
export const wrongAddresses = (...lists: string[]) => lists.flatMap(splitAddresses).filter((a) => !validAddress(a));

const same = (a: string, b: string) => parseAddress(a).email.toLowerCase() === parseAddress(b).email.toLowerCase();

/** Kolom penerima: tiap alamat jadi kotak sendiri. `value` tetap teks dipisah koma, termasuk yang sedang diketik. */
export function Recipients({ id, label, value, onChange, addresses, autoFocus, extra, locked = [] }: {
  id: string; label: string; value: string;
  /** `typing`: alamat yang masih diketik, belum jadi kotak. */
  onChange: (v: string, typing: string) => void; addresses: string[]; autoFocus?: boolean; extra?: React.ReactNode;
  /** Alamat yang belum punya kunci saat email dienkripsi. */
  locked?: string[];
}) {
  const [chips, setChips] = useState(() => splitAddresses(value));
  const [text, setText] = useState("");
  const [focus, setFocus] = useState(false);
  /** Kotak yang akan dihapus bila Backspace ditekan sekali lagi. */
  const [marked, setMarked] = useState(false);
  /** Saran yang disorot. null: belum dipilih dengan panah. */
  const [active, setActive] = useState<number | null>(null);
  const [hidden, setHidden] = useState(false);
  const input = useRef<HTMLInputElement>(null);

  const last = text.trim().toLowerCase();
  const hits = focus && !hidden && last ? addresses.filter((a) => a.toLowerCase().includes(last) && a.toLowerCase() !== last && !chips.some((c) => same(c, a))).slice(0, 5) : [];
  const at = active ?? (validAddress(text) ? -1 : 0);

  function update(next: string[], typed: string) {
    setChips(next);
    setText(typed);
    setMarked(false);
    setActive(null);
    setHidden(false);
    onChange([...next, typed.trim()].filter(Boolean).join(", "), typed.trim());
  }
  /** Jadikan kotak; alamat yang sudah ada tidak diulang. */
  function add(parts: string[], rest = "", base = chips) {
    const next = [...base];
    for (const p of parts) if (!next.some((c) => same(c, p))) next.push(p);
    update(next, rest);
  }
  const commit = () => { if (text.trim()) add(splitAddresses(text)); };

  function type(v: string) {
    // Koma, titik koma, atau baris baru menutup satu alamat. Kutip yang belum ditutup berarti namanya belum selesai.
    if (/[,;\n]/.test(v) && (v.match(/"/g) ?? []).length % 2 === 0) {
      const parts = splitAddresses(v);
      const open = /[,;\n]\s*$/.test(v) ? "" : parts.pop() ?? "";
      add(parts, open);
    } else if (/\s$/.test(v) && !v.includes("<") && validAddress(v)) add([v.trim()]);
    else update(chips, v);
  }

  function key(e: React.KeyboardEvent<HTMLInputElement>) {
    if (e.nativeEvent.isComposing) return;
    if (hits.length && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
      e.preventDefault();
      setActive(Math.min(hits.length - 1, Math.max(0, at + (e.key === "ArrowDown" ? 1 : -1))));
    } else if (hits.length && e.key === "Escape") {
      e.preventDefault();
      setHidden(true);
    } else if ((e.key === "Enter" && !e.metaKey && !e.ctrlKey) || (e.key === "Tab" && !e.shiftKey)) {
      if (!text.trim()) return;
      e.preventDefault();
      if (hits[at]) add([hits[at]]);
      else commit();
    } else if (e.key === "Backspace" && !text && chips.length) {
      e.preventDefault();
      if (marked) update(chips.slice(0, -1), "");
      else setMarked(true);
    } else if (marked && !["Shift", "Meta", "Control", "Alt"].includes(e.key)) setMarked(false);
  }

  /** Kembalikan kotak jadi teks supaya salah ketik bisa dibetulkan. */
  function edit(i: number) {
    const parts = text.trim() ? splitAddresses(text) : [];
    const rest = chips.filter((_, j) => j !== i);
    const target = chips[i];
    add(parts, target, rest);
    input.current?.focus();
  }

  return (
    <div className="field recipients" onMouseDown={(e) => { if (!(e.target as HTMLElement).closest("button, input, label")) { e.preventDefault(); input.current?.focus(); } }}>
      <label htmlFor={id}>{label}</label>
      <div className="rcpt-list">
        {chips.map((c, i) => {
          const { name, email } = parseAddress(c);
          const ok = validAddress(c);
          const noKey = ok && locked.some((l) => same(l, c));
          const hint = !ok ? t("Alamat ini belum benar. Klik untuk membetulkan.") : noKey ? t("{email}: belum ada kuncinya", { email }) : email;
          return (
            <span key={`${c}-${i}`} className={`rcpt ${ok ? "" : "bad"} ${noKey ? "nokey" : ""} ${marked && i === chips.length - 1 ? "marked" : ""}`}>
              <button type="button" className="rcpt-name" title={hint} aria-label={ok ? undefined : `${c}: ${hint}`} onClick={() => edit(i)}>{name || email || c}</button>
              <button type="button" className="rcpt-x" aria-label={t("Hapus {name}", { name: email || c })} onClick={() => { update(chips.filter((_, j) => j !== i), text); input.current?.focus(); }}><IconX size={12} /></button>
            </span>
          );
        })}
        <input ref={input} id={id} value={text} autoFocus={autoFocus} autoComplete="off" autoCapitalize="off" spellCheck={false}
          role="combobox" aria-expanded={hits.length > 0} aria-autocomplete="list" aria-controls={`${id}-hits`} aria-activedescendant={hits[at] ? `${id}-hit-${at}` : undefined}
          onChange={(e) => type(e.target.value)} onKeyDown={key}
          onPaste={(e) => {
            const pasted = e.clipboardData.getData("text/plain");
            if (!/[,;\n]|@.*@/.test(pasted.trim())) return;
            e.preventDefault();
            add([...splitAddresses(text), ...splitAddresses(pasted)]);
          }}
          onFocus={() => setFocus(true)} onBlur={() => { setFocus(false); setMarked(false); commit(); }} />
      </div>
      {extra}
      {hits.length > 0 && (
        <div className="suggest" role="listbox" id={`${id}-hits`}>
          {hits.map((a, i) => (
            <button key={a} type="button" role="option" id={`${id}-hit-${i}`} aria-selected={i === at} className={i === at ? "on" : ""} tabIndex={-1}
              onMouseDown={(e) => { e.preventDefault(); add([a]); }}>{a}</button>
          ))}
        </div>
      )}
    </div>
  );
}
