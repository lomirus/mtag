import { t } from "/i18n.js";
import { $, state } from "./state.js";

export function buildUrlFromState() {
  const params = new URLSearchParams();
  if (state.rootId != null && state.roots.length > 1) {
    params.set("root", String(state.rootId));
  }
  if (state.folderId != null) params.set("folder", String(state.folderId));
  if (state.mode === "untagged") params.set("mode", "untagged");
  if (state.query.trim()) params.set("q", state.query.trim());
  for (const tag of state.tagsAll) params.append("tag", tag);
  for (const ex of state.tagsExclude) params.append("exclude", ex);
  if (state.minDurationSec != null) params.set("min_dur", String(state.minDurationSec));
  if (state.maxDurationSec != null) params.set("max_dur", String(state.maxDurationSec));
  if (state.sortBy && state.sortBy !== "episode") params.set("sort", state.sortBy);
  if (state.sortDir && !(state.sortBy === "episode" && state.sortDir === "asc")) {
    params.set("dir", state.sortDir);
  }
  const qs = params.toString();
  return qs ? `/?${qs}` : "/";
}

export function syncCollapseButton() {
  const btn = $("btn-collapse-series");
  if (!btn) return;
  btn.classList.toggle("active", state.collapseSeries);
  btn.setAttribute("aria-pressed", state.collapseSeries ? "true" : "false");
  btn.dataset.tooltip = state.collapseSeries
    ? t("collapseSeriesOnTooltip")
    : t("collapseSeriesOffTooltip");
}

export function loadViewPrefs() {
  try {
    const savedView = localStorage.getItem("mtag_view");
    if (savedView === "grid" || savedView === "list") {
      state.view = savedView;
    }
    const savedCollapse = localStorage.getItem("mtag_collapse_series");
    if (savedCollapse === "0" || savedCollapse === "1") {
      state.collapseSeries = savedCollapse === "1";
    }
    const savedDimPrefs = localStorage.getItem("mtag_dim_collapse");
    if (savedDimPrefs) {
      const parsed = JSON.parse(savedDimPrefs);
      if (parsed && typeof parsed === "object") {
        state.dimCollapsePrefs = parsed;
      }
    }
  } catch {}
  syncCollapseButton();
  $("btn-view-list").classList.toggle("active", state.view === "list");
  $("btn-view-grid").classList.toggle("active", state.view === "grid");
}

export function syncUrl({ replace = false, leavingFolderId = null, prevSelection = null } = {}) {
  const target = buildUrlFromState();
  const current = window.location.pathname + window.location.search;
  if (current === target) return;
  if (replace) {
    history.replaceState({ navKey: state.navKey }, "", target);
  } else {
    // Save current scroll & selection before navigating away
    const contentEl = $("content-area");
    if (contentEl) {
      state.scrollMemory.set(state.navKey, contentEl.scrollTop);
    }
    state.selectionMemory.set(
      state.navKey,
      prevSelection || {
        fileId: leavingFolderId != null ? null : state.selectedFileId,
        folderId: leavingFolderId != null ? leavingFolderId : state.selectedFolderId,
      }
    );
    const nextKey = `nav_${++state.navSeq}`;
    state.navKey = nextKey;
    state.pendingScrollTop = 0;
    history.pushState({ navKey: nextKey }, "", target);
  }
}

export function applyStateFromUrl() {
  const params = new URLSearchParams(window.location.search);
  const rRaw = params.get("root");
  if (rRaw !== null && rRaw !== "" && !Number.isNaN(Number(rRaw))) {
    state.rootId = Number(rRaw);
  } else if (state.roots.length > 0 && state.rootId == null) {
    state.rootId = state.roots[0].id;
  }

  const fRaw = params.get("folder");
  const fid = fRaw !== null && fRaw !== "" && !Number.isNaN(Number(fRaw)) ? Number(fRaw) : null;
  state.folderId = fid;

  const modeRaw = params.get("mode");
  if (modeRaw === "untagged") {
    state.mode = "untagged";
  } else if (fid != null) {
    state.mode = "folder";
  } else {
    state.mode = "all";
  }

  state.query = params.get("q") || "";
  state.tagsAll = params.getAll("tag").filter(Boolean);
  state.tagsExclude = params.getAll("exclude").filter(Boolean);
  const parseDur = (raw) => {
    if (raw === null || raw === "") return null;
    const n = Number(raw);
    return Number.isFinite(n) && n >= 0 ? n : null;
  };
  state.minDurationSec = parseDur(params.get("min_dur"));
  state.maxDurationSec = parseDur(params.get("max_dur"));
  state.sortBy = params.get("sort") || "episode";
  state.sortDir = params.get("dir") === "desc" ? "desc" : "asc";
  state.selectedFileId = null;
  state.selectedFile = null;
  state.selectedFolderId = null;

  // Sync topbar controls
  $("search-input").value = state.query;
}

export function saveActiveRootPref(rootId) {
  try {
    if (rootId != null) {
      localStorage.setItem("mtag_active_root", String(rootId));
    } else {
      localStorage.removeItem("mtag_active_root");
    }
  } catch {}
}

export function resolveActiveRoot(roots) {
  if (!roots.length) return null;
  if (state.rootId != null && roots.some((r) => r.id === state.rootId)) {
    return state.rootId;
  }
  try {
    const saved = Number(localStorage.getItem("mtag_active_root"));
    if (saved && roots.some((r) => r.id === saved)) {
      return saved;
    }
  } catch {}
  return roots[0].id;
}

export function expandFolderAncestors(folderId) {
  const byId = new Map(state.folders.map((d) => [d.id, d]));
  let cur = byId.get(folderId) || null;
  let guard = 0;
  let changed = false;
  while (cur && cur.parent_id != null && guard < 128) {
    if (!state.expandedFolders.has(cur.parent_id)) {
      state.expandedFolders.add(cur.parent_id);
      changed = true;
    }
    cur = byId.get(cur.parent_id) || null;
    guard += 1;
  }
  return changed;
}
