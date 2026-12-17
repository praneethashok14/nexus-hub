// Presentation for NEXUS Notch: where the surface sits in the window's canvas and
// what shape it has. Everything else (content, events, Shelf, Claude cards, input
// and keyboard handling) is shared by both styles in NotchApp.svelte and store.svelte.ts.
//
// - Island: the original floating pill, below the top edge, left/centre/right.
// - Notch: attached to the top edge like a laptop's camera notch, always centred,
//   flat on top with rounded bottom corners, growing downwards when it opens.
//
// Both styles use the same DOM, so switching while something is open (a notification,
// a Claude card with a half-typed answer, an AI reply) only changes the shape.
import type { NotchSettings } from "../lib/api";
import type { Mode } from "./store.svelte";

/** Logical size of the transparent canvas (src-tauri/src/notch.rs CANVAS_W). */
export const CANVAS_W = 760;
/** Gap from the screen edge for the Island's left/right positions. */
const SIDE = 10;

export const SIZES = {
  compact: { h: 30, font: 12.5, pad: 12, panel: 500 },
  regular: { h: 34, font: 13.5, pad: 14, panel: 548 },
  large: { h: 40, font: 15, pad: 17, panel: 610 },
} as const;
export type SizeSpec = (typeof SIZES)[keyof typeof SIZES];

export type Style = "island" | "notch";
export interface Rect { x: number; y: number; w: number; h: number }

export interface Layout {
  style: Style;
  /** Horizontal place in the canvas. */
  align: "center" | "left" | "right";
  /** Size of the collapsed surface's content: height, smallest width, side padding. */
  idle: { h: number; minW: number; pad: number };
  /** CSS border-radius for the surface in this state, at this height. */
  radius(mode: Mode, h: number): string;
  /** Concave "shoulders" joining the surface to the top edge (0: none). */
  shoulder: number;
  /** The part of the canvas that takes pointer input and drops. */
  inputRect(mode: Mode, w: number, h: number): Rect;
}

function xFor(align: Layout["align"], width: number) {
  return align === "left" ? SIDE : align === "right" ? CANVAS_W - SIDE - width : (CANVAS_W - width) / 2;
}

function island(n: NotchSettings, sz: SizeSpec): Layout {
  const align = n.position;
  return {
    style: "island",
    align,
    idle: { h: sz.h, minW: 150, pad: sz.pad },
    radius: (mode, h) => `${mode === "idle" ? h / 2 : mode === "event" ? Math.min(h / 2, 26) : 30}px`,
    shoulder: 0,
    inputRect(mode, w, h) {
      const pad = mode === "idle" ? 8 : 3; // a little extra around the idle pill so drags find it
      return { x: Math.max(0, xFor(align, w) - pad), y: 0, w: w + pad * 2, h: h + pad };
    },
  };
}

/** Default collapsed notch for each size: wide enough for the clock on one side and the status on the other. */
const NOTCH_W = { compact: 250, regular: 290, large: 340 } as const;

function notch(n: NotchSettings, sz: SizeSpec): Layout {
  const ih = n.notch_height || sz.h;
  const iw = Math.min(n.notch_width || NOTCH_W[n.size] || NOTCH_W.regular, CANVAS_W - 40);
  const shoulder = 9;
  return {
    style: "notch",
    align: "center",
    idle: { h: ih, minW: iw, pad: sz.pad + 2 },
    // Flat top (it's part of the screen edge), rounded bottom corners.
    radius: (mode, h) => {
      const r = mode === "idle" ? Math.min(h * 0.42, 14) : mode === "event" ? 22 : 30;
      return `0 0 ${r}px ${r}px`;
    },
    shoulder,
    inputRect(mode, w, h) {
      const pad = mode === "idle" ? 8 : 3;
      const side = pad + shoulder;
      return { x: Math.max(0, xFor("center", w) - side), y: 0, w: w + side * 2, h: h + pad };
    },
  };
}

export function layoutFor(n: NotchSettings): Layout {
  const sz = SIZES[n.size] ?? SIZES.regular;
  return n.style === "notch" ? notch(n, sz) : island(n, sz);
}
