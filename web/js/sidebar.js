import { t } from "/i18n.js";
import { $, state } from "./state.js";
import {
  escapeHtml,
  formatDimLabel,
  formatDuration,
  formatDurationRangeLabel,
  formatTagFullLabel,
  formatTagValueLabel,
  getDimToneClass,
} from "./utils.js";
import { expandFolderAncestors, syncUrl } from "./url_state.js";
import { closeMobileDrawer, isMobileViewport } from "./mobile.js";
import {
  clearAllFilters,
  enterFolder,
  refreshContent,
  setDurationFilter,
  toggleTagExclude,
  toggleTagInclude,
} from "./actions.js";

const DIM_AUTO_COLLAPSE_THRESHOLD = 12;
const DIM_VISIBLE_CAP = 20;

let isDraggingDuration = false;

function clamp(v, lo, hi) {
  return Math.max(lo, Math.min(hi, v));
}

function durationBoundEquals(a, b) {
  if (a == null && b == null) return true;
  if (a == null || b == null) return false;
  return Math.abs(a - b) < 1e-6;
}

function paintDurationSlider(valMin, valMax, bounds) {
  const fill = $("duration-slider-fill");
  const label = $("duration-range-label");
  const minInput = $("range-dur-min");
  const maxInput = $("range-dur-max");
  const span = Math.max(1, bounds.max - bounds.min);
  const leftPct = clamp(((valMin - bounds.min) / span) * 100, 0, 100);
  const rightPct = clamp(((valMax - bounds.min) / span) * 100, 0, 100);

  if (fill) {
    fill.style.left = `${leftPct}%`;
    fill.style.width = `${Math.max(0, rightPct - leftPct)}%`;
  }

  const isFiltered = valMin > bounds.min || valMax < bounds.max;
  if (label) {
    label.textContent = `${formatDuration(valMin)} – ${formatDuration(valMax)}`;
    label.classList.toggle("active", isFiltered);
  }

  // Keep left thumb reachable when both thumbs meet near the right end
  if (minInput && maxInput) {
    minInput.style.zIndex = valMin >= bounds.min + span * 0.5 ? "3" : "2";
    maxInput.style.zIndex = valMin >= bounds.min + span * 0.5 ? "2" : "3";
  }
}

export function syncDurationFilterUI() {
  const section = $("duration-filter-section");
  const minInput = $("range-dur-min");
  const maxInput = $("range-dur-max");
  if (!section || !minInput || !maxInput) return;

  const bounds = state.durationBounds;
  if (!bounds || bounds.max <= bounds.min) {
    section.classList.add("hidden");
    return;
  }

  section.classList.remove("hidden");
  if (isDraggingDuration) return;

  minInput.min = String(bounds.min);
  minInput.max = String(bounds.max);
  maxInput.min = String(bounds.min);
  maxInput.max = String(bounds.max);

  let curMin =
    state.minDurationSec != null
      ? clamp(Math.round(state.minDurationSec), bounds.min, bounds.max)
      : bounds.min;
  let curMax =
    state.maxDurationSec != null
      ? clamp(Math.round(state.maxDurationSec), bounds.min, bounds.max)
      : bounds.max;
  if (curMin > curMax) {
    curMax = curMin;
  }

  minInput.value = String(curMin);
  maxInput.value = String(curMax);
  paintDurationSlider(curMin, curMax, bounds);
}

