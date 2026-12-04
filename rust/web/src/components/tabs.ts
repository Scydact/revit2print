// A tab bar's current tab, remembered in this browser.
import { useState } from "preact/hooks";

export function useTab<T extends string>(bar: string, initial: T): [T, (t: T) => void] {
  const [t, set] = useState<T>(() => {
    try { return (localStorage.getItem("revit2print-tab-" + bar) as T) || initial; } catch (_) { return initial; }
  });
  return [t, (v: T) => { set(v); try { localStorage.setItem("revit2print-tab-" + bar, v); } catch (_) { /* private mode */ } }];
}
