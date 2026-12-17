export const LANGUAGES = [
  { code: "en", label: "English" },
  { code: "zh-CN", label: "简体中文" },
  { code: "zh-TW", label: "繁體中文" },
];

const DICT = {
  en: {
    pageTitle: "mtag — Media Explorer",
    homeTitle: "Back to all files",
    searchPlaceholder: "Search name, path, or tag…",
    collapseSeriesOnTooltip: "Collapse series: ON — Group series folders into single items",
    collapseSeriesOffTooltip: "Collapse series: OFF — Show all files flat",
    viewSwitchLabel: "View mode",
    viewList: "List",
    viewGrid: "Grid",
    rescan: "Rescan",
    rescanTitle: "Incrementally rescan current directory",
    addDir: "+ Add Folder",
    settings: "Settings",
    settingsTitle: "Settings",

    sideDirectory: "DIRECTORY",
    sideViews: "VIEWS",
    allFiles: "All Files",
    untagged: "Untagged",
    sideFolders: "FOLDERS",
    noFoldersYet: "No folders added yet",
    sideTags: "TAGS",
    tagFilterHint: "Click include · Right-click exclude",
    tagFilterHintTitle: "Left-click to include tag, right-click to exclude tag",
    noTagsYet: "No tags yet. Select a file or folder to add tags.",

    filterUntaggedOnly: "Untagged only",
    filterInclude: "Include {tag}",
    filterExclude: "Exclude {tag}",
    filterSearch: "Search: {q}",
    clearFilters: "Clear filters",

    emptyNoDirsTitle: "No directories added yet",
    emptyNoDirsDesc: "Add a local folder to start indexing. Source files remain read-only.",
    emptyNoMatchTitle: "No matching items",
    emptyNoMatchDesc: "Try adjusting your filters or switching to another folder.",

    colName: "Name",
    colSpec: "Spec",
    colDuration: "Duration",
    colSize: "Size",
    colTags: "Tags",
    folderKind: "Folder ({count})",
    seriesBadge: "Series",
    seriesBadgeCount: "Series · {count} items",
    seriesCollection: "Collection",
    gridFoldersSection: "Folders & Series",
    gridFilesSection: "Files",
    gridFolderSubtitle: "Folder",
    gridSeriesFolderSubtitle: "Series folder",
    gridSeriesSubtitle: "Series",
    itemsUnit: "{count} items",

    inspectorEmpty: "Select a file or open a folder to view properties and edit tags",
    previewPlay: "Preview",
    previewPlayTitle: "Click to preview",
    openSystem: "Open Externally",
    openFileFolder: "Open Folder",
    enterFolderBtn: "Open",
    revealFolder: "Open in Explorer",
    fileProps: "PROPERTIES",
    propId: "ID",
    propResolution: "Resolution",
    propDuration: "Duration",
    propSize: "Size",
    propCodec: "Codec",
    propMd5: "MD5",
    propMd5Uncomputed: "Not computed",
    propPath: "Path",
    fileTagsTitle: "TAGS",
    noFileTags: "No tags",
    inheritedBadge: "inherited",
    inheritedTitle: "Inherited from parent folder",
    tagSourceTitle: "Source: {source}",
    removeTagTitle: "Remove tag",
    fileTagPlaceholder: "dimension:tag, e.g. genre:scifi actor:A",
    addBtn: "Add",
    fileTagHint: "Separate multiple tags with spaces or commas, press Enter to submit.",

    seriesModeTitle: "SERIES MODE",
    seriesModeCheckbox: "Mark folder as a series (collapses in global views)",
    markChildrenSeries: "Mark all subfolders as series",
    unmarkChildrenSeries: "Unmark subfolders",
    folderTagsTitle: "FOLDER TAGS (INHERITED BY CHILDREN)",
    noFolderTags: "No folder tags",
    folderTagPlaceholder: "e.g. genre:scifi actor:A",
    folderTagHint: "Tags added to a folder are automatically inherited by all files inside.",

    statusReady: "Ready",
    statusLoading: "Loading…",
    statusCount: "{total} items ({files} files)",
    statusReadOnly: "Read-only on source files · Checksums preserved",
    statusRescanning: "Incrementally rescanning current directory…",
    statusRescanDone: "Rescan complete: {added} added, {relocated} relocated",
    statusScanDone: "Scan complete: {added} added, {relocated} relocated, {unchanged} unchanged",
    statusScanCancelled: "Scan cancelled ({processed}/{total} processed, {added} added)",
    statusScanProgress: "Scanning {processed} / {total} · {file}",
    statusScanDiscovering: "Discovering files…",
    statusScanCancelling: "Cancelling scan…",
    cancelScan: "Cancel Scan",
    statusRescanFailed: "Rescan failed: {err}",
    statusInitFailed: "Initialization failed: {err}",
    requestFailed: "Request failed ({status})",

    scanModalTitle: "Add Folder (Read-Only Scan)",
    scanModalDesc: "Choose or enter a local directory path. mtag only reads your files and never writes extra files into your folders.",
    scanPathPlaceholder: "e.g. E:\\Videos or /Users/name/Movies",
    browseFolder: "Browse…",
    hideBrowser: "Hide",
    dirThisPc: "This PC",
    dirUp: "Up",
    dirEmpty: "No subfolders",
    scanOptMd5: "Compute MD5 fingerprint (slower on large libraries; preserves tags on move)",
    scanPathRequired: "Please enter a directory path",
    cancel: "Cancel",
    startScan: "Start Scan",
    scanning: "Scanning…",

    playerOpenSystem: "Open in System Player",

    settingsModalTitle: "Settings",
    settingsLanguage: "Interface Language",
    settingsLanguageDesc: "Applies immediately and is saved to your local mtag database.",
    settingsDblClick: "Double-Click File Action",
    settingsDblClickDesc: "Choose what happens when you double-click a file in the list or grid.",
    settingsDblClickWeb: "Preview in browser",
    settingsDblClickSystem: "Open in system player",
    settingsRoots: "Mounted Directories",
    settingsRootCurrent: "Current",
    settingsNoRoots: "No directories mounted yet.",
    settingsRemoveRoot: "Remove",
    settingsRemoveConfirm: "Remove “{name}” from mtag index? Your actual files on disk will NOT be deleted.",
    close: "Close",
  },

  "zh-CN": {
    pageTitle: "mtag — 媒体资源管理器",
    homeTitle: "回到全部文件",
    searchPlaceholder: "搜索文件名、路径或标签…",
    collapseSeriesOnTooltip: "折叠剧集（已开启）：将剧集文件夹合并为单条合集",
    collapseSeriesOffTooltip: "折叠剧集（已关闭）：展开平铺所有文件",
    viewSwitchLabel: "视图切换",
    viewList: "列表",
    viewGrid: "网格",
    rescan: "刷新扫描",
    rescanTitle: "增量重扫当前目录",
    addDir: "+ 添加目录",
    settings: "设置",
    settingsTitle: "设置",

    sideDirectory: "当前目录",
    sideViews: "视图",
    allFiles: "全部文件",
    untagged: "未打标签",
    sideFolders: "文件夹",
    noFoldersYet: "尚未添加目录",
    sideTags: "属性标签",
    tagFilterHint: "点击筛选 · 右键排除",
    tagFilterHintTitle: "左键点击包含该标签，右键点击排除该标签",
    noTagsYet: "暂无标签，选中文件或文件夹即可添加",

    filterUntaggedOnly: "仅未打标签",
    filterInclude: "包含 {tag}",
    filterExclude: "排除 {tag}",
    filterSearch: "搜索: {q}",
    clearFilters: "清空筛选",

    emptyNoDirsTitle: "尚未添加任何目录",
    emptyNoDirsDesc: "添加一个本地目录开始索引，原文件保持只读不变。",
    emptyNoMatchTitle: "没有匹配的项目",
    emptyNoMatchDesc: "可以调整筛选条件，或切换到其他文件夹查看。",

    colName: "名称",
    colSpec: "规格",
    colDuration: "时长",
    colSize: "大小",
    colTags: "标签",
    folderKind: "文件夹 ({count})",
    seriesBadge: "剧集",
    seriesBadgeCount: "剧集 · {count} 集",
    seriesCollection: "合集",
    gridFoldersSection: "文件夹与剧集",
    gridFilesSection: "文件",
    gridFolderSubtitle: "文件夹",
    gridSeriesFolderSubtitle: "剧集文件夹",
    gridSeriesSubtitle: "剧集合集",
    itemsUnit: "{count} 项",

    inspectorEmpty: "选中任意文件或进入文件夹以查看属性与编辑标签",
    previewPlay: "预览播放",
    previewPlayTitle: "点击预览播放",
    openSystem: "本机打开",
    openFileFolder: "打开所在目录",
    enterFolderBtn: "打开目录",
    revealFolder: "在资源管理器中打开",
    fileProps: "文件属性",
    propId: "ID",
    propResolution: "分辨率",
    propDuration: "时长",
    propSize: "大小",
    propCodec: "编码",
    propMd5: "MD5",
    propMd5Uncomputed: "未计算",
    propPath: "路径",
    fileTagsTitle: "多维标签",
    noFileTags: "暂无标签",
    inheritedBadge: "继承",
    inheritedTitle: "继承自上级文件夹",
    tagSourceTitle: "来源: {source}",
    removeTagTitle: "移除标签",
    fileTagPlaceholder: "维度:标签，如 题材:古装 演员:A",
    addBtn: "添加",
    fileTagHint: "支持空格或逗号分隔一次添加多个，回车提交。",

    seriesModeTitle: "剧集模式",
    seriesModeCheckbox: "将此目录标记为剧集（全局视图折叠为合集）",
    markChildrenSeries: "子文件夹全部设为剧集",
    unmarkChildrenSeries: "取消子文件夹剧集",
    folderTagsTitle: "文件夹统一标签（子文件自动继承）",
    noFolderTags: "暂无文件夹标签",
    folderTagPlaceholder: "例如 题材:科幻 演员:A",
    folderTagHint: "给文件夹打标签后，里面的子文件会自动继承，无需重复打标。",

    statusReady: "就绪",
    statusLoading: "正在加载…",
    statusCount: "共 {total} 项（文件 {files}）",
    statusReadOnly: "原文件只读保护 · MD5 不变",
    statusRescanning: "正在增量重扫当前目录…",
    statusRescanDone: "重扫完成：新增 {added}，移动认回 {relocated}",
    statusScanDone: "扫描完成：新增 {added}，移动认回 {relocated}，未变动 {unchanged}",
    statusScanCancelled: "已取消扫描（已处理 {processed}/{total}，新增 {added}）",
    statusScanProgress: "正在扫描 {processed} / {total} · {file}",
    statusScanDiscovering: "正在遍历目录文件…",
    statusScanCancelling: "正在取消扫描…",
    cancelScan: "取消扫描",
    statusRescanFailed: "重扫失败: {err}",
    statusInitFailed: "初始化失败: {err}",
    requestFailed: "请求失败 ({status})",

    scanModalTitle: "添加目录（只读扫描）",
    scanModalDesc: "选择或输入本地文件夹完整路径。mtag 仅做只读索引，不会修改原文件或在该目录生成任何额外文件。",
    scanPathPlaceholder: "例如：E:\\Videos 或 /Users/name/Movies",
    browseFolder: "浏览…",
    hideBrowser: "收起",
    dirThisPc: "此电脑",
    dirUp: "上级",
    dirEmpty: "此目录无子文件夹",
    scanOptMd5: "计算完整 MD5 指纹（大视频库较慢；用于移动文件后自动保留标签）",
    scanPathRequired: "请先输入目录路径",
    cancel: "取消",
    startScan: "开始扫描",
    scanning: "扫描中…",

    playerOpenSystem: "本机播放器打开",

    settingsModalTitle: "设置",
    settingsLanguage: "界面语言",
    settingsLanguageDesc: "切换后立即生效，并保存在本地 mtag 数据库中。",
    settingsDblClick: "双击文件打开方式",
    settingsDblClickDesc: "设置双击列表或网格中的文件时默认执行的操作。",
    settingsDblClickWeb: "在网页内预览播放",
    settingsDblClickSystem: "使用本机程序打开",
    settingsRoots: "已挂载目录",
    settingsRootCurrent: "当前",
    settingsNoRoots: "尚未挂载任何目录。",
    settingsRemoveRoot: "移除索引",
    settingsRemoveConfirm: "确定从 mtag 索引中移除「{name}」吗？硬盘上的原始文件不会被删除。",
    close: "关闭",
  },

  "zh-TW": {
    pageTitle: "mtag — 媒體檔案總管",
    homeTitle: "回到全部檔案",
    searchPlaceholder: "搜尋檔名、路徑或標籤…",
    collapseSeriesOnTooltip: "摺疊劇集（已開啟）：將劇集資料夾合併為單筆合輯",
    collapseSeriesOffTooltip: "摺疊劇集（已關閉）：展開平鋪所有檔案",
    viewSwitchLabel: "檢視模式",
    viewList: "清單",
    viewGrid: "格狀",
    rescan: "重新掃描",
    rescanTitle: "增量重新掃描目前資料夾",
    addDir: "+ 新增資料夾",
    settings: "設定",
    settingsTitle: "設定",

    sideDirectory: "目前資料夾",
    sideViews: "檢視",
    allFiles: "全部檔案",
    untagged: "未貼標籤",
    sideFolders: "資料夾",
    noFoldersYet: "尚未新增資料夾",
    sideTags: "屬性標籤",
    tagFilterHint: "左鍵篩選 · 右鍵排除",
    tagFilterHintTitle: "左鍵點擊包含此標籤，右鍵點擊排除此標籤",
    noTagsYet: "尚無標籤，選取檔案或資料夾即可新增",

    filterUntaggedOnly: "僅未貼標籤",
    filterInclude: "包含 {tag}",
    filterExclude: "排除 {tag}",
    filterSearch: "搜尋: {q}",
    clearFilters: "清除篩選",

    emptyNoDirsTitle: "尚未新增任何資料夾",
    emptyNoDirsDesc: "新增一個本機資料夾開始建立索引，原始檔案保持唯讀不變。",
    emptyNoMatchTitle: "沒有符合的項目",
    emptyNoMatchDesc: "請調整篩選條件，或切換至其他資料夾檢視。",

    colName: "名稱",
    colSpec: "規格",
    colDuration: "時長",
    colSize: "大小",
    colTags: "標籤",
    folderKind: "資料夾 ({count})",
    seriesBadge: "劇集",
    seriesBadgeCount: "劇集 · {count} 集",
    seriesCollection: "合輯",
    gridFoldersSection: "資料夾與劇集",
    gridFilesSection: "檔案",
    gridFolderSubtitle: "資料夾",
    gridSeriesFolderSubtitle: "劇集資料夾",
    gridSeriesSubtitle: "劇集合輯",
    itemsUnit: "{count} 項",

    inspectorEmpty: "選取任意檔案或進入資料夾以檢視屬性與編輯標籤",
    previewPlay: "預覽播放",
    previewPlayTitle: "點擊預覽播放",
    openSystem: "本機開啟",
    openFileFolder: "開啟所在資料夾",
    enterFolderBtn: "開啟資料夾",
    revealFolder: "在檔案總管開啟",
    fileProps: "檔案屬性",
    propId: "ID",
    propResolution: "解析度",
    propDuration: "時長",
    propSize: "大小",
    propCodec: "編碼",
    propMd5: "MD5",
    propMd5Uncomputed: "未計算",
    propPath: "路徑",
    fileTagsTitle: "多維標籤",
    noFileTags: "尚無標籤",
    inheritedBadge: "繼承",
    inheritedTitle: "繼承自上層資料夾",
    tagSourceTitle: "來源: {source}",
    removeTagTitle: "移除標籤",
    fileTagPlaceholder: "維度:標籤，如 題材:古裝 演員:A",
    addBtn: "新增",
    fileTagHint: "支援以空白或逗號分隔一次新增多個，按 Enter 送出。",

    seriesModeTitle: "劇集模式",
    seriesModeCheckbox: "將此資料夾標記為劇集（全域檢視時摺疊為合輯）",
    markChildrenSeries: "子資料夾全部設為劇集",
    unmarkChildrenSeries: "取消子資料夾劇集",
    folderTagsTitle: "資料夾統一標籤（子檔案自動繼承）",
    noFolderTags: "尚無資料夾標籤",
    folderTagPlaceholder: "例如 題材:科幻 演員:A",
    folderTagHint: "為資料夾加上標籤後，裡面的子檔案會自動繼承，無須重複標記。",

    statusReady: "就緒",
    statusLoading: "載入中…",
    statusCount: "共 {total} 項（檔案 {files}）",
    statusReadOnly: "原始檔案唯讀保護 · MD5 不變",
    statusRescanning: "正在增量重新掃描目前資料夾…",
    statusRescanDone: "重新掃描完成：新增 {added}，移動認回 {relocated}",
    statusScanDone: "掃描完成：新增 {added}，移動認回 {relocated}，未變動 {unchanged}",
    statusScanCancelled: "已取消掃描（已處理 {processed}/{total}，新增 {added}）",
    statusScanProgress: "正在掃描 {processed} / {total} · {file}",
    statusScanDiscovering: "正在遍歷資料夾檔案…",
    statusScanCancelling: "正在取消掃描…",
    cancelScan: "取消掃描",
    statusRescanFailed: "重新掃描失敗: {err}",
    statusInitFailed: "初始化失敗: {err}",
    requestFailed: "請求失敗 ({status})",

    scanModalTitle: "新增資料夾（唯讀掃描）",
    scanModalDesc: "選擇或輸入本機資料夾完整路徑。mtag 僅做唯讀索引，不會修改原始檔案或在該資料夾產生任何額外檔案。",
    scanPathPlaceholder: "例如：E:\\Videos 或 /Users/name/Movies",
    browseFolder: "瀏覽…",
    hideBrowser: "收合",
    dirThisPc: "本機",
    dirUp: "上層",
    dirEmpty: "此資料夾無子資料夾",
    scanOptMd5: "計算完整 MD5 指紋（大型影片庫較慢；用於移動檔案後自動保留標籤）",
    scanPathRequired: "請先輸入資料夾路徑",
    cancel: "取消",
    startScan: "開始掃描",
    scanning: "掃描中…",

    playerOpenSystem: "以本機播放器開啟",

    settingsModalTitle: "設定",
    settingsLanguage: "介面語言",
    settingsLanguageDesc: "切換後立即套用，並儲存於本機 mtag 資料庫中。",
    settingsDblClick: "雙擊檔案開啟方式",
    settingsDblClickDesc: "設定雙擊清單或格狀檢視中的檔案時預設執行的操作。",
    settingsDblClickWeb: "在網頁內預覽播放",
    settingsDblClickSystem: "使用本機程式開啟",
    settingsRoots: "已掛載資料夾",
    settingsRootCurrent: "目前",
    settingsNoRoots: "尚未掛載任何資料夾。",
    settingsRemoveRoot: "移除索引",
    settingsRemoveConfirm: "確定要從 mtag 索引中移除「{name}」嗎？硬碟上的原始檔案不會被刪除。",
    close: "關閉",
  },
};

