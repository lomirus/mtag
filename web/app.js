import { LANGUAGES, applyStaticI18n, getLang, setLang, t } from "/i18n.js";

const state = {
  mode: "all", // all | untagged | folder
  rootId: null,
  folderId: null,
  query: "",
  tagsAll: [],
  tagsExclude: [],
  collapseSeries: true,
  sortBy: "episode",
  sortDir: "asc",
  view: "list", // list | grid
  doubleClickAction: "web", // web | system
  hideFilteredTags: false,
  lanShare: false,
  networkInfo: null,
  lanSwitching: false,
  lanRemoteClosed: false,

  roots: [],
  folders: [],
  expandedFolders: new Set(),
  dimCollapsePrefs: {}, // `${rootId}:${dim}` -> boolean (true = collapsed)
  expandedMoreDims: new Set(), // `${rootId}:${dim}` -> show all items beyond initial cap
  tags: [],
  facetTags: null,
  dimToneMap: new Map(),
  rootRules: [],
  lastCheckReport: null,
  healthCheckTimer: null,
  healthCheckReqId: 0,
  statusClickHandler: null,
  stats: null,
  browseData: null,

  selectedFileId: null,
  selectedFile: null,
  selectedFolderId: null,
  highlightFolderTagId: null,
  playingFileId: null,
  editingRootId: null,

  dirBrowserOpen: false,
  dirBrowserCurrent: "",
  dirBrowserParent: null,
  dirBrowserReqId: 0,

  scanPollTimer: null,
  scanRefreshTick: 0,
  lastScanRunning: false,
  browseReqId: 0,
  dimOrderSeq: 0,

  navSeq: 0,
  navKey: "nav_0",
  scrollMemory: new Map(),
  selectionMemory: new Map(),
  pendingScrollTop: null,
  pendingSelection: null,
  renderObserver: null,
  renderGen: 0,
};

const $ = (id) => document.getElementById(id);

async function api(path, options = {}) {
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

function setStatus(text, level = "normal", { onClick = null } = {}) {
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

function formatDimLabel(dim) {
  if (dim === "@aspect") return t("aspectDim");
  return dim;
}

function formatTagValueLabel(dim, name) {
  if (dim === "@aspect") {
    if (name === "landscape") return t("aspectLandscape");
    if (name === "portrait") return t("aspectPortrait");
    if (name === "square") return t("aspectSquare");
  }
  return name;
}

function formatTagFullLabel(full) {
  const idx = full.indexOf(":");
  if (idx < 0) return full;
  const dim = full.slice(0, idx);
  const name = full.slice(idx + 1);
  if (dim === "@aspect") {
    return `${formatDimLabel(dim)}:${formatTagValueLabel(dim, name)}`;
  }
  return full;
}

const DIM_TONE_COUNT = 8;

function rebuildDimToneMap(tags) {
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

function getDimToneClass(dim) {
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

function formatSize(bytes) {
  if (bytes == null) return "-";
  const kb = 1024;
  const mb = kb * 1024;
  const gb = mb * 1024;
  if (bytes >= gb) return (bytes / gb).toFixed(2) + " GB";
  if (bytes >= mb) return (bytes / mb).toFixed(1) + " MB";
  if (bytes >= kb) return (bytes / kb).toFixed(1) + " KB";
  return bytes + " B";
}

function formatDuration(sec) {
  if (sec == null || Number.isNaN(sec)) return "-";
  const total = Math.floor(sec);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
}

function escapeHtml(str) {
  return String(str ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function hasActiveFilters() {
  return Boolean(
    state.query.trim() ||
    state.tagsAll.length > 0 ||
    state.tagsExclude.length > 0 ||
    state.mode === "untagged"
  );
}

// --- Browser History & URL state synchronization ---

function buildUrlFromState() {
  const params = new URLSearchParams();
  if (state.rootId != null && state.roots.length > 1) {
    params.set("root", String(state.rootId));
  }
  if (state.folderId != null) params.set("folder", String(state.folderId));
  if (state.mode === "untagged") params.set("mode", "untagged");
  if (state.query.trim()) params.set("q", state.query.trim());
  for (const tag of state.tagsAll) params.append("tag", tag);
  for (const ex of state.tagsExclude) params.append("exclude", ex);
  if (state.sortBy && state.sortBy !== "episode") params.set("sort", state.sortBy);
  if (state.sortDir && !(state.sortBy === "episode" && state.sortDir === "asc")) {
    params.set("dir", state.sortDir);
  }
  const qs = params.toString();
  return qs ? `/?${qs}` : "/";
}

function syncCollapseButton() {
  const btn = $("btn-collapse-series");
  if (!btn) return;
  btn.classList.toggle("active", state.collapseSeries);
  btn.setAttribute("aria-pressed", state.collapseSeries ? "true" : "false");
  btn.dataset.tooltip = state.collapseSeries
    ? t("collapseSeriesOnTooltip")
    : t("collapseSeriesOffTooltip");
}

function loadViewPrefs() {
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

function syncUrl({ replace = false, leavingFolderId = null, prevSelection = null } = {}) {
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

function applyStateFromUrl() {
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
  state.sortBy = params.get("sort") || "episode";
  state.sortDir = params.get("dir") === "desc" ? "desc" : "asc";
  state.selectedFileId = null;
  state.selectedFile = null;
  state.selectedFolderId = null;

  // Sync topbar controls
  $("search-input").value = state.query;
}

// --- Data loading ---

async function loadSettings() {
  try {
    const s = await api("/api/settings");
    if (s?.language) {
      setLang(s.language);
    }
    if (s?.double_click_action === "system" || s?.double_click_action === "web") {
      state.doubleClickAction = s.double_click_action;
    }
    if (typeof s?.hide_filtered_tags === "boolean") {
      state.hideFilteredTags = s.hide_filtered_tags;
    }
    if (typeof s?.lan_share === "boolean") {
      state.lanShare = s.lan_share;
    }
  } catch {
    applyStaticI18n();
  }
  await loadNetworkInfo();
  syncSettingsControls();
  syncCollapseButton();
}

async function loadNetworkInfo() {
  try {
    const info = await api("/api/network");
    state.networkInfo = info;
    state.lanRemoteClosed = false;
    if (typeof info?.lan_share === "boolean") {
      state.lanShare = info.lan_share;
    }
    return info;
  } catch {
    return null;
  }
}

async function saveSettingsToServer() {
  return api("/api/settings", {
    method: "PUT",
    body: JSON.stringify({
      language: getLang(),
      double_click_action: state.doubleClickAction,
      hide_filtered_tags: state.hideFilteredTags,
      lan_share: state.lanShare,
    }),
  });
}

function isLocalBrowserHost() {
  const h = (window.location.hostname || "").toLowerCase();
  return h === "127.0.0.1" || h === "localhost" || h === "::1" || h === "[::1]";
}

async function copyTextToClipboard(text) {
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

async function waitForLanSwitch(desiredLanShare) {
  const maxAttempts = 16;
  for (let i = 0; i < maxAttempts; i++) {
    await new Promise((r) => setTimeout(r, i === 0 ? 120 : 150));
    try {
      const info = await api("/api/network");
      state.networkInfo = info;
      state.lanRemoteClosed = false;
      if (typeof info?.lan_share === "boolean") {
        state.lanShare = info.lan_share;
      }
      if (!info.switching && (info.host_override || info.lan_accessible === desiredLanShare || info.last_error)) {
        return info;
      }
    } catch {
      // If we disabled LAN sharing from a non-loopback client, the remote socket is expected to close.
      if (!desiredLanShare && !isLocalBrowserHost() && i >= 3) {
        state.lanRemoteClosed = true;
        if (state.networkInfo) {
          state.networkInfo = {
            ...state.networkInfo,
            lan_share: false,
            lan_accessible: false,
            lan_urls: [],
            switching: false,
          };
        }
        return state.networkInfo;
      }
    }
  }
  return await loadNetworkInfo();
}

function saveActiveRootPref(rootId) {
  try {
    if (rootId != null) {
      localStorage.setItem("mtag_active_root", String(rootId));
    } else {
      localStorage.removeItem("mtag_active_root");
    }
  } catch {}
}

function resolveActiveRoot(roots) {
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

async function refreshMeta() {
  const roots = await api("/api/roots");
  state.roots = roots;

  // If landed directly on a ?folder=<id> link without ?root=, infer its owning root
  if (state.rootId == null && state.folderId != null && roots.length > 0) {
    const allFolders = await api("/api/folders");
    const targetFolder = allFolders.find((f) => f.id === state.folderId);
    if (targetFolder) {
      state.rootId = targetFolder.root_id;
    }
  }

  const resolvedRootId = resolveActiveRoot(roots);
  const rootChanged = resolvedRootId !== state.rootId;
  state.rootId = resolvedRootId;
  saveActiveRootPref(state.rootId);

  if (state.rootId == null) {
    state.stats = { root_count: 0, folder_count: 0, file_count: 0, untagged_count: 0 };
    state.folders = [];
    state.tags = [];
    state.facetTags = [];
    state.rootRules = [];
    $("stat-all").textContent = "0";
    $("stat-untagged").textContent = "0";
    renderRootSwitcher();
    renderFolderTree();
    renderTagFacets();
    renderTagSuggestions();
    renderSettingsRoots();
    renderSettingsRootOptions();
    return;
  }

  const rootQ = `?root_id=${encodeURIComponent(state.rootId)}`;
  const [stats, folders, tags, rules] = await Promise.all([
    api(`/api/stats${rootQ}`),
    api(`/api/folders${rootQ}`),
    api(`/api/tags${rootQ}`),
    api(`/api/roots/${state.rootId}/rules`).catch(() => []),
  ]);
  state.stats = stats;
  state.folders = folders;
  state.tags = tags;
  rebuildDimToneMap(tags);
  state.rootRules = Array.isArray(rules) ? rules : [];

  if (state.folderId != null && !folders.some((f) => f.id === state.folderId)) {
    state.folderId = null;
    if (state.mode === "folder") state.mode = "all";
  }

  if (rootChanged) {
    syncUrl({ replace: true });
  }

  $("stat-all").textContent = stats.file_count;
  $("stat-untagged").textContent = stats.untagged_count;

  renderRootSwitcher();
  renderFolderTree();
  if (state.facetTags === null) {
    renderTagFacets();
  }
  renderTagSuggestions();
  renderSettingsRoots();
  renderSettingsRootOptions();
}

function syncFolderTreeActive() {
  document.querySelectorAll("#folder-tree .tree-row").forEach((row) => {
    row.classList.toggle("active", Number(row.dataset.fid) === state.folderId);
  });
}

function syncTagFacetClasses() {
  document.querySelectorAll("#tag-facets .filter-chip[data-tag]").forEach((btn) => {
    const full = btn.dataset.tag;
    btn.classList.toggle("active", state.tagsAll.includes(full));
    btn.classList.toggle("excluded", state.tagsExclude.includes(full));
  });
  document.querySelectorAll("#tag-facets .dim-group[data-dim]").forEach((grp) => {
    const dim = grp.dataset.dim;
    const prefix = `${dim}:`;
    const incCount = state.tagsAll.filter((tag) => tag.startsWith(prefix)).length;
    const excCount = state.tagsExclude.filter((tag) => tag.startsWith(prefix)).length;
    const dot = grp.querySelector(".dim-active-dot");
    if (!dot) return;
    const total = incCount + excCount;
    if (total > 0) {
      dot.textContent = String(total);
      dot.classList.remove("hidden");
      dot.classList.toggle("has-exclude", incCount === 0 && excCount > 0);
    } else {
      dot.textContent = "";
      dot.classList.add("hidden");
      dot.classList.remove("has-exclude");
    }
  });
}

async function refreshContent() {
  const reqId = ++state.browseReqId;

  const params = new URLSearchParams();
  if (state.rootId != null) {
    params.set("root_id", String(state.rootId));
  }
  if (state.folderId != null) {
    params.set("folder_id", String(state.folderId));
    params.set("recursive", hasActiveFilters() ? "1" : "0");
  } else {
    params.set("recursive", "1");
  }
  if (state.query.trim()) params.set("q", state.query.trim());
  if (state.mode === "untagged") params.set("untagged", "1");
  if (state.collapseSeries) params.set("collapse_series", "1");
  params.set("sort_by", state.sortBy);
  params.set("sort_dir", state.sortDir);
  for (const tag of state.tagsAll) params.append("tag", tag);
  for (const ex of state.tagsExclude) params.append("exclude", ex);

  const contentEl = $("content-area");
  const slowTimer = setTimeout(() => {
    if (reqId === state.browseReqId) {
      contentEl.classList.add("loading");
      setStatus(t("statusLoading"));
    }
  }, 180);

  let data;
  try {
    data = await api(`/api/browse?${params.toString()}`);
  } catch (err) {
    clearTimeout(slowTimer);
    if (reqId === state.browseReqId) {
      contentEl.classList.remove("loading");
      setStatus(err.message, true);
    }
    return;
  }

  clearTimeout(slowTimer);
  if (reqId !== state.browseReqId) return;
  contentEl.classList.remove("loading");

  state.browseData = data;
  if (Array.isArray(data.facets)) {
    state.facetTags = data.facets;
  }

  // Restore selection if returning via history or breadcrumb
  if (state.pendingSelection) {
    state.selectedFileId = state.pendingSelection.fileId ?? null;
    state.selectedFolderId = state.pendingSelection.folderId ?? null;
    state.pendingSelection = null;
  }

  if (state.selectedFileId != null) {
    const found = state.browseData.files.find((f) => f.id === state.selectedFileId);
    if (found) {
      state.selectedFile = found;
    } else {
      state.selectedFileId = null;
      state.selectedFile = null;
    }
  }
  if (state.selectedFolderId != null) {
    const stillVisible =
      state.browseData.subfolders.some((d) => d.id === state.selectedFolderId) ||
      state.browseData.series_cards.some((s) => s.folder_id === state.selectedFolderId);
    if (!stillVisible) {
      state.selectedFolderId = null;
    }
  }

  // Commit all layout & content updates atomically in one frame to eliminate double-jump flicker
  const preserveTop = state.pendingScrollTop !== null ? state.pendingScrollTop : contentEl.scrollTop;
  state.pendingScrollTop = null;

  renderQuickViews();
  syncFolderTreeActive();
  renderTagFacets();
  renderBreadcrumbs();
  renderActiveFiltersBar();
  renderContentArea(preserveTop);
  renderInspector();

  contentEl.scrollTop = preserveTop;
  requestAnimationFrame(() => {
    contentEl.scrollTop = preserveTop;
    state.scrollMemory.set(state.navKey, contentEl.scrollTop);
  });

  const totalCount =
    state.browseData.subfolders.length +
    state.browseData.series_cards.length +
    state.browseData.files.length;
  setStatus(t("statusCount", { total: totalCount, files: state.browseData.files.length }));
}

function rerenderDynamicViews() {
  renderRootSwitcher();
  renderQuickViews();
  renderFolderTree();
  renderTagFacets();
  renderBreadcrumbs();
  renderActiveFiltersBar();
  renderContentArea();
  renderInspector();
  renderSettingsRoots();
  renderSettingsRootOptions();

  if (state.browseData) {
    const totalCount =
      state.browseData.subfolders.length +
      state.browseData.series_cards.length +
      state.browseData.files.length;
    setStatus(t("statusCount", { total: totalCount, files: state.browseData.files.length }));
  } else {
    setStatus(t("statusReady"));
  }
}

async function refreshAll() {
  await refreshMeta();
  await refreshContent();
  scheduleSilentHealthCheck();
}

// --- Left sidebar ---

function renderRootSwitcher() {
  const section = $("root-switcher-section");
  const select = $("select-root");
  if (!section || !select) return;

  if (state.roots.length <= 1) {
    section.classList.add("hidden");
    return;
  }

  section.classList.remove("hidden");
  select.innerHTML = state.roots
    .map(
      (r) =>
        `<option value="${r.id}" title="${escapeHtml(r.path)}">${escapeHtml(r.name)} (${r.file_count})</option>`
    )
    .join("");
  if (state.rootId != null) {
    select.value = String(state.rootId);
  }
}

async function switchRoot(newRootId, { pushHistory = true } = {}) {
  const targetId = Number(newRootId);
  if (!targetId || targetId === state.rootId) return;
  if (!state.roots.some((r) => r.id === targetId)) return;

  state.rootId = targetId;
  saveActiveRootPref(targetId);

  state.mode = "all";
  state.folderId = null;
  state.query = "";
  $("search-input").value = "";
  state.tagsAll = [];
  state.tagsExclude = [];
  state.selectedFileId = null;
  state.selectedFile = null;
  state.selectedFolderId = null;
  state.expandedFolders.clear();
  state.facetTags = null;

  syncUrl({ replace: !pushHistory });
  await refreshAll();
}

function renderQuickViews() {
  document.querySelectorAll("#quick-views .nav-item").forEach((btn) => {
    const m = btn.dataset.mode;
    const isActive = state.folderId == null && state.mode === m;
    btn.classList.toggle("active", isActive);
  });
}

function renderFolderTree() {
  const container = $("folder-tree");
  if (!state.folders.length) {
    container.innerHTML = `<div class="muted" style="padding:4px 8px;font-size:12px;">${escapeHtml(t("noFoldersYet"))}</div>`;
    return;
  }

  const childrenMap = new Map();
  for (const f of state.folders) {
    const pid = f.parent_id ?? 0;
    if (!childrenMap.has(pid)) childrenMap.set(pid, []);
    childrenMap.get(pid).push(f);
  }

  const html = [];
  function walk(parentId, depth) {
    const list = childrenMap.get(parentId) || [];
    for (const f of list) {
      const hasChildren = (childrenMap.get(f.id) || []).length > 0;
      const expanded = state.expandedFolders.has(f.id);
      const active = state.folderId === f.id;
      const indent = 6 + depth * 14;
      html.push(`
        <div class="tree-row ${active ? "active" : ""}" data-fid="${f.id}" style="padding-left:${indent}px">
          <span class="tree-caret"${hasChildren ? ` data-toggle="${f.id}"` : ""}>${hasChildren ? (expanded ? "▾" : "▸") : ""}</span>
          <span class="tree-label" title="${escapeHtml(f.rel_path || f.name)}">${escapeHtml(f.name)}</span>
          ${f.is_series ? `<span class="series-dot">${escapeHtml(t("seriesBadge"))}</span>` : ""}
          <span class="muted-count">${f.file_count}</span>
        </div>
      `);
      if (hasChildren && expanded) {
        walk(f.id, depth + 1);
      }
    }
  }
  walk(0, 0);
  container.innerHTML = html.join("");

  container.querySelectorAll(".tree-row").forEach((row) => {
    row.addEventListener("click", (e) => {
      const toggleId = e.target?.dataset?.toggle;
      const fid = Number(row.dataset.fid);
      if (toggleId) {
        e.stopPropagation();
        if (state.expandedFolders.has(fid)) state.expandedFolders.delete(fid);
        else state.expandedFolders.add(fid);
        renderFolderTree();
        return;
      }
      enterFolder(fid);
    });
  });
}

const DIM_AUTO_COLLAPSE_THRESHOLD = 12;
const DIM_VISIBLE_CAP = 20;

function dimPrefKey(dim) {
  return `${state.rootId ?? 0}:${dim}`;
}

function saveDimCollapsePrefs() {
  try {
    localStorage.setItem("mtag_dim_collapse", JSON.stringify(state.dimCollapsePrefs));
  } catch {}
}

function isDimCollapsed(dim, list) {
  const key = dimPrefKey(dim);
  if (Object.prototype.hasOwnProperty.call(state.dimCollapsePrefs, key)) {
    return Boolean(state.dimCollapsePrefs[key]);
  }
  const hasActive = list.some(
    (tag) => state.tagsAll.includes(tag.full) || state.tagsExclude.includes(tag.full)
  );
  if (hasActive) return false;
  return list.length > DIM_AUTO_COLLAPSE_THRESHOLD;
}

function renderTagFacets() {
  const container = $("tag-facets");
  const tagList = state.facetTags !== null ? state.facetTags : state.tags;
  if (!tagList.length) {
    const emptyMsg = state.tags.length > 0 ? t("noMatchingTags") : t("noTagsYet");
    container.innerHTML = `<div class="muted" style="font-size:12px;">${escapeHtml(emptyMsg)}</div>`;
    return;
  }

  const byDim = new Map();
  for (const tag of tagList) {
    if (!byDim.has(tag.dimension)) byDim.set(tag.dimension, []);
    byDim.get(tag.dimension).push(tag);
  }

  const parts = [];
  for (const [dim, list] of byDim.entries()) {
    const key = dimPrefKey(dim);
    const collapsed = isDimCollapsed(dim, list);
    const incCount = list.filter((tag) => state.tagsAll.includes(tag.full)).length;
    const excCount = list.filter((tag) => state.tagsExclude.includes(tag.full)).length;
    const activeTotal = incCount + excCount;

    let bodyHtml = "";
    if (!collapsed) {
      const showAll = state.expandedMoreDims.has(key) || list.length <= DIM_VISIBLE_CAP;
      let visibleList = list;
      let hiddenCount = 0;

      if (!showAll) {
        const top = list.slice(0, DIM_VISIBLE_CAP);
        const topSet = new Set(top.map((tag) => tag.full));
        const extraActive = list
          .slice(DIM_VISIBLE_CAP)
          .filter(
            (tag) =>
              !topSet.has(tag.full) &&
              (state.tagsAll.includes(tag.full) || state.tagsExclude.includes(tag.full))
          );
        visibleList = [...top, ...extraActive];
        hiddenCount = list.length - visibleList.length;
      }

      const chips = visibleList
        .map((tag) => {
          const isInc = state.tagsAll.includes(tag.full);
          const isExc = state.tagsExclude.includes(tag.full);
          const cls = isInc ? "active" : isExc ? "excluded" : "";
          const valLabel = formatTagValueLabel(tag.dimension, tag.name);
          const fullLabel = formatTagFullLabel(tag.full);
          return `<button type="button" class="filter-chip ${cls}" data-tag="${escapeHtml(tag.full)}" title="${escapeHtml(fullLabel)} (${tag.file_count})">${escapeHtml(valLabel)} <span class="muted-count">${tag.file_count}</span></button>`;
        })
        .join("");

      const moreBtn =
        hiddenCount > 0
          ? `<button type="button" class="filter-chip filter-chip-more" data-dim-more="${escapeHtml(dim)}">${escapeHtml(t("tagsShowMore", { count: hiddenCount }))}</button>`
          : list.length > DIM_VISIBLE_CAP
            ? `<button type="button" class="filter-chip filter-chip-more" data-dim-less="${escapeHtml(dim)}">${escapeHtml(t("tagsShowLess"))}</button>`
            : "";

      bodyHtml = `<div class="chip-group" style="padding:0 2px;">${chips}${moreBtn}</div>`;
    }

    const dimLabel = formatDimLabel(dim);
    const toneCls = getDimToneClass(dim);
    const dotHtml = dim !== "@aspect" ? `<span class="dim-color-dot ${toneCls}"></span>` : "";
    parts.push(`
      <div class="dim-group" data-dim="${escapeHtml(dim)}">
        <button type="button" class="dim-group-toggle" data-toggle-dim="${escapeHtml(dim)}" aria-expanded="${collapsed ? "false" : "true"}">
          <span class="dim-caret">${collapsed ? "▸" : "▾"}</span>
          ${dotHtml}
          <span class="dim-name" title="${escapeHtml(dimLabel)}">${escapeHtml(dimLabel)}</span>
          <span class="dim-active-dot ${activeTotal > 0 ? "" : "hidden"} ${incCount === 0 && excCount > 0 ? "has-exclude" : ""}">${activeTotal > 0 ? activeTotal : ""}</span>
          <span class="muted-count">${list.length}</span>
        </button>
        ${bodyHtml}
      </div>
    `);
  }
  container.innerHTML = parts.join("");

  container.querySelectorAll("[data-toggle-dim]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const dim = btn.dataset.toggleDim;
      const list = byDim.get(dim) || [];
      const currentlyCollapsed = isDimCollapsed(dim, list);
      state.dimCollapsePrefs[dimPrefKey(dim)] = !currentlyCollapsed;
      saveDimCollapsePrefs();
      renderTagFacets();
    });
  });

  container.querySelectorAll("[data-dim-more]").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.expandedMoreDims.add(dimPrefKey(btn.dataset.dimMore));
      renderTagFacets();
    });
  });

  container.querySelectorAll("[data-dim-less]").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.expandedMoreDims.delete(dimPrefKey(btn.dataset.dimLess));
      renderTagFacets();
    });
  });

  container.querySelectorAll(".filter-chip[data-tag]").forEach((btn) => {
    const full = btn.dataset.tag;
    btn.addEventListener("click", () => toggleTagInclude(full));
    btn.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      toggleTagExclude(full);
    });
  });
}

