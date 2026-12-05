// The empty 3D view: what the app does, as a small looping animation (a building that splits
// into storey pieces, each in its own colour, and comes back together), and the call to
// pick or drop an STL.

const C = Math.cos(Math.PI / 6), S = Math.sin(Math.PI / 6);
// isometric projection: x to the right-down, y to the left-down, z up
const iso = (x: number, y: number, z: number): [number, number] => [(x - y) * C, (x + y) * S - z];
const pts = (p: [number, number, number][]) => p.map((q) => iso(...q).map((v) => v.toFixed(1)).join(",")).join(" ");

// same palette as the pieces in the 3D view and exploded.png
const COLOURS = ["#e65a46", "#468cdc", "#5ab45a", "#dcaa32", "#a064c8", "#3cbebe"];

/// one box (x0..x1, y0..y1, z0..z1): its top and two visible sides, and a row of windows
function Box(p: { x: [number, number]; y: [number, number]; z: [number, number]; colour: string; windows?: boolean }) {
  const [x0, x1] = p.x, [y0, y1] = p.y, [z0, z1] = p.z;
  const win: string[] = [];
  if (p.windows) {
    const n = Math.max(1, Math.round((x1 - x0) / 22));
    for (let i = 0; i < n; i++) {
      const a = x0 + ((i + 0.3) * (x1 - x0)) / n, b = x0 + ((i + 0.7) * (x1 - x0)) / n;
      win.push(pts([[a, y1, z0 + 6], [b, y1, z0 + 6], [b, y1, z1 - 8], [a, y1, z1 - 8]]));
    }
  }
  return (
    <g style={{ "--c": p.colour } as Record<string, string>}>
      <polygon class="side l" points={pts([[x0, y1, z0], [x1, y1, z0], [x1, y1, z1], [x0, y1, z1]])} />
      <polygon class="side r" points={pts([[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]])} />
      <polygon class="top" points={pts([[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]])} />
      {win.map((w) => <polygon class="win" points={w} />)}
    </g>
  );
}

// a building 140 x 70, three storeys of 34, cut in two along x: six pieces
const PIECES = [0, 1, 2].flatMap((lv) => [0, 1].map((col) => ({ lv, col })));

export function Welcome(p: { onPick: () => void }) {
  return (
    <div class="welcome">
      <svg class="anim" viewBox="-110 -150 280 290" role="img" aria-label="A building split into storey pieces, each in its own colour">
        {/* the bed under it */}
        <polygon class="bed" points={pts([[-20, -20, -2], [170, -20, -2], [170, 90, -2], [-20, 90, -2]])} />
        {/* painter's order: lower storeys first, then the far column before the near one */}
        {PIECES.map(({ lv, col }, i) => (
          // pulled apart: each storey up, the near column out along x
          <g class="pc" style={{ "--d": `${i * 0.06}s`, "--tx": `${(col * C * 26).toFixed(1)}px`, "--ty": `${(col * S * 26 - lv * 18).toFixed(1)}px` } as Record<string, string>}>
            <Box x={[col * 70, col * 70 + 70]} y={[0, 70]} z={[lv * 34, lv * 34 + 34]} colour={COLOURS[i % COLOURS.length]} windows />
          </g>
        ))}
      </svg>
      <h2>Revit model to 3D printed parts</h2>
      <ol class="how">
        <li><b>Load</b> a Revit STL export (or a 3MF: plate 1 of a slicer project) and choose the scale: it shows here in 3D, as exported.</li>
        <li><b>Clean</b>: at your scale, parts too thin to print go (and the interior too, if you choose).</li>
        <li><b>Clean and split</b>: the fewest pieces that fit your printer, packed on plates, ready for the slicer.</li>
      </ol>
      <button class="pri big" onClick={p.onPick}>Choose an STL or 3MF</button>
      <p class="hint">or drop it anywhere on this page. It stays on this computer: everything runs in the browser.</p>
    </div>
  );
}
