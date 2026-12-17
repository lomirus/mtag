// 极简媒体资源管理器前端（原生 ES Module，零构建依赖）

const state = {
  mode: "all", // all | untagged | folder
  folderId: null,
  query: "",
  tagsAll: [],
  tagsExclude: [],
  collapseSeries: true,
  sortBy: "episode",
  view: "list", // list | grid

  folders: [],
  expandedFolders: new Set(),
  tags: [],
  stats: null,
  browseData: null,

  selectedFileId: null,
  selectedFile: null,
  playingFileId: null,
};

const $ = (id) => document.getElementById(id);

async function api(path, options = {}) {
  const res = await fetch(path, {
    headers: { "Content-Type": "application/json", ...(options.headers || {}) },
    ...options,
  });
  if (!res.ok) {
    let msg = `请求失败 (${res.status})`;
    try {
      const body = await res.json();
      if (body.error) msg = body.error;
    } catch {}
    throw new Error(msg);
  }
  if (res.status === 204) return null;
  return res.json();
}

function setStatus(text) {
  $("status-left").textContent = text;
}

function formatSize(bytes) {
  if (bytes == null) return "-";
  const kb = 1024;
  const mb = kb * 1024;
  const gb = mb * 1024;
  if (bytes >= gb) return (bytes / gb).toFixed(2) + " GB";
  if (bytes >= mb) return (bytes / mb).toFixed(1) + " MB";
  if (bytes >= kb) return (bytes / kb).toFixed(1) + " KB";
  return bytes + " B";
}

function formatDuration(sec) {
  if (sec == null || Number.isNaN(sec)) return "-";
  const total = Math.floor(sec);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
}