function renderTagSuggestions() {
  const dl = $("tag-suggestions");
  dl.innerHTML = state.tags
    .filter((tag) => tag.dimension !== "@aspect")
    .map((tag) => `<option value="${escapeHtml(tag.full)}"></option>`)
    .join("");
}

function renderBreadcrumbs() {
  const nav = $("breadcrumbs");
  const crumbs = [
    `<button type="button" class="crumb-btn ${state.folderId == null ? "current" : ""}" data-fid="">${escapeHtml(t("allFiles"))}</button>`,
  ];
  const list = state.browseData?.breadcrumbs || [];
  list.forEach((f, idx) => {
    crumbs.push(`<span class="crumb-sep">/</span>`);
    const isLast = idx === list.length - 1;
    crumbs.push(
      `<button type="button" class="crumb-btn ${isLast ? "current" : ""}" data-fid="${f.id}">${escapeHtml(f.name)}</button>`
    );
  });
  nav.innerHTML = crumbs.join("");
  nav.querySelectorAll(".crumb-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const val = btn.dataset.fid;
      const prevFolderId = state.folderId;
      if (!val) {
        state.folderId = null;
        state.mode = "all";
        state.selectedFileId = null;
        state.selectedFile = null;
        state.selectedFolderId = null;
        if (prevFolderId != null) {
          state.pendingSelection = { fileId: null, folderId: prevFolderId };
        }
        syncUrl();
        syncFolderTreeActive();
        refreshContent();
      } else {
        const targetId = Number(val);
        if (prevFolderId != null && prevFolderId !== targetId) {
          // Find the direct child of targetId along the path from prevFolderId so returning highlights it
          let child = state.folders.find((f) => f.id === prevFolderId);
          while (child && child.parent_id != null && child.parent_id !== targetId) {
            child = state.folders.find((f) => f.id === child.parent_id);
          }
          if (child && child.parent_id === targetId) {
            state.pendingSelection = { fileId: null, folderId: child.id };
          }
        }
        enterFolder(targetId);
      }
    });
  });
}

function renderActiveFiltersBar() {
  const bar = $("active-filters-bar");
  const pills = [];
  if (state.mode === "untagged") {
    pills.push(`<span class="active-pill">${escapeHtml(t("filterUntaggedOnly"))} <button data-clear="untagged">&times;</button></span>`);
  }
  for (const tag of state.tagsAll) {
    pills.push(`<span class="active-pill include">${escapeHtml(t("filterInclude", { tag: formatTagFullLabel(tag) }))} <button data-clear-inc="${escapeHtml(tag)}">&times;</button></span>`);
  }
  for (const x of state.tagsExclude) {
    pills.push(`<span class="active-pill exclude">${escapeHtml(t("filterExclude", { tag: formatTagFullLabel(x) }))} <button data-clear-exc="${escapeHtml(x)}">&times;</button></span>`);
  }
  if (state.query.trim()) {
    pills.push(`<span class="active-pill">${escapeHtml(t("filterSearch", { q: state.query.trim() }))} <button data-clear="query">&times;</button></span>`);
  }

  if (!pills.length) {
    bar.classList.add("hidden");
    bar.innerHTML = "";
    return;
  }

  bar.classList.remove("hidden");
  bar.innerHTML =
    pills.join("") +
    `<button type="button" class="clear-filters-btn" id="btn-clear-all-filters">${escapeHtml(t("clearFilters"))}</button>`;

  bar.querySelectorAll("[data-clear]").forEach((b) => {
    b.addEventListener("click", () => {
      const key = b.dataset.clear;
      if (key === "untagged") state.mode = state.folderId ? "folder" : "all";
      if (key === "query") {
        state.query = "";
        $("search-input").value = "";
      }
      syncUrl();
      refreshContent();
    });
  });
  bar.querySelectorAll("[data-clear-inc]").forEach((b) => {
    b.addEventListener("click", () => {
      state.tagsAll = state.tagsAll.filter((tag) => tag !== b.dataset.clearInc);
      syncUrl();
      syncTagFacetClasses();
      refreshContent();
    });
  });
  bar.querySelectorAll("[data-clear-exc]").forEach((b) => {
    b.addEventListener("click", () => {
      state.tagsExclude = state.tagsExclude.filter((tag) => tag !== b.dataset.clearExc);
      syncUrl();
      syncTagFacetClasses();
      refreshContent();
    });
  });
  $("btn-clear-all-filters").addEventListener("click", clearAllFilters);
}

// --- Main content pane (progressive chunked rendering + delegated events) ---

const LIST_CHUNK_SIZE = 150;
const GRID_CHUNK_SIZE = 100;

function stopContentObserver() {
  if (state.renderObserver) {
    state.renderObserver.disconnect();
    state.renderObserver = null;
  }
}

