import { afterEach, describe, expect, it } from "vitest";
import type { NoteFile } from "../data/pim";
import {
  checklistEnter, checklistItem, checklistToBullets, cleanPaste, decorateChecklists, editorToHtml, ensureLine, htmlToEditor, htmlToText, isEmptyHtml,
  previewLine, sanitizeNoteHtml, toggleChecklist, toggleItem, usedCids,
} from "./noteEditor";

const PNG = "iVBORw0KGgo=";
const image = (cid: string): NoteFile => ({ name: "a.png", mime: "image/png", size: 8, cid, data: PNG });

function editor(html: string): HTMLDivElement {
  const el = document.createElement("div");
  el.innerHTML = html;
  document.body.append(el);
  return el;
}
function at(node: Node, offset = 0, end?: [Node, number]): Range {
  const r = document.createRange();
  r.setStart(node, offset);
  if (end) r.setEnd(...end);
  else r.collapse(true);
  return r;
}
afterEach(() => document.body.replaceChildren());

describe("sanitasi", () => {
  it("membuang skrip, event, gaya, dan gambar jarak jauh", () => {
    const out = sanitizeNoteHtml(`<div style="color:red" onclick="x()" id="a" class="b">Halo<script>x()</script><img src="https://x.test/a.png" onerror="x()"><iframe src="https://x.test"></iframe></div><style>a{}</style><svg onload="x()"></svg>`);
    expect(out).toBe("<div>Halo</div>");
  });

  it("hanya menerima tautan http, https, mailto, dan tel", () => {
    expect(sanitizeNoteHtml(`<a href="https://a.test">a</a><a href="mailto:a@a.test">b</a>`)).toBe(`<a href="https://a.test">a</a><a href="mailto:a@a.test">b</a>`);
    for (const bad of ["javascript:alert(1)", "java&#10;script:alert(1)", "data:text/html,x", "file:///etc/passwd", "/a"]) {
      expect(sanitizeNoteHtml(`<a href="${bad}">a</a>`)).toBe("<a>a</a>");
    }
  });

  it("mempertahankan daftar centang dan merapikan tandanya", () => {
    expect(sanitizeNoteHtml(`<ul class="x checklist"><li data-checked="true">a</li><li>b</li><li data-checked="ya">c</li></ul><ul class="lain"><li data-checked="true">d</li></ul>`))
      .toBe(`<ul class="checklist"><li data-checked="true">a</li><li data-checked="false">b</li><li data-checked="false">c</li></ul><ul><li>d</li></ul>`);
  });

  it("gambar tampil lewat data URL, tapi tidak pernah ikut tersimpan", () => {
    const html = `<div>a<img data-cid="c1" alt="x"></div>`;
    const shown = htmlToEditor(html, new Map([["c1", image("c1")]]));
    expect(shown).toContain(`src="data:image/png;base64,${PNG}"`);
    expect(editorToHtml(editor(shown))).toBe(html);
    expect([...usedCids(html)]).toEqual(["c1"]);
  });

  it("gambar tanpa data tetap disimpan, jenis bukan gambar tidak ditampilkan", () => {
    const html = `<div><img data-cid="c1"></div>`;
    expect(htmlToEditor(html, new Map())).toBe(html);
    expect(htmlToEditor(html, new Map([["c1", { ...image("c1"), mime: "text/html" }]]))).toBe(html);
  });
});

describe("tempelan", () => {
  it("data URL menjadi berkas cid, gambar jarak jauh dibuang, gambar yang dikenal tetap", () => {
    const { html, files } = cleanPaste(`<p>a<img src="data:image/png;base64,${PNG}"><img src="https://x.test/p.gif"><img data-cid="lama" src="data:image/png;base64,${PNG}"><img data-cid="asing" src="cid:1"></p>`, new Set(["lama"]));
    expect(files).toHaveLength(1);
    expect(files[0]).toMatchObject({ mime: "image/png", data: PNG, size: 8 });
    expect([...usedCids(html)]).toEqual([files[0].cid, "lama"]);
    expect(html).not.toMatch(/src=|x\.test|asing/);
  });
});

