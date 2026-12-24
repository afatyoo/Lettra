// Tes ditulis dengan teks bahasa Indonesia, jadi bahasa awalnya dikunci di sini.
localStorage.setItem("lettra.lang", "id");
// Jendela tiruan selebar aplikasi biasa. Bawaan jsdom (1024) membuat sidebar menciut sendiri.
window.innerWidth = 1280;
import { afterEach } from "vitest";
import { cleanup } from "@testing-library/react";

afterEach(cleanup);