function attachLoadMoreSentinel(area, gen, onMore) {
  const sentinel = document.createElement("div");
  sentinel.className = "load-more-sentinel";
  sentinel.style.height = "1px";
  area.appendChild(sentinel);

  const observer = new IntersectionObserver(
    (entries) => {
      if (gen !== state.renderGen) {
        observer.disconnect();
        return;
      }
      if (entries.some((e) => e.isIntersecting)) {
        const hasMore = onMore();
        if (!hasMore) {
          observer.disconnect();
          sentinel.remove();
          if (state.renderObserver === observer) state.renderObserver = null;
        }
      }
    },
    { root: area, rootMargin: "500px 0px" }
  );
  observer.observe(sentinel);
  state.renderObserver = observer;
}

function renderContentArea(targetScrollTop = 0) {
  const area = $("content-area");
  const data = state.browseData;
  if (!data) return;

  stopContentObserver();
  const gen = ++state.renderGen;

  if (!state.roots.length) {
    area.innerHTML = `
      <div class="empty-state">
        <h3>${escapeHtml(t("emptyNoDirsTitle"))}</h3>
        <p>${escapeHtml(t("emptyNoDirsDesc"))}</p>
        <button type="button" class="btn-primary" id="btn-empty-add">${escapeHtml(t("addDir"))}</button>
      </div>
    `;
    $("btn-empty-add").addEventListener("click", openScanModal);
    return;
  }

  const hasItems =
    data.subfolders.length > 0 ||
    data.series_cards.length > 0 ||
    data.files.length > 0;

  if (!hasItems) {
    area.innerHTML = `
      <div class="empty-state">
        <h3>${escapeHtml(t("emptyNoMatchTitle"))}</h3>
        <p>${escapeHtml(t("emptyNoMatchDesc"))}</p>
      </div>
    `;
    return;
  }

  if (state.view === "list") {
    renderListView(area, data, gen, targetScrollTop);
  } else {
    renderGridView(area, data, gen, targetScrollTop);
  }
}

function renderTagInlineHtml(tags, hiddenTagSet = null) {
  if (!tags || !tags.length) return `<span class="muted">-</span>`;
  const visible = hiddenTagSet ? tags.filter((tag) => !hiddenTagSet.has(tag.full)) : tags;
  if (!visible.length) return `<span class="muted">-</span>`;
  return `<div class="tag-inline-list">${visible
    .map(
      (tag) =>
        `<span class="tag-badge ${getDimToneClass(tag.dimension)} ${tag.inherited ? "inherited" : ""}" title="${escapeHtml(tag.full)}">${escapeHtml(tag.name)}</span>`
    )
    .join("")}</div>`;
}

function renderListRowHtml(item, showFolderOrigin, hiddenTagSet = null) {
  if (item.kind === "folder") {
    const d = item.v;
    const selected = state.selectedFolderId === d.id;
    const thumb = d.cover_file_id
      ? `<img class="row-thumb" src="/api/thumbs/${d.cover_file_id}" alt="" loading="lazy" decoding="async" />`
      : `<span class="row-icon">📁</span>`;
    return `
      <tr class="explorer-row ${selected ? "selected" : ""}" data-folder-open="${d.id}">
        <td>
          <div class="name-cell">
            ${thumb}
            <span class="truncate">${escapeHtml(d.name)}</span>
            ${d.is_series ? `<span class="series-dot">${escapeHtml(t("seriesBadge"))}</span>` : ""}
          </div>
        </td>
        <td class="muted">${escapeHtml(t("folderKind", { count: d.file_count }))}</td>
        <td class="muted">${d.total_duration_sec > 0 ? formatDuration(d.total_duration_sec) : "-"}</td>
        <td class="muted">${d.total_size > 0 ? formatSize(d.total_size) : "-"}</td>
        <td class="tags-cell">${renderTagInlineHtml(d.tags, hiddenTagSet)}</td>
      </tr>
    `;
  }
  if (item.kind === "series") {
    const s = item.v;
    const selected = state.selectedFolderId === s.folder_id;
    const thumb = s.cover_file_id
      ? `<img class="row-thumb" src="/api/thumbs/${s.cover_file_id}" alt="" loading="lazy" decoding="async" />`
      : `<span class="row-icon">🎞</span>`;
    return `
      <tr class="explorer-row ${selected ? "selected" : ""}" data-folder-open="${s.folder_id}">
        <td>
          <div class="name-cell">
            ${thumb}
            <span class="truncate">${escapeHtml(s.name)}</span>
            <span class="series-dot">${escapeHtml(t("seriesBadgeCount", { count: s.episode_count }))}</span>
          </div>
        </td>
        <td class="muted">${escapeHtml(t("seriesCollection"))}</td>
        <td class="muted">${s.total_duration_sec > 0 ? formatDuration(s.total_duration_sec) : "-"}</td>
        <td class="muted">${formatSize(s.total_size)}</td>
        <td class="tags-cell">${renderTagInlineHtml(s.tags, hiddenTagSet)}</td>
      </tr>
    `;
  }
  const f = item.v;
  const selected = state.selectedFileId === f.id;
  const canThumb = f.has_thumb || f.media_type === "video" || f.media_type === "image";
  const icon = canThumb
    ? `<img class="row-thumb" src="/api/thumbs/${f.id}" alt="" loading="lazy" decoding="async" />`
    : `<span class="row-icon">${f.media_type === "audio" ? "♪" : "▶"}</span>`;
  const dim =
    f.width && f.height
      ? `${f.width}×${f.height}`
      : f.ext
        ? f.ext.toUpperCase()
        : "-";
  const originHtml =
    showFolderOrigin && f.folder_name
      ? `<span class="file-folder-pill" title="${escapeHtml(f.rel_path)}">${escapeHtml(f.folder_name)}</span>`
      : "";
  return `
    <tr class="explorer-row ${selected ? "selected" : ""}" data-file-id="${f.id}">
      <td>
        <div class="name-cell">
          ${icon}
          <span class="truncate" title="${escapeHtml(f.rel_path)}">${escapeHtml(f.filename)}</span>
          ${originHtml}
        </div>
      </td>
      <td class="muted">${escapeHtml(dim)}</td>
      <td class="muted">${formatDuration(f.duration_sec)}</td>
      <td class="muted">${formatSize(f.size)}</td>
      <td class="tags-cell">${renderTagInlineHtml(f.tags, hiddenTagSet)}</td>
    </tr>
  `;
}

function renderListView(area, data, gen, targetScrollTop) {
  const showFolderOrigin = state.folderId == null || hasActiveFilters();
  const hiddenTagSet =
    state.hideFilteredTags && state.tagsAll.length > 0 ? new Set(state.tagsAll) : null;
  const items = [];
  let selectedIdx = -1;
  for (const d of data.subfolders) {
    if (state.selectedFolderId === d.id) selectedIdx = items.length;
    items.push({ kind: "folder", v: d });
  }
  for (const s of data.series_cards) {
    if (state.selectedFolderId === s.folder_id) selectedIdx = items.length;
    items.push({ kind: "series", v: s });
  }
  for (const f of data.files) {
    if (state.selectedFileId === f.id) selectedIdx = items.length;
    items.push({ kind: "file", v: f });
  }

  const sortArrow = (col) => {
    const active = state.sortBy === col || (col === "episode" && state.sortBy === "name");
    if (!active) return "";
    return `<span class="sort-arrow">${state.sortDir === "asc" ? "↑" : "↓"}</span>`;
  };
  const sortCls = (col) => {
    const active = state.sortBy === col || (col === "episode" && state.sortBy === "name");
    return `sortable${active ? " sorted" : ""}`;
  };

  // Render enough rows upfront to cover viewport, restored scroll position, and restored selection
  const scrollNeed = targetScrollTop > 0 ? Math.ceil(targetScrollTop / 36) + 60 : 0;
  const selNeed = selectedIdx >= 0 ? selectedIdx + 40 : 0;
  let rendered = Math.min(items.length, Math.max(LIST_CHUNK_SIZE, scrollNeed, selNeed));

  const initialHtml = [];
  for (let i = 0; i < rendered; i++) {
    initialHtml.push(renderListRowHtml(items[i], showFolderOrigin, hiddenTagSet));
  }

  area.innerHTML = `
    <table class="explorer-table">
      <thead>
        <tr>
          <th class="${sortCls("episode")}" data-sort-col="episode" style="width:36%">${escapeHtml(t("colName"))}${sortArrow("episode")}</th>
          <th class="${sortCls("resolution")}" data-sort-col="resolution" style="width:10%">${escapeHtml(t("colSpec"))}${sortArrow("resolution")}</th>
          <th class="${sortCls("duration")}" data-sort-col="duration" style="width:8%">${escapeHtml(t("colDuration"))}${sortArrow("duration")}</th>
          <th class="${sortCls("size")}" data-sort-col="size" style="width:8%">${escapeHtml(t("colSize"))}${sortArrow("size")}</th>
          <th style="width:38%">${escapeHtml(t("colTags"))}</th>
        </tr>
      </thead>
      <tbody id="explorer-tbody">${initialHtml.join("")}</tbody>
    </table>
  `;

  if (rendered < items.length) {
    const tbody = $("explorer-tbody");
    attachLoadMoreSentinel(area, gen, () => {
      if (!tbody || rendered >= items.length) return false;
      const nextEnd = Math.min(items.length, rendered + LIST_CHUNK_SIZE);
      const chunk = [];
      for (let i = rendered; i < nextEnd; i++) {
        chunk.push(renderListRowHtml(items[i], showFolderOrigin, hiddenTagSet));
      }
      tbody.insertAdjacentHTML("beforeend", chunk.join(""));
      rendered = nextEnd;
      return rendered < items.length;
    });
  }
}

function renderGridFolderCardHtml(item) {
  if (item.kind === "folder") {
    const d = item.v;
    const selected = state.selectedFolderId === d.id;
    const thumb = d.cover_file_id
      ? `<img src="/api/thumbs/${d.cover_file_id}" alt="" loading="lazy" decoding="async" />`
      : `<span class="thumb-placeholder">📁</span>`;
    return `
      <div class="grid-card ${selected ? "selected" : ""}" data-folder-open="${d.id}">
        <div class="grid-thumb-wrap">
          ${thumb}
          <span class="thumb-corner">${escapeHtml(t("itemsUnit", { count: d.file_count }))}</span>
        </div>
        <div class="grid-card-body">
          <div class="grid-card-title" title="${escapeHtml(d.name)}">${escapeHtml(d.name)}</div>
          <div class="grid-card-meta">
            <span>${escapeHtml(d.is_series ? t("gridSeriesFolderSubtitle") : t("gridFolderSubtitle"))}</span>
            <span>${d.total_size > 0 ? formatSize(d.total_size) : ""}</span>
          </div>
        </div>
      </div>
    `;
  }
  const s = item.v;
  const selected = state.selectedFolderId === s.folder_id;
  const thumb = s.cover_file_id
    ? `<img src="/api/thumbs/${s.cover_file_id}" alt="" loading="lazy" decoding="async" />`
    : `<span class="thumb-placeholder">🎞</span>`;
  return `
    <div class="grid-card ${selected ? "selected" : ""}" data-folder-open="${s.folder_id}">
      <div class="grid-thumb-wrap">
        ${thumb}
        <span class="thumb-corner">${escapeHtml(t("itemsUnit", { count: s.episode_count }))}</span>
      </div>
      <div class="grid-card-body">
        <div class="grid-card-title" title="${escapeHtml(s.name)}">${escapeHtml(s.name)}</div>
        <div class="grid-card-meta">
          <span>${escapeHtml(t("gridSeriesSubtitle"))}</span>
          <span>${formatSize(s.total_size)}</span>
        </div>
      </div>
    </div>
  `;
}

function renderGridFileCardHtml(f) {
  const selected = state.selectedFileId === f.id;
  const canThumb = f.has_thumb || f.media_type === "video" || f.media_type === "image";
  const thumb = canThumb
    ? `<img src="/api/thumbs/${f.id}" alt="" loading="lazy" decoding="async" />`
    : `<span class="thumb-placeholder">${f.media_type === "audio" ? "♪" : "▶"}</span>`;
  const corner = f.duration_sec
    ? formatDuration(f.duration_sec)
    : f.ext
      ? f.ext.toUpperCase()
      : "";
  return `
    <div class="grid-card ${selected ? "selected" : ""}" data-file-id="${f.id}">
      <div class="grid-thumb-wrap">
        ${thumb}
        ${corner ? `<span class="thumb-corner">${escapeHtml(corner)}</span>` : ""}
      </div>
      <div class="grid-card-body">
        <div class="grid-card-title" title="${escapeHtml(f.filename)}">${escapeHtml(f.filename)}</div>
        <div class="grid-card-meta">
          <span>${f.width && f.height ? `${f.width}×${f.height}` : f.ext ? f.ext.toUpperCase() : "-"}</span>
          <span>${formatSize(f.size)}</span>
        </div>
      </div>
    </div>
  `;
}

function renderGridView(area, data, gen, targetScrollTop) {
  const folderItems = [];
  let selectedFolderIdx = -1;
  for (const d of data.subfolders) {
    if (state.selectedFolderId === d.id) selectedFolderIdx = folderItems.length;
    folderItems.push({ kind: "folder", v: d });
  }
  for (const s of data.series_cards) {
    if (state.selectedFolderId === s.folder_id) selectedFolderIdx = folderItems.length;
    folderItems.push({ kind: "series", v: s });
  }
  const files = data.files;
  let selectedFileIdx = -1;
  if (state.selectedFileId != null) {
    selectedFileIdx = files.findIndex((f) => f.id === state.selectedFileId);
  }

  const approxCols = Math.max(2, Math.floor((area.clientWidth || 800) / 190));
  const scrollNeed = targetScrollTop > 0 ? (Math.ceil(targetScrollTop / 180) + 6) * approxCols : 0;
  const totalItems = folderItems.length + files.length;
  const selNeed =
    selectedFileIdx >= 0
      ? folderItems.length + selectedFileIdx + approxCols * 4
      : selectedFolderIdx >= 0
        ? selectedFolderIdx + approxCols * 4
        : 0;
  let rendered = Math.min(totalItems, Math.max(GRID_CHUNK_SIZE, scrollNeed, selNeed));

  const sections = [];
  let foldersRendered = Math.min(folderItems.length, rendered);
  let filesRendered = Math.max(0, rendered - folderItems.length);

  if (folderItems.length) {
    const cards = [];
    for (let i = 0; i < foldersRendered; i++) {
      cards.push(renderGridFolderCardHtml(folderItems[i]));
    }
    sections.push(
      `<div class="grid-section-title">${escapeHtml(t("gridFoldersSection"))}</div><div class="media-grid" id="grid-folders-wrap">${cards.join("")}</div>`
    );
  }

  if (files.length && filesRendered > 0) {
    const cards = [];
    for (let i = 0; i < filesRendered; i++) {
      cards.push(renderGridFileCardHtml(files[i]));
    }
    sections.push(
      `<div class="grid-section-title">${escapeHtml(t("gridFilesSection"))}</div><div class="media-grid" id="grid-files-wrap">${cards.join("")}</div>`
    );
  }

  area.innerHTML = sections.join("");

  if (rendered < totalItems) {
    attachLoadMoreSentinel(area, gen, () => {
      if (rendered >= totalItems) return false;
      const target = Math.min(totalItems, rendered + GRID_CHUNK_SIZE);
      if (foldersRendered < folderItems.length) {
        const nextFolders = Math.min(folderItems.length, target);
        const fWrap = $("grid-folders-wrap");
        if (fWrap) {
          const chunk = [];
          for (let i = foldersRendered; i < nextFolders; i++) {
            chunk.push(renderGridFolderCardHtml(folderItems[i]));
          }
          fWrap.insertAdjacentHTML("beforeend", chunk.join(""));
        }
        foldersRendered = nextFolders;
      }
      const wantFiles = Math.max(0, target - folderItems.length);
      if (wantFiles > filesRendered && files.length) {
        let wrap = $("grid-files-wrap");
        if (!wrap) {
          const sentinel = area.querySelector(".load-more-sentinel");
          const html = `<div class="grid-section-title">${escapeHtml(t("gridFilesSection"))}</div><div class="media-grid" id="grid-files-wrap"></div>`;
          if (sentinel) sentinel.insertAdjacentHTML("beforebegin", html);
          else area.insertAdjacentHTML("beforeend", html);
          wrap = $("grid-files-wrap");
        }
        if (wrap) {
          const chunk = [];
          for (let i = filesRendered; i < wantFiles; i++) {
            chunk.push(renderGridFileCardHtml(files[i]));
          }
          wrap.insertAdjacentHTML("beforeend", chunk.join(""));
        }
        filesRendered = wantFiles;
      }
      rendered = foldersRendered + filesRendered;
      return rendered < totalItems;
    });
  }
}