function escapeHtml(str) {
  return String(str ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function hasActiveFilters() {
  return Boolean(
    state.query.trim() ||
    state.tagsAll.length > 0 ||
    state.tagsExclude.length > 0 ||
    state.mode === "untagged"
  );
}

// --- 数据加载 ---

async function refreshMeta() {
  const [stats, folders, tags] = await Promise.all([
    api("/api/stats"),
    api("/api/folders"),
    api("/api/tags"),
  ]);
  state.stats = stats;
  state.folders = folders;
  state.tags = tags;

  // 默认展开所有顶层根目录
  for (const f of folders) {
    if (f.parent_id === null) {
      state.expandedFolders.add(f.id);
    }
  }

  $("stat-all").textContent = stats.file_count;
  $("stat-untagged").textContent = stats.untagged_count;

  renderFolderTree();
  renderTagFacets();
  renderTagSuggestions();
}

async function refreshContent() {
  renderQuickViews();
  renderActiveFiltersBar();

  const params = new URLSearchParams();
  if (state.folderId != null) {
    params.set("folder_id", String(state.folderId));
    // 存在搜索或标签/属性筛选时递归查找子目录；纯浏览文件夹时只看当前目录
    params.set("recursive", hasActiveFilters() ? "1" : "0");
  } else {
    params.set("recursive", "1");
  }
  if (state.query.trim()) params.set("q", state.query.trim());
  if (state.mode === "untagged") params.set("untagged", "1");
  if (state.collapseSeries) params.set("collapse_series", "1");
  params.set("sort_by", state.sortBy);
  for (const t of state.tagsAll) params.append("tag", t);
  for (const x of state.tagsExclude) params.append("exclude", x);

  setStatus("正在加载…");
  state.browseData = await api(`/api/browse?${params.toString()}`);

  // 同步当前选中文件详情
  if (state.selectedFileId != null) {
    const found = state.browseData.files.find((f) => f.id === state.selectedFileId);
    if (found) {
      state.selectedFile = found;
    } else {
      state.selectedFileId = null;
      state.selectedFile = null;
    }
  }

  renderBreadcrumbs();
  renderContentArea();
  renderInspector();

  const totalCount =
    state.browseData.subfolders.length +
    state.browseData.series_cards.length +
    state.browseData.files.length;
  setStatus(`共 ${totalCount} 项（文件 ${state.browseData.files.length}）`);
}

async function refreshAll() {
  await refreshMeta();
  await refreshContent();
}

// --- 左侧栏渲染 ---

function renderQuickViews() {
  document.querySelectorAll("#quick-views .nav-item").forEach((btn) => {
    const m = btn.dataset.mode;
    const isActive = state.folderId == null && state.mode === m;
    btn.classList.toggle("active", isActive);
  });
}

function renderFolderTree() {
  const container = $("folder-tree");
  if (!state.folders.length) {
    container.innerHTML = `<div class="muted" style="padding:4px 8px;font-size:12px;">尚未添加目录</div>`;
    return;
  }

  const childrenMap = new Map();
  for (const f of state.folders) {
    const pid = f.parent_id ?? 0;
    if (!childrenMap.has(pid)) childrenMap.set(pid, []);
    childrenMap.get(pid).push(f);
  }

  const html = [];
  function walk(parentId, depth) {
    const list = childrenMap.get(parentId) || [];
    for (const f of list) {
      const hasChildren = (childrenMap.get(f.id) || []).length > 0;
      const expanded = state.expandedFolders.has(f.id);
      const active = state.folderId === f.id;
      const indent = 6 + depth * 14;
      html.push(`
        <div class="tree-row ${active ? "active" : ""}" data-fid="${f.id}" style="padding-left:${indent}px">
          <span class="tree-caret" data-toggle="${f.id}">${hasChildren ? (expanded ? "▾" : "▸") : ""}</span>
          <span class="tree-label" title="${escapeHtml(f.rel_path || f.name)}">${escapeHtml(f.name)}</span>
          ${f.is_series ? `<span class="series-dot">剧集</span>` : ""}
          <span class="muted-count">${f.file_count}</span>
        </div>
      `);
      if (hasChildren && expanded) {
        walk(f.id, depth + 1);
      }
    }
  }
  walk(0, 0);
  container.innerHTML = html.join("");

  container.querySelectorAll(".tree-row").forEach((row) => {
    row.addEventListener("click", (e) => {
      const toggleId = e.target?.dataset?.toggle;
      const fid = Number(row.dataset.fid);
      if (toggleId) {
        e.stopPropagation();
        if (state.expandedFolders.has(fid)) state.expandedFolders.delete(fid);
        else state.expandedFolders.add(fid);
        renderFolderTree();
        return;
      }
      enterFolder(fid);
    });
  });
}

function renderTagFacets() {
  const container = $("tag-facets");
  if (!state.tags.length) {
    container.innerHTML = `<div class="muted" style="font-size:12px;">暂无标签，选中文件或文件夹即可添加</div>`;
    return;
  }

  const byDim = new Map();
  for (const t of state.tags) {
    if (!byDim.has(t.dimension)) byDim.set(t.dimension, []);
    byDim.get(t.dimension).push(t);
  }

  const parts = [];
  for (const [dim, list] of byDim.entries()) {
    const chips = list
      .map((t) => {
        const isInc = state.tagsAll.includes(t.full);
        const isExc = state.tagsExclude.includes(t.full);
        const cls = isInc ? "active" : isExc ? "excluded" : "";
        return `<button type="button" class="filter-chip ${cls}" data-tag="${escapeHtml(t.full)}" title="${escapeHtml(t.full)} (${t.file_count})">${escapeHtml(t.name)} <span class="muted-count">${t.file_count}</span></button>`;
      })
      .join("");
    parts.push(`
      <div>
        <div class="dim-group-title">${escapeHtml(dim)}</div>
        <div class="chip-group" style="padding:0;">${chips}</div>
      </div>
    `);
  }
  container.innerHTML = parts.join("");

  container.querySelectorAll(".filter-chip").forEach((btn) => {
    const full = btn.dataset.tag;
    btn.addEventListener("click", () => toggleTagInclude(full));
    btn.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      toggleTagExclude(full);
    });
  });
}

