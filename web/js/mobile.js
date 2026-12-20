import { t } from "/i18n.js";
import { $, state } from "./state.js";

export const MOBILE_BREAKPOINT_MQ = "(max-width: 768px)";

let backdropHideTimer = null;

export function isMobileViewport() {
  return window.matchMedia(MOBILE_BREAKPOINT_MQ).matches;
}

export function openMobileDrawer() {
  const sidebar = $("sidebar");
  const backdrop = $("mobile-drawer-backdrop");
  const trigger = $("btn-mobile-drawer");
  if (!sidebar || !backdrop) return;

  if (backdropHideTimer) {
    clearTimeout(backdropHideTimer);
    backdropHideTimer = null;
  }

  state.mobileDrawerOpen = true;
  sidebar.classList.remove("dragging");
  sidebar.style.transform = "";
  backdrop.classList.remove("dragging");
  backdrop.style.opacity = "";
  backdrop.classList.remove("hidden");
  sidebar.classList.add("mobile-open");
  if (trigger) trigger.setAttribute("aria-expanded", "true");
  requestAnimationFrame(() => {
    if (state.mobileDrawerOpen) {
      backdrop.classList.add("open");
    }
  });
  syncMobileUiState();
}

export function closeMobileDrawer() {
  const sidebar = $("sidebar");
  const backdrop = $("mobile-drawer-backdrop");
  const trigger = $("btn-mobile-drawer");

  state.mobileDrawerOpen = false;
  if (sidebar) {
    sidebar.classList.remove("dragging", "mobile-open");
    sidebar.style.transform = "";
  }
  if (trigger) trigger.setAttribute("aria-expanded", "false");
  if (backdrop) {
    backdrop.classList.remove("dragging", "open");
    backdrop.style.opacity = "";
    if (backdropHideTimer) clearTimeout(backdropHideTimer);
    backdropHideTimer = setTimeout(() => {
      backdropHideTimer = null;
      if (!state.mobileDrawerOpen) {
        backdrop.classList.add("hidden");
      }
    }, 210);
  }
}

export function toggleMobileSearch(forceOpen = null) {
  const bar = $("mobile-search-bar");
  const input = $("mobile-search-input");
  const btn = $("btn-mobile-search");
  if (!bar || !input || !btn) return;

  const next = forceOpen !== null ? Boolean(forceOpen) : !state.mobileSearchOpen;
  state.mobileSearchOpen = next;
  bar.classList.toggle("hidden", !next);
  btn.setAttribute("aria-expanded", next ? "true" : "false");
  btn.classList.toggle("active", next || Boolean(state.query.trim()));

  if (next) {
    input.value = state.query;
    $("btn-mobile-search-clear")?.classList.toggle("hidden", !state.query);
    requestAnimationFrame(() => input.focus());
  }
}

export function syncMobileTagModeUI() {
  document.querySelectorAll("#mobile-tag-mode [data-tag-mode]").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.tagMode === state.mobileTagFilterMode);
  });
}