function initContentDelegation() {
  const area = $("content-area");
  area.addEventListener("click", (e) => {
    const th = e.target.closest("th[data-sort-col]");
    if (th) {
      const col = th.dataset.sortCol;
      const isSame = state.sortBy === col || (col === "episode" && state.sortBy === "name");
      if (isSame) {
        state.sortDir = state.sortDir === "asc" ? "desc" : "asc";
      } else {
        state.sortBy = col;
        state.sortDir = col === "episode" ? "asc" : "desc";
      }
      syncUrl({ replace: true });
      refreshContent();
      return;
    }
    const folderEl = e.target.closest("[data-folder-open]");
    if (folderEl) {
      selectFolder(Number(folderEl.dataset.folderOpen));
      return;
    }
    const fileEl = e.target.closest("[data-file-id]");
    if (fileEl) {
      selectFile(Number(fileEl.dataset.fileId));
    }
  });

  area.addEventListener("dblclick", (e) => {
    const folderEl = e.target.closest("[data-folder-open]");
    if (folderEl) {
      enterFolder(Number(folderEl.dataset.folderOpen));
      return;
    }
    const fileEl = e.target.closest("[data-file-id]");
    if (fileEl) {
      const fid = Number(fileEl.dataset.fileId);
      if (state.doubleClickAction === "system") {
        api(`/api/files/${fid}/open`, { method: "POST" });
      } else {
        openPlayerModal(fid);
      }
    }
  });
}

// --- Right property inspector ---

function renderInspectorPathHtml(folderId, fallbackPath, { leafFileName = null, linkLastFolder = false } = {}) {
  const byId = new Map(state.folders.map((d) => [d.id, d]));
  const chain = [];
  let cur = byId.get(folderId) || null;
  let guard = 0;
  while (cur && guard < 128) {
    if (cur.rel_path) {
      chain.push(cur);
    }
    cur = cur.parent_id != null ? byId.get(cur.parent_id) || null : null;
    guard += 1;
  }
  chain.reverse();

  if (!chain.length) {
    if (leafFileName) return escapeHtml(leafFileName);
    return escapeHtml(fallbackPath || "/");
  }

  const parts = chain.map((d, idx) => {
    const clickable = Boolean(leafFileName) || idx < chain.length - 1 || linkLastFolder;
    if (clickable) {
      return `<button type="button" class="insp-path-link" data-locate-folder="${d.id}" title="${escapeHtml(
        t("locateFolderSegmentTitle", { folder: d.name })
      )}">${escapeHtml(d.name)}</button>`;
    }
    return `<span>${escapeHtml(d.name)}</span>`;
  });
  if (leafFileName) {
    parts.push(`<span class="insp-path-leaf">${escapeHtml(leafFileName)}</span>`);
  }
  return parts.join(`<span class="insp-path-sep">/</span>`);
}

function renderInspectorTagPill(tag, { rmAttr, highlightTagId = null }) {
  const toneCls = getDimToneClass(tag.dimension);
  if (tag.inherited) {
    const srcFolderId = tag.inherited_from_folder_id;
    const srcFolderName = tag.inherited_from_folder_name || "";
    if (srcFolderId != null) {
      const title = srcFolderName
        ? t("inheritedFromLocateTitle", { folder: srcFolderName })
        : t("inheritedLocateTitle");
      return `
        <button type="button" class="tag-removable ${toneCls} inherited tag-locate-btn" data-locate-folder="${srcFolderId}" data-locate-tag="${tag.id}" title="${escapeHtml(title)}">
          <span>${escapeHtml(tag.full)}</span>
          <span class="tag-inherited-meta">${escapeHtml(t("inheritedBadge"))} ↗</span>
        </button>
      `;
    }
    return `
      <span class="tag-removable ${toneCls} inherited" title="${escapeHtml(t("inheritedTitle"))}">
        <span>${escapeHtml(tag.full)}</span>
        <span class="tag-inherited-meta">${escapeHtml(t("inheritedBadge"))}</span>
      </span>
    `;
  }
  const highlightCls = highlightTagId != null && highlightTagId === tag.id ? " just-located" : "";
  return `
    <span class="tag-removable ${toneCls}${highlightCls}" title="${escapeHtml(t("tagSourceTitle", { source: tag.source }))}">
      <span>${escapeHtml(tag.full)}</span>
      <button type="button" ${rmAttr}="${tag.id}" title="${escapeHtml(t("removeTagTitle"))}">&times;</button>
    </span>
  `;
}

function bindInspectorLocateLinks(insp) {
  insp.querySelectorAll("[data-locate-folder]").forEach((el) => {
    el.addEventListener("click", () => {
      const targetFid = Number(el.dataset.locateFolder);
      if (!Number.isFinite(targetFid)) return;
      const tagId = el.dataset.locateTag ? Number(el.dataset.locateTag) : null;
      locateFolder(targetFid, { highlightTagId: tagId });
    });
  });
}

function renderInspector() {
  const insp = $("inspector");

  if (state.selectedFile) {
    const f = state.selectedFile;
    const canThumb = f.has_thumb || f.media_type === "video" || f.media_type === "image";
    const preview = canThumb
      ? `<img src="/api/thumbs/${f.id}" alt="" />`
      : `<span class="thumb-placeholder">${f.media_type === "audio" ? "♪" : "▶"}</span>`;
    const tagPills = f.tags.length
      ? f.tags.map((tag) => renderInspectorTagPill(tag, { rmAttr: "data-rm-file-tag" })).join("")
      : `<span class="muted" style="font-size:12px;">${escapeHtml(t("noFileTags"))}</span>`;
    const pathHtml = renderInspectorPathHtml(f.folder_id, f.rel_path, { leafFileName: f.filename });

    insp.innerHTML = `
      <div class="insp-preview" id="insp-play-trigger" title="${escapeHtml(t("previewPlayTitle"))}">${preview}</div>
      <h3 class="insp-title">${escapeHtml(f.filename)}</h3>
      <div class="insp-actions">
        <button type="button" class="btn-primary" id="btn-insp-play">${escapeHtml(t("previewPlay"))}</button>
        <button type="button" class="btn-ghost" id="btn-insp-open">${escapeHtml(t("openSystem"))}</button>
        <button type="button" class="btn-ghost" id="btn-insp-locate-folder" title="${escapeHtml(t("locateFolderTitle"))}">${escapeHtml(t("locateFolderBtn"))}</button>
        <button type="button" class="btn-ghost" id="btn-insp-folder" title="${escapeHtml(t("openFileFolderTitle"))}">${escapeHtml(t("openFileFolder"))}</button>
      </div>
      <div>
        <div class="insp-section-title">${escapeHtml(t("fileProps"))}</div>
        <div class="insp-kv">
          <span class="insp-k">${escapeHtml(t("propId"))}</span><span class="insp-v mono">#${f.id}</span>
          <span class="insp-k">${escapeHtml(t("propResolution"))}</span><span class="insp-v">${f.width && f.height ? `${f.width}×${f.height}` : "-"}</span>
          <span class="insp-k">${escapeHtml(t("propDuration"))}</span><span class="insp-v">${formatDuration(f.duration_sec)}</span>
          <span class="insp-k">${escapeHtml(t("propSize"))}</span><span class="insp-v">${formatSize(f.size)}</span>
          <span class="insp-k">${escapeHtml(t("propCodec"))}</span><span class="insp-v">${escapeHtml([f.video_codec, f.audio_codec].filter(Boolean).join(" / ") || "-")}</span>
          <span class="insp-k">${escapeHtml(t("propMd5"))}</span><span class="insp-v mono">${escapeHtml(f.md5 || t("propMd5Uncomputed"))}</span>
          <span class="insp-k">${escapeHtml(t("propPath"))}</span><span class="insp-v insp-path-value">${pathHtml}</span>
        </div>
      </div>
      <div>
        <div class="insp-section-title">${escapeHtml(t("fileTagsTitle"))}</div>
        <div class="tag-edit-list">${tagPills}</div>
        <div class="tag-input-row">
          <input
            type="text"
            id="input-file-tag"
            class="text-input"
            list="tag-suggestions"
            placeholder="${escapeHtml(t("fileTagPlaceholder"))}"
          />
          <button type="button" class="btn-ghost" id="btn-add-file-tag">${escapeHtml(t("addBtn"))}</button>
        </div>
        <div class="insp-hint">${escapeHtml(t("fileTagHint"))}</div>
      </div>
    `;

    $("insp-play-trigger").addEventListener("click", () => openPlayerModal(f.id));
    $("btn-insp-play").addEventListener("click", () => openPlayerModal(f.id));
    $("btn-insp-open").addEventListener("click", () => api(`/api/files/${f.id}/open`, { method: "POST" }));
    $("btn-insp-locate-folder").addEventListener("click", () => locateFolder(f.folder_id));
    $("btn-insp-folder").addEventListener("click", () => api(`/api/files/${f.id}/reveal`, { method: "POST" }));
    bindInspectorLocateLinks(insp);

    insp.querySelectorAll("[data-rm-file-tag]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        await api(`/api/files/${f.id}/tags/${btn.dataset.rmFileTag}`, { method: "DELETE" });
        await refreshAll();
      });
    });

    const submitFileTag = async () => {
      const raw = $("input-file-tag").value.trim();
      if (!raw) return;
      const tags = splitTagInput(raw);
      await api(`/api/files/${f.id}/tags`, {
        method: "POST",
        body: JSON.stringify({ tags, source: "manual" }),
      });
      $("input-file-tag").value = "";
      await refreshAll();
    };
    $("btn-add-file-tag").addEventListener("click", submitFileTag);
    $("input-file-tag").addEventListener("keydown", (e) => {
      if (e.key === "Enter") submitFileTag();
    });
    return;
  }

  const selectedFolderObj =
    state.selectedFolderId != null
      ? state.folders.find((d) => d.id === state.selectedFolderId) || null
      : null;
  const folder = selectedFolderObj || state.browseData?.current_folder;
  if (folder) {
    const seriesCard = state.browseData?.series_cards?.find((s) => s.folder_id === folder.id);
    const isSelectedItem = Boolean(selectedFolderObj);
    const coverId = seriesCard?.cover_file_id || folder.cover_file_id;
    const totalSize = seriesCard ? seriesCard.total_size : folder.total_size;
    const totalDur = seriesCard ? seriesCard.total_duration_sec : folder.total_duration_sec;
    const coverHtml = coverId
      ? `<div class="insp-preview" id="insp-folder-enter-preview"><img src="/api/thumbs/${coverId}" alt="" /></div>`
      : "";
    const highlightTagId = !isSelectedItem ? state.highlightFolderTagId : null;
    if (!isSelectedItem && state.highlightFolderTagId != null) {
      state.highlightFolderTagId = null;
    }
    const tagPills = folder.tags.length
      ? folder.tags
          .map((tag) =>
            renderInspectorTagPill(tag, { rmAttr: "data-rm-folder-tag", highlightTagId })
          )
          .join("")
      : `<span class="muted" style="font-size:12px;">${escapeHtml(t("noFolderTags"))}</span>`;
    const pathHtml = renderInspectorPathHtml(folder.id, folder.rel_path || "/", {
      linkLastFolder: isSelectedItem,
    });

    const hasSubfolders = state.folders.some((d) => d.parent_id === folder.id);
    const childrenSeriesControls = hasSubfolders
      ? `
        <div class="insp-actions" style="margin-top:8px;">
          <button type="button" class="btn-ghost" id="btn-children-series-on" style="height:26px;padding:0 9px;font-size:12px;">${escapeHtml(t("markChildrenSeries"))}</button>
          <button type="button" class="btn-ghost" id="btn-children-series-off" style="height:26px;padding:0 9px;font-size:12px;">${escapeHtml(t("unmarkChildrenSeries"))}</button>
        </div>
      `
      : "";

    insp.innerHTML = `
      ${coverHtml}
      <h3 class="insp-title">📁 ${escapeHtml(folder.name)}</h3>
      <div class="insp-actions">
        ${isSelectedItem ? `<button type="button" class="btn-primary" id="btn-folder-enter">${escapeHtml(t("enterFolderBtn"))}</button>` : ""}
        <button type="button" class="btn-ghost" id="btn-folder-reveal">${escapeHtml(t("revealFolder"))}</button>
      </div>
      <div>
        <div class="insp-section-title">${escapeHtml(t("fileProps"))}</div>
        <div class="insp-kv">
          <span class="insp-k">${escapeHtml(t("propId"))}</span><span class="insp-v mono">#${folder.id}</span>
          <span class="insp-k">${escapeHtml(t("colSize"))}</span><span class="insp-v">${totalSize > 0 ? formatSize(totalSize) : t("itemsUnit", { count: folder.file_count })}</span>
          ${totalDur > 0 ? `<span class="insp-k">${escapeHtml(t("propDuration"))}</span><span class="insp-v">${formatDuration(totalDur)}</span>` : ""}
          <span class="insp-k">${escapeHtml(t("propPath"))}</span><span class="insp-v insp-path-value">${pathHtml}</span>
        </div>
      </div>
      <div>
        <div class="insp-section-title">${escapeHtml(t("seriesModeTitle"))}</div>
        <label class="toggle-inline">
          <input type="checkbox" id="chk-folder-series" ${folder.is_series ? "checked" : ""} />
          <span>${escapeHtml(t("seriesModeCheckbox"))}</span>
        </label>
        ${childrenSeriesControls}
      </div>
      <div>
        <div class="insp-section-title">${escapeHtml(t("folderTagsTitle"))}</div>
        <div class="tag-edit-list">${tagPills}</div>
        <div class="tag-input-row">
          <input
            type="text"
            id="input-folder-tag"
            class="text-input"
            list="tag-suggestions"
            placeholder="${escapeHtml(t("folderTagPlaceholder"))}"
          />
          <button type="button" class="btn-ghost" id="btn-add-folder-tag">${escapeHtml(t("addBtn"))}</button>
        </div>
        <div class="insp-hint">${escapeHtml(t("folderTagHint"))}</div>
      </div>
    `;

    if ($("btn-folder-enter")) {
      $("btn-folder-enter").addEventListener("click", () => enterFolder(folder.id));
    }
    if ($("insp-folder-enter-preview")) {
      $("insp-folder-enter-preview").addEventListener("click", () => enterFolder(folder.id));
    }

    $("btn-folder-reveal").addEventListener("click", () =>
      api(`/api/folders/${folder.id}/reveal`, { method: "POST" })
    );
    bindInspectorLocateLinks(insp);
    $("chk-folder-series").addEventListener("change", async (e) => {
      await api(`/api/folders/${folder.id}/series`, {
        method: "POST",
        body: JSON.stringify({ is_series: e.target.checked }),
      });
      await refreshAll();
    });
    if ($("btn-children-series-on")) {
      $("btn-children-series-on").addEventListener("click", async () => {
        await api(`/api/folders/${folder.id}/children-series`, {
          method: "POST",
          body: JSON.stringify({ is_series: true }),
        });
        await refreshAll();
      });
    }
    if ($("btn-children-series-off")) {
      $("btn-children-series-off").addEventListener("click", async () => {
        await api(`/api/folders/${folder.id}/children-series`, {
          method: "POST",
          body: JSON.stringify({ is_series: false }),
        });
        await refreshAll();
      });
    }
    insp.querySelectorAll("[data-rm-folder-tag]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        await api(`/api/folders/${folder.id}/tags/${btn.dataset.rmFolderTag}`, { method: "DELETE" });
        await refreshAll();
      });
    });
    const submitFolderTag = async () => {
      const raw = $("input-folder-tag").value.trim();
      if (!raw) return;
      const tags = splitTagInput(raw);
      await api(`/api/folders/${folder.id}/tags`, {
        method: "POST",
        body: JSON.stringify({ tags, source: "manual" }),
      });
      $("input-folder-tag").value = "";
      await refreshAll();
    };
    $("btn-add-folder-tag").addEventListener("click", submitFolderTag);
    $("input-folder-tag").addEventListener("keydown", (e) => {
      if (e.key === "Enter") submitFolderTag();
    });
    return;
  }

  insp.innerHTML = `<div class="inspector-empty">${escapeHtml(t("inspectorEmpty"))}</div>`;
}

