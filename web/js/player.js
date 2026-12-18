import { $, state } from "./state.js";
import { api, isLocalBrowserHost, setStatus } from "./utils.js";

/**
 * Local and remote access are mutually exclusive:
 * - on the host machine the file is opened with the system default app (no web preview);
 * - on other devices system open is unavailable, so the file is previewed in the browser.
 */
export function activateFile(fileId) {
  if (isLocalBrowserHost()) {
    api(`/api/files/${fileId}/open`, { method: "POST" }).catch((err) => setStatus(err.message, true));
  } else {
    openPlayerModal(fileId);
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
    stage.innerHTML = `<video controls autoplay src="${src}"></video>`;
  } else if (file.media_type === "audio") {
    stage.innerHTML = `<audio controls autoplay src="${src}"></audio>`;
  } else {
    stage.innerHTML = `<img src="${src}" alt="" />`;
  }
  $("modal-player").classList.remove("hidden");
}

export function closePlayerModal() {
  $("modal-player").classList.add("hidden");
  $("player-stage").innerHTML = "";
  state.playingFileId = null;
}
