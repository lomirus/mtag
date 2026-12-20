import { t } from "/i18n.js";
import { $, state } from "./state.js";
import { api, escapeHtml, setStatus } from "./utils.js";
import { syncUrl } from "./url_state.js";
import { refreshAll, refreshContent, switchRoot } from "./actions.js";
import { revealFolderInTree } from "./sidebar.js";

export function updateStatusHealthUI(report) {
  const healthBtn = $("status-health");
  const checkBtn = $("btn-check");
  if (!healthBtn || !checkBtn) return;

  checkBtn.classList.remove("has-error", "has-warning");
  if (!report || state.rootId == null) {
    healthBtn.classList.add("hidden");
    return;
  }

  healthBtn.classList.remove("hidden", "is-ok", "is-warning", "is-error");
  healthBtn.title = t("statusHealthTitle");
  if (report.error_count > 0) {
    healthBtn.classList.add("is-error");
    checkBtn.classList.add("has-error");
    healthBtn.textContent = t("statusHealthErr", {
      errors: report.error_count,
      warnings: report.warning_count,
    });
  } else if (report.warning_count > 0) {
    healthBtn.classList.add("is-warning");
    checkBtn.classList.add("has-warning");
    healthBtn.textContent = t("statusHealthWarn", {
      warnings: report.warning_count,
    });
  } else {
    healthBtn.classList.add("is-ok");
    healthBtn.textContent = t("statusHealthOk");
  }
}

export function scheduleSilentHealthCheck() {
  if (state.healthCheckTimer) {
    clearTimeout(state.healthCheckTimer);
    state.healthCheckTimer = null;
  }
  if (state.rootId == null) {
    updateStatusHealthUI(null);
    return;
  }
  const targetRootId = state.rootId;
  state.healthCheckTimer = setTimeout(async () => {
    state.healthCheckTimer = null;
    if (state.rootId !== targetRootId) return;
    const reqId = ++state.healthCheckReqId;
    try {
      const qs = new URLSearchParams({
        root_id: String(targetRootId),
        verify_disk: "0",
      });
      const report = await api(`/api/check?${qs.toString()}`);
      if (reqId !== state.healthCheckReqId || state.rootId !== targetRootId) return;
      state.lastCheckReport = report;
      updateStatusHealthUI(report);
      if (!$("modal-check").classList.contains("hidden")) {
        renderCheckModal();
      }
    } catch {
      // Silent background check should never interrupt the user
    }
  }, 120);
}

export function openCheckModal() {
  renderCheckModal();
  $("modal-check").classList.remove("hidden");
}

export function closeCheckModal() {
  $("modal-check").classList.add("hidden");
}

async function runAutoFix() {
  if (state.rootId == null) return;
  const verifyDisk = Boolean($("chk-check-disk")?.checked);
  setStatus(t("checkAutoFixing"));
  try {
    const res = await api("/api/check/fix", {
      method: "POST",
      body: JSON.stringify({
        root_id: state.rootId,
        prune_missing: true,
        remove_redundant: true,
        verify_disk: verifyDisk,
      }),
    });
    state.lastCheckReport = res.remaining;
    updateStatusHealthUI(res.remaining);
    renderCheckModal();
    setStatus(
      t("checkAutoFixDone", {
        missing: res.pruned_missing_files,
        redundant: res.removed_redundant_tags,
      }),
      "normal"
    );
    await refreshAll();
  } catch (err) {
    setStatus(err.message, "error");
  }
}

async function quickTagMissingDimension(fileIds, dim, value) {
  if (!fileIds.length) return;
  const tagSpec = `${dim}:${value}`;
  try {
    await api("/api/batch", {
      method: "POST",
      body: JSON.stringify({
        file_tags: fileIds.map((fid) => ({
          file_id: fid,
          add: [tagSpec],
          source: "manual",
        })),
      }),
    });
    setStatus(
      t("checkQuickTagDone", {
        tag: tagSpec,
        count: fileIds.length,
      }),
      "normal"
    );
    await refreshAll();
    await runLibraryCheck({ openModal: false, verifyDisk: Boolean($("chk-check-disk")?.checked) });
  } catch (err) {
    setStatus(err.message, "error");
  }
}

