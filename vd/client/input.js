// NEXUS Virtual Desktop: controlling the computer from this device (protocol v1 input).
// Positions go to the computer as 0–1 across the picture of its screen; the computer maps
// them onto that screen. Keys go by their position (KeyboardEvent.code), so the computer's
// own layout decides the character; text from an on-screen keyboard goes as text.
//
// Touch works two ways. "mouse" (the default, like the iPad itself): tap = click, swipe =
// scroll (it glides on), hold a moment then move = drag, hold still = right click, two
// fingers = scroll, two-finger tap = right click. "touch": the computer gets
// touches as from a touchscreen. A mouse, trackpad or Apple Pencil always acts as a mouse.

const HOLD_TO_DRAG_MS = 300; // hold this long before moving to drag instead of scroll
const LONG_PRESS_MS = 700; // hold still this long for a right click
const SCROLL_GAIN = 3; // desktop pixels scrolled per pixel the finger moves
const MOVE_SLOP = 8; // CSS pixels a finger may wander before a tap becomes a drag
const TWO_TAP_MS = 350;
const FLUSH_MS = 8;

export class Control {
  /**
   * @param {HTMLCanvasElement} canvas the picture of the computer's screen
   * @param {HTMLTextAreaElement} textarea hidden, focused to bring up the on-screen keyboard
   * @param {(msg: object) => void} send
   */
  constructor(canvas, textarea, send) {
    this.canvas = canvas;
    this.text = textarea;
    this.send = send;
    this.on = false;
    this.touchMode = localStorage.getItem("nexus-vd:touch-mode") === "touch" ? "touch" : "mouse";
    // On Apple keyboards ⌘ is where people expect Ctrl to be (⌘C, ⌘V…).
    const apple = /Mac|iPhone|iPad|iPod/.test(navigator.platform) || /iPad|iPhone|Macintosh/.test(navigator.userAgent);
    this.cmdIsCtrl = (localStorage.getItem("nexus-vd:cmd-ctrl") ?? (apple ? "1" : "0")) === "1";
    this.queue = [];
    this.flushTimer = null;
    this.keys = new Set(); // codes held down, as sent
    this.buttons = new Set();
    this.touches = new Map(); // pointerId → {x, y, sx, sy, t}
    this.gesture = null; // touch-as-mouse gesture state
    this.scrollTimer = null;
    this.glideFrame = null;
    this.bind();
  }

  // ---------- sending ----------
  push(ev) {
    if (!this.on) return;
    const last = this.queue[this.queue.length - 1];
    if (ev.k === "move" && last?.k === "move") this.queue[this.queue.length - 1] = ev;
    else this.queue.push(ev);
    if (!this.flushTimer) this.flushTimer = setTimeout(() => this.flush(), FLUSH_MS);
  }

  flush() {
    clearTimeout(this.flushTimer);
    this.flushTimer = null;
    if (!this.queue.length) return;
    this.send({ t: "input", ev: this.queue });
    this.queue = [];
  }

  /** The 0–1 position on the picture (the canvas is letterboxed with object-fit: contain). */
  pos(e) {
    const r = this.canvas.getBoundingClientRect();
    const cw = this.canvas.width || 1;
    const ch = this.canvas.height || 1;
    const s = Math.min(r.width / cw, r.height / ch);
    const w = cw * s;
    const h = ch * s;
    const left = r.left + (r.width - w) / 2;
    const top = r.top + (r.height - h) / 2;
    const clamp = (v) => Math.min(1, Math.max(0, v));
    return { x: clamp((e.clientX - left) / w), y: clamp((e.clientY - top) / h) };
  }

  move(p) {
    this.push({ k: "move", x: p.x, y: p.y });
  }

  button(b, down) {
    if (down === this.buttons.has(b)) return;
    if (down) this.buttons.add(b);
    else this.buttons.delete(b);
    this.push({ k: "button", b, down });
  }

  click(p, b) {
    this.move(p);
    this.button(b, true);
    this.button(b, false);
  }

  key(code, down) {
    if (down === this.keys.has(code)) return;
    if (down) this.keys.add(code);
    else this.keys.delete(code);
    this.push({ k: "key", code, down });
    this.flush();
  }

  /** Lets go of everything (also on the computer). */
  releaseAll() {
    if (this.glideFrame != null) cancelAnimationFrame(this.glideFrame);
    this.glideFrame = null;
    this.keys.clear();
    this.buttons.clear();
    this.touches.clear();
    this.gesture = null;
    if (this.on) {
      this.queue.push({ k: "release" });
      this.flush();
    }
  }

