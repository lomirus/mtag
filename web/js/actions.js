import { t } from "/i18n.js";
import { $, state } from "./state.js";
import { api, rebuildDimToneMap, setStatus } from "./utils.js";
import { resolveActiveRoot, saveActiveRootPref, syncUrl } from "./url_state.js";
import {
  renderActiveFiltersBar,
  renderBreadcrumbs,
  renderFolderTree,
  renderQuickViews,
  renderRootSwitcher,
  renderTagFacets,
  renderTagSuggestions,
  revealFolderInTree,
  syncDurationFilterUI,
  syncFolderTreeActive,
  syncTagFacetClasses,
} from "./sidebar.js";
import { renderContentArea } from "./content.js";
import { renderInspector } from "./inspector.js";
import { renderSettingsRootOptions, renderSettingsRoots } from "./settings.js";
import { scheduleSilentHealthCheck } from "./check.js";
import { isMobileViewport, syncMobileUiState } from "./mobile.js";

export async function refreshMeta() {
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
    state.durationBounds = null;
    state.rootRules = [];
    $("stat-all").textContent = "0";
    $("stat-untagged").textContent = "0";
    renderRootSwitcher();
    renderFolderTree();
    syncDurationFilterUI();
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
  syncMobileUiState();
}

export async function refreshContent() {
  const reqId = ++state.browseReqId;

  const params = new URLSearchParams();
  if (state.rootId != null) {
    params.set("root_id", String(state.rootId));
  }
  if (state.folderId != null) {
    params.set("folder_id", String(state.folderId));
  }
  params.set("recursive", "1");
  if (state.query.trim()) params.set("q", state.query.trim());
  if (state.mode === "untagged") params.set("untagged", "1");
  if (state.minDurationSec != null) params.set("min_duration", String(state.minDurationSec));
  if (state.maxDurationSec != null) params.set("max_duration", String(state.maxDurationSec));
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
  if (
    typeof data.duration_min_sec === "number" &&
    typeof data.duration_max_sec === "number" &&
    Number.isFinite(data.duration_min_sec) &&
    Number.isFinite(data.duration_max_sec)
  ) {
    const min = Math.floor(data.duration_min_sec);
    const max = Math.ceil(data.duration_max_sec);
    state.durationBounds = max > min ? { min, max } : null;
  } else {
    state.durationBounds = null;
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
    const stillVisible = state.browseData.series_cards.some(
      (s) => s.folder_id === state.selectedFolderId
    );
    if (!stillVisible) {
      state.selectedFolderId = null;
    }
  }

  // Commit all layout & content updates atomically in one frame to eliminate double-jump flicker
  const preserveTop = state.pendingScrollTop !== null ? state.pendingScrollTop : contentEl.scrollTop;
  state.pendingScrollTop = null;

  renderQuickViews();
  syncFolderTreeActive();
  syncDurationFilterUI();
  renderTagFacets();
  renderBreadcrumbs();
  renderActiveFiltersBar();
  renderContentArea(preserveTop);
  renderInspector();
  syncMobileUiState();

  contentEl.scrollTop = preserveTop;
  requestAnimationFrame(() => {
    contentEl.scrollTop = preserveTop;
    state.scrollMemory.set(state.navKey, contentEl.scrollTop);
  });

  const totalCount = state.browseData.series_cards.length + state.browseData.files.length;
  setStatus(t("statusCount", { total: totalCount, files: state.browseData.files.length }));
}

export function rerenderDynamicViews() {
  renderRootSwitcher();
  renderQuickViews();
  renderFolderTree();
  syncDurationFilterUI();
  renderTagFacets();
  renderBreadcrumbs();
  renderActiveFiltersBar();
  renderContentArea();
  renderInspector();
  renderSettingsRoots();
  renderSettingsRootOptions();
  syncMobileUiState();

  if (state.browseData) {
    const totalCount = state.browseData.series_cards.length + state.browseData.files.length;
    setStatus(t("statusCount", { total: totalCount, files: state.browseData.files.length }));
  } else {
    setStatus(t("statusReady"));
  }
}