function renderTagSuggestions() {
  const dl = $("tag-suggestions");
  dl.innerHTML = state.tags
    .map((t) => `<option value="${escapeHtml(t.full)}"></option>`)
    .join("");
}

function renderBreadcrumbs() {
  const nav = $("breadcrumbs");
  const crumbs = [
    `<button type="button" class="crumb-btn ${state.folderId == null ? "current" : ""}" data-fid="">全部文件</button>`,
  ];
  const list = state.browseData?.breadcrumbs || [];
  list.forEach((f, idx) => {
    crumbs.push(`<span class="crumb-sep">/</span>`);
    const isLast = idx === list.length - 1;
    crumbs.push(
      `<button type="button" class="crumb-btn ${isLast ? "current" : ""}" data-fid="${f.id}">${escapeHtml(f.name)}</button>`
    );
  });
  nav.innerHTML = crumbs.join("");
  nav.querySelectorAll(".crumb-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const val = btn.dataset.fid;
      if (!val) {
        state.folderId = null;
        state.mode = "all";
        state.selectedFileId = null;
        state.selectedFile = null;
        renderFolderTree();
        refreshContent();
      } else {
        enterFolder(Number(val));
      }
    });
  });
}

function renderActiveFiltersBar() {
  const bar = $("active-filters-bar");
  const pills = [];
  if (state.mode === "untagged") {
    pills.push(`<span class="active-pill">仅未打标签 <button data-clear="untagged">&times;</button></span>`);
  }
  for (const t of state.tagsAll) {
    pills.push(`<span class="active-pill">包含 ${escapeHtml(t)} <button data-clear-inc="${escapeHtml(t)}">&times;</button></span>`);
  }
  for (const x of state.tagsExclude) {
    pills.push(`<span class="active-pill exclude">排除 ${escapeHtml(x)} <button data-clear-exc="${escapeHtml(x)}">&times;</button></span>`);
  }
  if (state.query.trim()) {
    pills.push(`<span class="active-pill">搜索: ${escapeHtml(state.query.trim())} <button data-clear="query">&times;</button></span>`);
  }

  if (!pills.length) {
    bar.classList.add("hidden");
    bar.innerHTML = "";
    return;
  }

  bar.classList.remove("hidden");
  bar.innerHTML =
    pills.join("") +
    `<button type="button" class="clear-filters-btn" id="btn-clear-all-filters">清空筛选</button>`;

  bar.querySelectorAll("[data-clear]").forEach((b) => {
    b.addEventListener("click", () => {
      const key = b.dataset.clear;
      if (key === "untagged") state.mode = state.folderId ? "folder" : "all";
      if (key === "query") {
        state.query = "";
        $("search-input").value = "";
      }
      refreshContent();
    });
  });
  bar.querySelectorAll("[data-clear-inc]").forEach((b) => {
    b.addEventListener("click", () => {
      state.tagsAll = state.tagsAll.filter((t) => t !== b.dataset.clearInc);
      renderTagFacets();
      refreshContent();
    });
  });
  bar.querySelectorAll("[data-clear-exc]").forEach((b) => {
    b.addEventListener("click", () => {
      state.tagsExclude = state.tagsExclude.filter((t) => t !== b.dataset.clearExc);
      renderTagFacets();
      refreshContent();
    });
  });
  $("btn-clear-all-filters").addEventListener("click", clearAllFilters);
}

// --- 中间内容区渲染 ---

function renderContentArea() {
  const area = $("content-area");
  const data = state.browseData;
  if (!data) return;

  if (!state.folders.length) {
    area.innerHTML = `
      <div class="empty-state">
        <h3>尚未添加任何媒体目录</h3>
        <p>点击右上角「+ 添加目录」，mtag 会以只读方式扫描视频和音频，绝不修改原文件。</p>
        <button type="button" class="btn-primary" id="btn-empty-add">+ 添加目录</button>
      </div>
    `;
    $("btn-empty-add").addEventListener("click", openScanModal);
    return;
  }

  const hasItems =
    data.subfolders.length > 0 ||
    data.series_cards.length > 0 ||
    data.files.length > 0;

  if (!hasItems) {
    area.innerHTML = `
      <div class="empty-state">
        <h3>没有匹配的项目</h3>
        <p>可以调整筛选条件，或切换到其他文件夹查看。</p>
      </div>
    `;
    return;
  }

  if (state.view === "list") {
    renderListView(area, data);
  } else {
    renderGridView(area, data);
  }
}

