import { t } from "/i18n.js";
import { $, state } from "./state.js";
import {
  api,
  escapeHtml,
  formatDuration,
  formatSize,
  getDimToneClass,
  isLocalBrowserHost,
  setStatus,
  splitTagInput,
} from "./utils.js";
import { enterFolder, locateFolder, refreshAll } from "./actions.js";
import { activateFile } from "./player.js";
import { isMobileViewport } from "./mobile.js";

function renderInspectorPathHtml(
  folderId,
  fallbackPath,
  { leafFileName = null, linkLastFolder = false } = {}
) {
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

let activeSingleTagDropdown = null;
let pendingInheritedAction = null;
let inheritedActionBusy = false;

export function closeInheritedTagModal() {
  if (inheritedActionBusy) return;
  pendingInheritedAction = null;
  const modal = $("modal-inherited-tag");
  if (modal) modal.classList.add("hidden");
}

async function commitInheritedTagAction(scope) {
  if (inheritedActionBusy || !pendingInheritedAction) return;
  const action = pendingInheritedAction;
  const btnFolder = $("btn-inherited-scope-folder");
  const btnItem = $("btn-inherited-scope-item");
  const msgEl = $("inherited-tag-modal-msg");
  inheritedActionBusy = true;
  if (btnFolder) btnFolder.disabled = true;
  if (btnItem) btnItem.disabled = true;
  if (msgEl) msgEl.textContent = "";

  try {
    await api("/api/inherited-tag-action", {
      method: "POST",
      body: JSON.stringify({
        target_type: action.targetType,
        target_id: action.targetId,
        source_folder_id: action.sourceFolderId,
        tag_id: action.tagId,
        scope,
        new_value: action.mode === "switch" ? action.newVal : null,
        source: "manual",
      }),
    });
    inheritedActionBusy = false;
    closeInheritedTagModal();
    await refreshAll();
  } catch (err) {
    inheritedActionBusy = false;
    if (btnFolder) btnFolder.disabled = false;
    if (btnItem) btnItem.disabled = false;
    if (msgEl) msgEl.textContent = err.message;
    setStatus(err.message, "error");
  }
}

function openInheritedTagModal(action) {
  pendingInheritedAction = action;
  inheritedActionBusy = false;

  const folderLabel = action.sourceFolderName || `#${action.sourceFolderId}`;
  const itemLabel = action.targetName || `#${action.targetId}`;
  const isSwitch = action.mode === "switch";
  const newFull = isSwitch ? `${action.dimension}:${action.newVal}` : "";

  $("inherited-tag-modal-title").textContent = isSwitch
    ? t("inheritedModalSwitchTitle")
    : t("inheritedModalDeleteTitle");
  $("inherited-tag-modal-desc").textContent = isSwitch
    ? t("inheritedModalSwitchDesc", {
        oldTag: action.oldFull,
        newTag: newFull,
        folder: folderLabel,
      })
    : t("inheritedModalDeleteDesc", {
        tag: action.oldFull,
        folder: folderLabel,
      });

  $("inherited-scope-folder-title").textContent = isSwitch
    ? t("inheritedSwitchFolderTitle", { folder: folderLabel })
    : t("inheritedDeleteFolderTitle", { folder: folderLabel });
  $("inherited-scope-folder-desc").textContent = isSwitch
    ? t("inheritedSwitchFolderDesc", { newTag: newFull })
    : t("inheritedDeleteFolderDesc", { tag: action.oldFull });

  $("inherited-scope-item-title").textContent = isSwitch
    ? t("inheritedSwitchItemTitle", { item: itemLabel })
    : t("inheritedDeleteItemTitle", { item: itemLabel });
  $("inherited-scope-item-desc").textContent = isSwitch
    ? t("inheritedSwitchItemDesc", { oldTag: action.oldFull, newTag: newFull })
    : t("inheritedDeleteItemDesc", { tag: action.oldFull });

  const btnFolder = $("btn-inherited-scope-folder");
  const btnItem = $("btn-inherited-scope-item");
  const msgEl = $("inherited-tag-modal-msg");
  if (btnFolder) btnFolder.disabled = false;
  if (btnItem) btnItem.disabled = false;
  if (msgEl) msgEl.textContent = "";

  $("modal-inherited-tag").classList.remove("hidden");
  if (btnFolder) btnFolder.focus({ preventScroll: true });
}

export function initInheritedTagModalEvents() {
  const modal = $("modal-inherited-tag");
  if (!modal) return;
  $("btn-close-inherited-tag").addEventListener("click", closeInheritedTagModal);
  $("btn-cancel-inherited-tag").addEventListener("click", closeInheritedTagModal);
  modal.addEventListener("click", (e) => {
    if (e.target === modal) closeInheritedTagModal();
  });
  $("btn-inherited-scope-folder").addEventListener("click", () => {
    commitInheritedTagAction("folder");
  });
  $("btn-inherited-scope-item").addEventListener("click", () => {
    commitInheritedTagAction("item");
  });
}

function findSingleTagRule(dimension) {
  if (!dimension || dimension === "@aspect") return null;
  return (
    (state.rootRules || []).find((r) => r.dimension === dimension && Boolean(r.single)) || null
  );
}

function getSingleTagOptions(rule, currentVal) {
  if (Array.isArray(rule.allowed_values) && rule.allowed_values.length > 0) {
    return {
      options: [...rule.allowed_values],
      allowCustom: false,
    };
  }
  const seen = new Set();
  const options = [];
  for (const tag of state.tags || []) {
    if (tag.dimension === rule.dimension && tag.name && !seen.has(tag.name)) {
      seen.add(tag.name);
      options.push(tag.name);
    }
  }
  if (currentVal && !seen.has(currentVal)) {
    options.unshift(currentVal);
  }
  return {
    options,
    allowCustom: true,
  };
}

export function closeSingleTagDropdown({ restoreFocus = false } = {}) {
  if (!activeSingleTagDropdown) return false;
  const { menuEl, triggerEl, pillEl, cleanup } = activeSingleTagDropdown;
  activeSingleTagDropdown = null;
  cleanup();
  menuEl.remove();
  if (pillEl) pillEl.classList.remove("dropdown-open");
  if (triggerEl) {
    triggerEl.setAttribute("aria-expanded", "false");
    if (restoreFocus && triggerEl.isConnected) {
      triggerEl.focus();
    }
  }
  return true;
}

function positionSingleTagDropdown(menuEl, anchorEl) {
  const anchorRect = anchorEl.getBoundingClientRect();
  const minW = Math.min(240, Math.max(148, Math.ceil(anchorRect.width)));
  menuEl.style.minWidth = `${minW}px`;

  const menuRect = menuEl.getBoundingClientRect();
  const margin = 8;
  const gap = 4;

  let left = anchorRect.left;
  if (left + menuRect.width > window.innerWidth - margin) {
    left = window.innerWidth - menuRect.width - margin;
  }
  left = Math.max(margin, left);

  let top = anchorRect.bottom + gap;
  const spaceBelow = window.innerHeight - anchorRect.bottom - margin;
  const spaceAbove = anchorRect.top - margin;
  if (menuRect.height > spaceBelow && spaceAbove > spaceBelow) {
    top = Math.max(margin, anchorRect.top - menuRect.height - gap);
  }

  menuEl.style.left = `${Math.round(left)}px`;
  menuEl.style.top = `${Math.round(top)}px`;
}

async function applySingleTagSwitch({
  targetType,
  targetId,
  targetName,
  ownTags,
  dimension,
  currentVal,
  nextVal,
  pillEl,
  inherited = false,
  tagId = null,
  sourceFolderId = null,
  sourceFolderName = "",
}) {
  let cleanVal = String(nextVal ?? "").trim();
  const prefixAscii = `${dimension}:`;
  const prefixFull = `${dimension}：`;
  if (cleanVal.startsWith(prefixAscii)) {
    cleanVal = cleanVal.slice(prefixAscii.length).trim();
  } else if (cleanVal.startsWith(prefixFull)) {
    cleanVal = cleanVal.slice(prefixFull.length).trim();
  }
  if (!cleanVal) return;

  if (inherited && sourceFolderId != null && tagId != null) {
    closeSingleTagDropdown();
    if (cleanVal === currentVal) return;
    openInheritedTagModal({
      mode: "switch",
      targetType,
      targetId,
      targetName,
      sourceFolderId,
      sourceFolderName,
      tagId,
      oldFull: `${dimension}:${currentVal}`,
      dimension,
      newVal: cleanVal,
    });
    return;
  }

  const ownInDim = (ownTags || []).filter((t) => !t.inherited && t.dimension === dimension);
  const toRemove = ownInDim.filter((t) => t.name !== cleanVal).map((t) => t.full);
  const alreadyHasTarget = ownInDim.some((t) => t.name === cleanVal);

  closeSingleTagDropdown();
  if (alreadyHasTarget && toRemove.length === 0) return;

  const op = {
    add: alreadyHasTarget ? [] : [`${dimension}:${cleanVal}`],
    remove: toRemove,
    source: "manual",
  };
  const payload =
    targetType === "folder"
      ? { folder_tags: [{ folder_id: targetId, ...op }] }
      : { file_tags: [{ file_id: targetId, ...op }] };

  if (pillEl) pillEl.classList.add("is-updating");
  try {
    await api("/api/batch", {
      method: "POST",
      body: JSON.stringify(payload),
    });
    await refreshAll();
  } catch (err) {
    if (pillEl && pillEl.isConnected) pillEl.classList.remove("is-updating");
    setStatus(err.message, "error");
  }
}

function openSingleTagDropdown(
  triggerEl,
  {
    targetType,
    targetId,
    targetName,
    ownTags,
    dimension,
    currentVal,
    inherited = false,
    tagId = null,
    sourceFolderId = null,
    sourceFolderName = "",
  }
) {
  const wasSameTrigger = activeSingleTagDropdown?.triggerEl === triggerEl;
  closeSingleTagDropdown();
  if (wasSameTrigger) return;

  const rule = findSingleTagRule(dimension);
  if (!rule) return;

  const { options, allowCustom } = getSingleTagOptions(rule, currentVal);
  const toneCls = getDimToneClass(dimension);
  const pillEl = triggerEl.closest(".tag-removable");

  const menuEl = document.createElement("div");
  menuEl.className = "tag-switch-dropdown";
  menuEl.setAttribute("role", "listbox");
  menuEl.setAttribute("aria-label", dimension);

  const optionsHtml = options.length
    ? options
        .map((val) => {
          const isCurrent = val === currentVal;
          return `
            <button
              type="button"
              class="tag-switch-option${isCurrent ? " active" : ""}"
              role="option"
              aria-selected="${isCurrent ? "true" : "false"}"
              data-switch-opt="${escapeHtml(val)}"
            >
              <span class="tag-switch-opt-label truncate">${escapeHtml(val)}</span>
              <span class="tag-switch-opt-check" aria-hidden="true">${isCurrent ? "✓" : ""}</span>
            </button>
          `;
        })
        .join("")
    : `<div class="tag-switch-empty">${escapeHtml(t("switchSingleTagEmpty"))}</div>`;

  const customHtml = allowCustom
    ? `
      <div class="tag-switch-divider"></div>
      <div class="tag-switch-custom-row">
        <input
          type="text"
          class="tag-switch-custom-input"
          placeholder="${escapeHtml(t("switchSingleTagCustomPlaceholder"))}"
          autocomplete="off"
        />
      </div>
    `
    : "";

  menuEl.innerHTML = `
    <div class="tag-switch-header">
      <span class="dim-color-dot ${toneCls}"></span>
      <span class="tag-switch-dim truncate">${escapeHtml(dimension)}</span>
    </div>
    <div class="tag-switch-options">${optionsHtml}</div>
    ${customHtml}
  `;

  document.body.appendChild(menuEl);
  positionSingleTagDropdown(menuEl, pillEl || triggerEl);

  if (pillEl) pillEl.classList.add("dropdown-open");
  triggerEl.setAttribute("aria-expanded", "true");

  const commit = (val) => {
    applySingleTagSwitch({
      targetType,
      targetId,
      targetName,
      ownTags,
      dimension,
      currentVal,
      nextVal: val,
      pillEl,
      inherited,
      tagId,
      sourceFolderId,
      sourceFolderName,
    });
  };

  menuEl.querySelectorAll("[data-switch-opt]").forEach((optBtn) => {
    optBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      commit(optBtn.dataset.switchOpt);
    });
  });

  const customInput = menuEl.querySelector(".tag-switch-custom-input");
  if (customInput) {
    customInput.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        e.stopPropagation();
        commit(customInput.value);
      } else if (e.key === "ArrowUp") {
        const optBtns = Array.from(menuEl.querySelectorAll("[data-switch-opt]"));
        if (optBtns.length) {
          e.preventDefault();
          optBtns[optBtns.length - 1].focus();
        }
      }
    });
  }

  menuEl.addEventListener("keydown", (e) => {
    const optBtns = Array.from(menuEl.querySelectorAll("[data-switch-opt]"));
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeSingleTagDropdown({ restoreFocus: true });
      return;
    }
    if (!optBtns.length) return;
    if (document.activeElement === customInput) return;

    const idx = optBtns.indexOf(document.activeElement);
    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (idx === optBtns.length - 1 && customInput) {
        customInput.focus();
      } else {
        optBtns[(idx + 1 + optBtns.length) % optBtns.length].focus();
      }
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      optBtns[(idx - 1 + optBtns.length) % optBtns.length].focus();
    } else if (e.key === "Home") {
      e.preventDefault();
      optBtns[0].focus();
    } else if (e.key === "End") {
      e.preventDefault();
      optBtns[optBtns.length - 1].focus();
    }
  });

  const onDocPointerDown = (e) => {
    if (menuEl.contains(e.target) || (pillEl && pillEl.contains(e.target))) return;
    closeSingleTagDropdown();
  };
  const onDocKeyDown = (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeSingleTagDropdown({ restoreFocus: true });
    }
  };
  const onViewportChange = () => closeSingleTagDropdown();
  const inspEl = $("inspector");

  document.addEventListener("pointerdown", onDocPointerDown, true);
  document.addEventListener("keydown", onDocKeyDown, true);
  window.addEventListener("resize", onViewportChange);
  if (inspEl) inspEl.addEventListener("scroll", onViewportChange, { passive: true });

  activeSingleTagDropdown = {
    menuEl,
    triggerEl,
    pillEl,
    cleanup: () => {
      document.removeEventListener("pointerdown", onDocPointerDown, true);
      document.removeEventListener("keydown", onDocKeyDown, true);
      window.removeEventListener("resize", onViewportChange);
      if (inspEl) inspEl.removeEventListener("scroll", onViewportChange);
    },
  };

  // Focus active option (or first option / custom input) for immediate keyboard navigation
  const activeOpt = menuEl.querySelector(".tag-switch-option.active");
  const firstOpt = menuEl.querySelector(".tag-switch-option");
  if (activeOpt) {
    activeOpt.focus({ preventScroll: true });
    activeOpt.scrollIntoView({ block: "nearest" });
  } else if (firstOpt) {
    firstOpt.focus({ preventScroll: true });
  } else if (customInput) {
    customInput.focus({ preventScroll: true });
  }
}

