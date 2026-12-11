import { mount } from "svelte";
import { getCurrentWindow } from "@tauri-apps/api/window";
import "./app.css";
import App from "./App.svelte";
import SearchApp from "./SearchApp.svelte";

const target = document.getElementById("app")!;
// The same frontend serves the main window and the floating Nexus Search window.
const isSearch = getCurrentWindow().label === "search";
export default mount(isSearch ? SearchApp : App, { target });