function renderTagInlineHtml(tags) {
  if (!tags || !tags.length) return `<span class="muted">-</span>`;
  return `<div class="tag-inline-list">${tags
    .slice(0, 4)
    .map(
      (t) =>
        `<span class="tag-badge ${t.inherited ? "inherited" : ""} ${t.source === "ai" ? "ai" : ""}" title="${escapeHtml(t.full)}">${escapeHtml(t.full)}</span>`
    )
    .join("")}${tags.length > 4 ? `<span class="muted">+${tags.length - 4}</span>` : ""}</div>`;
}

function renderListView(area, data) {
  const rows = [];

  for (const d of data.subfolders) {
    rows.push(`
      <tr class="explorer-row" data-folder-open="${d.id}">
        <td>
          <div class="name-cell">
            <span class="row-icon">📁</span>
            <span class="truncate">${escapeHtml(d.name)}</span>
            ${d.is_series ? `<span class="series-dot">剧集</span>` : ""}
          </div>
        </td>
        <td class="muted">文件夹 (${d.file_count})</td>
        <td class="muted">-</td>
        <td class="muted">-</td>
        <td>${renderTagInlineHtml(d.tags)}</td>
      </tr>
    `);
  }

  for (const s of data.series_cards) {
    const thumb = s.cover_file_id
      ? `<img class="row-thumb" src="/api/thumbs/${s.cover_file_id}" alt="" loading="lazy" />`
      : `<span class="row-icon">🎞</span>`;
    rows.push(`
      <tr class="explorer-row" data-folder-open="${s.folder_id}">
        <td>
          <div class="name-cell">
            ${thumb}
            <span class="truncate">${escapeHtml(s.name)}</span>
            <span class="series-dot">剧集 · ${s.episode_count} 集</span>
          </div>
        </td>
        <td class="muted">合集</td>
        <td class="muted">-</td>
        <td class="muted">${formatSize(s.total_size)}</td>
        <td>${renderTagInlineHtml(s.tags)}</td>
      </tr>
    `);
  }

  for (const f of data.files) {
    const selected = state.selectedFileId === f.id;
    const icon = f.has_thumb
      ? `<img class="row-thumb" src="/api/thumbs/${f.id}" alt="" loading="lazy" />`
      : `<span class="row-icon">${f.media_type === "audio" ? "♪" : f.media_type === "image" ? "🖼" : "▶"}</span>`;
    const dim =
      f.width && f.height
        ? `${f.width}×${f.height}`
        : (f.ext ? f.ext.toUpperCase() : "-");
    rows.push(`
      <tr class="explorer-row ${selected ? "selected" : ""}" data-file-id="${f.id}">
        <td>
          <div class="name-cell">
            ${icon}
            <span class="truncate" title="${escapeHtml(f.rel_path)}">${escapeHtml(f.filename)}</span>
          </div>
        </td>
        <td class="muted">${escapeHtml(dim)}</td>
        <td class="muted">${formatDuration(f.duration_sec)}</td>
        <td class="muted">${formatSize(f.size)}</td>
        <td>${renderTagInlineHtml(f.tags)}</td>
      </tr>
    `);
  }

  area.innerHTML = `
    <table class="explorer-table">
      <thead>
        <tr>
          <th style="width:38%">名称</th>
          <th style="width:14%">规格</th>
          <th style="width:9%">时长</th>
          <th style="width:10%">大小</th>
          <th style="width:29%">标签</th>
        </tr>
      </thead>
      <tbody>${rows.join("")}</tbody>
    </table>
  `;

  bindItemEvents(area);
}