describe("teks", () => {
  it("satu baris per blok", () => {
    expect(htmlToText("<h1>Judul</h1><div>satu <b>dua</b><br>tiga</div><ul><li>x</li><li>y</li></ul>")).toBe("Judul\nsatu dua\ntiga\nx\ny");
  });
  it("pratinjau melewati judul", () => {
    expect(previewLine("Judul\n\nsatu\ndua", "Judul")).toBe("satu dua");
    expect(previewLine("satu\ndua", "Lain")).toBe("satu dua");
  });
  it("catatan kosong", () => {
    expect(isEmptyHtml("<div><br></div><div>&nbsp;</div>")).toBe(true);
    expect(isEmptyHtml(`<div><img data-cid="a"></div>`)).toBe(false);
  });
});

describe("daftar centang", () => {
  it("toggle mengubah tanda dan aria", () => {
    const el = editor(`<ul class="checklist"><li>a</li></ul>`);
    decorateChecklists(el);
    const li = el.querySelector("li")!;
    expect(li.getAttribute("role")).toBe("checkbox");
    expect(toggleItem(li)).toBe(true);
    expect(li.getAttribute("aria-checked")).toBe("true");
    expect(editorToHtml(el)).toBe(`<ul class="checklist"><li data-checked="true">a</li></ul>`);
  });

  it("Enter memecah butir dan butir baru belum dicentang", () => {
    const el = editor(`<ul class="checklist"><li data-checked="true">satu dua</li></ul>`);
    expect(checklistEnter(el, at(el.querySelector("li")!.firstChild!, 4))).toBe(true);
    expect(el.innerHTML).toBe(`<ul class="checklist"><li data-checked="true">satu</li><li data-checked="false"> dua</li></ul>`);
    expect(checklistItem(el, window.getSelection()!.anchorNode)).toBe(el.querySelectorAll("li")[1]);
  });

  it("Enter di butir kosong mengakhiri daftar, sisanya tetap daftar centang", () => {
    const el = editor(`<ul class="checklist"><li data-checked="false">a</li><li data-checked="false"><br></li><li data-checked="true">b</li></ul>`);
    checklistEnter(el, at(el.querySelectorAll("li")[1]));
    expect(el.innerHTML).toBe(`<ul class="checklist"><li data-checked="false">a</li></ul><div><br></div><ul class="checklist"><li data-checked="true">b</li></ul>`);
    const only = editor(`<ul class="checklist"><li data-checked="false"><br></li></ul>`);
    checklistEnter(only, at(only.querySelector("li")!));
    expect(only.innerHTML).toBe("<div><br></div>");
  });

  it("Enter di luar daftar centang dibiarkan", () => {
    const el = editor(`<ul><li>a</li></ul><div>b</div>`);
    expect(checklistEnter(el, at(el.querySelector("li")!))).toBe(false);
    expect(checklistEnter(el, at(el.querySelector("div")!))).toBe(false);
  });

  it("tombol mengubah baris terpilih jadi daftar centang dan sebaliknya", () => {
    const el = editor("<div>judul</div><div>a</div><div>b</div>");
    const [, a, b] = el.children;
    toggleChecklist(el, at(a.firstChild!, 0, [b.firstChild!, 1]));
    expect(editorToHtml(el)).toBe(`<div>judul</div><ul class="checklist"><li data-checked="false">a</li><li data-checked="false">b</li></ul>`);
    toggleChecklist(el, at(el.querySelector("li")!.firstChild!));
    expect(editorToHtml(el)).toBe("<div>judul</div><div>a</div><div>b</div>");
  });

  it("daftar bernomor jadi daftar centang, lalu jadi titik", () => {
    const el = editor("<ol><li>a</li></ol>");
    toggleChecklist(el, at(el.querySelector("li")!.firstChild!));
    expect(editorToHtml(el)).toBe(`<ul class="checklist"><li data-checked="false">a</li></ul>`);
    checklistToBullets(el.querySelector("ul")!);
    expect(editorToHtml(el)).toBe("<ul><li>a</li></ul>");
  });

  it("baris kosong dan editor kosong bisa jadi daftar centang", () => {
    const el = editor("");
    ensureLine(el);
    toggleChecklist(el, at(el.firstChild!));
    expect(editorToHtml(el)).toBe(`<ul class="checklist"><li data-checked="false"><br></li></ul>`);
  });
});