function splitTagInput(raw) {
  return raw
    .split(/[\s,，;；]+/)
    .map((s) => s.trim())
    .filter(Boolean);
}

// --- Settings modal ---

function syncSettingsControls() {
  const sel = $("select-language");
  if (sel) {
    if (!sel.options.length) {
      sel.innerHTML = LANGUAGES.map(
        (l) => `<option value="${l.code}">${escapeHtml(l.label)}</option>`
      ).join("");
    }
    sel.value = getLang();
  }
  const dbl = $("select-dblclick");
  if (dbl) {
    dbl.value = state.doubleClickAction;
  }
  const hideFiltered = $("chk-hide-filtered-tags");
  if (hideFiltered) {
    hideFiltered.checked = Boolean(state.hideFilteredTags);
  }
  const lanShare = $("chk-lan-share");
  if (lanShare) {
    lanShare.checked = Boolean(state.lanShare);
    lanShare.disabled = Boolean(state.lanSwitching);
  }
  renderLanShareInfo();
}

function renderLanShareInfo() {
  const box = $("lan-share-info");
  if (!box) return;
  const info = state.networkInfo;

  const parts = [];
  if (state.lanSwitching) {
    parts.push(`<div class="lan-share-note">${escapeHtml(t("settingsLanSwitching"))}</div>`);
  } else if (state.lanRemoteClosed) {
    parts.push(`<div class="lan-share-note">${escapeHtml(t("settingsLanRemoteClosed"))}</div>`);
  } else if (info) {
    if (info.last_error) {
      parts.push(`<div class="lan-share-error">${escapeHtml(info.last_error)}</div>`);
    }
    if (info.host_override) {
      parts.push(
        `<div class="lan-share-note">${escapeHtml(
          t("settingsLanOverrideNote", { host: info.host_override })
        )}</div>`
      );
    }
    if (info.lan_accessible) {
      const urls = info.lan_urls || [];
      if (urls.length > 0) {
        parts.push(`<div class="lan-share-note">${escapeHtml(t("settingsLanUrlsLabel"))}</div>`);
        for (const url of urls) {
          parts.push(`
            <div class="lan-url-row">
              <code class="lan-url-code" title="${escapeHtml(url)}">${escapeHtml(url)}</code>
              <button type="button" class="btn-ghost lan-copy-btn" data-copy-url="${escapeHtml(url)}">${escapeHtml(
            t("settingsLanCopy")
          )}</button>
            </div>
          `);
        }
      } else {
        parts.push(
          `<div class="lan-share-note">${escapeHtml(
            t("settingsLanNoIp", { port: info.port })
          )}</div>`
        );
      }
    }
  }

  if (!parts.length) {
    box.classList.add("hidden");
    box.innerHTML = "";
    return;
  }
  box.classList.remove("hidden");
  box.innerHTML = parts.join("");
  box.querySelectorAll("[data-copy-url]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const url = btn.dataset.copyUrl;
      if (!url) return;
      const ok = await copyTextToClipboard(url);
      if (ok) {
        btn.textContent = t("settingsLanCopied");
        setTimeout(() => {
          if (btn.isConnected) btn.textContent = t("settingsLanCopy");
        }, 1500);
      }
    });
  });
}

function renderSettingsRoots() {
  const box = $("settings-roots-list");
  if (!box) return;
  if (!state.roots.length) {
    box.innerHTML = `<div class="muted" style="font-size:12px;">${escapeHtml(t("settingsNoRoots"))}</div>`;
    return;
  }
  box.innerHTML = state.roots
    .map((r) => {
      const isCurrent = r.id === state.rootId;
      const isEditing = r.id === state.editingRootId;
      if (isEditing) {
        return `
      <div class="root-item ${isCurrent ? "active" : ""}" data-editing-root="${r.id}">
        <div class="root-item-info">
          <input
            type="text"
            class="root-rename-input"
            id="input-rename-root-${r.id}"
            value="${escapeHtml(r.name)}"
            placeholder="${escapeHtml(t("settingsRenamePlaceholder"))}"
            autocomplete="off"
          />
          <div class="root-item-path" title="${escapeHtml(r.path)}">${escapeHtml(r.path)}</div>
        </div>
        <div class="root-item-actions">
          <button type="button" class="btn-primary" data-save-rename-root="${r.id}" style="height:26px;padding:0 10px;font-size:12px;">${escapeHtml(t("settingsSave"))}</button>
          <button type="button" class="btn-ghost" data-cancel-rename-root="${r.id}" style="height:26px;padding:0 10px;font-size:12px;">${escapeHtml(t("cancel"))}</button>
        </div>
      </div>
    `;
      }
      return `
      <div class="root-item ${isCurrent ? "active" : ""}" data-select-root="${r.id}">
        <div class="root-item-info">
          <div class="root-item-name">
            ${escapeHtml(r.name)}
            <span class="muted-count">(${r.file_count})</span>
            ${isCurrent && state.roots.length > 1 ? `<span class="root-active-badge">${escapeHtml(t("settingsRootCurrent"))}</span>` : ""}
          </div>
          <div class="root-item-path" title="${escapeHtml(r.path)}">${escapeHtml(r.path)}</div>
        </div>
        <div class="root-item-actions">
          <button type="button" class="btn-ghost" data-rename-root="${r.id}" style="height:26px;padding:0 10px;font-size:12px;">${escapeHtml(t("settingsRenameRoot"))}</button>
          <button type="button" class="btn-ghost" data-remove-root="${r.id}" data-root-name="${escapeHtml(r.name)}" style="height:26px;padding:0 10px;font-size:12px;">${escapeHtml(t("settingsRemoveRoot"))}</button>
        </div>
      </div>
    `;
    })
    .join("");

  box.querySelectorAll("[data-select-root]").forEach((row) => {
    row.addEventListener("click", async (e) => {
      if (e.target.closest(".root-item-actions")) return;
      const rid = Number(row.dataset.selectRoot);
      if (rid !== state.rootId) {
        await switchRoot(rid);
      }
    });
  });

  box.querySelectorAll("[data-rename-root]").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      const rid = Number(btn.dataset.renameRoot);
      state.editingRootId = rid;
      renderSettingsRoots();
      const input = $(`input-rename-root-${rid}`);
      if (input) {
        input.focus();
        input.select();
      }
    });
  });

  if (state.editingRootId != null) {
    const rid = state.editingRootId;
    const input = $(`input-rename-root-${rid}`);
    const submitRename = async () => {
      if (!input) return;
      const nextName = input.value.trim();
      if (!nextName) {
        input.focus();
        return;
      }
      try {
        await api(`/api/roots/${rid}`, {
          method: "PATCH",
          body: JSON.stringify({ name: nextName }),
        });
        state.editingRootId = null;
        await refreshAll();
      } catch (err) {
        setStatus(err.message, true);
      }
    };
    const cancelRename = () => {
      state.editingRootId = null;
      renderSettingsRoots();
    };
    const saveBtn = box.querySelector(`[data-save-rename-root="${rid}"]`);
    const cancelBtn = box.querySelector(`[data-cancel-rename-root="${rid}"]`);
    if (saveBtn) {
      saveBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        submitRename();
      });
    }
    if (cancelBtn) {
      cancelBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        cancelRename();
      });
    }
    if (input) {
      input.addEventListener("click", (e) => e.stopPropagation());
      input.addEventListener("keydown", (e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          e.stopPropagation();
          submitRename();
        } else if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          cancelRename();
        }
      });
    }
  }

  box.querySelectorAll("[data-remove-root]").forEach((btn) => {
    btn.addEventListener("click", async (e) => {
      e.stopPropagation();
      const id = Number(btn.dataset.removeRoot);
      const name = btn.dataset.rootName;
      if (!confirm(t("settingsRemoveConfirm", { name }))) return;
      await api(`/api/roots/${id}`, { method: "DELETE" });
      if (state.editingRootId === id) {
        state.editingRootId = null;
      }
      if (state.rootId === id) {
        state.rootId = null;
        saveActiveRootPref(null);
        state.folderId = null;
        state.mode = "all";
        state.query = "";
        $("search-input").value = "";
        state.tagsAll = [];
        state.tagsExclude = [];
        state.selectedFileId = null;
        state.selectedFile = null;
        state.selectedFolderId = null;
        state.expandedFolders.clear();
      }
      syncUrl({ replace: true });
      await refreshAll();
    });
  });
}

function getOrderedDimensionsForCurrentRoot(currentRoot) {
  const saved = Array.isArray(currentRoot?.dim_order)
    ? currentRoot.dim_order.filter((d) => d && d !== "@aspect")
    : [];
  const discovered = new Set();
  for (const tag of state.tags || []) {
    if (tag.dimension && tag.dimension !== "@aspect") discovered.add(tag.dimension);
  }
  for (const rule of state.rootRules || []) {
    if (rule.dimension && rule.dimension !== "@aspect") discovered.add(rule.dimension);
  }
  const ordered = [];
  const seen = new Set();
  for (const d of saved) {
    if (!seen.has(d)) {
      ordered.push(d);
      seen.add(d);
    }
  }
  const remaining = [...discovered].filter((d) => !seen.has(d)).sort();
  return [...ordered, ...remaining];
}

function applyDimOrderLocally(order) {
  const rankMap = new Map();
  (order || []).forEach((dim, idx) => {
    if (dim && dim !== "@aspect" && !rankMap.has(dim)) {
      rankMap.set(dim, idx);
    }
  });
  const cmpDim = (a, b) => {
    if (a === b) return 0;
    if (a === "@aspect") return -1;
    if (b === "@aspect") return 1;
    const ra = rankMap.has(a) ? rankMap.get(a) : Number.MAX_SAFE_INTEGER;
    const rb = rankMap.has(b) ? rankMap.get(b) : Number.MAX_SAFE_INTEGER;
    if (ra !== rb) return ra - rb;
    return a < b ? -1 : 1;
  };
  const sortSummary = (arr) => {
    if (!Array.isArray(arr)) return;
    arr.sort((a, b) => {
      const d = cmpDim(a.dimension, b.dimension);
      if (d !== 0) return d;
      if (b.file_count !== a.file_count) return b.file_count - a.file_count;
      return a.name < b.name ? -1 : a.name > b.name ? 1 : 0;
    });
  };
  const sortBadges = (arr) => {
    if (!Array.isArray(arr)) return;
    arr.sort((a, b) => {
      const d = cmpDim(a.dimension, b.dimension);
      if (d !== 0) return d;
      return a.name < b.name ? -1 : a.name > b.name ? 1 : 0;
    });
  };

  sortSummary(state.tags);
  sortSummary(state.facetTags);
  for (const f of state.folders || []) sortBadges(f.tags);
  if (state.browseData) {
    for (const d of state.browseData.subfolders || []) sortBadges(d.tags);
    for (const s of state.browseData.series_cards || []) sortBadges(s.tags);
    for (const f of state.browseData.files || []) sortBadges(f.tags);
    if (state.browseData.current_folder) sortBadges(state.browseData.current_folder.tags);
  }
  if (state.selectedFile) sortBadges(state.selectedFile.tags);
}