export function syncMobileUiState() {
  // Active filter count badge on the topbar menu button
  const hasDurationFilter = state.minDurationSec != null || state.maxDurationSec != null;
  const badge = $("mobile-filter-badge");
  if (badge) {
    const filterCount =
      state.tagsAll.length + state.tagsExclude.length + (hasDurationFilter ? 1 : 0);
    if (filterCount > 0) {
      badge.textContent = String(filterCount);
      badge.classList.remove("hidden");
    } else {
      badge.textContent = "";
      badge.classList.add("hidden");
    }
  }

  // Drawer header "Reset" button visibility (only shown when filters/folder are active)
  const resetBtn = $("btn-mobile-drawer-reset");
  if (resetBtn) {
    const hasFilterOrFolder =
      state.tagsAll.length > 0 ||
      state.tagsExclude.length > 0 ||
      hasDurationFilter ||
      Boolean(state.query.trim()) ||
      state.folderId != null ||
      state.mode === "untagged";
    resetBtn.classList.toggle("hidden", !hasFilterOrFolder);
  }

  // Mobile search bar sync
  const searchBtn = $("btn-mobile-search");
  const searchBar = $("mobile-search-bar");
  const searchInput = $("mobile-search-input");
  const searchClear = $("btn-mobile-search-clear");
  const hasQuery = Boolean(state.query.trim());
  if (hasQuery && !state.mobileSearchOpen && isMobileViewport()) {
    state.mobileSearchOpen = true;
  }
  if (searchBar) {
    searchBar.classList.toggle("hidden", !state.mobileSearchOpen);
  }
  if (searchBtn) {
    searchBtn.classList.toggle("active", state.mobileSearchOpen || hasQuery);
    searchBtn.setAttribute("aria-expanded", state.mobileSearchOpen ? "true" : "false");
  }
  if (searchInput && document.activeElement !== searchInput && searchInput.value !== state.query) {
    searchInput.value = state.query;
  }
  if (searchClear) {
    searchClear.classList.toggle("hidden", !state.query);
  }

  // Mobile sort controls sync
  const sortSelect = $("mobile-sort-select");
  if (sortSelect) {
    const normalizedSort = state.sortBy === "name" ? "episode" : state.sortBy || "episode";
    if (sortSelect.value !== normalizedSort) {
      sortSelect.value = normalizedSort;
    }
    const sortLabel = $("mobile-sort-label");
    if (sortLabel) {
      const selectedOpt = sortSelect.options[sortSelect.selectedIndex];
      if (selectedOpt) {
        sortLabel.textContent = selectedOpt.textContent;
      }
    }
  }
  const sortDirBtn = $("btn-mobile-sort-dir");
  if (sortDirBtn) {
    const isAsc = state.sortDir === "asc";
    sortDirBtn.textContent = isAsc ? "↑" : "↓";
    sortDirBtn.title = isAsc ? t("mobileSortAsc") : t("mobileSortDesc");
    sortDirBtn.setAttribute("aria-label", sortDirBtn.title);
  }

  syncMobileTagModeUI();
}

function initDrawerSwipeToClose() {
  const sidebar = $("sidebar");
  const backdrop = $("mobile-drawer-backdrop");
  if (!sidebar || !backdrop) return;

  let tracking = false;
  let mode = "pending"; // pending | horizontal | vertical
  let startX = 0;
  let startY = 0;
  let dragOriginX = 0;
  let lastX = 0;
  let lastTime = 0;
  let velocityX = 0; // px/ms, negative = leftward
  let currentOffset = 0;
  let drawerWidth = 300;

  const onTouchStart = (e) => {
    if (!state.mobileDrawerOpen || !isMobileViewport()) return;
    if (!e.touches || e.touches.length !== 1) return;
    if (e.target && typeof e.target.closest === "function" && e.target.closest(".duration-slider-wrap")) {
      return;
    }
    const touch = e.touches[0];
    tracking = true;
    mode = "pending";
    startX = touch.clientX;
    startY = touch.clientY;
    dragOriginX = startX;
    lastX = startX;
    lastTime = performance.now();
    velocityX = 0;
    currentOffset = 0;
    drawerWidth = sidebar.offsetWidth || 300;
  };

  const onTouchMove = (e) => {
    if (!tracking || !e.touches || e.touches.length !== 1) return;
    const touch = e.touches[0];
    const dx = touch.clientX - startX;
    const dy = touch.clientY - startY;

    if (mode === "pending") {
      if (Math.hypot(dx, dy) < 8) return;
      if (Math.abs(dy) > Math.abs(dx) || dx > 0) {
        mode = "vertical";
        return;
      }
      mode = "horizontal";
      dragOriginX = touch.clientX;
      lastX = touch.clientX;
      lastTime = performance.now();
      sidebar.classList.add("dragging");
      backdrop.classList.add("dragging");
    }

    if (mode !== "horizontal") return;
    if (e.cancelable) e.preventDefault();

    const now = performance.now();
    const dt = now - lastTime;
    if (dt > 0) {
      velocityX = (touch.clientX - lastX) / dt;
    }
    lastX = touch.clientX;
    lastTime = now;

    currentOffset = Math.min(0, Math.max(-drawerWidth, touch.clientX - dragOriginX));
    sidebar.style.transform = `translateX(${currentOffset}px)`;
    const progress = Math.max(0, Math.min(1, 1 + currentOffset / drawerWidth));
    backdrop.style.opacity = String(progress);
  };

  const onTouchEnd = () => {
    if (!tracking) return;
    const wasHorizontal = mode === "horizontal";
    tracking = false;
    mode = "pending";

    if (!wasHorizontal) return;

    const shouldClose =
      Math.abs(currentOffset) >= drawerWidth * 0.28 ||
      (velocityX < -0.35 && currentOffset <= -24);

    // Re-enable CSS transition before releasing inline transform so it glides smoothly
    sidebar.classList.remove("dragging");
    backdrop.classList.remove("dragging");
    void sidebar.offsetWidth;
    sidebar.style.transform = "";
    backdrop.style.opacity = "";

    if (shouldClose) {
      closeMobileDrawer();
    }
  };

  for (const target of [sidebar, backdrop]) {
    target.addEventListener("touchstart", onTouchStart, { passive: true });
    target.addEventListener("touchmove", onTouchMove, { passive: false });
    target.addEventListener("touchend", onTouchEnd, { passive: true });
    target.addEventListener("touchcancel", onTouchEnd, { passive: true });
  }
}

