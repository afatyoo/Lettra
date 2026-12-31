export type FolderRole = "inbox" | "sent" | "drafts" | "archive" | "junk" | "trash" | null;

export type Folder = { id: string; name: string; role: FolderRole; unread: number };

export type Attachment = { name: string; size: string };

export type Message = {
  id: string;
  folderId: string;
  from: { name: string; email: string };
  to: string;
  subject: string;
  preview: string;
  html: string;
  date: string; // ISO
  unread: boolean;
  flagged: boolean;
  attachments: Attachment[];
  labels?: string[];
};

export type Label = { id: string; name: string; color: string };

export const labels: Label[] = [
  { id: "proyek", name: "Proyek", color: "#1d1f23" },
  { id: "klien", name: "Klien", color: "#4f8fe6" },
  { id: "internal", name: "Internal", color: "#9b7be6" },
  { id: "keuangan", name: "Keuangan", color: "#e6a04f" },
];

export const folders: Folder[] = [
  { id: "inbox", name: "Kotak Masuk", role: "inbox", unread: 3 },
  { id: "drafts", name: "Draft", role: "drafts", unread: 0 },
  { id: "sent", name: "Terkirim", role: "sent", unread: 0 },
  { id: "archive", name: "Arsip", role: "archive", unread: 0 },
  { id: "junk", name: "Junk", role: "junk", unread: 1 },
  { id: "trash", name: "Sampah", role: "trash", unread: 0 },
  { id: "f-proyek", name: "Proyek", role: null, unread: 0 },
  { id: "f-klien", name: "Klien", role: null, unread: 0 },
];

const today = new Date();
const at = (daysAgo: number, h: number, m: number) => {
  const d = new Date(today);
  d.setDate(d.getDate() - daysAgo);
  d.setHours(h, m, 0, 0);
  return d.toISOString();
};

export const messages: Message[] = [
  {
    id: "m1",
    labels: ["proyek", "klien"],
    folderId: "inbox",
    from: { name: "Budi Santoso", email: "budi@contoh.test" },
    to: "Uji Lettra <uji@lettra.test>",
    subject: "Penawaran proyek migrasi email",
    preview: "Pagi, berikut penawaran untuk proyek migrasinya. Silakan dicek dulu.",
    html: "<p>Pagi,</p><p>Berikut penawaran untuk proyek migrasi email. Silakan dicek, kalau ada yang perlu disesuaikan kabari saja.</p><p>Salam,<br>Budi</p>",
    date: at(0, 9, 12),
    unread: true,
    flagged: true,
    attachments: [{ name: "penawaran.pdf", size: "240 KB" }],
  },
  {
    id: "m2",
    labels: ["internal"],
    folderId: "inbox",
    from: { name: "Sari Wijaya", email: "sari@contoh.test" },
    to: "Uji Lettra <uji@lettra.test>",
    subject: "Jadwal rapat mingguan",
    preview: "Rapat minggu ini bisa dipindah ke Kamis jam 10?",
    html: "<p>Halo,</p><p>Rapat minggu ini bisa dipindah ke <b>Kamis jam 10</b>? Ruangannya tetap sama.</p><p>Terima kasih,<br>Sari</p>",
    date: at(0, 8, 3),
    unread: true,
    flagged: false,
    attachments: [],
  },
  {
    id: "m3",
    folderId: "inbox",
    from: { name: "Tim IT", email: "it@contoh.test" },
    to: "semua@contoh.test",
    subject: "Maintenance server Sabtu malam",
    preview: "Layanan email akan dihentikan sementara pukul 22.00 sampai 23.00.",
    html: "<p>Rekan-rekan,</p><p>Layanan email akan dihentikan sementara pada Sabtu pukul 22.00 sampai 23.00 untuk pemeliharaan.</p><ul><li>Email yang masuk tetap tersimpan</li><li>Aplikasi akan tersambung lagi otomatis</li></ul><p>Tim IT</p>",
    date: at(1, 16, 40),
    unread: true,
    flagged: false,
    attachments: [],
  },
  {
    id: "m4",
    labels: ["keuangan"],
    folderId: "inbox",
    from: { name: "Rina Kartika", email: "rina@contoh.test" },
    to: "Uji Lettra <uji@lettra.test>",
    subject: "Laporan bulanan November",
    preview: "Terlampir laporan bulanan untuk direview sebelum Jumat.",
    html: "<p>Halo,</p><p>Terlampir laporan bulanan November untuk direview sebelum Jumat.</p><p>Rina</p>",
    date: at(1, 10, 15),
    unread: false,
    flagged: false,
    attachments: [
      { name: "laporan-november.xlsx", size: "88 KB" },
      { name: "grafik.png", size: "312 KB" },
    ],
  },
  {
    id: "m5",
    labels: ["internal"],
    folderId: "inbox",
    from: { name: "Andi Pratama", email: "andi@contoh.test" },
    to: "Uji Lettra <uji@lettra.test>",
    subject: "Akses VPN untuk karyawan baru",
    preview: "Mohon dibuatkan akses VPN untuk dua karyawan baru mulai Senin.",
    html: "<p>Mohon dibuatkan akses VPN untuk dua karyawan baru mulai Senin.</p><p>Sekalian saya undang ke rapat proyek Kamis, undangannya terlampir.</p><p>Andi</p>",
    date: at(5, 13, 20),
    unread: false,
    flagged: false,
    attachments: [{ name: "undangan.ics", size: "2 KB" }],
  },
  {
    id: "m6",
    folderId: "sent",
    from: { name: "Anda", email: "uji@lettra.test" },
    to: "Budi Santoso <budi@contoh.test>",
    subject: "Re: Penawaran proyek migrasi email",
    preview: "Terima kasih, saya cek dulu dan kabari besok.",
    html: "<p>Terima kasih, saya cek dulu dan kabari besok.</p>",
    date: at(0, 9, 40),
    unread: false,
    flagged: false,
    attachments: [],
  },
];

/** Isi akun contoh kedua. Id-nya sengaja sama dengan akun pertama, seperti yang terjadi di server sungguhan. */
export const workMessages: Message[] = [
  {
    id: "m1", folderId: "inbox", from: { name: "Dewi Lestari", email: "dewi@contoh.test" }, to: "kerja@contoh.test",
    subject: "Jadwal piket kantor", preview: "Jadwal piket minggu depan sudah siap, tolong dicek.",
    html: "<p>Jadwal piket minggu depan sudah siap, tolong dicek.</p>", date: at(0, 8, 30), unread: true, flagged: false, attachments: [],
  },
  {
    id: "m2", folderId: "inbox", from: { name: "Bagian Umum", email: "umum@contoh.test" }, to: "kerja@contoh.test",
    subject: "Kunci ruang rapat", preview: "Kunci ruang rapat sekarang dititipkan di resepsionis.",
    html: "<p>Kunci ruang rapat sekarang dititipkan di resepsionis.</p>", date: at(1, 14, 5), unread: false, flagged: false, attachments: [],
  },
];