function refreshListTagCellsInPlace() {
  if (state.view !== "list" || !state.browseData) return;
  const tbody = $("explorer-tbody");
  if (!tbody) return;
  const hiddenTagSet =
    state.hideFilteredTags && state.tagsAll.length > 0 ? new Set(state.tagsAll) : null;

  const folderTagsMap = new Map();
  for (const d of state.browseData.subfolders || []) folderTagsMap.set(d.id, d.tags);
  for (const s of state.browseData.series_cards || []) folderTagsMap.set(s.folder_id, s.tags);
  const fileTagsMap = new Map();
  for (const f of state.browseData.files || []) fileTagsMap.set(f.id, f.tags);

  tbody.querySelectorAll("tr.explorer-row").forEach((row) => {
    const cell = row.querySelector(".tags-cell");
    if (!cell) return;
    if (row.dataset.fileId) {
      const tags = fileTagsMap.get(Number(row.dataset.fileId));
      if (tags) cell.innerHTML = renderTagInlineHtml(tags, hiddenTagSet);
    } else if (row.dataset.folderOpen) {
      const tags = folderTagsMap.get(Number(row.dataset.folderOpen));
      if (tags) cell.innerHTML = renderTagInlineHtml(tags, hiddenTagSet);
    }
  });
}

async function saveCurrentRootDimOrder(newOrder) {
  if (state.rootId == null) return;
  const targetRootId = state.rootId;
  const seq = ++state.dimOrderSeq;
  const currentRoot = state.roots.find((r) => r.id === targetRootId);
  const modalBody = document.querySelector("#modal-settings .modal-body");
  const prevScroll = modalBody ? modalBody.scrollTop : 0;

  if (currentRoot) {
    currentRoot.dim_order = [...newOrder];
    renderSettingsDimOrder(currentRoot);
    if (modalBody) modalBody.scrollTop = prevScroll;
  }

  // Reorder already-loaded data in memory and update UI in place (zero flicker, no thumbnail reload)
  applyDimOrderLocally(newOrder);
  renderTagFacets();
  refreshListTagCellsInPlace();
  renderInspector();

  try {
    await api(`/api/roots/${targetRootId}`, {
      method: "PATCH",
      body: JSON.stringify({ dim_order: newOrder }),
    });
  } catch (err) {
    if (seq === state.dimOrderSeq) {
      setStatus(err.message, "error");
      await refreshAll();
    }
  }
}

function renderSettingsDimOrder(currentRoot) {
  const listEl = $("settings-dim-order-list");
  const resetBtn = $("btn-reset-dim-order");
  if (!listEl) return;

  const hasCustom = Array.isArray(currentRoot.dim_order) && currentRoot.dim_order.length > 0;
  if (resetBtn) {
    resetBtn.classList.toggle("hidden", !hasCustom);
  }

  const dims = getOrderedDimensionsForCurrentRoot(currentRoot);
  if (!dims.length) {
    listEl.innerHTML = `<div class="muted" style="font-size:12px;">${escapeHtml(t("settingsNoDims"))}</div>`;
    return;
  }

  listEl.innerHTML = dims
    .map((dim, idx) => {
      const toneCls = getDimToneClass(dim);
      return `
        <div class="dim-order-item" draggable="true" data-dim-item="${escapeHtml(dim)}" data-dim-idx="${idx}">
          <span class="dim-order-grip" aria-hidden="true">⋮⋮</span>
          <span class="dim-color-dot ${toneCls}"></span>
          <span class="dim-order-label" title="${escapeHtml(dim)}">${escapeHtml(dim)}</span>
          <div class="dim-order-btns">
            <button type="button" class="dim-move-btn" data-dim-move="-1" data-dim-idx="${idx}" title="${escapeHtml(t("moveUpTitle"))}" ${idx === 0 ? "disabled" : ""}>↑</button>
            <button type="button" class="dim-move-btn" data-dim-move="1" data-dim-idx="${idx}" title="${escapeHtml(t("moveDownTitle"))}" ${idx === dims.length - 1 ? "disabled" : ""}>↓</button>
          </div>
        </div>
      `;
    })
    .join("");

  listEl.querySelectorAll("[data-dim-move]").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      const idx = Number(btn.dataset.dimIdx);
      const delta = Number(btn.dataset.dimMove);
      const target = idx + delta;
      if (target < 0 || target >= dims.length) return;
      const next = [...dims];
      const [moved] = next.splice(idx, 1);
      next.splice(target, 0, moved);
      saveCurrentRootDimOrder(next);
    });
  });

  let dragSrcIdx = null;
  const clearDropMarks = () => {
    listEl.querySelectorAll(".dim-order-item").forEach((el) => {
      el.classList.remove("drag-over-before", "drag-over-after");
    });
  };

  listEl.querySelectorAll(".dim-order-item").forEach((item) => {
    item.addEventListener("dragstart", (e) => {
      dragSrcIdx = Number(item.dataset.dimIdx);
      item.classList.add("dragging");
      if (e.dataTransfer) {
        e.dataTransfer.effectAllowed = "move";
        e.dataTransfer.setData("text/plain", String(dragSrcIdx));
      }
    });
    item.addEventListener("dragend", () => {
      dragSrcIdx = null;
      item.classList.remove("dragging");
      clearDropMarks();
    });
    item.addEventListener("dragover", (e) => {
      if (dragSrcIdx === null) return;
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = "move";
      const targetIdx = Number(item.dataset.dimIdx);
      if (targetIdx === dragSrcIdx) {
        clearDropMarks();
        return;
      }
      clearDropMarks();
      const rect = item.getBoundingClientRect();
      const after = e.clientY > rect.top + rect.height / 2;
      item.classList.add(after ? "drag-over-after" : "drag-over-before");
    });
    item.addEventListener("drop", (e) => {
      e.preventDefault();
      if (dragSrcIdx === null) return;
      const targetIdx = Number(item.dataset.dimIdx);
      const rect = item.getBoundingClientRect();
      const after = e.clientY > rect.top + rect.height / 2;
      clearDropMarks();
      if (targetIdx === dragSrcIdx) return;

      const next = [...dims];
      const [moved] = next.splice(dragSrcIdx, 1);
      let insertAt = targetIdx + (after ? 1 : 0);
      if (dragSrcIdx < insertAt) insertAt -= 1;
      insertAt = Math.max(0, Math.min(next.length, insertAt));
      next.splice(insertAt, 0, moved);
      if (next.some((d, i) => d !== dims[i])) {
        saveCurrentRootDimOrder(next);
      }
    });
  });
}

function renderSettingsRootOptions() {
  const sec = $("settings-root-opts-section");
  if (!sec) return;
  const currentRoot = state.roots.find((r) => r.id === state.rootId);
  if (!currentRoot) {
    sec.classList.add("hidden");
    return;
  }
  sec.classList.remove("hidden");
  $("settings-root-opts-title").textContent = t("settingsRootOptsTitle", { name: currentRoot.name });
  $("chk-root-auto-aspect").checked = Boolean(currentRoot.auto_aspect);

  renderSettingsDimOrder(currentRoot);

  const listEl = $("settings-rules-list");
  if (!state.rootRules.length) {
    listEl.innerHTML = `<div class="muted" style="font-size:12px;">${escapeHtml(t("settingsNoRules"))}</div>`;
    return;
  }
  listEl.innerHTML = state.rootRules
    .map((rule) => {
      const badges = [];
      if (rule.required) badges.push(`<span class="rule-badge">${escapeHtml(t("ruleRequired"))}</span>`);
      if (rule.single) badges.push(`<span class="rule-badge">${escapeHtml(t("ruleSingle"))}</span>`);
      if (rule.allowed_values && rule.allowed_values.length) {
        badges.push(
          `<span class="rule-badge">${escapeHtml(t("ruleAllowLabel", { values: rule.allowed_values.join(", ") }))}</span>`
        );
      }
      return `
        <div class="rule-item">
          <div class="rule-item-meta">
            <span class="rule-dim-name">${escapeHtml(rule.dimension)}</span>
            ${badges.join("")}
          </div>
          <button type="button" class="rule-del-btn" data-del-rule="${escapeHtml(rule.dimension)}" aria-label="${escapeHtml(t("removeTagTitle"))}"><svg width="11" height="11" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M2.5 2.5l7 7M9.5 2.5l-7 7"/></svg></button>
        </div>
      `;
    })
    .join("");

  listEl.querySelectorAll("[data-del-rule]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const dim = btn.dataset.delRule;
      try {
        await api(`/api/roots/${currentRoot.id}/rules/${encodeURIComponent(dim)}`, {
          method: "DELETE",
        });
        await refreshMeta();
      } catch (err) {
        $("settings-rule-msg").textContent = err.message;
      }
    });
  });
}

function openSettingsModal() {
  state.editingRootId = null;
  if ($("settings-rule-msg")) $("settings-rule-msg").textContent = "";
  syncSettingsControls();
  renderSettingsRoots();
  renderSettingsRootOptions();
  $("modal-settings").classList.remove("hidden");
  loadNetworkInfo().then(() => syncSettingsControls());
}

function closeSettingsModal() {
  state.editingRootId = null;
  $("modal-settings").classList.add("hidden");
}

// --- Library check & report modal ---

function updateStatusHealthUI(report) {
  const healthBtn = $("status-health");
  const checkBtn = $("btn-check");
  if (!healthBtn || !checkBtn) return;

  checkBtn.classList.remove("has-error", "has-warning");
  if (!report || state.rootId == null) {
    healthBtn.classList.add("hidden");
    return;
  }

  healthBtn.classList.remove("hidden", "is-ok", "is-warning", "is-error");
  healthBtn.title = t("statusHealthTitle");
  if (report.error_count > 0) {
    healthBtn.classList.add("is-error");
    checkBtn.classList.add("has-error");
    healthBtn.textContent = t("statusHealthErr", {
      errors: report.error_count,
      warnings: report.warning_count,
    });
  } else if (report.warning_count > 0) {
    healthBtn.classList.add("is-warning");
    checkBtn.classList.add("has-warning");
    healthBtn.textContent = t("statusHealthWarn", {
      warnings: report.warning_count,
    });
  } else {
    healthBtn.classList.add("is-ok");
    healthBtn.textContent = t("statusHealthOk");
  }
}

function scheduleSilentHealthCheck() {
  if (state.healthCheckTimer) {
    clearTimeout(state.healthCheckTimer);
    state.healthCheckTimer = null;
  }
  if (state.rootId == null) {
    updateStatusHealthUI(null);
    return;
  }
  const targetRootId = state.rootId;
  state.healthCheckTimer = setTimeout(async () => {
    state.healthCheckTimer = null;
    if (state.rootId !== targetRootId) return;
    const reqId = ++state.healthCheckReqId;
    try {
      const qs = new URLSearchParams({
        root_id: String(targetRootId),
        verify_disk: "0",
      });
      const report = await api(`/api/check?${qs.toString()}`);
      if (reqId !== state.healthCheckReqId || state.rootId !== targetRootId) return;
      state.lastCheckReport = report;
      updateStatusHealthUI(report);
      if (!$("modal-check").classList.contains("hidden")) {
        renderCheckModal();
      }
    } catch {
      // Silent background check should never interrupt the user
    }
  }, 120);
}

function openCheckModal() {
  renderCheckModal();
  $("modal-check").classList.remove("hidden");
}

function closeCheckModal() {
  $("modal-check").classList.add("hidden");
}

async function runAutoFix() {
  if (state.rootId == null) return;
  const verifyDisk = Boolean($("chk-check-disk")?.checked);
  setStatus(t("checkAutoFixing"));
  try {
    const res = await api("/api/check/fix", {
      method: "POST",
      body: JSON.stringify({
        root_id: state.rootId,
        prune_missing: true,
        remove_redundant: true,
        verify_disk: verifyDisk,
      }),
    });
    state.lastCheckReport = res.remaining;
    updateStatusHealthUI(res.remaining);
    renderCheckModal();
    setStatus(
      t("checkAutoFixDone", {
        missing: res.pruned_missing_files,
        redundant: res.removed_redundant_tags,
      }),
      "normal"
    );
    await refreshAll();
  } catch (err) {
    setStatus(err.message, "error");
  }
}

async function quickTagMissingDimension(fileIds, dim, value) {
  if (!fileIds.length) return;
  const tagSpec = `${dim}:${value}`;
  try {
    await api("/api/batch", {
      method: "POST",
      body: JSON.stringify({
        file_tags: fileIds.map((fid) => ({
          file_id: fid,
          add: [tagSpec],
          source: "manual",
        })),
      }),
    });
    setStatus(
      t("checkQuickTagDone", {
        tag: tagSpec,
        count: fileIds.length,
      }),
      "normal"
    );
    await refreshAll();
    await runLibraryCheck({ openModal: false, verifyDisk: Boolean($("chk-check-disk")?.checked) });
  } catch (err) {
    setStatus(err.message, "error");
  }
}

