/** Pemetaan tombol pintas menjadi aksi. Dipisah supaya mudah diuji. */

export type ShortcutAction =
  | { kind: "open"; delta: 1 | -1 }
  | { kind: "toggle" }
  | { kind: "trash" }
  | { kind: "archive" }
  | { kind: "reply"; all: boolean }
  | { kind: "forward" }
  | { kind: "star" }
  | { kind: "unread" }
  | { kind: "snooze" }
  | { kind: "inbox" }
  | { kind: "shortcuts" }
  | { kind: "none" };

/** `pendingG` berarti tombol `g` baru saja ditekan (jendela 1 detik). */
export function shortcutAction(key: string, pendingG: boolean): ShortcutAction {
  if (pendingG) {
    return key === "i" ? { kind: "inbox" } : { kind: "none" };
  }
  switch (key) {
    case "j":
    case "ArrowDown":
      return { kind: "open", delta: 1 };
    case "k":
    case "ArrowUp":
      return { kind: "open", delta: -1 };
    case "x":
      return { kind: "toggle" };
    case "#":
    case "Delete":
      return { kind: "trash" };
    case "e":
      return { kind: "archive" };
    case "r":
      return { kind: "reply", all: false };
    case "a":
      return { kind: "reply", all: true };
    case "f":
      return { kind: "forward" };
    case "s":
      return { kind: "star" };
    case "u":
      return { kind: "unread" };
    case "z":
      return { kind: "snooze" };
    case "?":
      return { kind: "shortcuts" };
    default:
      return { kind: "none" };
  }
}