function bindSingleTagSwitchers(insp, { targetType, targetId, targetName, ownTags }) {
  insp.querySelectorAll("[data-switch-dim]").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      const inherited = btn.dataset.switchInherited === "1";
      const tagId = btn.dataset.switchTagId ? Number(btn.dataset.switchTagId) : null;
      const sourceFolderId = btn.dataset.switchSrcFolder
        ? Number(btn.dataset.switchSrcFolder)
        : null;
      const sourceFolderName = btn.dataset.switchSrcName || "";
      openSingleTagDropdown(btn, {
        targetType,
        targetId,
        targetName,
        ownTags,
        dimension: btn.dataset.switchDim,
        currentVal: btn.dataset.switchVal,
        inherited,
        tagId,
        sourceFolderId,
        sourceFolderName,
      });
    });
  });
}

function bindInheritedTagRemovers(insp, { targetType, targetId, targetName }) {
  insp.querySelectorAll("[data-rm-inherited-tag]").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      closeSingleTagDropdown();
      const tagId = Number(btn.dataset.rmInheritedTag);
      const sourceFolderId = Number(btn.dataset.rmInheritedSrcFolder);
      if (!Number.isFinite(tagId) || !Number.isFinite(sourceFolderId)) return;
      openInheritedTagModal({
        mode: "delete",
        targetType,
        targetId,
        targetName,
        sourceFolderId,
        sourceFolderName: btn.dataset.rmInheritedSrcName || "",
        tagId,
        oldFull: btn.dataset.rmInheritedFull || "",
        dimension: btn.dataset.rmInheritedDim || "",
        newVal: null,
      });
    });
  });
}