function renderCheckModal() {
  const report = state.lastCheckReport;
  const summaryEl = $("check-summary");
  const actionsEl = $("check-actions-bar");
  const listEl = $("check-issues-list");
  if (!report) {
    summaryEl.className = "check-summary";
    summaryEl.textContent = "";
    actionsEl.classList.add("hidden");
    actionsEl.innerHTML = "";
    listEl.innerHTML = "";
    return;
  }

  if (report.error_count > 0) {
    summaryEl.className = "check-summary has-error";
    summaryEl.textContent = t("checkFoundIssues", {
      errors: report.error_count,
      warnings: report.warning_count,
      checked: report.checked_files,
    }).split(" — ")[0];
  } else if (report.warning_count > 0) {
    summaryEl.className = "check-summary has-warning";
    summaryEl.textContent = t("checkFoundIssues", {
      errors: report.error_count,
      warnings: report.warning_count,
      checked: report.checked_files,
    }).split(" — ")[0];
  } else {
    summaryEl.className = "check-summary";
    summaryEl.textContent = t("checkPassed", { checked: report.checked_files });
  }

  // Build allowed_values lookup from root rules
  const allowedByDim = new Map();
  for (const r of state.rootRules || []) {
    if (Array.isArray(r.allowed_values) && r.allowed_values.length > 0) {
      allowedByDim.set(r.dimension, r.allowed_values);
    }
  }

  const autoFixableCount = report.issues.filter(
    (i) => i.code === "missing_file" || i.code === "redundant_file_tag"
  ).length;

  const missingByDim = new Map();
  for (const iss of report.issues) {
    if (iss.code === "missing_required_dimension" && iss.dimension && iss.file_id != null) {
      if (allowedByDim.has(iss.dimension)) {
        if (!missingByDim.has(iss.dimension)) missingByDim.set(iss.dimension, new Set());
        missingByDim.get(iss.dimension).add(iss.file_id);
      }
    }
  }

  const actionParts = [];
  if (autoFixableCount > 0) {
    actionParts.push(
      `<button type="button" id="btn-check-autofix" class="check-quick-btn primary">${escapeHtml(
        t("checkAutoFixBtn", { count: autoFixableCount })
      )}</button>`
    );
  }
  for (const [dim, idSet] of missingByDim.entries()) {
    const vals = allowedByDim.get(dim) || [];
    const btns = vals
      .map(
        (v) =>
          `<button type="button" class="check-quick-btn" data-bulk-dim="${escapeHtml(dim)}" data-bulk-val="${escapeHtml(v)}">${escapeHtml(v)}</button>`
      )
      .join("");
    actionParts.push(
      `<div class="check-quick-group"><span class="check-quick-label">${escapeHtml(
        t("checkQuickSetAll", { dim, count: idSet.size })
      )}</span>${btns}</div>`
    );
  }

  if (actionParts.length > 0) {
    actionsEl.innerHTML = actionParts.join("");
    actionsEl.classList.remove("hidden");
    const autoBtn = $("btn-check-autofix");
    if (autoBtn) {
      autoBtn.addEventListener("click", () => {
        autoBtn.disabled = true;
        runAutoFix();
      });
    }
    actionsEl.querySelectorAll("[data-bulk-dim]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const dim = btn.dataset.bulkDim;
        const val = btn.dataset.bulkVal;
        const ids = Array.from(missingByDim.get(dim) || []);
        btn.disabled = true;
        quickTagMissingDimension(ids, dim, val);
      });
    });
  } else {
    actionsEl.classList.add("hidden");
    actionsEl.innerHTML = "";
  }

  if (!report.issues.length) {
    listEl.innerHTML = `<div class="muted" style="padding:18px 8px;text-align:center;font-size:12.5px;">${escapeHtml(t("checkNoIssues"))}</div>`;
    return;
  }

  const CAP = 200;
  const shown = report.issues.slice(0, CAP);
  const rowsHtml = shown
    .map((issue, idx) => {
      let quickHtml = "";
      if (
        issue.code === "missing_required_dimension" &&
        issue.dimension &&
        issue.file_id != null &&
        allowedByDim.has(issue.dimension)
      ) {
        const vals = allowedByDim.get(issue.dimension);
        quickHtml = `<div class="issue-quick-actions">${vals
          .map(
            (v) =>
              `<button type="button" class="check-quick-btn" data-one-fid="${issue.file_id}" data-one-dim="${escapeHtml(
                issue.dimension
              )}" data-one-val="${escapeHtml(v)}">${escapeHtml(v)}</button>`
          )
          .join("")}</div>`;
      }
      return `
      <div class="check-issue-row ${issue.file_id != null ? "clickable" : ""}" data-issue-idx="${idx}">
        <span class="issue-sev ${escapeHtml(issue.severity)}">${escapeHtml(issue.severity)}</span>
        <div class="issue-body">
          <div class="issue-path">${escapeHtml(issue.rel_path)}</div>
          <div class="issue-detail">${escapeHtml(issue.detail)}</div>
        </div>
        ${quickHtml}
      </div>
    `;
    })
    .join("");
  const extra =
    report.issues.length > CAP
      ? `<div class="muted" style="padding:8px 4px;font-size:11.5px;text-align:center;">${escapeHtml(t("checkTruncatedNote", { shown: CAP, total: report.issues.length }))}</div>`
      : "";
  listEl.innerHTML = rowsHtml + extra;

  listEl.querySelectorAll("[data-one-fid]").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      const fid = Number(btn.dataset.oneFid);
      const dim = btn.dataset.oneDim;
      const val = btn.dataset.oneVal;
      btn.disabled = true;
      quickTagMissingDimension([fid], dim, val);
    });
  });

  listEl.querySelectorAll(".check-issue-row.clickable").forEach((row) => {
    row.addEventListener("click", async () => {
      const issue = shown[Number(row.dataset.issueIdx)];
      if (!issue || issue.file_id == null) return;
      closeCheckModal();
      if (issue.root_id !== state.rootId) {
        await switchRoot(issue.root_id);
      }
      state.query = "";
      $("search-input").value = "";
      state.tagsAll = [];
      state.tagsExclude = [];
      state.mode = issue.folder_id != null ? "folder" : "all";
      state.folderId = issue.folder_id ?? null;
      state.pendingSelection = { fileId: issue.file_id, folderId: null };
      syncUrl();
      if (issue.folder_id != null) {
        revealFolderInTree(issue.folder_id);
      }
      await refreshContent();
    });
  });
}

async function runLibraryCheck({ openModal = true, verifyDisk = false } = {}) {
  if (state.rootId == null) return;
  setStatus(t("checkRunning"));
  try {
    const qs = new URLSearchParams({
      root_id: String(state.rootId),
      verify_disk: verifyDisk ? "1" : "0",
    });
    const report = await api(`/api/check?${qs.toString()}`);
    state.lastCheckReport = report;
    updateStatusHealthUI(report);
    if (report.error_count > 0) {
      setStatus(
        t("checkFoundIssues", {
          errors: report.error_count,
          warnings: report.warning_count,
          checked: report.checked_files,
        }),
        "error",
        { onClick: openCheckModal }
      );
    } else if (report.warning_count > 0) {
      setStatus(
        t("checkFoundIssues", {
          errors: report.error_count,
          warnings: report.warning_count,
          checked: report.checked_files,
        }),
        "warning",
        { onClick: openCheckModal }
      );
    } else {
      setStatus(t("checkPassed", { checked: report.checked_files }), "normal");
    }
    if (openModal) {
      openCheckModal();
    } else if (!$("modal-check").classList.contains("hidden")) {
      renderCheckModal();
    }
  } catch (err) {
    setStatus(err.message, "error");
  }
}

// --- Navigation & filter actions ---

function expandFolderAncestors(folderId) {
  const byId = new Map(state.folders.map((d) => [d.id, d]));
  let cur = byId.get(folderId) || null;
  let guard = 0;
  while (cur && cur.parent_id != null && guard < 128) {
    state.expandedFolders.add(cur.parent_id);
    cur = byId.get(cur.parent_id) || null;
    guard += 1;
  }
}

function revealFolderInTree(folderId) {
  expandFolderAncestors(folderId);
  renderFolderTree();
  const row = document.querySelector(`#folder-tree .tree-row[data-fid="${folderId}"]`);
  if (!row) return;
  row.scrollIntoView({ block: "nearest", behavior: "smooth" });
  row.classList.remove("just-located");
  // Force reflow so repeated locates retrigger the pulse animation
  void row.offsetWidth;
  row.classList.add("just-located");
  row.addEventListener("animationend", () => row.classList.remove("just-located"), { once: true });
}

function locateFolder(folderId, { highlightTagId = null, clearFilters = true } = {}) {
  if (folderId == null) return;
  const prevSelection = {
    fileId: state.selectedFileId,
    folderId: state.selectedFolderId,
  };
  if (clearFilters) {
    state.query = "";
    $("search-input").value = "";
    state.tagsAll = [];
    state.tagsExclude = [];
  }
  state.mode = "folder";
  state.folderId = folderId;
  state.selectedFileId = null;
  state.selectedFile = null;
  state.selectedFolderId = null;
  state.highlightFolderTagId = highlightTagId;
  syncUrl({ prevSelection });
  revealFolderInTree(folderId);
  syncTagFacetClasses();
  refreshContent();
}

function enterFolder(folderId) {
  state.mode = "folder";
  state.folderId = folderId;
  state.selectedFileId = null;
  state.selectedFile = null;
  state.selectedFolderId = null;
  syncUrl({ leavingFolderId: folderId });
  syncFolderTreeActive();
  refreshContent();
}

function selectFile(fileId) {
  state.selectedFolderId = null;
  state.selectedFileId = fileId;
  state.selectedFile = state.browseData?.files.find((f) => f.id === fileId) || null;
  const area = $("content-area");
  area.querySelectorAll(".selected").forEach((el) => el.classList.remove("selected"));
  const target = area.querySelector(`[data-file-id="${fileId}"]`);
  if (target) target.classList.add("selected");
  renderInspector();
}

function selectFolder(folderId) {
  state.selectedFileId = null;
  state.selectedFile = null;
  state.selectedFolderId = folderId;
  const area = $("content-area");
  area.querySelectorAll(".selected").forEach((el) => el.classList.remove("selected"));
  const target = area.querySelector(`[data-folder-open="${folderId}"]`);
  if (target) target.classList.add("selected");
  renderInspector();
}

function toggleTagInclude(full) {
  state.tagsExclude = state.tagsExclude.filter((tag) => tag !== full);
  if (state.tagsAll.includes(full)) {
    state.tagsAll = state.tagsAll.filter((tag) => tag !== full);
  } else {
    state.tagsAll.push(full);
  }
  syncUrl();
  syncTagFacetClasses();
  refreshContent();
}

function toggleTagExclude(full) {
  state.tagsAll = state.tagsAll.filter((tag) => tag !== full);
  if (state.tagsExclude.includes(full)) {
    state.tagsExclude = state.tagsExclude.filter((tag) => tag !== full);
  } else {
    state.tagsExclude.push(full);
  }
  syncUrl();
  syncTagFacetClasses();
  refreshContent();
}

function clearAllFilters() {
  state.query = "";
  $("search-input").value = "";
  state.tagsAll = [];
  state.tagsExclude = [];
  if (state.mode === "untagged") state.mode = state.folderId ? "folder" : "all";
  syncUrl();
  syncTagFacetClasses();
  refreshContent();
}

// --- Scan modal ---

function openScanModal() {
  $("scan-modal-msg").textContent = "";
  closeDirBrowser();
  $("modal-scan").classList.remove("hidden");
  $("input-scan-path").focus();
}

function closeScanModal() {
  closeDirBrowser();
  $("modal-scan").classList.add("hidden");
}

function closeDirBrowser() {
  state.dirBrowserOpen = false;
  $("dir-browser").classList.add("hidden");
  $("btn-pick-folder").textContent = t("browseFolder");
}

async function loadDirBrowser(path) {
  $("scan-modal-msg").textContent = "";
  const listEl = $("dir-browser-list");
  const reqId = ++state.dirBrowserReqId;

  // 仅在慢速磁盘超过 180ms 仍未返回时才显示淡化态，避免本地毫秒级切换白闪
  const slowTimer = setTimeout(() => {
    if (reqId === state.dirBrowserReqId) {
      listEl.classList.add("loading");
    }
  }, 180);

  try {
    const qs = path ? `?path=${encodeURIComponent(path)}` : "";
    const data = await api(`/api/system/dirs${qs}`);
    if (reqId !== state.dirBrowserReqId) return;

    clearTimeout(slowTimer);
    listEl.classList.remove("loading");

    state.dirBrowserCurrent = data.current || "";
    state.dirBrowserParent = data.parent;

    $("dir-browser-current").textContent = state.dirBrowserCurrent || t("dirThisPc");
    $("dir-browser-current").title = state.dirBrowserCurrent || t("dirThisPc");
    $("btn-dir-up").disabled = state.dirBrowserParent === null;

    if (state.dirBrowserCurrent) {
      $("input-scan-path").value = state.dirBrowserCurrent;
    }

    if (!data.entries.length) {
      listEl.innerHTML = `<div class="dir-empty">${escapeHtml(t("dirEmpty"))}</div>`;
      listEl.scrollTop = 0;
      return;
    }

    listEl.innerHTML = data.entries
      .map(
        (e) => `
        <div class="dir-row" data-dir-path="${escapeHtml(e.path)}" title="${escapeHtml(e.path)}">
          <span>${e.kind === "drive" ? "💾" : "📁"}</span>
          <span class="truncate">${escapeHtml(e.name)}</span>
        </div>
      `
      )
      .join("");
    listEl.scrollTop = 0;

    listEl.querySelectorAll(".dir-row").forEach((row) => {
      row.addEventListener("click", () => {
        loadDirBrowser(row.dataset.dirPath);
      });
    });
  } catch (err) {
    clearTimeout(slowTimer);
    listEl.classList.remove("loading");
    if (reqId !== state.dirBrowserReqId) return;

    if (path) {
      $("scan-modal-msg").textContent = err.message;
      await loadDirBrowser("");
    } else {
      listEl.innerHTML = `<div class="dir-empty">${escapeHtml(err.message)}</div>`;
    }
  }
}

async function toggleDirBrowser() {
  if (state.dirBrowserOpen) {
    closeDirBrowser();
    return;
  }
  state.dirBrowserOpen = true;
  $("dir-browser").classList.remove("hidden");
  $("btn-pick-folder").textContent = t("hideBrowser");
  const initial = $("input-scan-path").value.trim();
  await loadDirBrowser(initial);
}

async function runScanFromModal() {
  const path = $("input-scan-path").value.trim();
  if (!path) {
    $("scan-modal-msg").textContent = t("scanPathRequired");
    return;
  }
  const btn = $("btn-confirm-scan");
  btn.disabled = true;
  $("scan-modal-msg").textContent = "";
  try {
    const st = await api("/api/roots/scan", {
      method: "POST",
      body: JSON.stringify({
        path,
        compute_md5: $("chk-scan-md5").checked,
        generate_thumbs: false,
      }),
    });
    closeScanModal();
    $("input-scan-path").value = "";
    if (st && st.root_id != null && st.root_id !== state.rootId) {
      state.rootId = st.root_id;
      saveActiveRootPref(st.root_id);
      state.mode = "all";
      state.folderId = null;
      state.query = "";
      $("search-input").value = "";
      state.tagsAll = [];
      state.tagsExclude = [];
      state.selectedFileId = null;
      state.selectedFile = null;
      state.selectedFolderId = null;
      state.expandedFolders.clear();
      syncUrl();
      await refreshAll();
    }
    startScanPolling(true);
  } catch (err) {
    $("scan-modal-msg").textContent = err.message;
  } finally {
    btn.disabled = false;
  }
}

function updateScanBanner(st) {
  const banner = $("scan-banner");
  const textEl = $("scan-banner-text");
  const fillEl = $("scan-progress-fill");
  const cancelBtn = $("btn-cancel-running-scan");
  const rescanBtn = $("btn-rescan");

  if (rescanBtn) {
    rescanBtn.classList.toggle("spinning", Boolean(st.running));
  }

  if (!st.running) {
    banner.classList.add("hidden");
    fillEl.style.width = "0%";
    cancelBtn.disabled = false;
    return;
  }

  banner.classList.remove("hidden");
  cancelBtn.disabled = Boolean(st.cancelling);

  if (st.cancelling) {
    textEl.textContent = t("statusScanCancelling");
  } else if (st.total > 0) {
    const pct = Math.min(100, Math.round((st.processed / st.total) * 100));
    fillEl.style.width = `${pct}%`;
    textEl.textContent = t("statusScanProgress", {
      processed: st.processed,
      total: st.total,
      file: st.current_file || "",
    });
  } else {
    fillEl.style.width = "12%";
    textEl.textContent = t("statusScanDiscovering");
  }
}

async function pollScanStatusOnce() {
  try {
    const st = await api("/api/scan/status");
    updateScanBanner(st);

    if (st.running) {
      state.lastScanRunning = true;
      state.scanRefreshTick += 1;
      // 边扫边每 2.4 秒刷新一次视图，无需干等全部完成
      if (state.scanRefreshTick % 4 === 0) {
        refreshAll().catch(() => {});
      }
      return true;
    }

    if (state.lastScanRunning) {
      state.lastScanRunning = false;
      await refreshAll();
      if (st.error) {
        setStatus(t("statusRescanFailed", { err: st.error }), true);
      } else if (st.cancelled) {
        setStatus(
          t("statusScanCancelled", {
            processed: st.processed,
            total: st.total,
            added: st.added,
          })
        );
      } else {
        setStatus(
          t("statusScanDone", {
            added: st.added,
            relocated: st.relocated,
            unchanged: st.unchanged,
          })
        );
      }
    }
    return false;
  } catch {
    return false;
  }
}

