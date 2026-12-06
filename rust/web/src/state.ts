// The page's state around the engine: the loaded model, check and run results, the log and
// what the 3D view shows. Set by the engine (engine.ts), read by the components.
import { signal } from "@preact/signals";
import type { Src, ModelInfo, RawMesh, RunResult } from "./types";
import type { Opts } from "./settings";

export type Phase = "idle" | "loading" | "checking" | "running";

/// What the 3D view shows; set by the engine, read by the viewer (see View3D).
export type ViewData = { raw?: { mesh: RawMesh; info: ModelInfo; name: string }; simplified?: RawMesh; model?: { mesh: RawMesh; report: RunResult["report"] }; pieces?: RunResult };

export const src = signal<Src | null>(null);
export const phase = signal<Phase>("idle");
/// the print files are being written in the background (after a run's pieces are shown)
export const writing = signal(false);
export const info = signal<ModelInfo | null>(null);
export const checkResult = signal<{ r: RunResult; opts: Opts } | null>(null);
export const runResult = signal<{ r: RunResult; opts: Opts; root: string; images: string[]; imageNames?: string[]; done: boolean } | null>(null);
export const previewUrl = signal<string | null>(null);
export const logLines = signal<string[]>([]);
export const error = signal<string | null>(null);
export const workerMode = signal("");
export const view = signal<ViewData>({});

export const log = (s: string) => { logLines.value = [...logLines.value, s]; };
export const mb = (b: number) => b >= 1e6 ? `${(b / 1e6).toFixed(1)} MB` : `${Math.max(1, Math.round(b / 1e3))} kB`;
