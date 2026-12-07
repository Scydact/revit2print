// The settings panel: file, options in tabs (Print, Model, Split, Plates), and the run bar.
// Changing an option does not clean the model: the results are marked out of date until the
// next Clean or Clean and split. The original model in the 3D view follows the scale.
import { useRef, useEffect } from "preact/hooks";
import { useSignal, signal } from "@preact/signals";
import { form, setField, scaleTouched, printers, GENERIC, exportSettings, readSettingsFile, resetSettings, formDiff, DEFAULTS, type Form } from "../settings";
import { busy, writing, check, run, scaleOnly, cancel, sourceName, log } from "../engine";
import { Help } from "./Help";
import { theme } from "../theme";
import { openGuide } from "./Guide";
import { useTab } from "./tabs";

const Num = (p: { k: keyof Form; label: string; opt: string; step?: string; min?: string; max?: string; placeholder?: string; list?: string; wide?: boolean; disabled?: boolean; onInput?: () => void }) => (
  <label class={p.wide ? "wide" : ""}>
    <span class="lt">{p.label}<Help opt={p.opt} /></span>
    <input type="number" step={p.step ?? "any"} min={p.min} max={p.max} placeholder={p.placeholder} list={p.list} disabled={p.disabled}
      value={form.value[p.k] as string} onInput={(e) => { setField(p.k, e.currentTarget.value as never); p.onInput?.(); }} />
  </label>
);
const Sel = (p: { k: keyof Form; label: string; opt: string; options: [string, string][]; disabled?: boolean; wide?: boolean }) => (
  <label class={p.wide ? "wide" : ""}>
    <span class="lt">{p.label}<Help opt={p.opt} /></span>
    <select disabled={p.disabled} value={form.value[p.k] as string} onChange={(e) => setField(p.k, e.currentTarget.value as never)}>
      {p.options.map(([v, t]) => <option value={v}>{t}</option>)}
    </select>
  </label>
);
const Chk = (p: { k: keyof Form; label: string; opt: string; disabled?: boolean; wide?: boolean }) => (
  <div class={p.wide ? "wide" : ""}>
    <label class="chk"><input type="checkbox" disabled={p.disabled} checked={form.value[p.k] as boolean}
      onChange={(e) => setField(p.k, e.currentTarget.checked as never)} /> {p.label}<Help opt={p.opt} /></label>
  </div>
);

function PrinterSelect() {
  const f = form.value;
  const groups = new Map<string, typeof printers.value>();
  for (const p of printers.value) {
    if (!groups.has(p.v)) groups.set(p.v, []);
    groups.get(p.v)!.push(p);
  }
  return (
    <label class="wide">
      <span class="lt">Printer<Help opt="printer" /></span>
      <select value={f.bed} onChange={(e) => setField("bed", e.currentTarget.value)}>
        {[...groups].map(([v, ps]) => (
          <optgroup label={v === "BBL" ? "Bambu Lab" : v}>
            {ps.map((p) => <option value={"p:" + p.n}>{`${p.m} (${p.area[2] - p.area[0]} x ${p.area[3] - p.area[1]} x ${p.h})`}</option>)}
          </optgroup>
        ))}
        <optgroup label="Generic bed (no all-plates 3MF)">
          {GENERIC.map(([v, t]) => <option value={v}>{t}</option>)}
          <option value="custom">Custom size...</option>
        </optgroup>
      </select>
    </label>
  );
}

const Cog = () => (
  <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <circle cx="12" cy="12" r="3" />
    <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.65 1.65 0 0 0 4.68 15a1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.65 1.65 0 0 0 9 4.68a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06A1.65 1.65 0 0 0 19.4 9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
  </svg>
);