export function renderCheckModal() {
  const report = state.lastCheckReport;
  const summaryEl = $("check-summary");
  const actionsEl = $("check-actions-bar");
  const listEl = $("check-issues-list");
  if (!report) {
    summaryEl.className = "check-summary";
    summaryEl.textContent = "";
    actionsEl.classList.add("hidden");
    actionsEl.innerHTML = "";
    listEl.innerHTML = "";
    return;
  }

  if (report.error_count > 0) {
    summaryEl.className = "check-summary has-error";
    summaryEl.textContent = t("checkFoundIssues", {
      errors: report.error_count,
      warnings: report.warning_count,
      checked: report.checked_files,
    }).split(" — ")[0];
  } else if (report.warning_count > 0) {
    summaryEl.className = "check-summary has-warning";
    summaryEl.textContent = t("checkFoundIssues", {
      errors: report.error_count,
      warnings: report.warning_count,
      checked: report.checked_files,
    }).split(" — ")[0];
  } else {
    summaryEl.className = "check-summary";
    summaryEl.textContent = t("checkPassed", { checked: report.checked_files });
  }

  // Build allowed_values lookup from root rules
  const allowedByDim = new Map();
  for (const r of state.rootRules || []) {
    if (Array.isArray(r.allowed_values) && r.allowed_values.length > 0) {
      allowedByDim.set(r.dimension, r.allowed_values);
    }
  }

  const autoFixableCount = report.issues.filter(
    (i) => i.code === "missing_file" || i.code === "redundant_file_tag"
  ).length;

  const missingByDim = new Map();
  for (const iss of report.issues) {
    if (iss.code === "missing_required_dimension" && iss.dimension && iss.file_id != null) {
      if (allowedByDim.has(iss.dimension)) {
        if (!missingByDim.has(iss.dimension)) missingByDim.set(iss.dimension, new Set());
        missingByDim.get(iss.dimension).add(iss.file_id);
      }
    }
  }

  const actionParts = [];
  if (autoFixableCount > 0) {
    actionParts.push(
      `<button type="button" id="btn-check-autofix" class="check-quick-btn primary">${escapeHtml(
        t("checkAutoFixBtn", { count: autoFixableCount })
      )}</button>`
    );
  }
  for (const [dim, idSet] of missingByDim.entries()) {
    const vals = allowedByDim.get(dim) || [];
    const btns = vals
      .map(
        (v) =>
          `<button type="button" class="check-quick-btn" data-bulk-dim="${escapeHtml(dim)}" data-bulk-val="${escapeHtml(v)}">${escapeHtml(v)}</button>`
      )
      .join("");
    actionParts.push(
      `<div class="check-quick-group"><span class="check-quick-label">${escapeHtml(
        t("checkQuickSetAll", { dim, count: idSet.size })
      )}</span>${btns}</div>`
    );
  }

  if (actionParts.length > 0) {
    actionsEl.innerHTML = actionParts.join("");
    actionsEl.classList.remove("hidden");
    const autoBtn = $("btn-check-autofix");
    if (autoBtn) {
      autoBtn.addEventListener("click", () => {
        autoBtn.disabled = true;
        runAutoFix();
      });
    }
    actionsEl.querySelectorAll("[data-bulk-dim]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const dim = btn.dataset.bulkDim;
        const val = btn.dataset.bulkVal;
        const ids = Array.from(missingByDim.get(dim) || []);
        btn.disabled = true;
        quickTagMissingDimension(ids, dim, val);
      });
    });
  } else {
    actionsEl.classList.add("hidden");
    actionsEl.innerHTML = "";
  }

  if (!report.issues.length) {
    listEl.innerHTML = `<div class="muted" style="padding:18px 8px;text-align:center;font-size:12.5px;">${escapeHtml(t("checkNoIssues"))}</div>`;
    return;
  }

  const CAP = 200;
  const shown = report.issues.slice(0, CAP);
  const rowsHtml = shown
    .map((issue, idx) => {
      let quickHtml = "";
      if (
        issue.code === "missing_required_dimension" &&
        issue.dimension &&
        issue.file_id != null &&
        allowedByDim.has(issue.dimension)
      ) {
        const vals = allowedByDim.get(issue.dimension);
        quickHtml = `<div class="issue-quick-actions">${vals
          .map(
            (v) =>
              `<button type="button" class="check-quick-btn" data-one-fid="${issue.file_id}" data-one-dim="${escapeHtml(
                issue.dimension
              )}" data-one-val="${escapeHtml(v)}">${escapeHtml(v)}</button>`
          )
          .join("")}</div>`;
      }
      return `
      <div class="check-issue-row ${issue.file_id != null ? "clickable" : ""}" data-issue-idx="${idx}">
        <span class="issue-sev ${escapeHtml(issue.severity)}">${escapeHtml(issue.severity)}</span>
        <div class="issue-body">
          <div class="issue-path">${escapeHtml(issue.rel_path)}</div>
          <div class="issue-detail">${escapeHtml(issue.detail)}</div>
        </div>
        ${quickHtml}
      </div>
    `;
    })
    .join("");
  const extra =
    report.issues.length > CAP
      ? `<div class="muted" style="padding:8px 4px;font-size:11.5px;text-align:center;">${escapeHtml(t("checkTruncatedNote", { shown: CAP, total: report.issues.length }))}</div>`
      : "";
  listEl.innerHTML = rowsHtml + extra;

  listEl.querySelectorAll("[data-one-fid]").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      const fid = Number(btn.dataset.oneFid);
      const dim = btn.dataset.oneDim;
      const val = btn.dataset.oneVal;
      btn.disabled = true;
      quickTagMissingDimension([fid], dim, val);
    });
  });

  listEl.querySelectorAll(".check-issue-row.clickable").forEach((row) => {
    row.addEventListener("click", async () => {
      const issue = shown[Number(row.dataset.issueIdx)];
      if (!issue || issue.file_id == null) return;
      closeCheckModal();
      if (issue.root_id !== state.rootId) {
        await switchRoot(issue.root_id);
      }
      state.query = "";
      $("search-input").value = "";
      state.tagsAll = [];
      state.tagsExclude = [];
      state.minDurationSec = null;
      state.maxDurationSec = null;
      state.mode = issue.folder_id != null ? "folder" : "all";
      state.folderId = issue.folder_id ?? null;
      state.pendingSelection = { fileId: issue.file_id, folderId: null };
      syncUrl();
      if (issue.folder_id != null) {
        revealFolderInTree(issue.folder_id);
      }
      await refreshContent();
    });
  });
}

export async function runLibraryCheck({ openModal = true, verifyDisk = false } = {}) {
  if (state.rootId == null) return;
  setStatus(t("checkRunning"));
  try {
    const qs = new URLSearchParams({
      root_id: String(state.rootId),
      verify_disk: verifyDisk ? "1" : "0",
    });
    const report = await api(`/api/check?${qs.toString()}`);
    state.lastCheckReport = report;
    updateStatusHealthUI(report);
    if (report.error_count > 0) {
      setStatus(
        t("checkFoundIssues", {
          errors: report.error_count,
          warnings: report.warning_count,
          checked: report.checked_files,
        }),
        "error",
        { onClick: openCheckModal }
      );
    } else if (report.warning_count > 0) {
      setStatus(
        t("checkFoundIssues", {
          errors: report.error_count,
          warnings: report.warning_count,
          checked: report.checked_files,
        }),
        "warning",
        { onClick: openCheckModal }
      );
    } else {
      setStatus(t("checkPassed", { checked: report.checked_files }), "normal");
    }
    if (openModal) {
      openCheckModal();
    } else if (!$("modal-check").classList.contains("hidden")) {
      renderCheckModal();
    }
  } catch (err) {
    setStatus(err.message, "error");
  }
}
