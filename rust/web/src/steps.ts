// The steps of a load, check or run, and their progress (the bars and the step list).
import { signal, computed } from "@preact/signals";

export type StepKey = "read" | "weld" | "prepare" | "analyse" | "clean" | "plan" | "cut" | "plates" | "files";
export const STEP_NAMES: Record<StepKey, string> = { read: "Read", weld: "Weld", prepare: "Prepare", analyse: "Exterior", clean: "Clean", plan: "Plan cuts", cut: "Cut", plates: "Plates", files: "Files" };
export const UNITS: Partial<Record<StepKey, string>> = { analyse: "elements", plan: "layouts", cut: "elements", plates: "steps", files: "files" };
export const BY_ID: (StepKey | null)[] = [null, "analyse", "clean", "plan", "cut", "plates", "files"];
// log lines that end a step (the worker's log is the only signal in the single-thread build)
export const ENDS: [StepKey, RegExp][] = [
  ["analyse", /exterior: |exterior analysis reused|stairs kept/],
  ["clean", /kept \d+ elements/],
  ["plan", /^\[[ \d.]+s\] z: |dry run, report written|needs about/],
  ["cut", /cut check:/],
  ["plates", /\d+ pieces on \d+ plate/],
];
export type StepState = { key: StepKey; state: "" | "run" | "done" | "fail"; time?: string; detail?: string; frac?: number };
export const steps = signal<StepState[]>([]);
export const stepNote = signal("");
let stepT0 = 0;

export function stepsStart(keys: StepKey[]) {
  stepT0 = performance.now();
  steps.value = keys.map((key, i) => ({ key, state: i === 0 ? "run" : "" }));
  stepNote.value = "";
}
const elapsed = () => ((performance.now() - stepT0) / 1000).toFixed(1) + " s";
/// all steps up to `key` done, the next one running
export function stepsDoneThrough(key: StepKey) {
  const s = steps.value, i = s.findIndex((x) => x.key === key);
  if (i < 0) return;
  steps.value = s.map((x, j) => j <= i ? (x.state === "done" ? x : { ...x, state: "done", time: elapsed(), frac: 1 }) : j === i + 1 && x.state === "" ? { ...x, state: "run" } : x);
}
export function stepUpdate(key: StepKey, frac: number | undefined, detail: string) {
  const s = steps.value, i = s.findIndex((x) => x.key === key);
  if (i < 0) return;
  // reaching a later step completes the earlier ones
  if (i > 0 && s[i - 1].state !== "done") stepsDoneThrough(s[i - 1].key);
  steps.value = steps.value.map((x, j) => j === i ? { ...x, state: x.state === "done" ? "done" : "run", frac, detail } : x);
}
export function stepsEnd(err: string | null) {
  const t = elapsed();
  steps.value = steps.value.map((x) => x.state === "done" ? x : err ? { ...x, state: x.state === "run" ? "fail" : "" } : { ...x, state: "done", time: t, frac: 1 });
  stepNote.value = err === "cancelled" ? "stopped" : "";
}

/// overall progress of the work in hand, 0..1, and the running step's text, for the big bar
export const overall = computed(() => {
  const s = steps.value;
  if (!s.length) return { frac: 0, label: "" };
  let f = 0;
  for (const x of s) f += x.state === "done" ? 1 : x.state === "run" ? (x.frac ?? 0) : 0;
  const cur = s.find((x) => x.state === "run");
  return { frac: f / s.length, label: cur ? `${STEP_NAMES[cur.key]}${cur.detail ? `: ${cur.detail}` : ""}` : "" };
});
