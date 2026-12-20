import { t } from "/i18n.js";
import { $, state } from "./state.js";
import {
  api,
  escapeHtml,
  formatDuration,
  formatSize,
  getDimToneClass,
  isLocalBrowserHost,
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

export function renderInspector() {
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
