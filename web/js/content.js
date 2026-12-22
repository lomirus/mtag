import { t } from "/i18n.js";
import { $, state } from "./state.js";
import { escapeHtml, formatDuration, formatSize, getDimToneClass } from "./utils.js";
import { syncUrl } from "./url_state.js";
import { enterFolder, refreshContent, selectFile, selectFolder } from "./actions.js";
import { activateFile } from "./player.js";
import { openScanModal } from "./scan.js";
import { isMobileViewport } from "./mobile.js";

const LIST_CHUNK_SIZE = 150;
const GRID_CHUNK_SIZE = 100;

const SERIES_ICON_SVG = `<svg class="file-folder-pill-icon" width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="4" y="8" width="16" height="12" rx="2"></rect><path d="M7 5h10"></path><path d="M9 2h6"></path></svg>`;
const FOLDER_ICON_SVG = `<svg class="file-folder-pill-icon" width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"></path></svg>`;

function renderOriginPillHtml(label, { isSeries = false, title = "", extraClass = "" } = {}) {
  if (!label) return "";
  const icon = isSeries ? SERIES_ICON_SVG : FOLDER_ICON_SVG;
  const cls = extraClass ? `file-folder-pill ${extraClass}` : "file-folder-pill";
  const titleAttr = title ? ` title="${escapeHtml(title)}"` : "";
  return `<span class="${cls}"${titleAttr}>${icon}<span class="file-folder-pill-text">${escapeHtml(label)}</span></span>`;
}

function renderListOriginHtml(f, { includeTitle = true } = {}) {
  if (f.folder_id === state.folderId) return "";
  const inSameSeries =
    f.series_folder_id != null &&
    (state.folderId === f.series_folder_id ||
      Boolean(state.browseData?.breadcrumbs?.some((b) => b.id === f.series_folder_id)));
  const isSeriesOrigin = Boolean(f.series_name && !inSameSeries);
  const label = isSeriesOrigin ? f.series_name : f.folder_name;
  if (!label) return "";
  return renderOriginPillHtml(label, {
    isSeries: isSeriesOrigin,
    title: includeTitle ? f.rel_path : "",
  });
}

