import { t } from "/i18n.js";
import { $, state } from "./state.js";

export const DIM_TONE_COUNT = 8;

export async function api(path, options = {}) {
  const res = await fetch(path, {
    headers: { "Content-Type": "application/json", ...(options.headers || {}) },
    ...options,
  });
  if (!res.ok) {
    let msg = t("requestFailed", { status: res.status });
    try {
      const body = await res.json();
      if (body.error) msg = body.error;
    } catch {}
    throw new Error(msg);
  }
  if (res.status === 204) return null;
  return res.json();
}

export function setStatus(text, level = "normal", { onClick = null } = {}) {
  const el = $("status-left");
  el.textContent = text;
  state.statusClickHandler = onClick;
  el.classList.toggle("clickable", Boolean(onClick));
  const resolved = level === true ? "error" : level === false ? "normal" : level;
  const bar = el.closest(".statusbar");
  if (bar) {
    bar.classList.toggle("status-error", resolved === "error");
    bar.classList.toggle("status-warning", resolved === "warning");
  }
}

export function formatDimLabel(dim) {
  if (dim === "@aspect") return t("aspectDim");
  return dim;
}

export function formatTagValueLabel(dim, name) {
  if (dim === "@aspect") {
    if (name === "landscape") return t("aspectLandscape");
    if (name === "portrait") return t("aspectPortrait");
    if (name === "square") return t("aspectSquare");
  }
  return name;
}

export function formatTagFullLabel(full) {
  const idx = full.indexOf(":");
  if (idx < 0) return full;
  const dim = full.slice(0, idx);
  const name = full.slice(idx + 1);
  if (dim === "@aspect") {
    return `${formatDimLabel(dim)}:${formatTagValueLabel(dim, name)}`;
  }
  return full;
}

export function rebuildDimToneMap(tags) {
  const map = new Map();
  const dims = [];
  for (const tag of tags || []) {
    if (tag.dimension && tag.dimension !== "@aspect" && !dims.includes(tag.dimension)) {
      dims.push(tag.dimension);
    }
  }
  dims.sort();
  dims.forEach((dim, idx) => {
    map.set(dim, idx % DIM_TONE_COUNT);
  });
  state.dimToneMap = map;
}

export function getDimToneClass(dim) {
  if (!dim || dim === "@aspect") return "dim-tone-7";
  if (state.dimToneMap.has(dim)) {
    return `dim-tone-${state.dimToneMap.get(dim)}`;
  }
  let hash = 0;
  for (let i = 0; i < dim.length; i++) {
    hash = (hash * 31 + dim.charCodeAt(i)) >>> 0;
  }
  return `dim-tone-${hash % DIM_TONE_COUNT}`;
}

export function formatSize(bytes) {
  if (bytes == null) return "-";
  const kb = 1024;
  const mb = kb * 1024;
  const gb = mb * 1024;
  if (bytes >= gb) return (bytes / gb).toFixed(2) + " GB";
  if (bytes >= mb) return (bytes / mb).toFixed(1) + " MB";
  if (bytes >= kb) return (bytes / kb).toFixed(1) + " KB";
  return bytes + " B";
}

export function formatDuration(sec) {
  if (sec == null || Number.isNaN(sec)) return "-";
  const total = Math.floor(sec);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
}

export function formatDurationRangeLabel(minSec, maxSec) {
  const hasMin = minSec != null;
  const hasMax = maxSec != null;
  if (!hasMin && !hasMax) return "";
  if (!hasMin) return `≤ ${formatDuration(maxSec)}`;
  if (!hasMax) return `≥ ${formatDuration(minSec)}`;
  return `${formatDuration(minSec)}–${formatDuration(maxSec)}`;
}

export function escapeHtml(str) {
  return String(str ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

export function splitTagInput(raw) {
  return raw
    .split(/[\s,，;；]+/)
    .map((s) => s.trim())
    .filter(Boolean);
}

export function isLocalBrowserHost() {
  const h = (window.location.hostname || "").toLowerCase();
  return h === "127.0.0.1" || h === "localhost" || h === "::1" || h === "[::1]";
}

export async function copyTextToClipboard(text) {
  if (navigator.clipboard && window.isSecureContext) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {}
  }
  const ta = document.createElement("textarea");
  ta.value = text;
  ta.setAttribute("readonly", "");
  ta.style.position = "fixed";
  ta.style.opacity = "0";
  document.body.appendChild(ta);
  ta.select();
  let ok = false;
  try {
    ok = document.execCommand("copy");
  } catch {}
  document.body.removeChild(ta);
  return ok;
}