function renderGridView(area, data) {
  const sections = [];

  if (data.subfolders.length || data.series_cards.length) {
    const cards = [];
    for (const d of data.subfolders) {
      cards.push(`
        <div class="grid-card" data-folder-open="${d.id}">
          <div class="grid-thumb-wrap">
            <span class="thumb-placeholder">📁</span>
            <span class="thumb-corner">${d.file_count} 项</span>
          </div>
          <div class="grid-card-body">
            <div class="grid-card-title" title="${escapeHtml(d.name)}">${escapeHtml(d.name)}</div>
            <div class="grid-card-meta">
              <span>${d.is_series ? "剧集文件夹" : "文件夹"}</span>
            </div>
          </div>
        </div>
      `);
    }
    for (const s of data.series_cards) {
      const thumb = s.cover_file_id
        ? `<img src="/api/thumbs/${s.cover_file_id}" alt="" loading="lazy" />`
        : `<span class="thumb-placeholder">🎞</span>`;
      cards.push(`
        <div class="grid-card" data-folder-open="${s.folder_id}">
          <div class="grid-thumb-wrap">
            ${thumb}
            <span class="thumb-corner">${s.episode_count} 集</span>
          </div>
          <div class="grid-card-body">
            <div class="grid-card-title" title="${escapeHtml(s.name)}">${escapeHtml(s.name)}</div>
            <div class="grid-card-meta">
              <span>剧集合集</span>
              <span>${formatSize(s.total_size)}</span>
            </div>
          </div>
        </div>
      `);
    }
    sections.push(`<div class="grid-section-title">文件夹与剧集</div><div class="media-grid">${cards.join("")}</div>`);
  }

  if (data.files.length) {
    const cards = data.files.map((f) => {
      const selected = state.selectedFileId === f.id;
      const thumb = f.has_thumb
        ? `<img src="/api/thumbs/${f.id}" alt="" loading="lazy" />`
        : `<span class="thumb-placeholder">${f.media_type === "audio" ? "♪" : f.media_type === "image" ? "🖼" : "▶"}</span>`;
      const corner = f.duration_sec
        ? formatDuration(f.duration_sec)
        : (f.ext ? f.ext.toUpperCase() : "");
      return `
        <div class="grid-card ${selected ? "selected" : ""}" data-file-id="${f.id}">
          <div class="grid-thumb-wrap">
            ${thumb}
            ${corner ? `<span class="thumb-corner">${escapeHtml(corner)}</span>` : ""}
          </div>
          <div class="grid-card-body">
            <div class="grid-card-title" title="${escapeHtml(f.filename)}">${escapeHtml(f.filename)}</div>
            <div class="grid-card-meta">
              <span>${f.width && f.height ? `${f.width}×${f.height}` : (f.ext ? f.ext.toUpperCase() : "-")}</span>
              <span>${formatSize(f.size)}</span>
            </div>
          </div>
        </div>
      `;
    });
    sections.push(`<div class="grid-section-title">媒体文件</div><div class="media-grid">${cards.join("")}</div>`);
  }

  area.innerHTML = sections.join("");
  bindItemEvents(area);
}

function bindItemEvents(area) {
  area.querySelectorAll("[data-folder-open]").forEach((el) => {
    el.addEventListener("click", () => {
      enterFolder(Number(el.dataset.folderOpen));
    });
  });

  area.querySelectorAll("[data-file-id]").forEach((el) => {
    const fid = Number(el.dataset.fileId);
    el.addEventListener("click", () => {
      selectFile(fid);
    });
    el.addEventListener("dblclick", () => {
      openPlayerModal(fid);
    });
  });
}

// --- 右侧属性检查器 ---

