import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { Pickers } from "./ui/Pickers";

// Berkas yang dijatuhkan di luar tempat melampirkan diabaikan. Tanpa ini webview membuka berkasnya dan aplikasi hilang dari layar.
for (const kind of ["dragover", "drop"] as const) {
  window.addEventListener(kind, (e) => {
    if (e.defaultPrevented || !e.dataTransfer?.types.includes("Files")) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "none";
  });
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
    <Pickers />
  </React.StrictMode>,
);