  setOn(on) {
    if (this.on === on) return;
    if (!on) this.releaseAll();
    this.on = on;
    this.canvas.classList.toggle("control", on);
    if (!on) this.text.blur();
  }

  setTouchMode(mode) {
    this.releaseAll();
    this.touchMode = mode === "touch" ? "touch" : "mouse";
    localStorage.setItem("nexus-vd:touch-mode", this.touchMode);
  }

  setCmdIsCtrl(v) {
    this.cmdIsCtrl = !!v;
    localStorage.setItem("nexus-vd:cmd-ctrl", v ? "1" : "0");
  }

  showKeyboard() {
    this.text.value = "";
    this.text.focus({ preventScroll: true });
  }

  // ---------- events ----------
  bind() {
    const c = this.canvas;
    c.addEventListener("pointerdown", (e) => this.onDown(e));
    c.addEventListener("pointermove", (e) => this.onMove(e));
    c.addEventListener("pointerup", (e) => this.onUp(e, false));
    c.addEventListener("pointercancel", (e) => this.onUp(e, true));
    c.addEventListener("lostpointercapture", (e) => this.touches.has(e.pointerId) && this.onUp(e, true));
    c.addEventListener("contextmenu", (e) => this.on && e.preventDefault());
    c.addEventListener("wheel", (e) => this.onWheel(e), { passive: false });
    // iOS Safari's own gestures (double-tap zoom, magnifier) must not get in the way.
    for (const t of ["gesturestart", "gesturechange", "dblclick"]) c.addEventListener(t, (e) => this.on && e.preventDefault());
    document.addEventListener("keydown", (e) => this.onKey(e, true), true);
    document.addEventListener("keyup", (e) => this.onKey(e, false), true);
    window.addEventListener("blur", () => this.on && this.releaseAll());
    const t = this.text;
    t.addEventListener("beforeinput", (e) => this.onBeforeInput(e));
    t.addEventListener("input", () => this.onTextInput());
  }

  onDown(e) {
    if (!this.on) return;
    e.preventDefault();
    try {
      this.canvas.setPointerCapture(e.pointerId);
    } catch {}
    const p = this.pos(e);
    if (e.pointerType === "touch") return this.touchDown(e, p);
    // mouse, trackpad, pen
    this.move(p);
    this.button(e.pointerType === "pen" ? 0 : e.button, true);
    this.flush();
  }

  onMove(e) {
    if (!this.on) return;
    if (e.pointerType === "touch") return this.touchMove(e);
    // hover (mouse, trackpad, Pencil hover) moves the pointer too
    const evs = e.getCoalescedEvents?.() ?? [];
    this.move(this.pos(evs.length ? evs[evs.length - 1] : e));
  }

  onUp(e, cancelled) {
    if (!this.on) return;
    if (e.pointerType === "touch") return this.touchUp(e, cancelled);
    this.move(this.pos(e));
    this.button(e.pointerType === "pen" ? 0 : e.button, false);
    this.flush();
  }

  onWheel(e) {
    if (!this.on) return;
    e.preventDefault();
    if (e.deltaMode === 1 || e.deltaMode === 2) {
      // lines or pages: a mouse wheel's notches
      const n = (v) => (v === 0 ? 0 : Math.sign(v) * Math.max(1, Math.round(Math.abs(v) / 3)));
      this.push({ k: "scroll", dx: n(e.deltaX), dy: n(e.deltaY), discrete: true });
      return;
    }
    this.move(this.pos(e));
    this.push({ k: "scroll", dx: e.deltaX, dy: e.deltaY });
    clearTimeout(this.scrollTimer);
    this.scrollTimer = setTimeout(() => this.push({ k: "scroll_stop" }), 150);
  }

  // ----- touch -----
  // As on the iPad itself: a swipe scrolls (and keeps gliding), a tap clicks, holding a
  // moment and then moving drags, holding still right-clicks. Two fingers scroll too;
  // a two-finger tap right-clicks.
  touchDown(e, p) {
    const t = { x: e.clientX, y: e.clientY, sx: e.clientX, sy: e.clientY, p, t: performance.now() };
    this.touches.set(e.pointerId, t);
    if (this.touchMode === "touch") {
      this.push({ k: "touch", id: e.pointerId, phase: "down", x: p.x, y: p.y });
      this.flush();
      return;
    }
    this.stopGlide();
    const g = this.gesture;
    if (!g) {
      // one finger: the pointer jumps there; what it becomes depends on what follows
      this.move(p);
      this.flush();
      this.gesture = {
        kind: "pending",
        id: e.pointerId,
        start: p,
        at: t.t,
        armed: false,
        armTimer: setTimeout(() => this.gesture?.kind === "pending" && (this.gesture.armed = true), HOLD_TO_DRAG_MS),
        timer: setTimeout(() => this.longPress(), LONG_PRESS_MS),
      };
    } else if (g.kind === "pending" || g.kind === "scroll" || g.kind === "two") {
      // a second finger: two-finger scroll, or a right click if nothing moves
      clearTimeout(g.timer);
      clearTimeout(g.armTimer);
      const c = this.centroid();
      this.gesture = { kind: "two", start: g.start, at: g.at, cx: c.x, cy: c.y, moved: g.kind === "pending" ? 0 : MOVE_SLOP, v: { x: 0, y: 0 }, last: performance.now() };
    }
  }

