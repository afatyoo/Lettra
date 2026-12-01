export function MailFrame({ html, allowRemote }: { html: string; allowRemote: boolean }) {
  const img = allowRemote ? "data: https:" : "data:";
  const doc = `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src ${img}">${html}`;
  return <iframe title="Isi email" sandbox="" srcDoc={doc} style={{ width: "100%", minHeight: 280, border: 0, background: "#fff", borderRadius: 4 }} />;
}
