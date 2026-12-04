// Light, dark or the system's choice: kept in this browser (not part of the exported
// settings), applied as data-theme on <html>; `isDark` and the "r2p-theme" event tell the
// 3D view, which draws its own background.
import { signal, effect } from "@preact/signals";

export type Theme = "system" | "light" | "dark";
const KEY = "revit2print-theme";
const saved = (() => { try { return localStorage.getItem(KEY) as Theme | null; } catch (_) { return null; } })();
export const theme = signal<Theme>(saved === "light" || saved === "dark" ? saved : "system");

const mq = matchMedia("(prefers-color-scheme: dark)");
export const isDark = () => theme.value === "dark" || (theme.value === "system" && mq.matches);

effect(() => {
  const t = theme.value;
  if (t === "system") delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = t;
  try { localStorage.setItem(KEY, t); } catch (_) { /* private mode */ }
  dispatchEvent(new Event("r2p-theme"));
});
mq.addEventListener("change", () => dispatchEvent(new Event("r2p-theme")));
