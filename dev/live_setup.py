"""Siapkan Stalwart kosong untuk dev/live-tests.sh lewat API, tanpa wizard.

live_setup.py URL bootstrap   domain lettra.test (setelah ini server harus di-restart)
live_setup.py URL account     akun uji dan EWS
"""
import base64, json, os, sys, time, urllib.error, urllib.request

url, step = sys.argv[1:3]


def request(path, user, password, body=None):
    auth = base64.b64encode(f"{user}:{password}".encode()).decode()
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(url + path, data, {"Authorization": "Basic " + auth, "Content-Type": "application/json"})
    with urllib.request.urlopen(r, timeout=10) as f:
        return json.loads(f.read(), strict=False)


def wait(what, ready):
    last = None
    for _ in range(60):
        try:
            if ready():
                return
        except (OSError, urllib.error.URLError, ValueError) as e:
            last = e
        time.sleep(1)
    sys.exit(f"{what} tidak siap: {last}")


def call(method, args):
    body = {"using": ["urn:ietf:params:jmap:core", "urn:stalwart:jmap"], "methodCalls": [[method, args, "0"]]}
    name, r, _ = request("/jmap/", "admin", os.environ["ADMIN_PASS"], body)["methodResponses"][0]
    if name != method or r.get("notCreated") or r.get("notUpdated"):
        sys.exit(f"{method} ditolak: {json.dumps(r)[:500]}")
    return r


wait("Stalwart", lambda: request("/jmap/session", "admin", os.environ["ADMIN_PASS"]))
if step == "bootstrap":
    # Sertifikat dan DKIM tidak dibutuhkan: server ini tidak pernah terhubung ke internet sebagai mail server.
    call("x:Bootstrap/set", {"update": {"singleton": {
        "defaultHostname": "mail.lettra.test", "defaultDomain": "lettra.test",
        "requestTlsCertificate": False, "generateDkimKeys": False}}})
else:
    user, guest, password = (os.environ[k] for k in ("LETTRA_LIVE_USER", "LETTRA_LIVE_GUEST", "LETTRA_LIVE_PASS"))
    domain = user.split("@")[1]
    ids = [d["id"] for d in call("x:Domain/get", {"ids": None})["list"] if d["name"] == domain]
    if not ids:
        sys.exit(f"Domain {domain} belum ada: bootstrap gagal")
    # Akun kedua menjadi peserta rapat, untuk memeriksa undangan yang benar-benar sampai.
    for email in (user, guest):
        call("x:Account/set", {"create": {"u": {
            "@type": "User", "name": email.split("@")[0], "domainId": ids[0], "roles": {"@type": "User"}, "quotas": {"maxDiskQuota": 50 * 1024 * 1024},
            "credentials": {"0": {"@type": "Password", "secret": password}}}}})
    # EWS mati secara bawaan dan baru dilayani setelah pengaturan dimuat ulang.
    call("x:Exchange/set", {"update": {"singleton": {"enable": True}}})
    # Semua tes memakai satu akun, jadi batas bawaan 1000 permintaan per menit cepat habis.
    call("x:Http/set", {"update": {"singleton": {"rateLimitAuthenticated": {"count": 100000, "period": 60000}}}})
    call("x:Imap/set", {"update": {"singleton": {"rateLimit": {"count": 100000, "period": 60000}}}})
    # Batas bawaan 25 kiriman per jam per penerima habis di tengah rangkaian tes.
    limits = [t["id"] for t in call("x:MtaInboundThrottle/get", {"ids": None})["list"]]
    call("x:MtaInboundThrottle/set", {"update": {i: {"enable": False} for i in limits}})
    call("x:Action/set", {"create": {"r": {"@type": "ReloadSettings"}}})
    for email in (user, guest):
        wait(email, lambda: request("/jmap/session", email, password))
