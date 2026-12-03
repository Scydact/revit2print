#!/usr/bin/env python3
"""revit2print GUI - Windows/Linux/macOS front end for revit2print.py (Tkinter)."""
import contextlib, io, os, queue, subprocess, sys, threading, traceback
import tkinter as tk
from tkinter import ttk, filedialog, messagebox

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import revit2print as core  # noqa: E402

if sys.platform == "win32":
    try:
        import ctypes
        ctypes.windll.shcore.SetProcessDpiAwareness(1)
    except Exception:
        pass

SCALES = ["50", "75", "100", "125", "150", "200", "250", "300"]
BEDS = list(core.BEDS) + ["custom"]
UNITS = ["auto"] + list(core.UNITS)


class QueueWriter(io.TextIOBase):
    def __init__(self, q):
        self.q = q

    def write(self, s):
        if s:
            self.q.put(s)
        return len(s)


class App(tk.Tk):
    def __init__(self):
        super().__init__()
        self.title("revit2print - Revit STL to 3D print parts")
        self.geometry("860x680")
        self.minsize(720, 520)
        self.q = queue.Queue()
        self.worker = None
        self.last_out = None
        self._build()
        self.after(100, self._poll)

    # ------------------------------------------------------------ layout
    def _build(self):
        pad = {"padx": 6, "pady": 4}
        f = ttk.Frame(self); f.pack(fill="x", **pad)

        self.v_in = tk.StringVar(); self.v_out = tk.StringVar()
        ttk.Label(f, text="Revit STL").grid(row=0, column=0, sticky="w")
        ttk.Entry(f, textvariable=self.v_in).grid(row=0, column=1, sticky="ew", padx=4)
        ttk.Button(f, text="Browse...", command=self._pick_in).grid(row=0, column=2)
        ttk.Label(f, text="Output folder").grid(row=1, column=0, sticky="w")
        ttk.Entry(f, textvariable=self.v_out).grid(row=1, column=1, sticky="ew", padx=4)
        ttk.Button(f, text="Browse...", command=self._pick_out).grid(row=1, column=2)
        ttk.Label(f, text="(empty = next to the STL)", foreground="gray").grid(row=2, column=1, sticky="w", padx=4)
        f.columnconfigure(1, weight=1)

        g = ttk.LabelFrame(self, text="Print setup"); g.pack(fill="x", **pad)
        self.v_scale = tk.StringVar(value="100")
        self.v_bed = tk.StringVar(value="bambu")
        self.v_units = tk.StringVar(value="auto")
        self.v_bw, self.v_bd, self.v_bh = tk.StringVar(value="256"), tk.StringVar(value="256"), tk.StringVar(value="256")
        ttk.Label(g, text="Scale  1 :").grid(row=0, column=0, sticky="w", **pad)
        ttk.Combobox(g, textvariable=self.v_scale, values=SCALES, width=7).grid(row=0, column=1, sticky="w")
        ttk.Label(g, text="Printer bed").grid(row=0, column=2, sticky="e", **pad)
        cb = ttk.Combobox(g, textvariable=self.v_bed, values=BEDS, width=10, state="readonly")
        cb.grid(row=0, column=3, sticky="w"); cb.bind("<<ComboboxSelected>>", lambda e: self._bed_changed())
        self.custom = ttk.Frame(g)
        for i, (lbl, v) in enumerate((("W", self.v_bw), ("D", self.v_bd), ("H", self.v_bh))):
            ttk.Label(self.custom, text=lbl).grid(row=0, column=2 * i)
            ttk.Entry(self.custom, textvariable=v, width=5).grid(row=0, column=2 * i + 1, padx=2)
        ttk.Label(self.custom, text="mm").grid(row=0, column=6)
        self.custom.grid(row=0, column=4, sticky="w", padx=6)
        ttk.Label(g, text="Export units").grid(row=1, column=0, sticky="w", **pad)
        ttk.Combobox(g, textvariable=self.v_units, values=UNITS, width=7, state="readonly").grid(row=1, column=1, sticky="w")
        self._bed_changed()

        adv = ttk.LabelFrame(self, text="Advanced"); adv.pack(fill="x", **pad)
        self.v_margin, self.v_thr, self.v_minf = tk.StringVar(value="2.5"), tk.StringVar(value="0.04"), tk.StringVar(value="0.4")
        self.v_keepint, self.v_norot, self.v_expl, self.v_lbl = tk.BooleanVar(), tk.BooleanVar(), tk.BooleanVar(value=True), tk.BooleanVar(value=True)
        for i, (lbl, v, tip) in enumerate((("Brim margin mm", self.v_margin, ""),
                                           ("Exterior threshold", self.v_thr, "raise if interior walls survive"),
                                           ("Min feature mm", self.v_minf, "nozzle width; 0 = keep all"))):
            ttk.Label(adv, text=lbl).grid(row=0, column=2 * i, sticky="w", **pad)
            ttk.Entry(adv, textvariable=v, width=7).grid(row=0, column=2 * i + 1, sticky="w")
        ttk.Checkbutton(adv, text="Keep interior (cutaway models)", variable=self.v_keepint).grid(row=1, column=0, columnspan=3, sticky="w", **pad)
        ttk.Checkbutton(adv, text="Do not rotate in plan", variable=self.v_norot).grid(row=1, column=3, columnspan=3, sticky="w", **pad)
        ttk.Checkbutton(adv, text="Render exploded view", variable=self.v_expl,
                        command=lambda: self.cb_lbl.configure(state="normal" if self.v_expl.get() else "disabled")).grid(row=2, column=0, columnspan=3, sticky="w", **pad)
        self.cb_lbl = ttk.Checkbutton(adv, text="Label pieces in exploded view", variable=self.v_lbl)
        self.cb_lbl.grid(row=2, column=3, columnspan=3, sticky="w", **pad)

        b = ttk.Frame(self); b.pack(fill="x", **pad)
        self.btn_check = ttk.Button(b, text="1. Check (dry run)", command=lambda: self._run(dry=True))
        self.btn_run = ttk.Button(b, text="2. Clean, scale and split", command=lambda: self._run(dry=False))
        self.btn_open = ttk.Button(b, text="Open output folder", command=self._open_out, state="disabled")
        self.btn_map = ttk.Button(b, text="Assembly map", command=lambda: self._show_img("assembly.png", "Assembly map"), state="disabled")
        self.btn_expl = ttk.Button(b, text="Exploded view", command=lambda: self._show_img("exploded.png", "Exploded view"), state="disabled")
        for w in (self.btn_check, self.btn_run, self.btn_open, self.btn_map, self.btn_expl):
            w.pack(side="left", padx=3)
        self.pb = ttk.Progressbar(b, mode="indeterminate", length=140); self.pb.pack(side="right")

        lf = ttk.LabelFrame(self, text="Log"); lf.pack(fill="both", expand=True, **pad)
        self.log = tk.Text(lf, height=12, wrap="word", font=("Consolas" if sys.platform == "win32" else "Monospace", 9))
        sb = ttk.Scrollbar(lf, command=self.log.yview); self.log.configure(yscrollcommand=sb.set)
        self.log.pack(side="left", fill="both", expand=True); sb.pack(side="right", fill="y")
        self._say("Pick a Revit STL, choose scale and bed, then run Check first to see piece counts per scale.\n")

    # ------------------------------------------------------------ helpers
    def _say(self, s):
        self.log.insert("end", s); self.log.see("end")

    def _bed_changed(self):
        state = "normal" if self.v_bed.get() == "custom" else "disabled"
        for w in self.custom.winfo_children():
            try:
                w.configure(state=state)
            except tk.TclError:
                pass

    def _pick_in(self):
        p = filedialog.askopenfilename(title="Revit STL export", filetypes=[("STL", "*.stl *.STL"), ("All", "*.*")])
        if p:
            self.v_in.set(p)

    def _pick_out(self):
        p = filedialog.askdirectory(title="Output folder")
        if p:
            self.v_out.set(p)

    def _args(self, dry):
        stl = self.v_in.get().strip()
        if not os.path.isfile(stl):
            raise ValueError("Choose an existing STL file.")
        scale = float(self.v_scale.get())
        bed = self.v_bed.get()
        if bed == "custom":
            bed = f"{float(self.v_bw.get()):g}x{float(self.v_bd.get()):g}x{float(self.v_bh.get()):g}"
        out = self.v_out.get().strip() or os.path.splitext(stl)[0] + f"_print_1-{scale:g}_{bed}"
        args = [stl, "--scale", f"{scale:g}", "--bed", bed, "--units", self.v_units.get(),
                "--margin", self.v_margin.get(), "--threshold", self.v_thr.get(),
                "--min-feature", self.v_minf.get(), "--out", out]
        if self.v_keepint.get(): args.append("--keep-interior")
        if self.v_norot.get(): args.append("--no-rotate")
        if not self.v_expl.get(): args.append("--no-exploded")
        elif not self.v_lbl.get(): args.append("--no-labels")
        if dry: args.append("--dry-run")
        return args, out

    def _run(self, dry):
        if self.worker and self.worker.is_alive():
            return
        try:
            args, out = self._args(dry)
        except Exception as e:
            messagebox.showerror("revit2print", str(e)); return
        self._say(f"\n=== {'Check' if dry else 'Run'}: {os.path.basename(args[0])} ===\n")
        for w in (self.btn_check, self.btn_run):
            w.configure(state="disabled")
        self.pb.start(12)

        def work():
            try:
                with contextlib.redirect_stdout(QueueWriter(self.q)), contextlib.redirect_stderr(QueueWriter(self.q)):
                    rep = core.main(args)
                self.q.put(("done", out, dry, rep))
            except SystemExit as e:
                self.q.put(("fail", f"stopped (exit {e.code})"))
            except MemoryError:
                self.q.put(("fail", "out of memory: close other programs or use a smaller export"))
            except Exception:
                self.q.put(("fail", traceback.format_exc()))
        self.worker = threading.Thread(target=work, daemon=True); self.worker.start()

    def _poll(self):
        try:
            while True:
                m = self.q.get_nowait()
                if isinstance(m, str):
                    self._say(m)
                elif m[0] == "done":
                    _, out, dry, rep = m
                    self._finish()
                    self.last_out = out
                    self.btn_open.configure(state="normal")
                    if rep and not dry:
                        self.btn_map.configure(state="normal")
                        has_expl = os.path.isfile(os.path.join(out, "exploded.png"))
                        self.btn_expl.configure(state="normal" if has_expl else "disabled")
                        self._say(f"\nDONE: {rep.get('pieces')} pieces on {rep.get('plates')} plate(s). Print the files in plates\\.\n")
                    elif rep:
                        best = ", ".join(f"{k}: {v}" for k, v in rep.get("pieces_by_scale", {}).items())
                        self._say(f"\nCHECK: size {rep.get('model_size_mm')} mm, {rep.get('pieces')} pieces at {rep.get('scale')}.\nPieces per scale -> {best}\n")
                else:
                    self._finish(); self._say("\nERROR: " + m[1] + "\n")
        except queue.Empty:
            pass
        self.after(100, self._poll)

    def _finish(self):
        self.pb.stop()
        for w in (self.btn_check, self.btn_run):
            w.configure(state="normal")

    def _open_out(self):
        if not self.last_out or not os.path.isdir(self.last_out):
            return
        if sys.platform == "win32":
            os.startfile(self.last_out)  # noqa
        elif sys.platform == "darwin":
            subprocess.Popen(["open", self.last_out])
        else:
            subprocess.Popen(["xdg-open", self.last_out])

    def _show_img(self, name, title):
        p = os.path.join(self.last_out or "", name)
        if not os.path.isfile(p):
            return
        top = tk.Toplevel(self); top.title(title)
        img = tk.PhotoImage(file=p)
        f = max(1, (img.width() + 1099) // 1100)
        if f > 1:
            img = img.subsample(f, f)
        lbl = ttk.Label(top, image=img); lbl.image = img; lbl.pack()


if __name__ == "__main__":
    App().mainloop()
