// A (?) next to an option: hover, focus or tap shows its help. The tip is fixed to the
// window, so a scrolling panel neither clips it nor grows a scrollbar.
import { useRef, useState, useEffect } from "preact/hooks";
import type { ComponentChildren } from "preact";
import { OPTION_HELP } from "../options";
import { openGuide } from "./Guide";

function place(h: HTMLElement) {
  const t = h.querySelector<HTMLElement>(".tip");
  if (!t) return;
  // under the icon, shifted left to stay inside the window, above it when it would not fit
  const vw = document.documentElement.clientWidth, vh = document.documentElement.clientHeight;
  const r = h.getBoundingClientRect(), tw = Math.min(320, vw * 0.84);
  t.style.left = `${Math.max(8, Math.min(r.left - 10, vw - tw - 8))}px`;
  t.style.top = `${r.bottom + 5}px`;
  const th = t.offsetHeight;
  if (th && r.bottom + 5 + th > vh - 8) t.style.top = `${Math.max(8, r.top - 5 - th)}px`;
}

// one open tip at a time; a click elsewhere closes it, a scroll moves it with its icon
let closeOpen: (() => void) | null = null;
document.addEventListener("click", () => closeOpen?.());
document.addEventListener("scroll", () => document.querySelectorAll<HTMLElement>(".help:hover, .help:focus, .help.open").forEach(place), true);

/// One line per option for the tips (the full help, from the core, is in the Guide).
const SHORT: Record<string, string> = {
  scale: "The print scale: 100 means 1:100. A bigger number gives a smaller model and fewer pieces.",
  printer: "A real printer sets the usable bed and adds a slicer project with its settings; a generic bed only sets the size.",
  margin: "Space kept around each piece for the brim. 2.5 mm by default; 5 fits a normal brim but may split more.",
  units: "Units of the Revit export. Auto reads them from the storey height (or a 1:N in the file name).",
  from_scale: "For a model already at print size: its scale (auto reads it from the file name or storey height).",
  keep_interior: "Keeps only what is seen from outside (and stairs, columns). Off: everything is kept.",
  threshold: "How much open sky an element must see to stay. Raise it if interior walls survive.",
  min_feature: "Parts thinner than this at print scale are dropped. Use your nozzle width.",
  simplify: "Merges detail finer than the printer can show (a quarter of the min feature, or of a 0.4 mm nozzle when it is 0) before cleaning: big models need far less memory and time, the print is the same.",
  floors: "Cuts between storeys so each floor lifts off: one piece per N storeys.",
  floor_cut: "Where floor cuts go: under the beams (default), auto, under each slab, or on slab tops.",
  floor_shape: "A level cut per floor (default), or along the slabs: stepped slabs go up whole, columns are cut where they meet the floor.",
  slivers: "Bits hanging under a slab that end up loose under a cut: dropped by default.",
  ground_slab: "Adds a slab under the model when its bottom has no floor, so columns print as one piece, not many loose ones.",
  flatten: "For remeshed models with wavy slab undersides: snaps everything this close under a slab onto it.",
  plan_angle: "Turns the model in plan so cuts follow its walls. Auto by default.",
  no_rotate: "Keeps the model as it is instead of turning it 90 degrees when that needs fewer pieces.",
  optimise_plates: "Prints each piece in the pose that needs the fewest supports.",
  lay_down: "With Optimise plates: lets pieces print on their side or upside down.",
  plate_labels: "Prints each piece's name (P01...) one layer high on the plate.",
  merge_flat: "Walls, frames and slabs often come as a patchwork of small triangles: each piece's flat faces are filled again from their outline. Smaller files, a lighter slicer, the same shape.",
  merge_flat_early: "Also merges before cleaning, so every later step runs on fewer triangles. Cut planning weighs elements by their triangles, so cuts can land elsewhere. For testing.",
  piece_labels: "Each piece's name on the piece, to help assembly: raised on an inside floor or wall (hidden once assembled), engraved underneath, or raised outside as a fallback.",
  threemf: "Adds a 3MF per plate (any slicer) and, with a real printer, a project of every plate.",
  exploded: "Adds exploded.png: the pieces pulled apart, one colour each.",
  labels: "Writes the piece names on the exploded view.",
};

export function Help(p: { opt?: string; children?: ComponentChildren }) {
  const ref = useRef<HTMLSpanElement>(null);
  const [open, setOpen] = useState(false);
  useEffect(() => { if (open && ref.current) place(ref.current); }, [open]);
  // an option: its one-line summary here, the whole help in the Guide
  const short = p.opt ? SHORT[p.opt] ?? OPTION_HELP[p.opt] : null;
  const text = short != null
    ? <>{short}<a class="more" href="#" onClick={(e) => { e.preventDefault(); openGuide("options"); }}>More in the Guide</a></>
    : null;
  return (
    <span ref={ref} class={`help${open ? " open" : ""}`} tabIndex={0} role="button" aria-label="Help"
      onMouseEnter={() => ref.current && place(ref.current)} onFocus={() => ref.current && place(ref.current)}
      onClick={(e) => {
        // inside a label or the drop zone a click would toggle the option or open the file picker
        e.preventDefault(); e.stopPropagation();
        // a link in the tip (More in the Guide) has done its part: the tip closes
        if ((e.target as HTMLElement).closest("a")) { closeOpen?.(); setOpen(false); (document.activeElement as HTMLElement)?.blur(); return; }
        closeOpen?.();
        setOpen(!open);
        closeOpen = open ? null : () => { setOpen(false); closeOpen = null; };
      }}>
      ?<span class="tip" role="tooltip">{text ?? p.children}</span>
    </span>
  );
}