export function initMobileSupport({
  onResetFilters = () => {},
  onSearchInput = () => {},
  onSortChange = () => {},
  onViewportChange = () => {},
} = {}) {
  $("btn-mobile-drawer")?.addEventListener("click", () => {
    if (state.mobileDrawerOpen) closeMobileDrawer();
    else openMobileDrawer();
  });

  $("mobile-drawer-backdrop")?.addEventListener("click", closeMobileDrawer);
  initDrawerSwipeToClose();

  $("btn-mobile-drawer-reset")?.addEventListener("click", () => {
    onResetFilters();
  });

  $("btn-mobile-search")?.addEventListener("click", () => {
    toggleMobileSearch();
  });

  $("mobile-search-input")?.addEventListener("input", (e) => {
    const val = e.target.value;
    $("btn-mobile-search-clear")?.classList.toggle("hidden", !val);
    onSearchInput(val);
  });

  $("btn-mobile-search-clear")?.addEventListener("click", () => {
    const input = $("mobile-search-input");
    if (input) {
      input.value = "";
      input.focus();
    }
    $("btn-mobile-search-clear")?.classList.add("hidden");
    onSearchInput("");
  });

  $("mobile-sort-select")?.addEventListener("change", (e) => {
    const col = e.target.value;
    const defaultDir = col === "episode" ? "asc" : "desc";
    onSortChange(col, defaultDir);
  });

  $("btn-mobile-sort-dir")?.addEventListener("click", () => {
    const nextDir = state.sortDir === "asc" ? "desc" : "asc";
    onSortChange(state.sortBy, nextDir);
  });

  document.querySelectorAll("#mobile-tag-mode [data-tag-mode]").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.mobileTagFilterMode = btn.dataset.tagMode === "exclude" ? "exclude" : "include";
      syncMobileTagModeUI();
    });
  });

  const mql = window.matchMedia(MOBILE_BREAKPOINT_MQ);
  const handleMqChange = (e) => {
    if (!e.matches) {
      closeMobileDrawer();
    }
    syncMobileUiState();
    onViewportChange(e.matches);
  };
  if (typeof mql.addEventListener === "function") {
    mql.addEventListener("change", handleMqChange);
  } else if (typeof mql.addListener === "function") {
    mql.addListener(handleMqChange);
  }

  if (state.query.trim() && isMobileViewport()) {
    state.mobileSearchOpen = true;
  }
  syncMobileUiState();
}
