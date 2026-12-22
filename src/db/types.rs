use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RootEntry {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub created_at: i64,
    pub file_count: i64,
    pub auto_aspect: bool,
    #[serde(default)]
    pub dim_order: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagRule {
    pub root_id: i64,
    pub dimension: String,
    pub required: bool,
    pub single: bool,
    #[serde(default)]
    pub allowed_values: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckIssue {
    pub severity: String, // "error" | "warning"
    pub code: String,
    pub root_id: i64,
    pub root_name: String,
    pub file_id: Option<i64>,
    pub folder_id: Option<i64>,
    pub rel_path: String,
    pub dimension: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckReport {
    pub checked_files: usize,
    pub error_count: usize,
    pub warning_count: usize,
    pub issues: Vec<CheckIssue>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct FixOptions {
    #[serde(default = "default_true")]
    pub prune_missing: bool,
    #[serde(default = "default_true")]
    pub remove_redundant: bool,
    #[serde(default)]
    pub verify_disk: bool,
}

fn default_true() -> bool {
    true
}

impl Default for FixOptions {
    fn default() -> Self {
        Self {
            prune_missing: true,
            remove_redundant: true,
            verify_disk: false,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct FixReport {
    pub pruned_missing_files: usize,
    pub removed_redundant_tags: usize,
    pub pruned_folders: usize,
    pub pruned_orphan_tags: usize,
    pub remaining: CheckReport,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderEntry {
    pub id: i64,
    pub root_id: i64,
    pub parent_id: Option<i64>,
    pub rel_path: String,
    pub name: String,
    pub is_series: bool,
    pub file_count: i64,
    pub total_size: i64,
    pub total_duration_sec: f64,
    pub cover_file_id: Option<i64>,
    pub tags: Vec<TagBadge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagBadge {
    pub id: i64,
    pub dimension: String,
    pub name: String,
    pub full: String,
    pub source: String,
    pub inherited: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited_from_folder_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited_from_folder_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagSummary {
    pub id: i64,
    pub dimension: String,
    pub name: String,
    pub full: String,
    pub file_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub id: i64,
    pub root_id: i64,
    pub folder_id: i64,
    pub folder_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series_folder_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series_name: Option<String>,
    pub rel_path: String,
    pub abs_path: String,
    pub filename: String,
    pub ext: String,
    pub media_type: String,
    pub size: i64,
    pub mtime: i64,
    pub md5: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_sec: Option<f64>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub episode_num: Option<f64>,
    pub has_thumb: bool,
    pub tags: Vec<TagBadge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeriesCard {
    pub folder_id: i64,
    pub root_id: i64,
    pub name: String,
    pub rel_path: String,
    pub episode_count: usize,
    pub total_size: i64,
    pub total_duration_sec: f64,
    pub cover_file_id: Option<i64>,
    pub tags: Vec<TagBadge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowseResult {
    pub current_folder: Option<FolderEntry>,
    pub breadcrumbs: Vec<FolderEntry>,
    pub subfolders: Vec<FolderEntry>,
    pub series_cards: Vec<SeriesCard>,
    pub files: Vec<FileEntry>,
    pub total_files: usize,
    pub facets: Vec<TagSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_min_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_max_sec: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FileFilter {
    pub root_id: Option<i64>,
    pub folder_id: Option<i64>,
    pub recursive: bool,
    pub query: Option<String>,
    pub tags_all: Vec<String>,
    pub tags_exclude: Vec<String>,
    #[serde(default)]
    pub has_dims: Vec<String>,
    #[serde(default)]
    pub missing_dims: Vec<String>,
    pub untagged_only: bool,
    #[serde(default)]
    pub min_duration_sec: Option<f64>,
    #[serde(default)]
    pub max_duration_sec: Option<f64>,
    pub collapse_series: bool,
    pub sort_by: Option<String>,
    pub sort_dir: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatsSummary {
    pub root_count: i64,
    pub folder_count: i64,
    pub file_count: i64,
    pub untagged_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_double_click_action")]
    pub double_click_action: String,
    #[serde(default)]
    pub hide_filtered_tags: bool,
    #[serde(default)]
    pub lan_share: bool,
}

fn default_language() -> String {
    "en".to_string()
}

fn default_double_click_action() -> String {
    "web".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: default_language(),
            double_click_action: default_double_click_action(),
            hide_filtered_tags: false,
            lan_share: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct BatchOp {
    #[serde(default)]
    pub file_tags: Vec<BatchFileTagOp>,
    #[serde(default)]
    pub folder_tags: Vec<BatchFolderTagOp>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BatchFileTagOp {
    pub file_id: i64,
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
    #[serde(default = "default_source_manual")]
    pub source: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BatchFolderTagOp {
    pub folder_id: i64,
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
    pub is_series: Option<bool>,
    #[serde(default = "default_source_manual")]
    pub source: String,
}

fn default_source_manual() -> String {
    "manual".to_string()
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BatchResult {
    pub files_updated: usize,
    pub folders_updated: usize,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InheritedTagActionRequest {
    pub target_type: String, // "file" | "folder"
    pub target_id: i64,
    pub source_folder_id: i64,
    pub tag_id: i64,
    pub scope: String, // "folder" | "item"
    #[serde(default)]
    pub new_value: Option<String>,
    #[serde(default = "default_source_manual")]
    pub source: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct InheritedTagActionResult {
    pub folders_updated: usize,
    pub files_updated: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RootTagMutationResult {
    pub root_id: i64,
    pub dimension: String,
    pub old_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_name: Option<String>,
    pub old_full: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_full: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_tag_id: Option<i64>,
    pub files_updated: usize,
    pub folders_updated: usize,
    pub merged: bool,
    pub rule_updated: bool,
}

#[derive(Debug, Clone)]
pub struct UpsertFileInput {
    pub root_id: i64,
    pub folder_id: i64,
    pub rel_path: String,
    pub filename: String,
    pub ext: String,
    pub media_type: String,
    pub size: i64,
    pub mtime: i64,
    pub md5: Option<String>,
    pub quick_hash: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_sec: Option<f64>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub episode_num: Option<f64>,
}