export function initDurationFilterEvents() {
  const wrap = $("duration-slider-wrap");
  const minInput = $("range-dur-min");
  const maxInput = $("range-dur-max");
  if (!wrap || !minInput || !maxInput) return;

  let durTimer = null;

  const commitSlider = ({ replaceUrl = true } = {}) => {
    const bounds = state.durationBounds;
    if (!bounds || bounds.max <= bounds.min) return;
    const valMin = Number(minInput.value);
    const valMax = Number(maxInput.value);
    const nextMin = valMin <= bounds.min ? null : valMin;
    const nextMax = valMax >= bounds.max ? null : valMax;
    if (
      durationBoundEquals(state.minDurationSec, nextMin) &&
      durationBoundEquals(state.maxDurationSec, nextMax)
    ) {
      return;
    }
    setDurationFilter(nextMin, nextMax, { replaceUrl });
  };

  const handleRangeInput = (changed) => {
    const bounds = state.durationBounds;
    if (!bounds || bounds.max <= bounds.min) return;
    let valMin = Number(minInput.value);
    let valMax = Number(maxInput.value);
    if (changed === "min" && valMin > valMax) {
      valMin = valMax;
      minInput.value = String(valMin);
    } else if (changed === "max" && valMax < valMin) {
      valMax = valMin;
      maxInput.value = String(valMax);
    }
    paintDurationSlider(valMin, valMax, bounds);
    clearTimeout(durTimer);
    durTimer = setTimeout(() => commitSlider({ replaceUrl: true }), 160);
  };

  const startDrag = () => {
    isDraggingDuration = true;
  };
  const endDrag = () => {
    if (!isDraggingDuration) return;
    isDraggingDuration = false;
  };

  minInput.addEventListener("pointerdown", startDrag);
  maxInput.addEventListener("pointerdown", startDrag);
  window.addEventListener("pointerup", endDrag);
  window.addEventListener("pointercancel", endDrag);

  minInput.addEventListener("input", () => handleRangeInput("min"));
  maxInput.addEventListener("input", () => handleRangeInput("max"));

  for (const input of [minInput, maxInput]) {
    input.addEventListener("change", () => {
      isDraggingDuration = false;
      clearTimeout(durTimer);
      commitSlider({ replaceUrl: true });
    });
  }

  wrap.addEventListener("pointerdown", (e) => {
    if (e.target === minInput || e.target === maxInput) return;
    const bounds = state.durationBounds;
    if (!bounds || bounds.max <= bounds.min) return;
    const rect = wrap.getBoundingClientRect();
    const ratio = clamp((e.clientX - rect.left) / Math.max(1, rect.width), 0, 1);
    const target = Math.round(bounds.min + ratio * (bounds.max - bounds.min));
    const curMin = Number(minInput.value);
    const curMax = Number(maxInput.value);
    if (Math.abs(target - curMin) <= Math.abs(target - curMax)) {
      minInput.value = String(Math.min(target, curMax));
    } else {
      maxInput.value = String(Math.max(target, curMin));
    }
    paintDurationSlider(Number(minInput.value), Number(maxInput.value), bounds);
    clearTimeout(durTimer);
    commitSlider({ replaceUrl: false });
  });
}

export function renderRootSwitcher() {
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
  const label = $("select-root-label");
  if (label) {
    const opt = select.options[select.selectedIndex];
    label.textContent = opt ? opt.textContent : "";
  }
}

export function renderQuickViews() {
  document.querySelectorAll("#quick-views .nav-item").forEach((btn) => {
    const m = btn.dataset.mode;
    const isActive = state.folderId == null && state.mode === m;
    btn.classList.toggle("active", isActive);
  });
}

export function syncFolderTreeActive() {
  document.querySelectorAll("#folder-tree .tree-row").forEach((row) => {
    row.classList.toggle("active", Number(row.dataset.fid) === state.folderId);
  });
}

export function renderFolderTree() {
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
      if (isMobileViewport()) {
        closeMobileDrawer();
      }
    });
  });
}

export function revealFolderInTree(folderId) {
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

export function syncTagFacetClasses() {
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

export function renderTagFacets() {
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
    btn.addEventListener("click", () => {
      if (isMobileViewport() && state.mobileTagFilterMode === "exclude") {
        toggleTagExclude(full);
      } else {
        toggleTagInclude(full);
      }
    });
    btn.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      toggleTagExclude(full);
    });
  });
}

export function renderTagSuggestions() {
  const dl = $("tag-suggestions");
  dl.innerHTML = state.tags
    .filter((tag) => tag.dimension !== "@aspect")
    .map((tag) => `<option value="${escapeHtml(tag.full)}"></option>`)
    .join("");
}

export function renderBreadcrumbs() {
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
  const html = crumbs.join("");

  const targets = [$("breadcrumbs"), $("mobile-breadcrumbs")].filter(Boolean);
  for (const nav of targets) {
    nav.innerHTML = html;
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
            state.pendingSelection = { fileId: null, folderId: prevFolderId };
          }
          enterFolder(targetId);
        }
      });
    });
  }

  const mobileNav = $("mobile-breadcrumbs");
  if (mobileNav) {
    mobileNav.scrollLeft = mobileNav.scrollWidth;
  }
}

export function renderActiveFiltersBar() {
  const bar = $("active-filters-bar");
  const pills = [];
  if (state.mode === "untagged") {
    pills.push(`<span class="active-pill">${escapeHtml(t("filterUntaggedOnly"))} <button data-clear="untagged">&times;</button></span>`);
  }
  if (state.minDurationSec != null || state.maxDurationSec != null) {
    const range = formatDurationRangeLabel(state.minDurationSec, state.maxDurationSec);
    pills.push(`<span class="active-pill include">${escapeHtml(t("filterDuration", { range }))} <button data-clear="duration">&times;</button></span>`);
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
      if (key === "duration") {
        state.minDurationSec = null;
        state.maxDurationSec = null;
        syncDurationFilterUI();
      }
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
