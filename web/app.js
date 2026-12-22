import { applyStaticI18n, setLang, t } from "/i18n.js";
import { $, state } from "/js/state.js";
import { api, setStatus } from "/js/utils.js";
import {
  applyStateFromUrl,
  loadViewPrefs,
  syncCollapseButton,
  syncUrl,
} from "/js/url_state.js";
import {
  clearAllFilters,
  refreshAll,
  refreshContent,
  refreshMeta,
  rerenderDynamicViews,
  switchRoot,
} from "/js/actions.js";
import {
  initDurationFilterEvents,
  syncDurationFilterUI,
  syncFolderTreeActive,
  syncTagFacetClasses,
} from "/js/sidebar.js";
import {
  initContentDelegation,
  refreshListTagCellsInPlace,
  renderContentArea,
} from "/js/content.js";
import {
  closeSettingsModal,
  loadNetworkInfo,
  loadSettings,
  openSettingsModal,
  saveCurrentRootDimOrder,
  saveSettingsToServer,
  syncSettingsControls,
  waitForLanSwitch,
} from "/js/settings.js";
import {
  closeCheckModal,
  openCheckModal,
  runLibraryCheck,
  scheduleSilentHealthCheck,
  updateStatusHealthUI,
} from "/js/check.js";
import {
  cancelRunningScan,
  closeScanModal,
  loadDirBrowser,
  openScanModal,
  runScanFromModal,
  startScanPolling,
  toggleDirBrowser,
} from "/js/scan.js";
import {
  closeInheritedTagModal,
  initInheritedTagModalEvents,
  renderInspector,
} from "/js/inspector.js";
import { closePlayerModal, stepPlayerFile } from "/js/player.js";
import { initPaneResizers, syncDesktopPaneWidths } from "/js/resizer.js";
import {
  closeMobileDrawer,
  initMobileSupport,
  isMobileViewport,
  syncMobileUiState,
} from "/js/mobile.js";

function initEvents() {
  $("select-root").addEventListener("change", (e) => {
    switchRoot(Number(e.target.value));
  });

  $("btn-home").addEventListener("click", () => {
    state.folderId = null;
    state.mode = "all";
    clearAllFilters();
    syncFolderTreeActive();
    if (isMobileViewport()) {
      closeMobileDrawer();
    }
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
      if (isMobileViewport()) {
        closeMobileDrawer();
      }
      refreshContent();
    });
  });

  let searchTimer = null;
  const triggerSearch = (val) => {
    state.query = val;
    if ($("search-input").value !== val) {
      $("search-input").value = val;
    }
    const mobileInput = $("mobile-search-input");
    if (mobileInput && mobileInput.value !== val) {
      mobileInput.value = val;
    }
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => {
      syncUrl({ replace: true });
      refreshContent();
    }, 180);
  };

  $("search-input").addEventListener("input", (e) => {
    triggerSearch(e.target.value);
  });

  initMobileSupport({
    onResetFilters: () => {
      state.folderId = null;
      state.mode = "all";
      clearAllFilters();
      syncFolderTreeActive();
    },
    onSearchInput: (val) => {
      triggerSearch(val);
    },
    onSortChange: (col, dir) => {
      state.sortBy = col || "episode";
      state.sortDir = dir === "desc" ? "desc" : "asc";
      syncUrl({ replace: true });
      syncMobileUiState();
      refreshContent();
    },
    onViewportChange: (isMobile) => {
      syncDesktopPaneWidths();
      if (isMobile) {
        closeScanModal();
        closeSettingsModal();
        closeCheckModal();
        closeInheritedTagModal();
      } else {
        renderInspector();
        scheduleSilentHealthCheck();
      }
      renderContentArea();
    },
  });

  $("btn-collapse-series").addEventListener("click", () => {
    state.collapseSeries = !state.collapseSeries;
    syncCollapseButton();
    try {
      localStorage.setItem("mtag_collapse_series", state.collapseSeries ? "1" : "0");
    } catch {}
    refreshContent();
  });

  $("btn-view-list").addEventListener("click", () => {
    state.view = "list";
    $("btn-view-list").classList.add("active");
    $("btn-view-grid").classList.remove("active");
    try {
      localStorage.setItem("mtag_view", "list");
    } catch {}
    renderContentArea();
  });

  $("btn-view-grid").addEventListener("click", () => {
    state.view = "grid";
    $("btn-view-grid").classList.add("active");
    $("btn-view-list").classList.remove("active");
    try {
      localStorage.setItem("mtag_view", "grid");
    } catch {}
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
    closeMobileDrawer();
    closePlayerModal();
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
      syncDurationFilterUI();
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
      renderInspector();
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

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      closePlayerModal();
      closeMobileDrawer();
      closeScanModal();
      closeSettingsModal();
      closeCheckModal();
      closeInheritedTagModal();
      return;
    }
    if (state.playingFileId != null) {
      const tag = document.activeElement?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (e.key === "ArrowLeft") {
        e.preventDefault();
        stepPlayerFile(-1);
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        stepPlayerFile(1);
      }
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
initDurationFilterEvents();
initInheritedTagModalEvents();
initEvents();
loadSettings()
  .then(() => refreshAll())
  .then(() => startScanPolling())
  .catch((err) => setStatus(t("statusInitFailed", { err: err.message }), true));
