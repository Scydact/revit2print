// An empty tab: one line per step that fills it, each led by the real button for that step
// (the same as the run bar's, and greyed out until a file is loaded or while something runs).
import type { ComponentChildren } from "preact";
import { busy, check, run, src } from "../engine";

export type Step = "pick" | "clean" | "split";

const BUTTON: Record<Step, [string, string]> = {
  pick: ["Choose an STL or 3MF", "sec"],
  clean: ["Clean", "sec"],
  split: ["Clean and split", "pri"],
};

export function StepButton(p: { step: Step }) {
  const [label, cls] = BUTTON[p.step];
  const off = p.step !== "pick" && (busy.value || !src.value);
  const go = () => (p.step === "pick" ? document.getElementById("file")?.click() : p.step === "clean" ? check() : run());
  return <button type="button" class={`${cls} inline`} disabled={off || (p.step === "pick" && busy.value)} onClick={go}>{label}</button>;
}

export function Empty(p: { lines: [Step | null, ComponentChildren][] }) {
  // no model yet: the first step is to choose one
  const lines = !src.value && !p.lines.some(([s]) => s === "pick") ? [["pick", "loads a Revit STL (or a 3MF) first."] as [Step, string], ...p.lines] : p.lines;
  return (
    <div class="emptysteps">
      {lines.map(([s, text]) => <p>{s && <StepButton step={s} />}<span>{text}</span></p>)}
    </div>
  );
}