function renderInspectorTagPill(tag, { rmAttr, highlightTagId = null }) {
  const toneCls = getDimToneClass(tag.dimension);
  const isSingle = Boolean(findSingleTagRule(tag.dimension));
  if (tag.inherited) {
    const srcFolderId = tag.inherited_from_folder_id;
    const srcFolderName = tag.inherited_from_folder_name || "";
    if (srcFolderId != null) {
      const locateTitle = srcFolderName
        ? t("inheritedFromLocateTitle", { folder: srcFolderName })
        : t("inheritedLocateTitle");
      if (isSingle) {
        const switchTitle = t("switchInheritedSingleTagTitle", {
          dim: tag.dimension,
          folder: srcFolderName || `#${srcFolderId}`,
        });
        return `
          <span class="tag-removable ${toneCls} inherited is-single-switch">
            <button
              type="button"
              class="tag-switch-trigger"
              data-switch-dim="${escapeHtml(tag.dimension)}"
              data-switch-val="${escapeHtml(tag.name)}"
              data-switch-tag-id="${tag.id}"
              data-switch-inherited="1"
              data-switch-src-folder="${srcFolderId}"
              data-switch-src-name="${escapeHtml(srcFolderName)}"
              aria-haspopup="listbox"
              aria-expanded="false"
              title="${escapeHtml(switchTitle)}"
            >
              <span class="tag-switch-text">${escapeHtml(tag.full)}</span>
              <svg class="tag-switch-caret" width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <polyline points="6 9 12 15 18 9"></polyline>
              </svg>
            </button>
            <button
              type="button"
              class="tag-inherited-locate-btn"
              data-locate-folder="${srcFolderId}"
              data-locate-tag="${tag.id}"
              title="${escapeHtml(locateTitle)}"
            >${escapeHtml(t("inheritedBadge"))} ↗</button>
            <button
              type="button"
              class="tag-remove-btn"
              data-rm-inherited-tag="${tag.id}"
              data-rm-inherited-full="${escapeHtml(tag.full)}"
              data-rm-inherited-dim="${escapeHtml(tag.dimension)}"
              data-rm-inherited-src-folder="${srcFolderId}"
              data-rm-inherited-src-name="${escapeHtml(srcFolderName)}"
              title="${escapeHtml(t("removeInheritedTagTitle"))}"
            >&times;</button>
          </span>
        `;
      }
      return `
        <span class="tag-removable ${toneCls} inherited has-inherited-actions">
          <button
            type="button"
            class="tag-inherited-main-locate"
            data-locate-folder="${srcFolderId}"
            data-locate-tag="${tag.id}"
            title="${escapeHtml(locateTitle)}"
          >
            <span>${escapeHtml(tag.full)}</span>
            <span class="tag-inherited-meta">${escapeHtml(t("inheritedBadge"))} ↗</span>
          </button>
          <button
            type="button"
            class="tag-remove-btn"
            data-rm-inherited-tag="${tag.id}"
            data-rm-inherited-full="${escapeHtml(tag.full)}"
            data-rm-inherited-dim="${escapeHtml(tag.dimension)}"
            data-rm-inherited-src-folder="${srcFolderId}"
            data-rm-inherited-src-name="${escapeHtml(srcFolderName)}"
            title="${escapeHtml(t("removeInheritedTagTitle"))}"
          >&times;</button>
        </span>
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
  if (isSingle) {
    const switchTitle = t("switchSingleTagTitle", { dim: tag.dimension, source: tag.source });
    return `
      <span class="tag-removable ${toneCls}${highlightCls} is-single-switch">
        <button
          type="button"
          class="tag-switch-trigger"
          data-switch-dim="${escapeHtml(tag.dimension)}"
          data-switch-val="${escapeHtml(tag.name)}"
          aria-haspopup="listbox"
          aria-expanded="false"
          title="${escapeHtml(switchTitle)}"
        >
          <span class="tag-switch-text">${escapeHtml(tag.full)}</span>
          <svg class="tag-switch-caret" width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <polyline points="6 9 12 15 18 9"></polyline>
          </svg>
        </button>
        <button type="button" class="tag-remove-btn" ${rmAttr}="${tag.id}" title="${escapeHtml(t("removeTagTitle"))}">&times;</button>
      </span>
    `;
  }
  return `
    <span class="tag-removable ${toneCls}${highlightCls}" title="${escapeHtml(t("tagSourceTitle", { source: tag.source }))}">
      <span>${escapeHtml(tag.full)}</span>
      <button type="button" class="tag-remove-btn" ${rmAttr}="${tag.id}" title="${escapeHtml(t("removeTagTitle"))}">&times;</button>
    </span>
  `;
}

function bindInspectorLocateLinks(insp) {
  insp.querySelectorAll("[data-locate-folder]").forEach((el) => {
    el.addEventListener("click", (e) => {
      e.stopPropagation();
      closeSingleTagDropdown();
      const targetFid = Number(el.dataset.locateFolder);
      if (!Number.isFinite(targetFid)) return;
      const tagId = el.dataset.locateTag ? Number(el.dataset.locateTag) : null;
      locateFolder(targetFid, { highlightTagId: tagId });
    });
  });
}

export function renderInspector() {
  closeSingleTagDropdown();
  if (isMobileViewport()) return;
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

    const isLocal = isLocalBrowserHost();
    const triggerTitle = isLocal ? t("openSystem") : t("previewPlayTitle");
    const primaryAction = isLocal
      ? `<button type="button" class="btn-primary" id="btn-insp-activate">${escapeHtml(t("openSystem"))}</button>`
      : `<button type="button" class="btn-primary" id="btn-insp-activate">${escapeHtml(t("previewPlay"))}</button>`;
    const revealAction = isLocal
      ? `<button type="button" class="btn-ghost" id="btn-insp-folder" title="${escapeHtml(t("openFileFolderTitle"))}">${escapeHtml(t("openFileFolder"))}</button>`
      : "";

    insp.innerHTML = `
      <div class="insp-preview" id="insp-play-trigger" title="${escapeHtml(triggerTitle)}">${preview}</div>
      <h3 class="insp-title">${escapeHtml(f.filename)}</h3>
      <div class="insp-actions">
        ${primaryAction}
        <button type="button" class="btn-ghost" id="btn-insp-locate-folder" title="${escapeHtml(t("locateFolderTitle"))}">${escapeHtml(t("locateFolderBtn"))}</button>
        ${revealAction}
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

    $("insp-play-trigger").addEventListener("click", () => activateFile(f.id));
    $("btn-insp-activate").addEventListener("click", () => activateFile(f.id));
    $("btn-insp-locate-folder").addEventListener("click", () => locateFolder(f.folder_id));
    if ($("btn-insp-folder")) {
      $("btn-insp-folder").addEventListener("click", () => api(`/api/files/${f.id}/reveal`, { method: "POST" }));
    }
    bindInspectorLocateLinks(insp);
    bindSingleTagSwitchers(insp, {
      targetType: "file",
      targetId: f.id,
      targetName: f.filename,
      ownTags: f.tags,
    });
    bindInheritedTagRemovers(insp, {
      targetType: "file",
      targetId: f.id,
      targetName: f.filename,
    });

    insp.querySelectorAll("[data-rm-file-tag]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        closeSingleTagDropdown();
        try {
          await api(`/api/files/${f.id}/tags/${btn.dataset.rmFileTag}`, { method: "DELETE" });
          await refreshAll();
        } catch (err) {
          setStatus(err.message, "error");
        }
      });
    });

    const submitFileTag = async () => {
      const raw = $("input-file-tag").value.trim();
      if (!raw) return;
      const tags = splitTagInput(raw);
      try {
        await api(`/api/files/${f.id}/tags`, {
          method: "POST",
          body: JSON.stringify({ tags, source: "manual" }),
        });
        $("input-file-tag").value = "";
        await refreshAll();
      } catch (err) {
        setStatus(err.message, "error");
      }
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
      <h3 class="insp-title">${folder.is_series ? "🎞" : "📁"} ${escapeHtml(folder.name)}</h3>
      <div class="insp-actions">
        ${isSelectedItem ? `<button type="button" class="btn-primary" id="btn-folder-enter">${escapeHtml(t("enterFolderBtn"))}</button>` : ""}
        <button type="button" class="btn-ghost" id="btn-folder-locate" title="${escapeHtml(t("locateCurrentFolderTitle"))}">${escapeHtml(t("locateFolderBtn"))}</button>
        ${isLocalBrowserHost() ? `<button type="button" class="btn-ghost" id="btn-folder-reveal">${escapeHtml(t("revealFolder"))}</button>` : ""}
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
    if ($("btn-folder-locate")) {
      $("btn-folder-locate").addEventListener("click", () => locateFolder(folder.id));
    }

    if ($("btn-folder-reveal")) {
      $("btn-folder-reveal").addEventListener("click", () =>
        api(`/api/folders/${folder.id}/reveal`, { method: "POST" })
      );
    }
    bindInspectorLocateLinks(insp);
    bindSingleTagSwitchers(insp, {
      targetType: "folder",
      targetId: folder.id,
      targetName: folder.name,
      ownTags: folder.tags,
    });
    bindInheritedTagRemovers(insp, {
      targetType: "folder",
      targetId: folder.id,
      targetName: folder.name,
    });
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
        closeSingleTagDropdown();
        try {
          await api(`/api/folders/${folder.id}/tags/${btn.dataset.rmFolderTag}`, { method: "DELETE" });
          await refreshAll();
        } catch (err) {
          setStatus(err.message, "error");
        }
      });
    });
    const submitFolderTag = async () => {
      const raw = $("input-folder-tag").value.trim();
      if (!raw) return;
      const tags = splitTagInput(raw);
      try {
        await api(`/api/folders/${folder.id}/tags`, {
          method: "POST",
          body: JSON.stringify({ tags, source: "manual" }),
        });
        $("input-folder-tag").value = "";
        await refreshAll();
      } catch (err) {
        setStatus(err.message, "error");
      }
    };
    $("btn-add-folder-tag").addEventListener("click", submitFolderTag);
    $("input-folder-tag").addEventListener("keydown", (e) => {
      if (e.key === "Enter") submitFolderTag();
    });
    return;
  }

  insp.innerHTML = `<div class="inspector-empty">${escapeHtml(t("inspectorEmpty"))}</div>`;
}