  centroid() {
    let x = 0;
    let y = 0;
    for (const t of this.touches.values()) {
      x += t.x;
      y += t.y;
    }
    const n = this.touches.size || 1;
    return { x: x / n, y: y / n };
  }

  longPress() {
    const g = this.gesture;
    if (g?.kind !== "pending") return;
    g.kind = "done";
    this.click(g.start, 2);
    this.flush();
  }

  /** Scrolls by a finger movement of dx, dy (CSS pixels); content follows the finger. */
  scrollBy(g, dx, dy) {
    if (!dx && !dy) return;
    const now = performance.now();
    const dt = Math.max(1, now - g.last);
    g.last = now;
    // smoothed speed, for gliding on after the finger lifts
    g.v.x = g.v.x * 0.6 + (dx / dt) * 0.4;
    g.v.y = g.v.y * 0.6 + (dy / dt) * 0.4;
    this.push({ k: "scroll", dx: -dx * SCROLL_GAIN, dy: -dy * SCROLL_GAIN });
  }

  /** Keeps scrolling after a flick, slowing down, like iPadOS. */
  glide(v) {
    this.stopGlide();
    if (Math.hypot(v.x, v.y) < 0.25) {
      this.push({ k: "scroll_stop" });
      return;
    }
    let last = performance.now();
    const step = (now) => {
      const dt = Math.min(50, now - last);
      last = now;
      const dx = v.x * dt;
      const dy = v.y * dt;
      if (dx || dy) this.push({ k: "scroll", dx: -dx * SCROLL_GAIN, dy: -dy * SCROLL_GAIN });
      const k = Math.pow(0.95, dt / 16);
      v = { x: v.x * k, y: v.y * k };
      if (Math.hypot(v.x, v.y) < 0.03 || !this.on) {
        this.glideFrame = null;
        this.push({ k: "scroll_stop" });
        return;
      }
      this.glideFrame = requestAnimationFrame(step);
    };
    this.glideFrame = requestAnimationFrame(step);
  }

  stopGlide() {
    if (this.glideFrame == null) return;
    cancelAnimationFrame(this.glideFrame);
    this.glideFrame = null;
    this.push({ k: "scroll_stop" });
  }

  touchMove(e) {
    const t = this.touches.get(e.pointerId);
    if (!t) return;
    const px = t.x;
    const py = t.y;
    t.x = e.clientX;
    t.y = e.clientY;
    const p = this.pos(e);
    if (this.touchMode === "touch") {
      this.push({ k: "touch", id: e.pointerId, phase: "move", x: p.x, y: p.y });
      return;
    }
    const g = this.gesture;
    if (!g) return;
    if (g.kind === "pending" && e.pointerId === g.id) {
      if (Math.hypot(t.x - t.sx, t.y - t.sy) < MOVE_SLOP) return;
      clearTimeout(g.timer);
      clearTimeout(g.armTimer);
      if (g.armed) {
        // held, then moved: a drag, pressed where the finger came down
        g.kind = "drag";
        this.move(g.start);
        this.button(0, true);
      } else {
        // a swipe: scroll, from where the finger is now (no jump)
        g.kind = "scroll";
        g.v = { x: 0, y: 0 };
        g.last = performance.now();
        return;
      }
    }
    if (g.kind === "drag" && e.pointerId === g.id) {
      this.move(p);
    } else if (g.kind === "scroll" && e.pointerId === g.id) {
      this.scrollBy(g, t.x - px, t.y - py);
    } else if (g.kind === "two") {
      const c = this.centroid();
      const dx = c.x - g.cx;
      const dy = c.y - g.cy;
      g.cx = c.x;
      g.cy = c.y;
      g.moved += Math.hypot(dx, dy);
      if (g.moved >= MOVE_SLOP) this.scrollBy(g, dx, dy);
    }
  }

