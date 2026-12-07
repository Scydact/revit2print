// Shapes shared by the page, the worker and the 3D view.

/// An STL to load: a picked file, or a URL (automated tests: ?url=/ref.stl).
/// In the desktop app, a path on this computer.
export type Src = { file?: File; url?: string; path?: string };

/// A mesh as flat arrays: xyz per vertex, three vertex indices per triangle.
export type RawMesh = { pos: Float32Array; idx: Uint32Array };

/// What `prepare` tells about a loaded model before any run (metres).
export type ModelInfo = {
  unit: string;
  why: string;
  from_scale: number;
  factor: number;
  min_m: [number, number, number];
  size_m: [number, number, number];
  elements: number;
  stairs: number;
  triangles: number;
};

/// The report.json of a run (only the fields the page reads).
export type Report = {
  input: string;
  scale: string;
  from_scale?: number;
  printer?: string;
  bed_mm?: number[];
  bed_origin_mm?: number[];
  units?: { unit: string; reason: string };
  model_size_mm?: number[];
  /// a scale-only run: scaled.stl, no clean or cut figures
  scale_only?: boolean;
  fits_bed?: boolean;
  triangles?: number;
  rotated_90?: boolean;
  plan_rotation?: { source: string; deg?: number; detected_deg?: number; method?: string; confidence?: number };
  clean: { elements_out: number; elements_in: number; stairs_kept: number; thin_dropped: number };
  cleaned_triangles?: number;
  merge_flat?: { triangles_in: number; triangles: number; faces: number; left: number };
  merge_flat_cleaned?: { triangles_in: number; triangles: number; faces: number; left: number };
  merge_flat_early?: { triangles_in?: number; triangles: number; faces?: number; left?: number; reused?: boolean };
  simplify?: { cell_mm: number; triangles_in?: number; triangles: number; elements_left_out?: number; reused?: boolean };
  pieces?: number;
  plates?: number;
  parts?: { name: string; cell: number[]; size: number[]; min: number[]; plate: number; plate_tris?: number[] }[];
  packing?: { used: string; by_boxes: number };
  plate_optimisation?: { pieces_turned: number; support_cm2_upright: number; support_cm2_printed: number; plates_all_upright: number; plates: number };
  cuts_mm?: Record<"x" | "y" | "z", number[]>;
  floors?: { slabs_mm: unknown[]; floor_cuts_mm: number[]; cut_at: string };
  whole_levels?: { turn_deg: number }[];
  pieces_by_scale?: Record<string, number>;
  warnings?: { code: string; message: string }[];
  edge_warning?: { plates: number[]; min_edge_mm: number; message: string; edge_mm?: number[] };
};

/// A finished (or staged) run as the worker posts it.
export type RunResult = {
  report: Report;
  total: number;
  filesTime?: number;
  mode: string;
  memMB: number;
  model?: RawMesh;
  /// the whole model as simplified to print resolution (metres, before cleaning)
  simplified?: RawMesh;
  meshes?: Record<string, Uint8Array>;
  files?: [string, number][];
  /// every output file by path (a full run)
  fileData?: Record<string, Uint8Array>;
  "preview.png"?: Uint8Array;
  "assembly.png"?: Uint8Array;
  "exploded.png"?: Uint8Array;
};
