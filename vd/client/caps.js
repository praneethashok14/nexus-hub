// Measures what this device can do. Nothing here is assumed: every value comes from a
// browser API, and is null when the browser doesn't say.

export function platform() {
  const ua = navigator.userAgent;
  const touch = navigator.maxTouchPoints || 0;
  if (/OculusBrowser|Quest/i.test(ua)) return { platform: "Meta Quest", form: "headset" };
  if (/iPhone|iPod/.test(ua)) return { platform: "iOS", form: "phone" };
  if (/iPad/.test(ua) || (/Macintosh/.test(ua) && touch > 1)) return { platform: "iPadOS", form: "tablet" };
  if (/Android/.test(ua)) return { platform: "Android", form: /Mobile/.test(ua) ? "phone" : "tablet" };
  if (/Windows/.test(ua)) return { platform: "Windows", form: "desktop" };
  if (/Macintosh|Mac OS X/.test(ua)) return { platform: "macOS", form: "desktop" };
  if (/CrOS/.test(ua)) return { platform: "ChromeOS", form: "desktop" };
  if (/Linux/.test(ua)) return { platform: "Linux", form: touch > 1 && Math.min(screen.width, screen.height) < 900 ? "tablet" : "desktop" };
  return { platform: "Unknown", form: "unknown" };
}

export function defaultName() {
  const { platform: p, form } = platform();
  if (p === "iOS") return "iPhone";
  if (p === "iPadOS") return "iPad";
  if (p === "Android") return form === "phone" ? "Android phone" : "Android tablet";
  if (p === "Windows") return "Windows PC";
  if (p === "macOS") return "Mac";
  if (p === "Meta Quest") return "Meta Quest";
  if (p === "Linux") return "Linux computer";
  return "Browser";
}

function browserName() {
  const ua = navigator.userAgent;
  if (/OculusBrowser/.test(ua)) return "Meta Quest Browser";
  if (/Edg\//.test(ua)) return "Edge";
  if (/Firefox\//.test(ua)) return "Firefox";
  if (/SamsungBrowser/.test(ua)) return "Samsung Internet";
  if (/Chrome\//.test(ua) || /CriOS/.test(ua)) return "Chrome";
  if (/Safari\//.test(ua)) return "Safari";
  return "Browser";
}

const CODECS = {
  h264: { webcodecs: "avc1.640033", mime: 'video/mp4; codecs="avc1.640033"' },
  hevc: { webcodecs: "hvc1.1.6.L123.B0", mime: 'video/mp4; codecs="hvc1.1.6.L123.B0"' },
  av1: { webcodecs: "av01.0.08M.08", mime: 'video/mp4; codecs="av01.0.08M.08"' },
  vp9: { webcodecs: "vp09.00.40.08", mime: 'video/webm; codecs="vp09.00.40.08"' },
};

async function decodeSupport(w, h) {
  const out = {};
  for (const [name, c] of Object.entries(CODECS)) {
    const r = { webcodecs: null, smooth: null, power_efficient: null };
    if ("VideoDecoder" in window) {
      try {
        r.webcodecs = (await VideoDecoder.isConfigSupported({ codec: c.webcodecs, codedWidth: w, codedHeight: h })).supported === true;
      } catch {
        r.webcodecs = false;
      }
    }
    if (navigator.mediaCapabilities?.decodingInfo) {
      try {
        const info = await navigator.mediaCapabilities.decodingInfo({
          type: "file",
          video: { contentType: c.mime, width: w, height: h, bitrate: 20_000_000, framerate: 60 },
        });
        if (info.supported) {
          r.smooth = info.smooth;
          r.power_efficient = info.powerEfficient; // usually means hardware decoding
        } else {
          r.smooth = false;
        }
      } catch {
        /* the browser doesn't know this codec string */
      }
    }
    out[name] = r;
  }
  return out;
}

function webrtcCodecs() {
  try {
    const caps = RTCRtpReceiver.getCapabilities?.("video");
    if (!caps) return null;
    return [...new Set(caps.codecs.map((c) => c.mimeType.replace("video/", "")).filter((m) => !/rtx|red|ulpfec|flexfec/i.test(m)))];
  } catch {
    return null;
  }
}

/** Frames per second of the display, measured over ~40 animation frames. */
export function measureRefresh() {
  return new Promise((resolve) => {
    if (document.visibilityState !== "visible") return resolve(null);
    const times = [];
    const step = (t) => {
      times.push(t);
      if (times.length < 41) requestAnimationFrame(step);
      else {
        const d = [];
        for (let i = 1; i < times.length; i++) d.push(times[i] - times[i - 1]);
        d.sort((a, b) => a - b);
        const median = d[Math.floor(d.length / 2)];
        resolve(median > 0 ? Math.round(1000 / median) : null);
      }
    };
    requestAnimationFrame(step);
    setTimeout(() => resolve(null), 3000);
  });
}

export async function batteryManager() {
  try {
    return navigator.getBattery ? await navigator.getBattery() : null;
  } catch {
    return null;
  }
}

export function network() {
  const c = navigator.connection;
  if (!c) return null;
  return { type: c.type ?? null, effective_type: c.effectiveType ?? null, downlink_mbps: c.downlink ?? null };
}

export function screenInfo() {
  const dpr = window.devicePixelRatio || 1;
  return {
    width: Math.round(screen.width * dpr),
    height: Math.round(screen.height * dpr),
    css_width: screen.width,
    css_height: screen.height,
    dpr,
    orientation: screen.orientation?.type ?? null,
  };
}

export async function measureCaps() {
  const p = platform();
  const scr = screenInfo();
  const mq = (q) => window.matchMedia(q).matches;
  let spatial = false;
  try {
    spatial = navigator.xr ? await navigator.xr.isSessionSupported("immersive-vr") : false;
  } catch {
    spatial = false;
  }
  const b = await batteryManager();
  return {
    form: p.form,
    browser: browserName(),
    screen: scr,
    input: {
      touch_points: navigator.maxTouchPoints || 0,
      pointer: mq("(any-pointer: fine)") ? "fine" : mq("(any-pointer: coarse)") ? "coarse" : "none",
      hover: mq("(any-hover: hover)"),
      gamepad: typeof navigator.getGamepads === "function",
    },
    video: {
      webcodecs: "VideoDecoder" in window,
      webrtc: "RTCPeerConnection" in window,
      webrtc_codecs: webrtcCodecs(),
      decode: await decodeSupport(Math.max(scr.width, 1280), Math.max(scr.height, 720)),
    },
    display: {
      refresh_hz: await measureRefresh(),
      fullscreen: !!(document.documentElement.requestFullscreen || document.documentElement.webkitRequestFullscreen),
      wake_lock: "wakeLock" in navigator,
      hdr: mq("(dynamic-range: high)"),
    },
    spatial,
    battery: b ? { level: Math.round(b.level * 100), charging: b.charging } : null,
    network: network(),
    standalone: mq("(display-mode: standalone)") || navigator.standalone === true,
    secure_context: window.isSecureContext,
  };
}