export async function refreshAll() {
  await refreshMeta();
  await refreshContent();
  if (!isMobileViewport()) {
    scheduleSilentHealthCheck();
  }
}

export async function switchRoot(newRootId, { pushHistory = true } = {}) {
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
  state.minDurationSec = null;
  state.maxDurationSec = null;
  state.durationBounds = null;
  state.selectedFileId = null;
  state.selectedFile = null;
  state.selectedFolderId = null;
  state.expandedFolders.clear();
  state.facetTags = null;
  state.settingsSelectedDim = null;
  state.settingsDimTagFilter = "";
  state.settingsEditingTagId = null;

  syncUrl({ replace: !pushHistory });
  await refreshAll();
}

export function locateFolder(folderId, { highlightTagId = null, clearFilters = false } = {}) {
  if (folderId == null) return;
  const alreadyHere =
    state.mode === "folder" &&
    state.folderId === folderId &&
    state.selectedFileId == null &&
    state.selectedFolderId == null &&
    !clearFilters;

  if (alreadyHere && highlightTagId == null) {
    revealFolderInTree(folderId);
    return;
  }

  const prevSelection = {
    fileId: state.selectedFileId,
    folderId: state.selectedFolderId,
  };
  if (clearFilters) {
    state.query = "";
    $("search-input").value = "";
    state.tagsAll = [];
    state.tagsExclude = [];
    state.minDurationSec = null;
    state.maxDurationSec = null;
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

export function enterFolder(folderId) {
  const targetFolder = state.folders.find((f) => f.id === folderId);
  if (
    targetFolder?.is_series &&
    state.collapseSeries &&
    (state.minDurationSec != null || state.maxDurationSec != null)
  ) {
    // Duration filter on a collapsed view targeted total series duration;
    // reset it for the new episode view (browser Back restores the previous filter).
    state.minDurationSec = null;
    state.maxDurationSec = null;
  }
  state.mode = "folder";
  state.folderId = folderId;
  state.selectedFileId = null;
  state.selectedFile = null;
  state.selectedFolderId = null;
  syncUrl({ leavingFolderId: folderId });
  syncFolderTreeActive();
  refreshContent();
}

export function selectFile(fileId) {
  state.selectedFolderId = null;
  state.selectedFileId = fileId;
  state.selectedFile = state.browseData?.files.find((f) => f.id === fileId) || null;
  const area = $("content-area");
  area.querySelectorAll(".selected").forEach((el) => el.classList.remove("selected"));
  const target = area.querySelector(`[data-file-id="${fileId}"]`);
  if (target) target.classList.add("selected");
  renderInspector();
}

export function selectFolder(folderId) {
  state.selectedFileId = null;
  state.selectedFile = null;
  state.selectedFolderId = folderId;
  const area = $("content-area");
  area.querySelectorAll(".selected").forEach((el) => el.classList.remove("selected"));
  const target = area.querySelector(`[data-folder-open="${folderId}"]`);
  if (target) target.classList.add("selected");
  renderInspector();
}

export function toggleTagInclude(full) {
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

export function toggleTagExclude(full) {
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

export function setDurationFilter(minSec, maxSec, { replaceUrl = false } = {}) {
  state.minDurationSec = minSec != null && Number.isFinite(minSec) && minSec >= 0 ? minSec : null;
  state.maxDurationSec = maxSec != null && Number.isFinite(maxSec) && maxSec >= 0 ? maxSec : null;
  syncUrl({ replace: replaceUrl });
  syncDurationFilterUI();
  syncMobileUiState();
  refreshContent();
}

export function clearAllFilters() {
  state.query = "";
  $("search-input").value = "";
  const mobileSearch = $("mobile-search-input");
  if (mobileSearch) mobileSearch.value = "";
  state.tagsAll = [];
  state.tagsExclude = [];
  state.minDurationSec = null;
  state.maxDurationSec = null;
  if (state.mode === "untagged") state.mode = state.folderId ? "folder" : "all";
  syncUrl();
  syncDurationFilterUI();
  syncTagFacetClasses();
  syncMobileUiState();
  refreshContent();
}