function renderInspector() {
  const insp = $("inspector");

  if (state.selectedFile) {
    const f = state.selectedFile;
    const preview = f.has_thumb
      ? `<img src="/api/thumbs/${f.id}" alt="" />`
      : `<span class="thumb-placeholder">${f.media_type === "audio" ? "♪" : "▶"}</span>`;
    const tagPills = f.tags.length
      ? f.tags
          .map(
            (t) => `
          <span class="tag-removable ${t.inherited ? "inherited" : ""}" title="${t.inherited ? "继承自上级文件夹" : `来源: ${t.source}`}">
            <span>${escapeHtml(t.full)}</span>
            ${t.inherited ? `<span style="font-size:10px;">继承</span>` : `<button type="button" data-rm-file-tag="${t.id}" title="移除标签">&times;</button>`}
          </span>
        `
          )
          .join("")
      : `<span class="muted" style="font-size:12px;">暂无标签</span>`;

    insp.innerHTML = `
      <div class="insp-preview" id="insp-play-trigger" title="点击预览播放">${preview}</div>
      <h3 class="insp-title">${escapeHtml(f.filename)}</h3>
      <div class="insp-actions">
        <button type="button" class="btn-primary" id="btn-insp-play">预览播放</button>
        <button type="button" class="btn-ghost" id="btn-insp-open">本机打开</button>
        <button type="button" class="btn-ghost" id="btn-insp-reveal">定位文件</button>
      </div>
      <div>
        <div class="insp-section-title">文件属性</div>
        <div class="insp-kv">
          <span class="insp-k">ID</span><span class="insp-v mono">#${f.id}</span>
          <span class="insp-k">分辨率</span><span class="insp-v">${f.width && f.height ? `${f.width}×${f.height}` : "-"}</span>
          <span class="insp-k">时长</span><span class="insp-v">${formatDuration(f.duration_sec)}</span>
          <span class="insp-k">大小</span><span class="insp-v">${formatSize(f.size)}</span>
          <span class="insp-k">编码</span><span class="insp-v">${escapeHtml([f.video_codec, f.audio_codec].filter(Boolean).join(" / ") || "-")}</span>
          <span class="insp-k">MD5</span><span class="insp-v mono">${escapeHtml(f.md5 || "未计算")}</span>
          <span class="insp-k">路径</span><span class="insp-v">${escapeHtml(f.rel_path)}</span>
        </div>
      </div>
      <div>
        <div class="insp-section-title">多维标签</div>
        <div class="tag-edit-list">${tagPills}</div>
        <div class="tag-input-row">
          <input
            type="text"
            id="input-file-tag"
            class="text-input"
            list="tag-suggestions"
            placeholder="维度:标签，如 题材:古装 演员:A"
          />
          <button type="button" class="btn-ghost" id="btn-add-file-tag">添加</button>
        </div>
        <div class="insp-hint">支持空格或逗号分隔一次添加多个，回车提交。</div>
      </div>
    `;

    $("insp-play-trigger").addEventListener("click", () => openPlayerModal(f.id));
    $("btn-insp-play").addEventListener("click", () => openPlayerModal(f.id));
    $("btn-insp-open").addEventListener("click", () => api(`/api/files/${f.id}/open`, { method: "POST" }));
    $("btn-insp-reveal").addEventListener("click", () => api(`/api/files/${f.id}/reveal`, { method: "POST" }));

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

  // 若处于文件夹内，展示当前文件夹属性（剧集开关 + 文件夹统一标签）
  const folder = state.browseData?.current_folder;
  if (folder) {
    const tagPills = folder.tags.length
      ? folder.tags
          .map(
            (t) => `
          <span class="tag-removable ${t.inherited ? "inherited" : ""}">
            <span>${escapeHtml(t.full)}</span>
            ${t.inherited ? `<span style="font-size:10px;">继承</span>` : `<button type="button" data-rm-folder-tag="${t.id}">&times;</button>`}
          </span>
        `
          )
          .join("")
      : `<span class="muted" style="font-size:12px;">暂无文件夹标签</span>`;

    insp.innerHTML = `
      <h3 class="insp-title">📁 ${escapeHtml(folder.name)}</h3>
      <div class="insp-actions">
        <button type="button" class="btn-ghost" id="btn-folder-reveal">在资源管理器中打开</button>
      </div>
      <div>
        <div class="insp-section-title">剧集模式</div>
        <label class="toggle-inline">
          <input type="checkbox" id="chk-folder-series" ${folder.is_series ? "checked" : ""} />
          <span>将此目录标记为剧集（全局视图折叠为合集）</span>
        </label>
      </div>
      <div>
        <div class="insp-section-title">文件夹统一标签（子文件自动继承）</div>
        <div class="tag-edit-list">${tagPills}</div>
        <div class="tag-input-row">
          <input
            type="text"
            id="input-folder-tag"
            class="text-input"
            list="tag-suggestions"
            placeholder="例如 题材:科幻 演员:A"
          />
          <button type="button" class="btn-ghost" id="btn-add-folder-tag">添加</button>
        </div>
        <div class="insp-hint">给剧集文件夹打标签后，里面第 1~10 集会自动继承，无需重复打标。</div>
      </div>
    `;

    $("btn-folder-reveal").addEventListener("click", () =>
      api(`/api/folders/${folder.id}/reveal`, { method: "POST" })
    );
    $("chk-folder-series").addEventListener("change", async (e) => {
      await api(`/api/folders/${folder.id}/series`, {
        method: "POST",
        body: JSON.stringify({ is_series: e.target.checked }),
      });
      await refreshAll();
    });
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

  insp.innerHTML = `<div class="inspector-empty">选中任意文件或进入文件夹以查看属性与编辑标签</div>`;
}

function splitTagInput(raw) {
  return raw
    .split(/[\s,，;；]+/)
    .map((s) => s.trim())
    .filter(Boolean);
}

// --- 交互动作 ---

function enterFolder(folderId) {
  state.mode = "folder";
  state.folderId = folderId;
  state.selectedFileId = null;
  state.selectedFile = null;
  // 展开该文件夹的祖先链
  let cur = state.folders.find((f) => f.id === folderId);
  while (cur && cur.parent_id != null) {
    state.expandedFolders.add(cur.parent_id);
    cur = state.folders.find((f) => f.id === cur.parent_id);
  }
  renderFolderTree();
  refreshContent();
}

function selectFile(fileId) {
  state.selectedFileId = fileId;
  state.selectedFile = state.browseData?.files.find((f) => f.id === fileId) || null;
  document.querySelectorAll("[data-file-id]").forEach((el) => {
    el.classList.toggle("selected", Number(el.dataset.fileId) === fileId);
  });
  renderInspector();
}

function toggleTagInclude(full) {
  state.tagsExclude = state.tagsExclude.filter((t) => t !== full);
  if (state.tagsAll.includes(full)) {
    state.tagsAll = state.tagsAll.filter((t) => t !== full);
  } else {
    state.tagsAll.push(full);
  }
  renderTagFacets();
  refreshContent();
}

function toggleTagExclude(full) {
  state.tagsAll = state.tagsAll.filter((t) => t !== full);
  if (state.tagsExclude.includes(full)) {
    state.tagsExclude = state.tagsExclude.filter((t) => t !== full);
  } else {
    state.tagsExclude.push(full);
  }
  renderTagFacets();
  refreshContent();
}

function clearAllFilters() {
  state.query = "";
  $("search-input").value = "";
  state.tagsAll = [];
  state.tagsExclude = [];
  if (state.mode === "untagged") state.mode = state.folderId ? "folder" : "all";
  renderTagFacets();
  refreshContent();
}

// --- 扫描弹窗 ---

function openScanModal() {
  $("scan-modal-msg").textContent = "";
  $("modal-scan").classList.remove("hidden");
  $("input-scan-path").focus();
}

function closeScanModal() {
  $("modal-scan").classList.add("hidden");
}

async function runScanFromModal() {
  const path = $("input-scan-path").value.trim();
  if (!path) {
    $("scan-modal-msg").textContent = "请先输入目录路径";
    return;
  }
  const btn = $("btn-confirm-scan");
  btn.disabled = true;
  btn.textContent = "扫描中…";
  $("scan-modal-msg").textContent = "";
  try {
    const reports = await api("/api/roots/scan", {
      method: "POST",
      body: JSON.stringify({
        path,
        compute_md5: $("chk-scan-md5").checked,
        generate_thumbs: $("chk-scan-thumbs").checked,
      }),
    });
    closeScanModal();
    $("input-scan-path").value = "";
    await refreshAll();
    const r = reports[0];
    if (r) {
      setStatus(`扫描完成：新增 ${r.added}，移动认回 ${r.relocated}，未变动 ${r.unchanged}`);
    }
  } catch (err) {
    $("scan-modal-msg").textContent = err.message;
  } finally {
    btn.disabled = false;
    btn.textContent = "开始扫描";
  }
}

// --- 播放弹窗 ---

function openPlayerModal(fileId) {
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

function closePlayerModal() {
  $("modal-player").classList.add("hidden");
  $("player-stage").innerHTML = "";
  state.playingFileId = null;
}

// --- 事件绑定与初始化 ---

function initEvents() {
  $("btn-home").addEventListener("click", () => {
    state.folderId = null;
    state.mode = "all";
    clearAllFilters();
    renderFolderTree();
  });

  document.querySelectorAll("#quick-views .nav-item").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.mode = btn.dataset.mode;
      state.folderId = null;
      state.selectedFileId = null;
      state.selectedFile = null;
      renderFolderTree();
      refreshContent();
    });
  });

  let searchTimer = null;
  $("search-input").addEventListener("input", (e) => {
    state.query = e.target.value;
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => {
      refreshContent();
    }, 180);
  });

  $("sort-select").addEventListener("change", (e) => {
    state.sortBy = e.target.value;
    refreshContent();
  });

  $("chk-collapse-series").addEventListener("change", (e) => {
    state.collapseSeries = e.target.checked;
    refreshContent();
  });

  $("btn-view-list").addEventListener("click", () => {
    state.view = "list";
    $("btn-view-list").classList.add("active");
    $("btn-view-grid").classList.remove("active");
    renderContentArea();
  });

  $("btn-view-grid").addEventListener("click", () => {
    state.view = "grid";
    $("btn-view-grid").classList.add("active");
    $("btn-view-list").classList.remove("active");
    renderContentArea();
  });

  $("btn-add-root").addEventListener("click", openScanModal);
  $("btn-close-scan").addEventListener("click", closeScanModal);
  $("btn-cancel-scan").addEventListener("click", closeScanModal);
  $("btn-confirm-scan").addEventListener("click", runScanFromModal);
  $("input-scan-path").addEventListener("keydown", (e) => {
    if (e.key === "Enter") runScanFromModal();
  });

  $("btn-rescan").addEventListener("click", async () => {
    if (!state.folders.length) {
      openScanModal();
      return;
    }
    setStatus("正在增量重扫全部目录…");
    try {
      const reports = await api("/api/roots/scan", {
        method: "POST",
        body: JSON.stringify({ compute_md5: true, generate_thumbs: true }),
      });
      await refreshAll();
      const added = reports.reduce((s, r) => s + r.added, 0);
      const relocated = reports.reduce((s, r) => s + r.relocated, 0);
      setStatus(`重扫完成：新增 ${added}，移动认回 ${relocated}`);
    } catch (err) {
      setStatus("重扫失败: " + err.message);
    }
  });

  $("btn-close-player").addEventListener("click", closePlayerModal);
  $("modal-player").addEventListener("click", (e) => {
    if (e.target === $("modal-player")) closePlayerModal();
  });
  $("btn-player-system").addEventListener("click", () => {
    if (state.playingFileId != null) {
      api(`/api/files/${state.playingFileId}/open`, { method: "POST" });
    }
  });

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      closePlayerModal();
      closeScanModal();
    }
  });
}

initEvents();
refreshAll().catch((err) => setStatus("初始化失败: " + err.message));
