// Shows the computer's screen: H.264 frames from the host, decoded with WebCodecs and
// drawn on a canvas. Each binary message is one access unit in Annex B form after a
// 14-byte header ([u8 type][u8 flags][u32 seq][u64 capture µs], big-endian).
//
// The decoder is configured in "avc" form (avcC description + length-prefixed NAL
// units), which every browser with WebCodecs accepts, instead of relying on Annex B
// support, which differs between browsers.

const HEADER = 14;

export function webCodecsAvailable() {
  return typeof VideoDecoder === "function" && typeof EncodedVideoChunk === "function";
}

/** Splits an Annex B buffer into NAL units (views, no copies). */
export function nalUnits(b) {
  const out = [];
  let i = 0;
  let start = -1;
  while (i + 2 < b.length) {
    if (b[i] === 0 && b[i + 1] === 0 && (b[i + 2] === 1 || (b[i + 2] === 0 && i + 3 < b.length && b[i + 3] === 1))) {
      const sc = b[i + 2] === 1 ? 3 : 4;
      if (start >= 0) out.push(b.subarray(start, trimZeros(b, start, i)));
      i += sc;
      start = i;
    } else {
      i++;
    }
  }
  if (start >= 0 && start < b.length) out.push(b.subarray(start));
  return out;
}

function trimZeros(b, start, end) {
  while (end > start && b[end - 1] === 0) end--;
  return end;
}

/** avcC box contents for one SPS and one PPS. */
export function avcC(sps, pps) {
  const out = new Uint8Array(11 + sps.length + pps.length);
  out.set([1, sps[1], sps[2], sps[3], 0xff, 0xe1, sps.length >> 8, sps.length & 0xff], 0);
  out.set(sps, 8);
  let o = 8 + sps.length;
  out.set([1, pps.length >> 8, pps.length & 0xff], o);
  out.set(pps, o + 3);
  return out;
}

const hex = (n) => n.toString(16).padStart(2, "0").toUpperCase();
const same = (a, b) => a && b && a.length === b.length && a.every((v, i) => v === b[i]);

export class Player {
  /**
   * @param {HTMLCanvasElement} canvas
   * @param {{needKey: () => void, error: (msg: string) => void, firstFrame: () => void}} cb
   */
  constructor(canvas, cb) {
    this.canvas = canvas;
    this.ctx = canvas.getContext("2d", { alpha: false, desynchronized: true });
    this.cb = cb;
    this.decoder = null;
    this.sps = null;
    this.pps = null;
    this.waitKey = true;
    this.latest = null;
    this.latestT0 = 0;
    this.drawPending = false;
    this.inflight = new Map(); // seq → arrival time
    this.info = null;
    this.gotFirst = false;
    this.resetStats();
    this.statsTimer = null;
  }

  resetStats() {
    this.s = { decoded: 0, dropped: 0, bytes: 0, decodeSum: 0, decodeN: 0, displaySum: 0, displayN: 0, frames: 0 };
    this.total = { decoded: 0, dropped: 0 };
    this.last = { fps: 0, kbps: 0, decode_ms: 0, display_ms: 0 };
  }

  /** New stream format from the host (MirrorStarted). */
  start(info) {
    this.info = info;
    this.gotFirst = false;
    this.waitKey = true;
    this.sps = null; // reconfigure at the next keyframe
    if (!this.statsTimer) this.statsTimer = setInterval(() => this.roll(), 1000);
  }

  stop() {
    clearInterval(this.statsTimer);
    this.statsTimer = null;
    this.closeDecoder();
    this.latest?.close();
    this.latest = null;
    this.info = null;
    this.gotFirst = false;
    this.inflight.clear();
  }

  closeDecoder() {
    if (this.decoder && this.decoder.state !== "closed") {
      try {
        this.decoder.close();
      } catch {}
    }
    this.decoder = null;
  }

  async configure(sps, pps) {
    const codec = `avc1.${hex(sps[1])}${hex(sps[2])}${hex(sps[3])}`;
    const config = { codec, description: avcC(sps, pps), optimizeForLatency: true };
    try {
      const sup = await VideoDecoder.isConfigSupported(config);
      if (!sup.supported) {
        this.cb.error(`This device can't decode the stream (${codec}). Try a lower quality preset.`);
        return false;
      }
    } catch {}
    this.closeDecoder();
    this.decoder = new VideoDecoder({
      output: (f) => this.output(f),
      error: (e) => {
        console.warn("decoder error", e);
        this.total.dropped++;
        this.s.dropped++;
        this.decoder = null;
        this.sps = null;
        this.waitKey = true;
        this.cb.needKey();
      },
    });
    this.decoder.configure(config);
    this.sps = sps.slice();
    this.pps = pps.slice();
    return true;
  }

