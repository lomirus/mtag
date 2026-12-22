import { LANGUAGES, applyStaticI18n, getLang, setLang, t } from "/i18n.js";
import { $, state } from "./state.js";
import {
  api,
  copyTextToClipboard,
  escapeHtml,
  getDimToneClass,
  isLocalBrowserHost,
  setStatus,
} from "./utils.js";
import { saveActiveRootPref, syncCollapseButton, syncUrl } from "./url_state.js";
import { refreshAll, refreshMeta, switchRoot } from "./actions.js";
import { renderTagFacets } from "./sidebar.js";
import { refreshListTagCellsInPlace } from "./content.js";
import { renderInspector } from "./inspector.js";

export async function loadSettings() {
  try {
    const s = await api("/api/settings");
    if (s?.language) {
      setLang(s.language);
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

export async function loadNetworkInfo() {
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

export async function saveSettingsToServer() {
  return api("/api/settings", {
    method: "PUT",
    body: JSON.stringify({
      language: getLang(),
      hide_filtered_tags: state.hideFilteredTags,
      lan_share: state.lanShare,
    }),
  });
}

export async function waitForLanSwitch(desiredLanShare) {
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
      if (
        !info.switching &&
        (info.host_override || info.lan_accessible === desiredLanShare || info.last_error)
      ) {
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

export function syncSettingsControls() {
  const sel = $("select-language");
  if (sel) {
    if (!sel.options.length) {
      sel.innerHTML = LANGUAGES.map(
        (l) => `<option value="${l.code}">${escapeHtml(l.label)}</option>`
      ).join("");
    }
    sel.value = getLang();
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

export function renderLanShareInfo() {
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

export function renderSettingsRoots() {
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
        state.minDurationSec = null;
        state.maxDurationSec = null;
        state.selectedFileId = null;
        state.selectedFile = null;
        state.selectedFolderId = null;
        state.expandedFolders.clear();
        state.settingsSelectedDim = null;
        state.settingsDimTagFilter = "";
        state.settingsEditingTagId = null;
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
    for (const s of state.browseData.series_cards || []) sortBadges(s.tags);
    for (const f of state.browseData.files || []) sortBadges(f.tags);
    if (state.browseData.current_folder) sortBadges(state.browseData.current_folder.tags);
  }
  if (state.selectedFile) sortBadges(state.selectedFile.tags);
}

export async function saveCurrentRootDimOrder(newOrder) {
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

const SETTINGS_DIM_TAGS_CAP = 10;

function settingsDimExpandKey(rootId, dim) {
  return `${rootId ?? 0}:${dim}`;
}

function getActiveTagsForDimension(dim) {
  return (state.tags || []).filter((tag) => tag.dimension === dim && tag.id > 0);
}

function normalizeTagRenameInput(dim, raw) {
  let val = String(raw ?? "").trim();
  const prefixAscii = `${dim}:`;
  const prefixFull = `${dim}：`;
  if (val.startsWith(prefixAscii)) {
    val = val.slice(prefixAscii.length).trim();
  } else if (val.startsWith(prefixFull)) {
    val = val.slice(prefixFull.length).trim();
  }
  return val;
}

function replaceFilterTag(list, oldFull, newFull) {
  const next = [];
  for (const item of list) {
    const mapped = item === oldFull ? newFull : item;
    if (mapped && !next.includes(mapped)) {
      next.push(mapped);
    }
  }
  return next;
}

function renderSelectedDimTagsBody(drawerEl, currentRoot, dim) {
  if (!drawerEl) return;
  const dimTags = getActiveTagsForDimension(dim);
  const summaryEl = drawerEl.querySelector(".dim-tags-summary");
  const listEl = drawerEl.querySelector(".dim-tags-list");
  const footerEl = drawerEl.querySelector(".dim-tags-footer");
  const msgEl = drawerEl.querySelector(".dim-tags-msg");
  if (!listEl || !footerEl) return;

  const filterRaw = (state.settingsDimTagFilter || "").trim().toLowerCase();
  const isFiltering = filterRaw.length > 0;
  const filteredTags = isFiltering
    ? dimTags.filter((tag) => tag.name.toLowerCase().includes(filterRaw))
    : dimTags;

  if (summaryEl) {
    summaryEl.textContent = isFiltering
      ? t("settingsDimTagsFilteredSummary", {
          shown: filteredTags.length,
          total: dimTags.length,
        })
      : t("settingsDimTagsSummary", { count: dimTags.length });
  }

  if (
    state.settingsEditingTagId != null &&
    !dimTags.some((tag) => tag.id === state.settingsEditingTagId)
  ) {
    state.settingsEditingTagId = null;
  }

  if (!dimTags.length) {
    listEl.innerHTML = `<div class="dim-tags-empty">${escapeHtml(t("settingsDimTagsEmpty"))}</div>`;
    footerEl.innerHTML = "";
    footerEl.classList.add("hidden");
    return;
  }

  if (!filteredTags.length) {
    listEl.innerHTML = `<div class="dim-tags-empty">${escapeHtml(t("settingsDimTagsNoMatch"))}</div>`;
    footerEl.innerHTML = "";
    footerEl.classList.add("hidden");
    return;
  }

  const expandKey = settingsDimExpandKey(currentRoot.id, dim);
  const isExpanded = isFiltering || state.settingsExpandedDims.has(expandKey);
  let visibleTags = filteredTags;
  let hiddenCount = 0;

  if (!isExpanded && filteredTags.length > SETTINGS_DIM_TAGS_CAP) {
    visibleTags = filteredTags.slice(0, SETTINGS_DIM_TAGS_CAP);
    if (
      state.settingsEditingTagId != null &&
      !visibleTags.some((tag) => tag.id === state.settingsEditingTagId)
    ) {
      const editingTag = filteredTags.find((tag) => tag.id === state.settingsEditingTagId);
      if (editingTag) {
        visibleTags = [...visibleTags, editingTag];
      }
    }
    hiddenCount = Math.max(0, filteredTags.length - visibleTags.length);
  }

  listEl.classList.toggle("scrollable", isExpanded || visibleTags.length > SETTINGS_DIM_TAGS_CAP);
  listEl.innerHTML = visibleTags
    .map((tag) => {
      if (state.settingsEditingTagId === tag.id) {
        return `
          <div class="dim-tag-row editing" data-tag-row="${tag.id}">
            <input
              type="text"
              class="dim-tag-rename-input"
              id="input-rename-dim-tag-${tag.id}"
              value="${escapeHtml(tag.name)}"
              placeholder="${escapeHtml(t("settingsRenameTagPlaceholder"))}"
              autocomplete="off"
            />
            <div class="dim-tag-actions">
              <button type="button" class="btn-primary dim-tag-save-btn" data-save-dim-tag="${tag.id}">${escapeHtml(t("settingsSave"))}</button>
              <button type="button" class="btn-ghost dim-tag-cancel-btn" data-cancel-dim-tag="${tag.id}">${escapeHtml(t("cancel"))}</button>
            </div>
          </div>
        `;
      }
      return `
        <div class="dim-tag-row" data-tag-row="${tag.id}">
          <div class="dim-tag-info">
            <span class="dim-tag-name" title="${escapeHtml(tag.full)}">${escapeHtml(tag.name)}</span>
            <span class="dim-tag-count">${escapeHtml(t("settingsDimTagFileCount", { count: tag.file_count }))}</span>
          </div>
          <div class="dim-tag-actions">
            <button type="button" class="dim-tag-btn" data-rename-dim-tag="${tag.id}">${escapeHtml(t("settingsRenameTag"))}</button>
            <button type="button" class="dim-tag-btn danger" data-delete-dim-tag="${tag.id}">${escapeHtml(t("settingsDeleteTag"))}</button>
          </div>
        </div>
      `;
    })
    .join("");

  if (!isFiltering && filteredTags.length > SETTINGS_DIM_TAGS_CAP) {
    footerEl.classList.remove("hidden");
    footerEl.innerHTML =
      hiddenCount > 0
        ? `<button type="button" class="dim-tags-toggle-more-btn" data-dim-tags-expand="1">${escapeHtml(t("settingsDimTagsShowMore", { count: hiddenCount }))}</button>`
        : `<button type="button" class="dim-tags-toggle-more-btn" data-dim-tags-collapse="1">${escapeHtml(t("settingsDimTagsShowLess"))}</button>`;
  } else {
    footerEl.classList.add("hidden");
    footerEl.innerHTML = "";
  }

  const expandBtn = footerEl.querySelector("[data-dim-tags-expand]");
  if (expandBtn) {
    expandBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      state.settingsExpandedDims.add(expandKey);
      renderSelectedDimTagsBody(drawerEl, currentRoot, dim);
    });
  }

  const collapseBtn = footerEl.querySelector("[data-dim-tags-collapse]");
  if (collapseBtn) {
    collapseBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      state.settingsExpandedDims.delete(expandKey);
      renderSelectedDimTagsBody(drawerEl, currentRoot, dim);
    });
  }

  listEl.querySelectorAll("[data-rename-dim-tag]").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      const tid = Number(btn.dataset.renameDimTag);
      if (msgEl) msgEl.textContent = "";
      state.settingsEditingTagId = tid;
      renderSelectedDimTagsBody(drawerEl, currentRoot, dim);
      const input = $(`input-rename-dim-tag-${tid}`);
      if (input) {
        input.focus();
        input.select();
      }
    });
  });

  if (state.settingsEditingTagId != null) {
    const tid = state.settingsEditingTagId;
    const targetTag = dimTags.find((tag) => tag.id === tid);
    const input = $(`input-rename-dim-tag-${tid}`);
    const saveBtn = listEl.querySelector(`[data-save-dim-tag="${tid}"]`);
    const cancelBtn = listEl.querySelector(`[data-cancel-dim-tag="${tid}"]`);

    const cancelEdit = () => {
      state.settingsEditingTagId = null;
      if (msgEl) msgEl.textContent = "";
      renderSelectedDimTagsBody(drawerEl, currentRoot, dim);
    };

    const submitEdit = async () => {
      if (!input || !targetTag) return;
      const nextName = normalizeTagRenameInput(dim, input.value);
      if (!nextName) {
        input.focus();
        return;
      }
      if (nextName === targetTag.name) {
        cancelEdit();
        return;
      }
      const willMerge = dimTags.some((tag) => tag.id !== tid && tag.name === nextName);
      if (
        willMerge &&
        !confirm(
          t("settingsRenameTagMergeConfirm", {
            root: currentRoot.name,
            old: targetTag.name,
            target: nextName,
          })
        )
      ) {
        input.focus();
        return;
      }

      if (msgEl) msgEl.textContent = "";
      if (saveBtn) saveBtn.disabled = true;
      if (cancelBtn) cancelBtn.disabled = true;
      input.disabled = true;

      const modalBody = document.querySelector("#modal-settings .modal-body");
      const prevModalScroll = modalBody ? modalBody.scrollTop : 0;
      const prevListScroll = listEl.scrollTop;

      try {
        const res = await api(`/api/roots/${currentRoot.id}/tags/${tid}`, {
          method: "PATCH",
          body: JSON.stringify({ name: nextName }),
        });
        state.settingsEditingTagId = null;
        if (res?.old_full && res?.new_full) {
          state.tagsAll = replaceFilterTag(state.tagsAll, res.old_full, res.new_full);
          state.tagsExclude = replaceFilterTag(state.tagsExclude, res.old_full, res.new_full);
          syncUrl({ replace: true });
        }
        await refreshAll();
        if (modalBody) modalBody.scrollTop = prevModalScroll;
        const nextList = $("settings-dim-order-list")?.querySelector(".dim-tags-list");
        if (nextList) nextList.scrollTop = prevListScroll;
        if (res?.old_full && res?.new_full) {
          setStatus(
            t(res.merged ? "settingsTagMerged" : "settingsTagRenamed", {
              old: res.old_full,
              next: res.new_full,
            })
          );
        }
      } catch (err) {
        if (msgEl) msgEl.textContent = err.message;
        setStatus(err.message, true);
        if (saveBtn) saveBtn.disabled = false;
        if (cancelBtn) cancelBtn.disabled = false;
        input.disabled = false;
        input.focus();
      }
    };

    if (saveBtn) {
      saveBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        submitEdit();
      });
    }
    if (cancelBtn) {
      cancelBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        cancelEdit();
      });
    }
    if (input) {
      input.addEventListener("click", (e) => e.stopPropagation());
      input.addEventListener("keydown", (e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          e.stopPropagation();
          submitEdit();
        } else if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          cancelEdit();
        }
      });
    }
  }

  listEl.querySelectorAll("[data-delete-dim-tag]").forEach((btn) => {
    btn.addEventListener("click", async (e) => {
      e.stopPropagation();
      const tid = Number(btn.dataset.deleteDimTag);
      const targetTag = dimTags.find((tag) => tag.id === tid);
      if (!targetTag) return;
      if (
        !confirm(
          t("settingsDeleteTagConfirm", {
            root: currentRoot.name,
            tag: targetTag.full,
            count: targetTag.file_count,
          })
        )
      ) {
        return;
      }

      if (msgEl) msgEl.textContent = "";
      btn.disabled = true;

      const modalBody = document.querySelector("#modal-settings .modal-body");
      const prevModalScroll = modalBody ? modalBody.scrollTop : 0;
      const prevListScroll = listEl.scrollTop;

      try {
        const res = await api(`/api/roots/${currentRoot.id}/tags/${tid}`, {
          method: "DELETE",
        });
        if (state.settingsEditingTagId === tid) {
          state.settingsEditingTagId = null;
        }
        if (res?.old_full) {
          state.tagsAll = state.tagsAll.filter((tag) => tag !== res.old_full);
          state.tagsExclude = state.tagsExclude.filter((tag) => tag !== res.old_full);
          syncUrl({ replace: true });
        }
        await refreshAll();
        if (modalBody) modalBody.scrollTop = prevModalScroll;
        const nextList = $("settings-dim-order-list")?.querySelector(".dim-tags-list");
        if (nextList) nextList.scrollTop = prevListScroll;
        if (res?.old_full) {
          setStatus(t("settingsTagDeleted", { tag: res.old_full }));
        }
      } catch (err) {
        if (msgEl) msgEl.textContent = err.message;
        setStatus(err.message, true);
        btn.disabled = false;
      }
    });
  });
}

