// What the computer NEXUS runs on can do, for the bits of the UI that differ.
// WebKit on macOS always reports "Mac" in navigator.platform / the user agent.
export const IS_MAC = /Mac/i.test(navigator.platform || navigator.userAgent);

/** The modifier shown in shortcut hints: ⌘ on macOS (Cmd works there), Ctrl elsewhere. */
export const MOD = IS_MAC ? "⌘" : "Ctrl";

/** Nexus Search's global shortcut: Option+Space on macOS (Cmd+Space is Spotlight). */
export const SEARCH_KEYS: [string, string] = IS_MAC ? ["Option", "Space"] : ["Meta", "Space"];
export const SEARCH_SHORTCUT = SEARCH_KEYS.join("+");

/** Linux-only: Virtual Desktop (ScreenCast portal + libei). */
export const HAS_VD = !IS_MAC;

/** Notch parts that read Linux desktop services (MPRIS players, freedesktop notifications). */
export const NOTCH_UNAVAILABLE: readonly string[] = IS_MAC ? ["media", "notifications"] : [];
