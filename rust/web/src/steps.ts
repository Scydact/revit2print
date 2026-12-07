// The steps of a load, check or run, and their progress (the bars and the step list).
import { signal, computed } from "@preact/signals";

export type StepKey = "read" | "weld" | "prepare" | "units" | "elements" | "stairs" | "view" | "simplify" | "early" | "analyse" | "clean" | "plan" | "export" | "cut" | "merge" | "plates" | "files";
export const STEP_NAMES: Record<StepKey, string> = {
  read: "Read", weld: "Weld", prepare: "Prepare", units: "Units", elements: "Elements", stairs: "Stairs", view: "3D view", simplify: "Simplify", early: "Merge flat faces (before cleaning)", analyse: "Exterior",
  clean: "Clean", plan: "Plan cuts", export: "cleaned.stl", cut: "Cut", merge: "Merge flat faces", plates: "Plates", files: "Files",
};
export const UNITS: Partial<Record<StepKey, string>> = { elements: "triangles", stairs: "elements", simplify: "elements", early: "elements", analyse: "elements", plan: "layouts", export: "elements", cut: "elements", merge: "pieces", plates: "steps", files: "files" };
/// the core's progress step ids (r2p_core::progress) -> steps
export const BY_ID: (StepKey | null)[] = [null, "analyse", "clean", "plan", "cut", "plates", "files", "simplify", "early", "merge", "export", "elements", "stairs"];
// log lines that end a step (the worker's log is the only signal in the single-thread build)
export const ENDS: [StepKey, RegExp][] = [
  ["units", /^units: /],
  ["elements", /^elements \d+/],
  ["stairs", /^stairs found: /],
  ["simplify", /print resolution: /],
  ["early", /flat faces merged before cleaning/],
  ["analyse", /exterior: |exterior analysis reused/],
  ["clean", /kept \d+ elements/],
  ["plan", /^\[[ \d.]+s\] z: |dry run, report written|needs about/],
  ["export", /cleaned\.stl: /],
  ["cut", /cut check:/],
  ["merge", /flat faces merged in the pieces/],
  ["plates", /\d+ pieces on \d+ plate/],
];

/// The steps a Clean (check) or a Clean and split (run) goes through with these options:
/// only those that will run.
export function stepKeys(o: { simplify?: boolean; merge_flat?: boolean; merge_flat_early?: boolean; keep_interior?: boolean }, kind: "check" | "run"): StepKey[] {
  const k: StepKey[] = [];
  if (o.simplify) k.push("simplify");
  if (o.merge_flat && o.merge_flat_early) k.push("early");
  if (!o.keep_interior) k.push("analyse");
  k.push("clean", "plan");
  if (kind === "check") k.push("export");
  else {
    k.push("cut");
    if (o.merge_flat) k.push("merge");
    k.push("plates", "files");
  }
  return k;
}
/// time: how long the step took (from when it started running to when it ended); t0: when it
/// started (ms)
export type StepState = { key: StepKey; state: "" | "run" | "done" | "fail"; time?: string; detail?: string; frac?: number; t0?: number };
export const steps = signal<StepState[]>([]);
export const stepNote = signal("");
let stepT0 = 0;

export function stepsStart(keys: StepKey[]) {
  stepT0 = performance.now();
  steps.value = keys.map((key, i) => ({ key, state: i === 0 ? "run" : "", t0: i === 0 ? stepT0 : undefined }));
  stepNote.value = "";
}
const secs = (t0?: number) => ((performance.now() - (t0 ?? stepT0)) / 1000).toFixed(1) + " s";
/// the step's own time: since it started running (a step that never ran: 0)
const took = (x: StepState) => x.t0 === undefined ? "0.0 s" : secs(x.t0);
/// all steps up to `key` done, the next one running
export function stepsDoneThrough(key: StepKey) {
  const s = steps.value, i = s.findIndex((x) => x.key === key);
  if (i < 0) return;
  const now = performance.now();
  steps.value = s.map((x, j) => j <= i ? (x.state === "done" ? x : { ...x, state: "done", time: took(x), frac: 1 }) : j === i + 1 && x.state === "" ? { ...x, state: "run", t0: now } : x);
}
export function stepUpdate(key: StepKey, frac: number | undefined, detail: string) {
  const s = steps.value, i = s.findIndex((x) => x.key === key);
  if (i < 0) return;
  // reaching a later step completes the earlier ones
  if (i > 0 && s[i - 1].state !== "done") stepsDoneThrough(s[i - 1].key);
  steps.value = steps.value.map((x, j) => j === i ? { ...x, state: x.state === "done" ? "done" : "run", frac, detail, t0: x.t0 ?? performance.now() } : x);
}
export function stepsEnd(err: string | null) {
  steps.value = steps.value.map((x) => x.state === "done" ? x : err ? { ...x, state: x.state === "run" ? "fail" : "", time: x.state === "run" ? took(x) : undefined } : { ...x, state: "done", time: took(x), frac: 1 });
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
