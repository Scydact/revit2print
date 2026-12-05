import { render } from "preact";
import "./style.css";
import "./theme";
import { App } from "./App";
import { loadPrinters } from "./settings";
import { pickFile } from "./engine";
import { installNative } from "./native";

render(<App />, document.getElementById("app")!);
loadPrinters();
installNative((path) => pickFile({ path }));
// automated tests: ?url=/ref.stl loads that model
const q = new URLSearchParams(location.search);
if (q.get("url")) pickFile({ url: q.get("url")! });
// automated tests and debugging: the engine (signals and actions)
import * as engine from "./engine";
(window as unknown as { r2p: typeof engine }).r2p = engine;
