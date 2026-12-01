#!/usr/bin/env python3
"""Isi akun uji di Stalwart LOKAL dengan email contoh. Baca dev/secrets.local."""
import base64, datetime, json, pathlib, urllib.request

HERE = pathlib.Path(__file__).parent
env = dict(line.split("=", 1) for line in (HERE / "secrets.local").read_text().split() if "=" in line)
SERVER = "http://127.0.0.1:8080"
AUTH = "Basic " + base64.b64encode(f"{env['TEST_USER']}:{env['TEST_PASSWORD']}".encode()).decode()


def req(path, data=None, ctype="application/json"):
    r = urllib.request.Request(SERVER + path, data=data, headers={"Authorization": AUTH, "Content-Type": ctype})
    with urllib.request.urlopen(r, timeout=30) as res:
        return json.load(res)


account = req("/jmap/session")["primaryAccounts"]["urn:ietf:params:jmap:mail"]


def call(method, args):
    body = {"using": ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:mail"],
            "methodCalls": [[method, {"accountId": account, **args}, "0"]]}
    return req("/jmap/", json.dumps(body).encode())["methodResponses"][0][1]


inbox = next(m["id"] for m in call("Mailbox/get", {})["list"] if m.get("role") == "inbox")
blob = req(f"/jmap/upload/{account}/", b"%PDF-1.4 contoh", "application/pdf")["blobId"]

SAMPLES = [
    ("Budi Santoso", "budi@contoh.test", "Penawaran proyek migrasi email",
     "<p>Pagi,</p><p>Berikut penawaran untuk proyek migrasi email. Detailnya ada di <a href=\"https://example.com/penawaran\">halaman ini</a>.</p><p>Salam,<br>Budi</p>", 0, True),
    ("Sari Wijaya", "sari@contoh.test", "Jadwal rapat mingguan",
     "<p>Rapat minggu ini bisa dipindah ke <b>Kamis jam 10</b>?</p><p>Sari</p>", 0, False),
    ("Tim IT", "it@contoh.test", "Maintenance server Sabtu malam",
     "<p>Layanan email berhenti sementara pukul 22.00 sampai 23.00.</p><ul><li>Email tetap tersimpan</li><li>Tersambung lagi otomatis</li></ul>", 1, False),
    ("Rina Kartika", "rina@contoh.test", "Laporan bulanan November",
     "<p>Mohon direview sebelum Jumat.</p><img src=\"https://picsum.photos/120\" alt=\"grafik\">", 2, False),
    ("Andi Pratama", "andi@contoh.test", "Akses VPN karyawan baru",
     "<p>Mohon dibuatkan akses VPN mulai Senin.</p>", 6, False),
]
now = datetime.datetime.now(datetime.timezone.utc)
create = {}
for i, (name, addr, subject, html, days, attach) in enumerate(SAMPLES):
    create[f"m{i}"] = {
        "mailboxIds": {inbox: True},
        "from": [{"name": name, "email": addr}],
        "to": [{"email": env["TEST_USER"]}],
        "subject": subject,
        "receivedAt": (now - datetime.timedelta(days=days, minutes=i * 7)).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "htmlBody": [{"partId": "h", "type": "text/html"}],
        "bodyValues": {"h": {"value": html}},
        **({"attachments": [{"blobId": blob, "type": "application/pdf", "name": "penawaran.pdf", "disposition": "attachment"}]} if attach else {}),
    }
r = call("Email/set", {"create": create})
print("dibuat:", len(r.get("created") or {}), "gagal:", r.get("notCreated"))
