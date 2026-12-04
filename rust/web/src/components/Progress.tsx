// Progress: the step pills in the top bar (each with its count and a thin bar), and while
// the model is loaded, checked or cut, a big bar: along the bottom when there is a model to
// look at meanwhile, or a card filling the view when there is none yet.
import { steps, stepNote, overall, phase, writing, cancel, STEP_NAMES, view } from "../engine";

export function StepPills() {
  const s = steps.value;
  if (!s.length) return <div class="steps" />;
  return (
    <div class="steps" id="steps">
      {s.map((x) => (
        <span class={`step ${x.state}`}>
          <i />{STEP_NAMES[x.key]}
          {x.detail && x.state !== "done" ? <small> {x.detail}</small> : x.key === "files" && x.detail ? <small> {x.detail}</small> : null}
          {x.time && <small> {x.time}</small>}
          {x.state === "run" && x.frac !== undefined && <span class="fill" style={{ width: `${Math.round(x.frac * 100)}%` }} />}
        </span>
      ))}
      {stepNote.value && <span class="step"><small>{stepNote.value}</small></span>}
    </div>
  );
}

const TITLES = { loading: "Reading the model", checking: "Cleaning and planning the cuts", running: "Cleaning and splitting" } as const;

export function Busy() {
  const ph = phase.value;
  if (ph === "idle") return null;
  const o = overall.value, pct = Math.round(o.frac * 100);
  const v = view.value;
  const something = !!(v.raw || v.model || v.pieces);
  const bar = <div class="bar"><i style={{ width: `${pct}%` }} /></div>;
  if (!something) {
    return (
      <div class="loadcard">
        <div>
          <div class="title">{TITLES[ph]}... {pct}%</div>
          {bar}
          <ol>
            {steps.value.map((x) => <li class={x.state}>{STEP_NAMES[x.key]}{x.detail ? `: ${x.detail}` : ""}{x.time ? ` (${x.time})` : ""}</li>)}
          </ol>
          <button onClick={() => cancel()}>Cancel</button>
        </div>
      </div>
    );
  }
  return (
    <div class="busybar" role="status">
      <div class="what">
        <div class="title">{TITLES[ph]}... {pct}%</div>
        {bar}
        <div class="detail">{o.label || "starting"}{stepNote.value ? ` (${stepNote.value})` : ""}. The view above stays usable meanwhile.</div>
      </div>
      <button onClick={() => cancel()}>Cancel</button>
    </div>
  );
}

export const writingNow = () => writing.value;
