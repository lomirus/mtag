import { t } from "/i18n.js";
import { $, state } from "./state.js";
import {
  api,
  escapeHtml,
  formatDuration,
  formatSize,
  formatTagFullLabel,
  getDimToneClass,
  isLocalBrowserHost,
  setStatus,
} from "./utils.js";
import { enterFolder } from "./actions.js";
import { isMobileViewport } from "./mobile.js";

/**
 * Local and remote access are mutually exclusive:
 * - on desktop host machine the file is opened with the system default app (no web preview);
 * - on remote devices or mobile viewports the file is previewed in the browser player.
 */
export function activateFile(fileId) {
  if (!isMobileViewport() && isLocalBrowserHost()) {
    api(`/api/files/${fileId}/open`, { method: "POST" }).catch((err) => setStatus(err.message, true));
  } else {
    openPlayerModal(fileId);
  }
}

function renderPlayerMobileMeta(file) {
  const metaEl = $("player-mobile-meta");
  if (!metaEl) return;

  const files = state.browseData?.files || [];
  const idx = files.findIndex((f) => f.id === file.id);

  const navHtml =
    files.length > 1 && idx >= 0
      ? `
        <div class="player-nav-row">
          <button type="button" class="player-nav-btn" id="btn-player-prev" ${idx <= 0 ? "disabled" : ""}>‹ ${escapeHtml(t("playerPrev"))}</button>
          <span class="player-nav-pos">${idx + 1} / ${files.length}</span>
          <button type="button" class="player-nav-btn" id="btn-player-next" ${idx >= files.length - 1 ? "disabled" : ""}>${escapeHtml(t("playerNext"))} ›</button>
        </div>
      `
      : "";

  const specs = [
    file.width && file.height ? `${file.width}×${file.height}` : "",
    file.duration_sec ? formatDuration(file.duration_sec) : "",
    formatSize(file.size),
    [file.video_codec, file.audio_codec].filter(Boolean).join(" / "),
  ].filter(Boolean);

  const specsHtml = specs.length
    ? `<div class="player-meta-specs">${escapeHtml(specs.join(" · "))}</div>`
    : "";

  const tagsHtml =
    Array.isArray(file.tags) && file.tags.length
      ? `<div class="player-meta-tags">${file.tags
          .map(
            (tag) =>
              `<span class="tag-badge ${getDimToneClass(tag.dimension)} ${tag.inherited ? "inherited" : ""}" title="${escapeHtml(formatTagFullLabel(tag.full))}">${escapeHtml(formatTagFullLabel(tag.full))}</span>`
          )
          .join("")}</div>`
      : "";

  const canOpenFolder = file.folder_id != null && file.folder_id !== state.folderId;
  const pathText = file.rel_path || file.filename;
  const footerHtml =
    pathText || canOpenFolder
      ? `
        <div class="player-meta-footer">
          <span class="player-meta-path truncate" title="${escapeHtml(pathText)}">${escapeHtml(pathText)}</span>
          ${canOpenFolder ? `<button type="button" class="player-folder-btn" id="btn-player-open-folder">${escapeHtml(t("playerOpenFolder"))}</button>` : ""}
        </div>
      `
      : "";

  metaEl.innerHTML = navHtml + specsHtml + tagsHtml + footerHtml;

  $("btn-player-prev")?.addEventListener("click", () => stepPlayerFile(-1));
  $("btn-player-next")?.addEventListener("click", () => stepPlayerFile(1));
  $("btn-player-open-folder")?.addEventListener("click", () => {
    const targetFolderId = file.folder_id;
    closePlayerModal();
    if (targetFolderId != null) {
      enterFolder(targetFolderId);
    }
  });
}

export function stepPlayerFile(delta) {
  if (state.playingFileId == null) return;
  const files = state.browseData?.files || [];
  const idx = files.findIndex((f) => f.id === state.playingFileId);
  if (idx < 0) return;
  const next = files[idx + delta];
  if (next) {
    openPlayerModal(next.id);
  }
}

export function openPlayerModal(fileId) {
  const file = state.browseData?.files.find((f) => f.id === fileId);
  if (!file) return;
  state.playingFileId = fileId;
  $("player-title").textContent = file.filename;
  const stage = $("player-stage");
  const src = `/api/stream/${file.id}`;
  if (file.media_type === "video") {
    stage.innerHTML = `<video controls autoplay playsinline preload="metadata" src="${src}"></video>`;
  } else if (file.media_type === "audio") {
    stage.innerHTML = `<audio controls autoplay src="${src}"></audio>`;
  } else {
    stage.innerHTML = `<img src="${src}" alt="" />`;
  }
  renderPlayerMobileMeta(file);
  $("modal-player").classList.remove("hidden");
}

export function closePlayerModal() {
  $("modal-player").classList.add("hidden");
  $("player-stage").innerHTML = "";
  const metaEl = $("player-mobile-meta");
  if (metaEl) metaEl.innerHTML = "";
  state.playingFileId = null;
}
