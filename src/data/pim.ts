// Bentuk data Tugas dan Catatan. Harus sama dengan tasks.rs dan notes.rs.

export type TaskRule = { frequency: string; interval: number; count: number | null; until: string | null; byDay: string[]; nth: number | null };

export type Task = {
  uid: string; id: string;
  title: string; notes: string;
  /** "YYYY-MM-DD" atau waktu lokal "YYYY-MM-DDTHH:MM:SS". */
  due: string | null; start: string | null; timeZone: string | null;
  priority: "high" | "normal" | "low";
  status: "todo" | "doing" | "done";
  percent: number; completedAt: string | null;
  list: string; rule: TaskRule | null; alertMinutes: number | null;
  parent: string | null; order: number; emailId: string | null;
  created: string; updated: string; extra?: string[];
};
/** uid kosong berarti tugas baru. */
export type TaskInput = Partial<Task> & { title: string };

export type NoteFile = { name: string; mime: string; size: number; cid: string | null; data?: string | null };
export type Note = {
  uid: string; id: string; title: string; html: string; text: string;
  labels: string[]; pinned: boolean; created: string; updated: string;
  files: NoteFile[]; readOnly: boolean;
};
export type NoteInput = { uid?: string | null; html: string; labels: string[]; pinned: boolean; files: NoteFile[]; /** updated dari versi yang sedang disunting. */ base?: string | null };

export interface TasksApi {
  tasks(): Promise<Task[]>;
  saveTask(input: TaskInput): Promise<Task>;
  deleteTask(uid: string): Promise<void>;
  toggleTask(uid: string, done: boolean): Promise<void>;
  /** to kosong menghapus nama daftar dari semua tugasnya. */
  renameTaskList(from: string, to: string): Promise<void>;
}

export interface NotesApi {
  /** Tanpa isi lampiran (data kosong). */
  notes(): Promise<Note[]>;
  /** Lengkap dengan data gambar dan lampiran. */
  note(uid: string): Promise<Note>;
  saveNote(input: NoteInput): Promise<Note>;
  deleteNote(uid: string): Promise<void>;
  renameNoteLabel(from: string, to: string): Promise<void>;
}
