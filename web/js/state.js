export const state = {
  mode: "all", // all | untagged | folder
  rootId: null,
  folderId: null,
  query: "",
  tagsAll: [],
  tagsExclude: [],
  minDurationSec: null,
  maxDurationSec: null,
  durationBounds: null, // { min, max } in integer seconds for current list
  collapseSeries: true,
  sortBy: "name",
  sortDir: "asc",
  view: "list", // list | grid
  hideFilteredTags: false,
  lanShare: false,
  networkInfo: null,
  lanSwitching: false,
  lanRemoteClosed: false,

  roots: [],
  folders: [],
  expandedFolders: new Set(),
  dimCollapsePrefs: {}, // `${rootId}:${dim}` -> boolean (true = collapsed)
  expandedMoreDims: new Set(), // `${rootId}:${dim}` -> show all items beyond initial cap
  tags: [],
  facetTags: null,
  dimToneMap: new Map(),
  rootRules: [],
  lastCheckReport: null,
  healthCheckTimer: null,
  healthCheckReqId: 0,
  statusClickHandler: null,
  stats: null,
  browseData: null,

  selectedFileId: null,
  selectedFile: null,
  selectedFolderId: null,
  highlightFolderTagId: null,
  playingFileId: null,
  editingRootId: null,
  settingsSelectedDim: null,
  settingsExpandedDims: new Set(),
  settingsDimTagFilter: "",
  settingsEditingTagId: null,

  dirBrowserOpen: false,
  dirBrowserCurrent: "",
  dirBrowserParent: null,
  dirBrowserReqId: 0,

  scanPollTimer: null,
  scanRefreshTick: 0,
  lastScanRunning: false,
  browseReqId: 0,
  dimOrderSeq: 0,

  navSeq: 0,
  navKey: "nav_0",
  scrollMemory: new Map(),
  selectionMemory: new Map(),
  pendingScrollTop: null,
  pendingSelection: null,
  renderObserver: null,
  renderGen: 0,

  mobileDrawerOpen: false,
  mobileSearchOpen: false,
  mobileTagFilterMode: "include", // include | exclude
};

export const $ = (id) => document.getElementById(id);