async function startScanPolling(expectResult = false) {
  if (state.scanPollTimer) {
    clearInterval(state.scanPollTimer);
    state.scanPollTimer = null;
  }
  state.scanRefreshTick = 0;
  if (expectResult) {
    state.lastScanRunning = true;
  }
  const stillRunning = await pollScanStatusOnce();
  if (!stillRunning) return;
  state.scanPollTimer = setInterval(async () => {
    const running = await pollScanStatusOnce();
    if (!running && state.scanPollTimer) {
      clearInterval(state.scanPollTimer);
      state.scanPollTimer = null;
    }
  }, 600);
}

async function cancelRunningScan() {
  $("btn-cancel-running-scan").disabled = true;
  try {
    const st = await api("/api/scan/cancel", { method: "POST" });
    updateScanBanner(st);
  } catch {}
}

// --- Player modal ---

function openPlayerModal(fileId) {
  const file = state.browseData?.files.find((f) => f.id === fileId);
  if (!file) return;
  state.playingFileId = fileId;
  $("player-title").textContent = file.filename;
  const stage = $("player-stage");
  const src = `/api/stream/${file.id}`;
  if (file.media_type === "video") {
    stage.innerHTML = `<video controls autoplay src="${src}"></video>`;
  } else if (file.media_type === "audio") {
    stage.innerHTML = `<audio controls autoplay src="${src}"></audio>`;
  } else {
    stage.innerHTML = `<img src="${src}" alt="" />`;
  }
  $("modal-player").classList.remove("hidden");
}

function closePlayerModal() {
  $("modal-player").classList.add("hidden");
  $("player-stage").innerHTML = "";
  state.playingFileId = null;
}

// --- Resizable sidebars ---

function initPaneResizers() {
  const sidebar = document.querySelector(".sidebar");
  const inspector = $("inspector");
  const leftHandle = $("resizer-left");
  const rightHandle = $("resizer-right");
  if (!sidebar || !inspector || !leftHandle || !rightHandle) return;

  const DEFAULT_LEFT = 248;
  const DEFAULT_RIGHT = 300;
  const MIN_LEFT = 180;
  const MAX_LEFT = 480;
  const MIN_RIGHT = 220;
  const MAX_RIGHT = 540;
  const MIN_CENTER = 320;

  const clampLeft = (w) => {
    const maxAvail = Math.max(MIN_LEFT, window.innerWidth - inspector.offsetWidth - MIN_CENTER);
    return Math.round(Math.min(Math.max(w, MIN_LEFT), Math.min(MAX_LEFT, maxAvail)));
  };
  const clampRight = (w) => {
    const maxAvail = Math.max(MIN_RIGHT, window.innerWidth - sidebar.offsetWidth - MIN_CENTER);
    return Math.round(Math.min(Math.max(w, MIN_RIGHT), Math.min(MAX_RIGHT, maxAvail)));
  };

  // Restore persisted widths
  try {
    const savedL = Number(localStorage.getItem("mtag_sidebar_w"));
    if (savedL >= MIN_LEFT && savedL <= MAX_LEFT) {
      sidebar.style.width = `${clampLeft(savedL)}px`;
    }
    const savedR = Number(localStorage.getItem("mtag_inspector_w"));
    if (savedR >= MIN_RIGHT && savedR <= MAX_RIGHT) {
      inspector.style.width = `${clampRight(savedR)}px`;
    }
  } catch {}

  const bindDrag = (handle, side) => {
    handle.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      e.preventDefault();
      const startX = e.clientX;
      const startW = side === "left" ? sidebar.offsetWidth : inspector.offsetWidth;
      handle.classList.add("active");
      document.body.classList.add("resizing");

      const onMove = (ev) => {
        const dx = ev.clientX - startX;
        if (side === "left") {
          sidebar.style.width = `${clampLeft(startW + dx)}px`;
        } else {
          inspector.style.width = `${clampRight(startW - dx)}px`;
        }
      };

      const onUp = () => {
        handle.classList.remove("active");
        document.body.classList.remove("resizing");
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        window.removeEventListener("pointercancel", onUp);
        try {
          if (side === "left") {
            localStorage.setItem("mtag_sidebar_w", String(sidebar.offsetWidth));
          } else {
            localStorage.setItem("mtag_inspector_w", String(inspector.offsetWidth));
          }
        } catch {}
      };

      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
      window.addEventListener("pointercancel", onUp);
    });

    // Double-click divider to reset default width
    handle.addEventListener("dblclick", () => {
      if (side === "left") {
        sidebar.style.width = `${DEFAULT_LEFT}px`;
        try { localStorage.removeItem("mtag_sidebar_w"); } catch {}
      } else {
        inspector.style.width = `${DEFAULT_RIGHT}px`;
        try { localStorage.removeItem("mtag_inspector_w"); } catch {}
      }
    });
  };

  bindDrag(leftHandle, "left");
  bindDrag(rightHandle, "right");
}

// --- Event wiring & bootstrap ---

function initEvents() {
  $("select-root").addEventListener("change", (e) => {
    switchRoot(Number(e.target.value));
  });

  $("btn-home").addEventListener("click", () => {
    state.folderId = null;
    state.mode = "all";
    clearAllFilters();
    syncFolderTreeActive();
  });

  document.querySelectorAll("#quick-views .nav-item").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.mode = btn.dataset.mode;
      state.folderId = null;
      state.selectedFileId = null;
      state.selectedFile = null;
      state.selectedFolderId = null;
      syncUrl();
      syncFolderTreeActive();
      refreshContent();
    });
  });

  let searchTimer = null;
  $("search-input").addEventListener("input", (e) => {
    state.query = e.target.value;
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => {
      syncUrl({ replace: true });
      refreshContent();
    }, 180);
  });

  $("btn-collapse-series").addEventListener("click", () => {
    state.collapseSeries = !state.collapseSeries;
    syncCollapseButton();
    try { localStorage.setItem("mtag_collapse_series", state.collapseSeries ? "1" : "0"); } catch {}
    refreshContent();
  });

  $("btn-view-list").addEventListener("click", () => {
    state.view = "list";
    $("btn-view-list").classList.add("active");
    $("btn-view-grid").classList.remove("active");
    try { localStorage.setItem("mtag_view", "list"); } catch {}
    renderContentArea();
  });

  $("btn-view-grid").addEventListener("click", () => {
    state.view = "grid";
    $("btn-view-grid").classList.add("active");
    $("btn-view-list").classList.remove("active");
    try { localStorage.setItem("mtag_view", "grid"); } catch {}
    renderContentArea();
  });

  $("content-area").addEventListener(
    "scroll",
    () => {
      state.scrollMemory.set(state.navKey, $("content-area").scrollTop);
    },
    { passive: true }
  );

  window.addEventListener("popstate", async (e) => {
    const targetKey = e.state && e.state.navKey ? e.state.navKey : "nav_0";
    state.navKey = targetKey;
    state.pendingScrollTop = state.scrollMemory.get(targetKey) ?? 0;
    state.pendingSelection = state.selectionMemory.get(targetKey) ?? null;
    const prevRootId = state.rootId;
    applyStateFromUrl();
    if (state.rootId !== prevRootId) {
      await refreshMeta();
    } else {
      syncFolderTreeActive();
      syncTagFacetClasses();
    }
    refreshContent();
  });

  $("btn-settings-add-root").addEventListener("click", () => {
    closeSettingsModal();
    openScanModal();
  });
  $("btn-close-scan").addEventListener("click", closeScanModal);
  $("btn-cancel-scan").addEventListener("click", closeScanModal);
  $("btn-pick-folder").addEventListener("click", toggleDirBrowser);
  $("btn-dir-root").addEventListener("click", () => loadDirBrowser(""));
  $("btn-dir-up").addEventListener("click", () => {
    if (state.dirBrowserParent !== null) {
      loadDirBrowser(state.dirBrowserParent);
    }
  });
  $("btn-confirm-scan").addEventListener("click", runScanFromModal);
  $("input-scan-path").addEventListener("keydown", (e) => {
    if (e.key === "Enter") runScanFromModal();
  });
  $("modal-scan").addEventListener("click", (e) => {
    if (e.target === $("modal-scan")) closeScanModal();
  });

  $("btn-settings").addEventListener("click", openSettingsModal);
  $("btn-close-settings").addEventListener("click", closeSettingsModal);
  $("btn-done-settings").addEventListener("click", closeSettingsModal);
  $("modal-settings").addEventListener("click", (e) => {
    if (e.target === $("modal-settings")) closeSettingsModal();
  });

  $("btn-reset-dim-order").addEventListener("click", () => {
    saveCurrentRootDimOrder([]);
  });

  $("chk-root-auto-aspect").addEventListener("change", async (e) => {
    if (state.rootId == null) return;
    const enabled = e.target.checked;
    try {
      await api(`/api/roots/${state.rootId}`, {
        method: "PATCH",
        body: JSON.stringify({ auto_aspect: enabled }),
      });
      // Drop any active @aspect filter when turning off auto-aspect
      if (!enabled) {
        state.tagsAll = state.tagsAll.filter((tag) => !tag.startsWith("@aspect:"));
        state.tagsExclude = state.tagsExclude.filter((tag) => !tag.startsWith("@aspect:"));
        syncUrl({ replace: true });
      }
      await refreshAll();
    } catch (err) {
      setStatus(err.message, "error");
    }
  });

  const submitAddRule = async () => {
    if (state.rootId == null) return;
    const dim = $("input-rule-dim").value.trim();
    const msgEl = $("settings-rule-msg");
    msgEl.textContent = "";
    if (!dim) {
      msgEl.textContent = t("ruleDimRequiredMsg");
      $("input-rule-dim").focus();
      return;
    }
    const required = $("chk-rule-required").checked;
    const single = $("chk-rule-single").checked;
    const rawAllow = $("input-rule-allow").value.trim();
    const allowed_values = rawAllow
      ? rawAllow.split(/[,，;；]+/).map((s) => s.trim()).filter(Boolean)
      : [];
    try {
      await api(`/api/roots/${state.rootId}/rules`, {
        method: "PUT",
        body: JSON.stringify({ dimension: dim, required, single, allowed_values }),
      });
      $("input-rule-dim").value = "";
      $("input-rule-allow").value = "";
      await refreshMeta();
    } catch (err) {
      msgEl.textContent = err.message;
    }
  };
  $("btn-add-rule").addEventListener("click", submitAddRule);
  $("input-rule-dim").addEventListener("keydown", (e) => {
    if (e.key === "Enter") submitAddRule();
  });
  $("input-rule-allow").addEventListener("keydown", (e) => {
    if (e.key === "Enter") submitAddRule();
  });

  $("btn-check").addEventListener("click", () => {
    runLibraryCheck({ openModal: true, verifyDisk: $("chk-check-disk").checked });
  });
  $("status-health").addEventListener("click", () => {
    if (state.lastCheckReport) {
      openCheckModal();
    } else {
      runLibraryCheck({ openModal: true, verifyDisk: false });
    }
  });
  $("btn-rerun-check").addEventListener("click", () => {
    runLibraryCheck({ openModal: true, verifyDisk: $("chk-check-disk").checked });
  });
  $("btn-close-check").addEventListener("click", closeCheckModal);
  $("btn-done-check").addEventListener("click", closeCheckModal);
  $("modal-check").addEventListener("click", (e) => {
    if (e.target === $("modal-check")) closeCheckModal();
  });
  $("status-left").addEventListener("click", () => {
    if (typeof state.statusClickHandler === "function") {
      state.statusClickHandler();
    }
  });

  $("select-language").addEventListener("change", async (e) => {
    const lang = e.target.value;
    setLang(lang);
    syncSettingsControls();
    syncCollapseButton();
    rerenderDynamicViews();
    updateStatusHealthUI(state.lastCheckReport);
    try {
      await saveSettingsToServer();
    } catch {}
  });

  $("select-dblclick").addEventListener("change", async (e) => {
    state.doubleClickAction = e.target.value === "system" ? "system" : "web";
    try {
      await saveSettingsToServer();
    } catch {}
  });

  $("chk-hide-filtered-tags").addEventListener("change", async (e) => {
    state.hideFilteredTags = Boolean(e.target.checked);
    refreshListTagCellsInPlace();
    try {
      await saveSettingsToServer();
    } catch {}
  });

  $("chk-lan-share").addEventListener("change", async (e) => {
    const desired = Boolean(e.target.checked);
    const prev = state.lanShare;
    state.lanShare = desired;
    state.lanRemoteClosed = false;
    const isOverridden = Boolean(state.networkInfo?.host_override);
    state.lanSwitching = !isOverridden;
    syncSettingsControls();
    try {
      await saveSettingsToServer();
      if (isOverridden) {
        await loadNetworkInfo();
      } else {
        await waitForLanSwitch(desired);
      }
    } catch (err) {
      state.lanShare = prev;
      setStatus(err.message, true);
    } finally {
      state.lanSwitching = false;
      syncSettingsControls();
    }
  });

  $("btn-cancel-running-scan").addEventListener("click", cancelRunningScan);

  $("btn-rescan").addEventListener("click", async () => {
    if (!state.roots.length || state.rootId == null) {
      openScanModal();
      return;
    }
    setStatus(t("statusRescanning"));
    try {
      await api("/api/roots/scan", {
        method: "POST",
        body: JSON.stringify({
          root_id: state.rootId,
          compute_md5: false,
          generate_thumbs: false,
        }),
      });
      startScanPolling(true);
    } catch (err) {
      setStatus(t("statusRescanFailed", { err: err.message }), true);
    }
  });

  $("btn-close-player").addEventListener("click", closePlayerModal);
  $("modal-player").addEventListener("click", (e) => {
    if (e.target === $("modal-player")) closePlayerModal();
  });
  $("btn-player-system").addEventListener("click", () => {
    if (state.playingFileId != null) {
      api(`/api/files/${state.playingFileId}/open`, { method: "POST" });
    }
  });

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      closePlayerModal();
      closeScanModal();
      closeSettingsModal();
      closeCheckModal();
    }
  });
}

applyStaticI18n();
syncSettingsControls();
loadViewPrefs();
applyStateFromUrl();
history.replaceState({ navKey: state.navKey }, "", window.location.pathname + window.location.search);
initPaneResizers();
initContentDelegation();
initEvents();
loadSettings()
  .then(() => refreshAll())
  .then(() => startScanPolling())
  .catch((err) => setStatus(t("statusInitFailed", { err: err.message }), true));
