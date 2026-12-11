import { ask } from "@tauri-apps/plugin-dialog";

/** Yes/no question in a native dialog. */
export function confirmAsk(message: string, okLabel = "Delete"): Promise<boolean> {
  return ask(message, { title: "NEXUS", kind: "warning", okLabel, cancelLabel: "Cancel" });
}
