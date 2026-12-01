export function MailFrame({ html, allowRemote }: { html: string; allowRemote: boolean }) {
  const img = allowRemote ? "data: https:" : "data:";
  const doc = `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src ${img}"><style>body{font:14px/1.6 system-ui,sans-serif;color:#16181d;margin:8px 2px;overflow-wrap:anywhere}img{max-width:100%;height:auto}</style>${html}`;
  return <iframe title="Isi email" className="mail-body" sandbox="" srcDoc={doc} />;
}
