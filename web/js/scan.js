import { t } from "/i18n.js";
import { $, state } from "./state.js";
import { api, escapeHtml, setStatus } from "./utils.js";
import { saveActiveRootPref, syncUrl } from "./url_state.js";
import { refreshAll } from "./actions.js";

export function openScanModal() {
  $("scan-modal-msg").textContent = "";
  closeDirBrowser();
  $("modal-scan").classList.remove("hidden");
  $("input-scan-path").focus();
}

export function closeScanModal() {
  closeDirBrowser();
  $("modal-scan").classList.add("hidden");
}

export function closeDirBrowser() {
  state.dirBrowserOpen = false;
  $("dir-browser").classList.add("hidden");
  $("btn-pick-folder").textContent = t("browseFolder");
}

export async function loadDirBrowser(path) {
  $("scan-modal-msg").textContent = "";
  const listEl = $("dir-browser-list");
  const reqId = ++state.dirBrowserReqId;

  // Show loading fade only if disk takes >180ms to avoid flicker on fast local reads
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

export async function toggleDirBrowser() {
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

export async function runScanFromModal() {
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
      state.minDurationSec = null;
      state.maxDurationSec = null;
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
      // Refresh view every ~2.4s during scan so new items appear incrementally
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

export async function startScanPolling(expectResult = false) {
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

export async function cancelRunningScan() {
  $("btn-cancel-running-scan").disabled = true;
  try {
    const st = await api("/api/scan/cancel", { method: "POST" });
    updateScanBanner(st);
  } catch {}
}
