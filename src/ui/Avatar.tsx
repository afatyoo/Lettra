import { avatarColor, initials } from "./format";

export function Avatar({ name, size = 32 }: { name: string; size?: number }) {
  return <span className="avatar" style={{ ...avatarColor(name), width: size, height: size }}>{initials(name)}</span>;
}