  touchUp(e, cancelled) {
    const t = this.touches.get(e.pointerId);
    if (!t) return;
    this.touches.delete(e.pointerId);
    if (this.touchMode === "touch") {
      this.push({ k: "touch", id: e.pointerId, phase: cancelled ? "cancel" : "up" });
      this.flush();
      return;
    }
    const g = this.gesture;
    if (!g) return;
    if (g.kind === "pending" && e.pointerId === g.id) {
      clearTimeout(g.timer);
      clearTimeout(g.armTimer);
      if (!cancelled) this.click(g.start, 0);
    } else if (g.kind === "drag" && e.pointerId === g.id) {
      this.move(this.pos(e));
      this.button(0, false);
    } else if (g.kind === "scroll" && e.pointerId === g.id) {
      // a finger resting before lifting means no flick
      if (performance.now() - g.last > 80) g.v = { x: 0, y: 0 };
      this.glide(g.v);
    } else if (g.kind === "two") {
      if (this.touches.size > 0) {
        // keep scrolling with the fingers that are left, from where they are
        const c = this.centroid();
        g.cx = c.x;
        g.cy = c.y;
        return;
      }
      if (g.moved < MOVE_SLOP && performance.now() - g.at < TWO_TAP_MS + 300 && !cancelled) this.click(g.start, 2);
      else {
        if (performance.now() - g.last > 80) g.v = { x: 0, y: 0 };
        this.glide(g.v);
      }
    }
    if (this.touches.size === 0) this.gesture = null;
    this.flush();
  }

  // ----- keys -----
  onKey(e, down) {
    if (!this.on) return;
    // typing into the page's own fields (pairing, quality) stays there
    const tgt = e.target;
    if (tgt !== this.text && tgt instanceof HTMLElement && (tgt.isContentEditable || /^(INPUT|SELECT|TEXTAREA)$/.test(tgt.tagName))) return;
    // With the on-screen keyboard up, characters go as text (its keys may report no code,
    // or one that ignores Shift); hardware shortcuts with Ctrl, ⌘ or Alt still go as keys.
    if (tgt === this.text && e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) return;
    let code = e.code;
    if (!code || code === "Unidentified" || !KNOWN.has(code)) return; // on-screen keyboards: see onTextInput
    if (this.cmdIsCtrl && (code === "MetaLeft" || code === "MetaRight")) code = code === "MetaLeft" ? "ControlLeft" : "ControlRight";
    e.preventDefault();
    e.stopPropagation();
    this.key(code, down);
  }

  onBeforeInput(e) {
    if (!this.on) return;
    const k = { deleteContentBackward: "Backspace", deleteContentForward: "Delete", insertLineBreak: "Enter", insertParagraph: "Enter" }[e.inputType];
    if (!k) return;
    e.preventDefault();
    this.deleted = true;
    this.key(k, true);
    this.key(k, false);
  }

  onTextInput() {
    const v = this.text.value;
    if (v && this.on) {
      this.push({ k: "text", s: v });
      this.flush();
    } else if (!v && !this.deleted && this.on) {
      // a deletion the browser didn't let us cancel
      this.key("Backspace", true);
      this.key("Backspace", false);
    }
    this.deleted = false;
    this.text.value = "";
  }
}

// Keys the computer knows by position (the host's table has the same names).
const KNOWN = new Set([
  "Escape", "Minus", "Equal", "Backspace", "Tab", "BracketLeft", "BracketRight", "Enter", "ControlLeft", "Semicolon", "Quote",
  "Backquote", "ShiftLeft", "Backslash", "Comma", "Period", "Slash", "ShiftRight", "AltLeft", "Space", "CapsLock",
  "NumLock", "ScrollLock", "IntlBackslash", "IntlRo", "IntlYen", "ControlRight", "AltRight", "Home", "ArrowUp", "PageUp",
  "ArrowLeft", "ArrowRight", "End", "ArrowDown", "PageDown", "Insert", "Delete", "PrintScreen", "Pause", "MetaLeft",
  "MetaRight", "ContextMenu", "AudioVolumeMute", "AudioVolumeDown", "AudioVolumeUp", "MediaPlayPause",
  "MediaTrackPrevious", "MediaTrackNext", "MediaStop",
  ..."0123456789".split("").map((d) => `Digit${d}`),
  ..."ABCDEFGHIJKLMNOPQRSTUVWXYZ".split("").map((l) => `Key${l}`),
  ...Array.from({ length: 20 }, (_, i) => `F${i + 1}`),
  ..."0123456789".split("").map((d) => `Numpad${d}`),
  "NumpadMultiply", "NumpadSubtract", "NumpadAdd", "NumpadDecimal", "NumpadEnter", "NumpadDivide", "NumpadEqual", "NumpadComma",
]);