/// A confirmation before settings change: what changes, from what to what.
type ConfirmReq = { title: string; lines: [string, string, string][]; ok: string; run: () => void };
const confirmBox = signal<ConfirmReq | null>(null);
function Confirm() {
  const c = confirmBox.value;
  if (!c) return null;
  const close = () => { confirmBox.value = null; };
  return (
    <div class="modal" onClick={close}>
      <div class="dialog" role="dialog" aria-modal="true" onClick={(e) => e.stopPropagation()}>
        <h3>{c.title}</h3>
        {c.lines.length > 0 && (
          <table class="diff"><tbody>
            <tr><th>Setting</th><th>Now</th><th>After</th></tr>
            {c.lines.map(([k, a, b]) => <tr><td>{k}</td><td class="old">{a}</td><td class="new">{b}</td></tr>)}
          </tbody></table>
        )}
        <div class="dbtns">
          <button type="button" onClick={close}>{c.ok ? "Cancel" : "Close"}</button>
          {c.ok && <button type="button" class="pri" onClick={() => { close(); c.run(); }}>{c.ok} ({c.lines.length} change{c.lines.length > 1 ? "s" : ""})</button>}
        </div>
      </div>
    </div>
  );
}

// The run button: one action at a time, chosen from a menu (remembered); the button runs it.
type Action = "clean" | "scale" | "split";
const ACTIONS: { k: Action; label: string; about: string; go: () => void }[] = [
  { k: "clean", label: "Clean", about: "The cleaned model in 3D and as one STL (cleaned.stl), the summary and the pieces needed per scale. Not cut.", go: check },
  { k: "scale", label: "Scale only", about: "The whole model at print size as one STL (scaled.stl). Nothing cleaned or cut.", go: scaleOnly },
  { k: "split", label: "Clean and split", about: "Pieces, plates and every print file.", go: run },
];
const AKEY = "revit2print-action";
const action = signal<Action>(((): Action => {
  try { const a = localStorage.getItem(AKEY); if (ACTIONS.some((x) => x.k === a)) return a as Action; } catch (_) { /* private mode */ }
  return "split";
})());