  /** One binary message from the host. */
  frame(buf) {
    const dv = new DataView(buf);
    if (buf.byteLength <= HEADER || dv.getUint8(0) !== 1) return;
    const key = (dv.getUint8(1) & 1) === 1;
    const seq = dv.getUint32(2);
    const arrived = performance.now();
    this.s.bytes += buf.byteLength;
    const nals = nalUnits(new Uint8Array(buf, HEADER));
    if (key) {
      const sps = nals.find((n) => (n[0] & 0x1f) === 7);
      const pps = nals.find((n) => (n[0] & 0x1f) === 8);
      if (sps && pps && (!this.decoder || !same(sps, this.sps) || !same(pps, this.pps))) {
        // configure() is async only for the support check; keep frame order by
        // decoding this keyframe after it finishes and dropping deltas until then.
        this.waitKey = true;
        this.configure(sps, pps).then((ok) => ok && this.decode(nals, true, seq, arrived));
        return;
      }
    }
    if (!this.decoder || this.decoder.state !== "configured") return this.drop(false);
    if (this.waitKey && !key) return this.drop(false);
    // Falling behind: skip to the next keyframe rather than build up delay.
    if (!key && this.decoder.decodeQueueSize > 4) {
      this.waitKey = true;
      this.cb.needKey();
      return this.drop(true);
    }
    this.decode(nals, key, seq, arrived);
  }

  drop(count) {
    if (count) {
      this.s.dropped++;
      this.total.dropped++;
    }
  }

  decode(nals, key, seq, arrived) {
    if (!this.decoder || this.decoder.state !== "configured") return;
    // Length-prefixed NAL units without SPS/PPS/AUD (they're in the description).
    const keep = nals.filter((n) => {
      const t = n[0] & 0x1f;
      return t !== 7 && t !== 8 && t !== 9;
    });
    let len = 0;
    for (const n of keep) len += 4 + n.length;
    const data = new Uint8Array(len);
    let o = 0;
    for (const n of keep) {
      data[o] = n.length >>> 24;
      data[o + 1] = (n.length >> 16) & 0xff;
      data[o + 2] = (n.length >> 8) & 0xff;
      data[o + 3] = n.length & 0xff;
      data.set(n, o + 4);
      o += 4 + n.length;
    }
    try {
      this.decoder.decode(new EncodedVideoChunk({ type: key ? "key" : "delta", timestamp: seq, data }));
      this.waitKey = false;
      this.inflight.set(seq, arrived);
      if (this.inflight.size > 120) this.inflight.delete(this.inflight.keys().next().value);
    } catch (e) {
      console.warn("decode failed", e);
      this.waitKey = true;
      this.cb.needKey();
      this.drop(true);
    }
  }

  output(frame) {
    const t0 = this.inflight.get(frame.timestamp);
    this.inflight.delete(frame.timestamp);
    const now = performance.now();
    if (t0 !== undefined) {
      this.s.decodeSum += now - t0;
      this.s.decodeN++;
    }
    this.s.decoded++;
    this.total.decoded++;
    if (this.latest) {
      // a newer frame arrived before the last one was drawn
      this.latest.close();
    }
    this.latest = frame;
    this.latestT0 = t0 ?? now;
    if (!this.drawPending) {
      this.drawPending = true;
      requestAnimationFrame(() => this.draw());
    }
  }

  draw() {
    this.drawPending = false;
    const f = this.latest;
    if (!f) return;
    this.latest = null;
    const w = f.displayWidth;
    const h = f.displayHeight;
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w;
      this.canvas.height = h;
    }
    this.ctx.drawImage(f, 0, 0, w, h);
    f.close();
    this.s.frames++;
    this.s.displaySum += performance.now() - this.latestT0;
    this.s.displayN++;
    if (!this.gotFirst) {
      this.gotFirst = true;
      this.cb.firstFrame();
    }
  }

  roll() {
    const s = this.s;
    this.last = {
      fps: s.decoded,
      kbps: Math.round((s.bytes * 8) / 1000),
      decode_ms: s.decodeN ? +(s.decodeSum / s.decodeN).toFixed(1) : 0,
      display_ms: s.displayN ? +(s.displaySum / s.displayN).toFixed(1) : 0,
      drawn: s.frames,
    };
    this.s = { decoded: 0, dropped: 0, bytes: 0, decodeSum: 0, decodeN: 0, displaySum: 0, displayN: 0, frames: 0 };
  }

  /** Numbers for the host (ClientStats). */
  stats() {
    return {
      fps: this.last.fps,
      decode_ms: this.last.decode_ms,
      display_ms: this.last.display_ms,
      decoded: this.total.decoded,
      dropped: this.total.dropped,
      kbps: this.last.kbps,
      width: this.canvas.width,
      height: this.canvas.height,
    };
  }
}