export function renderSettingsDimOrder(currentRoot) {
  const listEl = $("settings-dim-order-list");
  const resetBtn = $("btn-reset-dim-order");
  if (!listEl) return;

  const hasCustom = Array.isArray(currentRoot.dim_order) && currentRoot.dim_order.length > 0;
  if (resetBtn) {
    resetBtn.classList.toggle("hidden", !hasCustom);
  }

  const dims = getOrderedDimensionsForCurrentRoot(currentRoot);
  if (!dims.length) {
    state.settingsSelectedDim = null;
    state.settingsEditingTagId = null;
    state.settingsDimTagFilter = "";
    listEl.innerHTML = `<div class="muted" style="font-size:12px;">${escapeHtml(t("settingsNoDims"))}</div>`;
    return;
  }

  if (state.settingsSelectedDim && !dims.includes(state.settingsSelectedDim)) {
    state.settingsSelectedDim = null;
    state.settingsEditingTagId = null;
    state.settingsDimTagFilter = "";
  } else if (
    state.settingsSelectedDim &&
    getActiveTagsForDimension(state.settingsSelectedDim).length <= SETTINGS_DIM_TAGS_CAP
  ) {
    state.settingsDimTagFilter = "";
  }

  listEl.innerHTML = dims
    .map((dim, idx) => {
      const toneCls = getDimToneClass(dim);
      const dimTags = getActiveTagsForDimension(dim);
      const isSelected = state.settingsSelectedDim === dim;
      const showFilter = isSelected && dimTags.length > SETTINGS_DIM_TAGS_CAP;
      const drawerHtml = isSelected
        ? `
          <div class="dim-tags-drawer" data-dim-drawer="${escapeHtml(dim)}">
            <div class="dim-tags-drawer-head">
              <span class="dim-tags-summary">${escapeHtml(t("settingsDimTagsSummary", { count: dimTags.length }))}</span>
              ${
                showFilter
                  ? `<input type="search" class="dim-tags-filter-input" value="${escapeHtml(state.settingsDimTagFilter)}" placeholder="${escapeHtml(t("settingsDimTagsFilterPlaceholder"))}" autocomplete="off" />`
                  : ""
              }
            </div>
            <div class="dim-tags-list"></div>
            <div class="dim-tags-footer hidden"></div>
            <div class="dim-tags-msg form-msg"></div>
          </div>
        `
        : "";
      return `
        <div class="dim-order-entry ${isSelected ? "selected" : ""}" data-dim-entry="${escapeHtml(dim)}">
          <div
            class="dim-order-item ${isSelected ? "selected" : ""}"
            draggable="true"
            data-dim-item="${escapeHtml(dim)}"
            data-dim-idx="${idx}"
            role="button"
            tabindex="0"
            aria-expanded="${isSelected ? "true" : "false"}"
          >
            <span class="dim-order-grip" aria-hidden="true">⋮⋮</span>
            <span class="dim-color-dot ${toneCls}"></span>
            <span class="dim-order-label" title="${escapeHtml(dim)}">${escapeHtml(dim)}</span>
            <span class="dim-order-count">${dimTags.length}</span>
            <span class="dim-order-caret" aria-hidden="true">${isSelected ? "▾" : "▸"}</span>
            <div class="dim-order-btns">
              <button type="button" class="dim-move-btn" data-dim-move="-1" data-dim-idx="${idx}" title="${escapeHtml(t("moveUpTitle"))}" ${idx === 0 ? "disabled" : ""}>↑</button>
              <button type="button" class="dim-move-btn" data-dim-move="1" data-dim-idx="${idx}" title="${escapeHtml(t("moveDownTitle"))}" ${idx === dims.length - 1 ? "disabled" : ""}>↓</button>
            </div>
          </div>
          ${drawerHtml}
        </div>
      `;
    })
    .join("");

  if (state.settingsSelectedDim) {
    const selectedDrawer = listEl.querySelector(".dim-tags-drawer");
    if (selectedDrawer) {
      const filterInput = selectedDrawer.querySelector(".dim-tags-filter-input");
      if (filterInput) {
        filterInput.addEventListener("click", (e) => e.stopPropagation());
        filterInput.addEventListener("input", (e) => {
          state.settingsDimTagFilter = e.target.value;
          renderSelectedDimTagsBody(selectedDrawer, currentRoot, state.settingsSelectedDim);
        });
        filterInput.addEventListener("keydown", (e) => {
          if (e.key === "Escape" && filterInput.value) {
            e.preventDefault();
            e.stopPropagation();
            filterInput.value = "";
            state.settingsDimTagFilter = "";
            renderSelectedDimTagsBody(selectedDrawer, currentRoot, state.settingsSelectedDim);
          }
        });
      }
      renderSelectedDimTagsBody(selectedDrawer, currentRoot, state.settingsSelectedDim);
    }
  }

  const toggleDimSelection = (dim) => {
    const modalBody = document.querySelector("#modal-settings .modal-body");
    const prevScroll = modalBody ? modalBody.scrollTop : 0;
    if (state.settingsSelectedDim === dim) {
      state.settingsSelectedDim = null;
    } else {
      state.settingsSelectedDim = dim;
    }
    state.settingsEditingTagId = null;
    state.settingsDimTagFilter = "";
    renderSettingsDimOrder(currentRoot);
    if (modalBody) modalBody.scrollTop = prevScroll;
  };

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
    item.addEventListener("click", (e) => {
      if (e.target.closest(".dim-order-btns")) return;
      const dim = item.dataset.dimItem;
      if (dim) toggleDimSelection(dim);
    });
    item.addEventListener("keydown", (e) => {
      if (e.target !== item) return;
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        const dim = item.dataset.dimItem;
        if (dim) toggleDimSelection(dim);
      }
    });
    item.addEventListener("dragstart", (e) => {
      if (e.target.closest(".dim-order-btns")) {
        e.preventDefault();
        return;
      }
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

export function renderSettingsRootOptions() {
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
        renderInspector();
      } catch (err) {
        $("settings-rule-msg").textContent = err.message;
      }
    });
  });
}

export function openSettingsModal() {
  state.editingRootId = null;
  state.settingsSelectedDim = null;
  state.settingsDimTagFilter = "";
  state.settingsEditingTagId = null;
  if ($("settings-rule-msg")) $("settings-rule-msg").textContent = "";
  syncSettingsControls();
  renderSettingsRoots();
  renderSettingsRootOptions();
  $("modal-settings").classList.remove("hidden");
  loadNetworkInfo().then(() => syncSettingsControls());
}

export function closeSettingsModal() {
  state.editingRootId = null;
  state.settingsSelectedDim = null;
  state.settingsDimTagFilter = "";
  state.settingsEditingTagId = null;
  $("modal-settings").classList.add("hidden");
}