export function stopContentObserver() {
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

export function renderContentArea(targetScrollTop = 0) {
  const area = $("content-area");
  const data = state.browseData;
  if (!data) return;

  stopContentObserver();
  const gen = ++state.renderGen;

  if (!state.roots.length) {
    if (isMobileViewport()) {
      area.innerHTML = `
        <div class="empty-state">
          <h3>${escapeHtml(t("emptyNoDirsTitle"))}</h3>
          <p>${escapeHtml(t("mobileEmptyNoDirsDesc"))}</p>
        </div>
      `;
      return;
    }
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

  const hasItems = data.series_cards.length > 0 || data.files.length > 0;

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

export function renderTagInlineHtml(tags, hiddenTagSet = null, { emptyFallback = true } = {}) {
  if (!tags || !tags.length) return emptyFallback ? `<span class="muted">-</span>` : "";
  const visible = hiddenTagSet ? tags.filter((tag) => !hiddenTagSet.has(tag.full)) : tags;
  if (!visible.length) return emptyFallback ? `<span class="muted">-</span>` : "";
  return `<div class="tag-inline-list">${visible
    .map(
      (tag) =>
        `<span class="tag-badge ${getDimToneClass(tag.dimension)} ${tag.inherited ? "inherited" : ""}" title="${escapeHtml(tag.full)}">${escapeHtml(tag.name)}</span>`
    )
    .join("")}</div>`;
}

function renderMobileListRowHtml(item, hiddenTagSet = null) {
  if (item.kind === "series") {
    const s = item.v;
    const thumb = s.cover_file_id
      ? `<img src="/api/thumbs/${s.cover_file_id}" alt="" loading="lazy" decoding="async" />`
      : `<span class="row-icon">🎞</span>`;
    const tagsHtml = renderTagInlineHtml(s.tags, hiddenTagSet, { emptyFallback: false });
    return `
      <div class="mobile-list-row" data-folder-open="${s.folder_id}">
        <div class="mobile-row-thumb-wrap">
          ${thumb}
          <span class="mobile-row-corner">${escapeHtml(t("itemsUnit", { count: s.episode_count }))}</span>
        </div>
        <div class="mobile-row-body">
          <div class="mobile-row-title-line">
            <span class="mobile-row-title">${escapeHtml(s.name)}</span>
            <span class="mobile-row-chevron" aria-hidden="true">›</span>
          </div>
          <div class="mobile-row-meta">
            <span class="series-dot">${escapeHtml(t("seriesBadgeCount", { count: s.episode_count }))}</span>
            ${s.total_duration_sec > 0 ? `<span>${formatDuration(s.total_duration_sec)}</span>` : ""}
            <span>${formatSize(s.total_size)}</span>
          </div>
          <div class="mobile-row-tags tags-cell ${tagsHtml ? "" : "hidden"}">${tagsHtml}</div>
        </div>
      </div>
    `;
  }
  const f = item.v;
  const canThumb = f.has_thumb || f.media_type === "video" || f.media_type === "image";
  const thumb = canThumb
    ? `<img src="/api/thumbs/${f.id}" alt="" loading="lazy" decoding="async" />`
    : `<span class="row-icon">${f.media_type === "audio" ? "♪" : "▶"}</span>`;
  const corner = f.duration_sec
    ? formatDuration(f.duration_sec)
    : f.ext
      ? f.ext.toUpperCase()
      : "";
  const dim =
    f.width && f.height
      ? `${f.width}×${f.height}`
      : f.ext
        ? f.ext.toUpperCase()
        : "-";
  const originHtml = renderListOriginHtml(f, { includeTitle: false });
  const tagsHtml = renderTagInlineHtml(f.tags, hiddenTagSet, { emptyFallback: false });
  return `
    <div class="mobile-list-row" data-file-id="${f.id}">
      <div class="mobile-row-thumb-wrap">
        ${thumb}
        ${corner ? `<span class="mobile-row-corner">${escapeHtml(corner)}</span>` : ""}
      </div>
      <div class="mobile-row-body">
        <div class="mobile-row-title-line">
          <span class="mobile-row-title">${escapeHtml(f.filename)}</span>
        </div>
        <div class="mobile-row-meta">
          <span>${escapeHtml(dim)}</span>
          <span>${formatSize(f.size)}</span>
          ${originHtml}
        </div>
        <div class="mobile-row-tags tags-cell ${tagsHtml ? "" : "hidden"}">${tagsHtml}</div>
      </div>
    </div>
  `;
}

function renderListRowHtml(item, hiddenTagSet = null) {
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
  const originHtml = renderListOriginHtml(f, { includeTitle: true });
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
  const hiddenTagSet =
    state.hideFilteredTags && state.tagsAll.length > 0 ? new Set(state.tagsAll) : null;
  const items = [];
  let selectedIdx = -1;
  for (const s of data.series_cards) {
    if (state.selectedFolderId === s.folder_id) selectedIdx = items.length;
    items.push({ kind: "series", v: s });
  }
  for (const f of data.files) {
    if (state.selectedFileId === f.id) selectedIdx = items.length;
    items.push({ kind: "file", v: f });
  }

  if (isMobileViewport()) {
    const scrollNeed = targetScrollTop > 0 ? Math.ceil(targetScrollTop / 74) + 30 : 0;
    let rendered = Math.min(items.length, Math.max(LIST_CHUNK_SIZE, scrollNeed));
    const initialHtml = [];
    for (let i = 0; i < rendered; i++) {
      initialHtml.push(renderMobileListRowHtml(items[i], hiddenTagSet));
    }
    area.innerHTML = `<div class="mobile-list" id="mobile-list-wrap">${initialHtml.join("")}</div>`;
    if (rendered < items.length) {
      const listWrap = $("mobile-list-wrap");
      attachLoadMoreSentinel(area, gen, () => {
        if (!listWrap || rendered >= items.length) return false;
        const nextEnd = Math.min(items.length, rendered + LIST_CHUNK_SIZE);
        const chunk = [];
        for (let i = rendered; i < nextEnd; i++) {
          chunk.push(renderMobileListRowHtml(items[i], hiddenTagSet));
        }
        listWrap.insertAdjacentHTML("beforeend", chunk.join(""));
        rendered = nextEnd;
        return rendered < items.length;
      });
    }
    return;
  }

  const sortArrow = (col) => {
    const active = state.sortBy === col || (col === "name" && state.sortBy === "episode");
    if (!active) return "";
    return `<span class="sort-arrow">${state.sortDir === "asc" ? "↑" : "↓"}</span>`;
  };
  const sortCls = (col) => {
    const active = state.sortBy === col || (col === "name" && state.sortBy === "episode");
    return `sortable${active ? " sorted" : ""}`;
  };

  // Render enough rows upfront to cover viewport, restored scroll position, and restored selection
  const scrollNeed = targetScrollTop > 0 ? Math.ceil(targetScrollTop / 36) + 60 : 0;
  const selNeed = selectedIdx >= 0 ? selectedIdx + 40 : 0;
  let rendered = Math.min(items.length, Math.max(LIST_CHUNK_SIZE, scrollNeed, selNeed));

  const initialHtml = [];
  for (let i = 0; i < rendered; i++) {
    initialHtml.push(renderListRowHtml(items[i], hiddenTagSet));
  }

  area.innerHTML = `
    <table class="explorer-table">
      <thead>
        <tr>
          <th class="${sortCls("name")}" data-sort-col="name" style="width:36%">${escapeHtml(t("colName"))}${sortArrow("name")}</th>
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
        chunk.push(renderListRowHtml(items[i], hiddenTagSet));
      }
      tbody.insertAdjacentHTML("beforeend", chunk.join(""));
      rendered = nextEnd;
      return rendered < items.length;
    });
  }
}

function renderGridSeriesCardHtml(s) {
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
  const seriesHtml =
    !state.collapseSeries && f.series_name
      ? renderOriginPillHtml(f.series_name, {
          isSeries: true,
          title: f.series_name,
          extraClass: "grid-card-series",
        })
      : "";
  return `
    <div class="grid-card ${selected ? "selected" : ""}" data-file-id="${f.id}">
      <div class="grid-thumb-wrap">
        ${thumb}
        ${corner ? `<span class="thumb-corner">${escapeHtml(corner)}</span>` : ""}
      </div>
      <div class="grid-card-body">
        <div class="grid-card-title" title="${escapeHtml(f.filename)}">${escapeHtml(f.filename)}</div>
        ${seriesHtml}
        <div class="grid-card-meta">
          <span>${f.width && f.height ? `${f.width}×${f.height}` : f.ext ? f.ext.toUpperCase() : "-"}</span>
          <span>${formatSize(f.size)}</span>
        </div>
      </div>
    </div>
  `;
}

function renderGridView(area, data, gen, targetScrollTop) {
  const seriesItems = data.series_cards;
  let selectedSeriesIdx = -1;
  if (state.selectedFolderId != null) {
    selectedSeriesIdx = seriesItems.findIndex((s) => s.folder_id === state.selectedFolderId);
  }
  const files = data.files;
  let selectedFileIdx = -1;
  if (state.selectedFileId != null) {
    selectedFileIdx = files.findIndex((f) => f.id === state.selectedFileId);
  }

  const approxCols = Math.max(2, Math.floor((area.clientWidth || 800) / 190));
  const scrollNeed = targetScrollTop > 0 ? (Math.ceil(targetScrollTop / 180) + 6) * approxCols : 0;
  const totalItems = seriesItems.length + files.length;
  const selNeed =
    selectedFileIdx >= 0
      ? seriesItems.length + selectedFileIdx + approxCols * 4
      : selectedSeriesIdx >= 0
        ? selectedSeriesIdx + approxCols * 4
        : 0;
  let rendered = Math.min(totalItems, Math.max(GRID_CHUNK_SIZE, scrollNeed, selNeed));

  const sections = [];
  let seriesRendered = Math.min(seriesItems.length, rendered);
  let filesRendered = Math.max(0, rendered - seriesItems.length);

  if (seriesItems.length) {
    const cards = [];
    for (let i = 0; i < seriesRendered; i++) {
      cards.push(renderGridSeriesCardHtml(seriesItems[i]));
    }
    sections.push(
      `<div class="grid-section-title">${escapeHtml(t("gridSeriesSection"))}</div><div class="media-grid" id="grid-series-wrap">${cards.join("")}</div>`
    );
  }

  if (files.length && filesRendered > 0) {
    const cards = [];
    for (let i = 0; i < filesRendered; i++) {
      cards.push(renderGridFileCardHtml(files[i]));
    }
    const heading = seriesItems.length
      ? `<div class="grid-section-title">${escapeHtml(t("gridFilesSection"))}</div>`
      : "";
    sections.push(`${heading}<div class="media-grid" id="grid-files-wrap">${cards.join("")}</div>`);
  }

  area.innerHTML = sections.join("");

  if (rendered < totalItems) {
    attachLoadMoreSentinel(area, gen, () => {
      if (rendered >= totalItems) return false;
      const target = Math.min(totalItems, rendered + GRID_CHUNK_SIZE);
      if (seriesRendered < seriesItems.length) {
        const nextSeries = Math.min(seriesItems.length, target);
        const sWrap = $("grid-series-wrap");
        if (sWrap) {
          const chunk = [];
          for (let i = seriesRendered; i < nextSeries; i++) {
            chunk.push(renderGridSeriesCardHtml(seriesItems[i]));
          }
          sWrap.insertAdjacentHTML("beforeend", chunk.join(""));
        }
        seriesRendered = nextSeries;
      }
      const wantFiles = Math.max(0, target - seriesItems.length);
      if (wantFiles > filesRendered && files.length) {
        let wrap = $("grid-files-wrap");
        if (!wrap) {
          const sentinel = area.querySelector(".load-more-sentinel");
          const heading = seriesItems.length
            ? `<div class="grid-section-title">${escapeHtml(t("gridFilesSection"))}</div>`
            : "";
          const html = `${heading}<div class="media-grid" id="grid-files-wrap"></div>`;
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
      rendered = seriesRendered + filesRendered;
      return rendered < totalItems;
    });
  }
}

export function refreshListTagCellsInPlace() {
  if (state.view !== "list" || !state.browseData) return;
  const tbody = $("explorer-tbody");
  const mobileWrap = $("mobile-list-wrap");
  if (!tbody && !mobileWrap) return;
  const hiddenTagSet =
    state.hideFilteredTags && state.tagsAll.length > 0 ? new Set(state.tagsAll) : null;

  const seriesTagsMap = new Map();
  for (const s of state.browseData.series_cards || []) seriesTagsMap.set(s.folder_id, s.tags);
  const fileTagsMap = new Map();
  for (const f of state.browseData.files || []) fileTagsMap.set(f.id, f.tags);

  if (tbody) {
    tbody.querySelectorAll("tr.explorer-row").forEach((row) => {
      const cell = row.querySelector(".tags-cell");
      if (!cell) return;
      if (row.dataset.fileId) {
        const tags = fileTagsMap.get(Number(row.dataset.fileId));
        if (tags) cell.innerHTML = renderTagInlineHtml(tags, hiddenTagSet);
      } else if (row.dataset.folderOpen) {
        const tags = seriesTagsMap.get(Number(row.dataset.folderOpen));
        if (tags) cell.innerHTML = renderTagInlineHtml(tags, hiddenTagSet);
      }
    });
  }

  if (mobileWrap) {
    mobileWrap.querySelectorAll(".mobile-list-row").forEach((row) => {
      const cell = row.querySelector(".tags-cell");
      if (!cell) return;
      const tags = row.dataset.fileId
        ? fileTagsMap.get(Number(row.dataset.fileId))
        : row.dataset.folderOpen
          ? seriesTagsMap.get(Number(row.dataset.folderOpen))
          : null;
      if (!tags) return;
      const html = renderTagInlineHtml(tags, hiddenTagSet, { emptyFallback: false });
      cell.innerHTML = html;
      cell.classList.toggle("hidden", !html);
    });
  }
}

export function initContentDelegation() {
  const area = $("content-area");
  area.addEventListener("click", (e) => {
    const th = e.target.closest("th[data-sort-col]");
    if (th) {
      const col = th.dataset.sortCol;
      const isSame = state.sortBy === col || (col === "name" && state.sortBy === "episode");
      if (isSame) {
        state.sortBy = col;
        state.sortDir = state.sortDir === "asc" ? "desc" : "asc";
      } else {
        state.sortBy = col;
        state.sortDir = col === "name" ? "asc" : "desc";
      }
      syncUrl({ replace: true });
      refreshContent();
      return;
    }
    const folderEl = e.target.closest("[data-folder-open]");
    if (folderEl) {
      const fid = Number(folderEl.dataset.folderOpen);
      if (isMobileViewport()) {
        enterFolder(fid);
      } else {
        selectFolder(fid);
      }
      return;
    }
    const fileEl = e.target.closest("[data-file-id]");
    if (fileEl) {
      const fid = Number(fileEl.dataset.fileId);
      if (isMobileViewport()) {
        activateFile(fid);
      } else {
        selectFile(fid);
      }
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
      activateFile(Number(fileEl.dataset.fileId));
    }
  });
}