let currentLang = "en";

try {
  const cached = localStorage.getItem("mtag_lang");
  if (cached && DICT[cached]) {
    currentLang = cached;
  }
} catch {}

export function getLang() {
  return currentLang;
}

export function setLang(code) {
  if (!DICT[code]) return;
  currentLang = code;
  try {
    localStorage.setItem("mtag_lang", code);
  } catch {}
  document.documentElement.lang = code;
  document.title = t("pageTitle");
  applyStaticI18n();
}

export function t(key, vars = null) {
  const table = DICT[currentLang] || DICT.en;
  let str = table[key] ?? DICT.en[key] ?? key;
  if (vars) {
    for (const [k, v] of Object.entries(vars)) {
      str = str.replaceAll(`{${k}}`, String(v));
    }
  }
  return str;
}

export function applyStaticI18n() {
  document.title = t("pageTitle");
  document.querySelectorAll("[data-i18n]").forEach((el) => {
    el.textContent = t(el.dataset.i18n);
  });
  document.querySelectorAll("[data-i18n-placeholder]").forEach((el) => {
    el.placeholder = t(el.dataset.i18nPlaceholder);
  });
  document.querySelectorAll("[data-i18n-title]").forEach((el) => {
    el.title = t(el.dataset.i18nTitle);
  });
  document.querySelectorAll("[data-i18n-tooltip]").forEach((el) => {
    el.dataset.tooltip = t(el.dataset.i18nTooltip);
    el.setAttribute("aria-label", t(el.dataset.i18nTooltip));
  });
}
