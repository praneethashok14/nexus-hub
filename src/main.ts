import { mount } from "svelte";
import { getCurrentWindow } from "@tauri-apps/api/window";
import "./app.css";
import App from "./App.svelte";
import SearchApp from "./SearchApp.svelte";
import NotchApp from "./notch/NotchApp.svelte";

const target = document.getElementById("app")!;
// One frontend serves all three windows of the one NEXUS process:
// the Dashboard ("main"), Nexus Search ("search") and NEXUS Notch ("notch").
const label = getCurrentWindow().label;
const root = label === "search" ? SearchApp : label === "notch" ? NotchApp : App;
export default mount(root, { target });