function RunButton(p: { disabled: boolean }) {
  const open = useSignal(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open.value) return;
    const away = (e: Event) => { if (box.current && !box.current.contains(e.target as Node)) open.value = false; };
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") open.value = false; };
    addEventListener("pointerdown", away); addEventListener("keydown", esc);
    return () => { removeEventListener("pointerdown", away); removeEventListener("keydown", esc); };
  }, [open.value]);
  const cur = ACTIONS.find((x) => x.k === action.value)!;
  const pick = (k: Action) => {
    action.value = k; open.value = false;
    try { localStorage.setItem(AKEY, k); } catch (_) { /* private mode */ }
  };
  return (
    <div class="splitbtn" ref={box}>
      <button id="go" class="pri" disabled={p.disabled} onClick={cur.go} title={cur.about}>{cur.label}</button>
      <button class="pri caret" aria-label="Choose what to run" aria-haspopup="menu" aria-expanded={open.value} title="Choose what to run"
        onClick={() => { open.value = !open.value; }}>▾</button>
      {open.value && (
        <div class="runmenu" role="menu">
          {ACTIONS.map((x) => (
            <button role="menuitemradio" aria-checked={x.k === cur.k} class={x.k === cur.k ? "on" : ""} onClick={() => pick(x.k)}>
              <b>{x.label}</b><small>{x.about}</small>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

export function Settings() {
  const f = form.value;
  const [tab, setTab] = useTab<"print" | "model" | "split" | "plates" | "settings">("stabs", "print");
  const setIn = useRef<HTMLInputElement>(null);
  const b = busy.value;
  const noFloors = f.floors === "0";
  const name = sourceName.value;
  const msg = useSignal("");
  return (
    <aside id="setup">
      <div class="scrollable">
        <fieldset disabled={b}>
          <nav class="tabs" role="tablist">
            {([["print", "Print"], ["model", "Clean"], ["split", "Split"], ["plates", "Plates"]] as const).map(([k, t]) =>
              <button type="button" class={tab === k ? "on" : ""} onClick={() => setTab(k)}>{t}</button>)}
            <button type="button" class={`cogtab${tab === "settings" ? " on" : ""}`} onClick={() => setTab("settings")} title="Settings: export, import, reset" aria-label="Settings">
              <Cog />
            </button>
          </nav>
          {tab === "print" && (
            <div class="fields">
              <Num k="scale" label="Scale 1:" opt="scale" min="0" list="scales" wide onInput={() => { scaleTouched.value = true; }} />
              <datalist id="scales">{[50, 75, 100, 125, 150, 200, 250, 300].map((s) => <option>{s}</option>)}</datalist>
              <PrinterSelect />
              {f.bed === "custom" && (
                <div class="wide" style="display:flex;gap:6px;align-items:center">
                  <span class="mode">Bed W x D x H mm</span>
                  {(["bw", "bd", "bh"] as const).map((k) => <input type="number" style="width:70px" aria-label={k} value={f[k]} onInput={(e) => setField(k, e.currentTarget.value)} />)}
                </div>
              )}
              <Num k="margin" label="Brim margin, mm" opt="margin" step="0.5" />
            </div>
          )}
          {tab === "model" && (<>
            <div class="fields">
              <Sel k="units" label="Export units" opt="units" options={["auto", "m", "mm", "cm", "ft", "in"].map((u) => [u, u])} />
              <Num k="from" label="File already at 1:" opt="from_scale" min="0" placeholder="auto" />
              <div class="wide">
                <label class="chk"><input type="checkbox" checked={!f.keepint} onChange={(e) => setField("keepint", !e.currentTarget.checked)} /> Remove interior geometry<Help opt="keep_interior" /></label>
              </div>
            </div>
            <div class="group">Cleaning</div>
            <div class="fields">
              <Num k="thr" label="Exterior threshold" opt="threshold" step="0.01" />
              <Num k="minf" label="Min feature, mm" opt="min_feature" step="0.1" />
              <Chk k="mflat" label="Merge flat faces" opt="merge_flat" wide />
              <Chk k="mflate" label="Merge before cleaning too (test: cuts can move)" opt="merge_flat_early" disabled={!f.mflat} wide />
              <div class="wide">
                <label class="chk"><input type="checkbox" checked={f.simp !== false} onChange={(e) => setField("simp", e.currentTarget.checked)} /> Simplify to print resolution<Help opt="simplify" /></label>
              </div>
            </div>
          </>)}
          {tab === "split" && (<>
            <div class="fields">
              <Sel k="floors" label="Split by floor" opt="floors" options={[["0", "off"], ["1", "every floor"], ["2", "every 2 floors"], ["3", "every 3 floors"]]} />
              <Sel k="fcut" label="Floor cut" opt="floor_cut" disabled={noFloors} options={[["beams", "under the beams"], ["auto", "auto (beams of a frame go up)"], ["under", "under each slab"], ["top", "on slab tops"]]} />
              <Sel k="fshape" label="Floor shape" opt="floor_shape" disabled={noFloors} options={[["plane", "a level cut per floor"], ["slabs", "along the slabs"]]} />
              <Sel k="sliv" label="Floating slivers" opt="slivers" options={[["drop", "drop"], ["attach", "attach to the piece above"], ["keep", "keep, loose"]]} />
              <Num k="flat" label="Flatten under slabs (m)" opt="flatten" min="0" max="1" step="0.05" disabled={noFloors} />
              <Sel k="ground" label="Ground slab" opt="ground_slab" options={[["auto", "auto (when there is no floor)"], ["on", "always"], ["off", "never"]]} />
            </div>
            <div class="group">Plan rotation</div>
            <div class="fields">
              <Num k="pang" label="Plan rotation, deg" opt="plan_angle" placeholder="auto" />
              <Chk k="norot" label="Do not rotate 90 degrees" opt="no_rotate" />
            </div>
          </>)}
          {tab === "settings" && (
            <div class="setlist">
              <div class="setrow">
                <div><b>Appearance</b><small>Light or dark page and 3D view, or as your system is set. Kept in this browser.</small></div>
                <span class="seg">
                  {(["system", "light", "dark"] as const).map((t) => (
                    <button type="button" class={theme.value === t ? "on" : ""} onClick={() => { theme.value = t; }}>{t}</button>
                  ))}
                </span>
              </div>
              <div class="setrow">
                <div><b>Export settings</b><small>Saves every setting (and the name of the model loaded) as a small JSON file: for a bug report, or another computer.</small></div>
                <button type="button" onClick={() => exportSettings(name)}>Export</button>
              </div>
              <div class="setrow">
                <div><b>Import settings</b><small>Loads the settings of a file made with Export. You see what changes before anything does.</small></div>
                <button type="button" onClick={() => setIn.current?.click()}>Import...</button>
              </div>
              <div class="setrow">
                <div><b>Reset settings</b><small>Goes back to the defaults. You see what changes before anything does.</small></div>
                <button type="button" onClick={() => {
                  const d = formDiff(form.value, DEFAULTS);
                  confirmBox.value = d.length
                    ? { title: "Reset every setting to its default?", lines: d, ok: "Reset", run: () => { resetSettings(); log("settings reset to the defaults"); } }
                    : { title: "The settings are already the defaults.", lines: [], ok: "", run: () => {} };
                }}>Reset...</button>
              </div>
              {msg.value && <p class="hint err">{msg.value}</p>}
            </div>
          )}
          {tab === "plates" && (<>
            <div class="fields">
              <Chk k="opt" label="Optimise plates" opt="optimise_plates" wide />
              <Chk k="lay" label="Lay pieces down" opt="lay_down" disabled={!f.opt} wide />
              <Chk k="plab" label="Label pieces on the plate" opt="plate_labels" disabled={!f.tmf} wide />
              <Sel k="pilab" label="Piece numbers on the pieces" opt="piece_labels" options={[["off", "off"], ["inside", "inside only (raised, hidden)"], ["inside_under", "inside, else engraved underneath"], ["under", "always engraved underneath"], ["inside_outside", "inside, else raised outside"]]} />
            </div>
            <div class="group">Files</div>
            <div class="fields">
              <Chk k="tmf" label="3MF files" opt="threemf" wide />
              <Chk k="expl" label="Exploded view" opt="exploded" />
            </div>
          </>)}
        </fieldset>
      </div>
      <div class="runbar">
        <div class="runbtns">
          <RunButton disabled={b || !name} />
          <Help><span class="line">The arrow picks what the button runs:</span><span class="line"><b>Clean</b>: the cleaned model as one STL, and piece counts.</span><span class="line"><b>Scale only</b>: the whole model at print size as one STL, nothing cleaned or cut.</span><span class="line"><b>Clean and split</b>: pieces, plates and print files.</span><a class="more" href="#" onClick={(e) => { e.preventDefault(); openGuide("steps"); }}>More in the Guide</a></Help>
          {writing.value && <button onClick={() => cancel()} title="Stops writing the print files">Stop files</button>}
        </div>
        <input type="file" ref={setIn} accept=".json,application/json" style="display:none" onChange={async (e) => {
          const x = e.currentTarget.files?.[0]; e.currentTarget.value = "";
          if (!x) return;
          try {
            const { form: next, model } = await readSettingsFile(x);
            const d = formDiff(form.value, next);
            msg.value = "";
            confirmBox.value = d.length
              ? { title: `Import the settings of ${x.name}${model ? ` (made for ${model})` : ""}?`, lines: d, ok: "Import",
                  run: () => { form.value = next; log(`settings imported from ${x.name}${model ? ` (made for ${model})` : ""}`); } }
              : { title: `${x.name} holds the settings you have now: nothing to change.`, lines: [], ok: "", run: () => {} };
          } catch (err) { msg.value = `Settings not imported: ${(err as Error).message || err}`; }
        }} />
      </div>
      <Confirm />
    </aside>
  );
}
