use clap::{Parser, Subcommand};
use std::path::PathBuf;

const MAIN_AFTER_LONG_HELP: &str = "\
CONCEPTS & RULES:
  - Read-only guarantee: mtag NEVER modifies source media files or writes sidecars into media folders.
  - Per-root libraries: Each mounted root directory acts as an independent library with its own isolated tags, optional auto-aspect facet, and validation rules. Pass `--root <ID|NAME|PATH>` to scope CLI queries.
  - Built-in auto-aspect: Enable per root via `mtag root-config <ROOT> --auto-aspect true` to derive virtual `@aspect:landscape|portrait|square` tags directly from probed width/height (does not affect `--untagged`).
  - Tag rules & lint: Configure required/single/allowed constraints per root via `mtag rules ...` and run `mtag check` (like `cargo check`) to detect missing required tags, duplicates, invalid values, or library health issues.
  - Tag format: `dimension:name` (e.g. `genre:scifi`, `actor:Alice`). If no colon is given, dimension defaults to `tag`.
  - Tag inheritance: Tags attached to a folder are automatically inherited by all files inside (and nested subfolders).
  - Provenance protection: Tags with `--source manual` are never overwritten by `--source ai`.
  - Machine output: Pass global `--json` before any subcommand for structured JSON output.

TYPICAL AI / AUTOMATION WORKFLOW:
  1. Scan directory:     mtag scan /path/to/videos
  2. List roots:         mtag --json roots
  3. Inspect folders:    mtag --json folders --root 1
  4. Find untagged:      mtag --json list --root 1 --untagged --limit 50
  5. Bulk apply tags:    mtag batch --file updates.json
  6. Verify compliance:  mtag --json check --root 1
  Run `mtag <subcommand> --help` for exact JSON schemas and examples.";

const LIST_AFTER_LONG_HELP: &str = "\
JSON OUTPUT SCHEMA (`mtag --json list ...`):
  Returns a JSON object (NOT a bare array):
  {
    \"total_files\": 42,
    \"facets\": [ { \"id\": 3, \"dimension\": \"genre\", \"name\": \"scifi\", \"full\": \"genre:scifi\", \"file_count\": 42 } ],
    \"series_cards\": [ { \"folder_id\": 5, \"name\": \"...\", \"rel_path\": \"...\", \"episode_count\": 10, \"tags\": [...] } ],
    \"files\": [ { \"id\": 12, \"folder_id\": 5, \"folder_name\": \"...\", \"rel_path\": \"...\", \"filename\": \"...\", \"size\": 12345, \"width\": 1920, \"height\": 1080, \"duration_sec\": 120.5, \"tags\": [{ \"full\": \"genre:scifi\", \"source\": \"manual\", \"inherited\": true }] } ]
  }

EXAMPLES:
  mtag --json list --untagged --limit 20
  mtag list --tag genre:scifi --tag actor:Alice --no-tag status:archived
  mtag list --root 1 --dim actor --no-dim genre --collapse-series
  mtag list --collapse-series --min-duration 30m --max-duration 2h
  mtag --json list --collapse-series --sort name";

const FOLDERS_AFTER_LONG_HELP: &str = "\
JSON OUTPUT SCHEMA (`mtag --json folders`):
  Returns a JSON array of folder objects:
  [
    {
      \"id\": 12,
      \"root_id\": 1,
      \"parent_id\": 1,
      \"rel_path\": \"Westworld\",
      \"name\": \"Westworld\",
      \"is_series\": true,
      \"file_count\": 10,
      \"tags\": [{ \"id\": 3, \"dimension\": \"genre\", \"name\": \"scifi\", \"full\": \"genre:scifi\", \"source\": \"manual\", \"inherited\": false }]
    }
  ]";

const TAG_AFTER_LONG_HELP: &str = "\
EXAMPLES:
  mtag tag 42 --add genre:scifi --add actor:Alice --source ai
  mtag tag 42 --remove tag:temp
  mtag --json tag 42 --add rating:favorite";

const FOLDER_TAG_AFTER_LONG_HELP: &str = "\
NOTES:
  - <TARGET> accepts either a numeric folder ID (from `mtag --json folders`) or an absolute folder path.
  - Setting `--series true` or `--series false` marks the folder as manually overridden so future scans preserve your choice.

EXAMPLES:
  mtag folder-tag 12 --series true --add genre:scifi --add actor:Alice
  mtag folder-tag \"E:\\Videos\\Westworld\" --add genre:scifi --source ai
  mtag folder-tag 12 --remove genre:draft";

const BATCH_AFTER_LONG_HELP: &str = "\
INPUT JSON SCHEMA (all top-level arrays and inner fields except IDs are optional):
  {
    \"folder_tags\": [
      {
        \"folder_id\": 12,                     // required integer (from `mtag --json folders`)
        \"is_series\": true,                   // optional bool (omitted = unchanged)
        \"add\": [\"genre:scifi\", \"actor:A\"],   // optional string[] in `dimension:name` format
        \"remove\": [\"tag:old\"],               // optional string[]
        \"source\": \"ai\"                       // optional: \"manual\" (default) | \"ai\"
      }
    ],
    \"file_tags\": [
      {
        \"file_id\": 104,                      // required integer (from `mtag --json list`)
        \"add\": [\"scene:highlight\"],          // optional string[]
        \"remove\": [],                        // optional string[]
        \"source\": \"ai\"                       // optional: \"manual\" (default) | \"ai\"
      }
    ]
  }

JSON OUTPUT (`mtag --json batch ...`):
  { \"files_updated\": 1, \"folders_updated\": 1 }

EXAMPLES:
  mtag --json batch --file updates.json
  cat updates.json | mtag --json batch";

const CHECK_AFTER_LONG_HELP: &str = "\
JSON OUTPUT SCHEMA (`mtag --json check ...`):
  {
    \"checked_files\": 4900,
    \"error_count\": 1,
    \"warning_count\": 0,
    \"issues\": [
      {
        \"severity\": \"error\",
        \"code\": \"missing_required_dimension\",
        \"root_id\": 1,
        \"root_name\": \"AI Dramas\",
        \"file_id\": 42,
        \"folder_id\": 10,
        \"rel_path\": \"Show/1.mp4\",
        \"dimension\": \"quality\",
        \"detail\": \"Missing required dimension 'quality'\"
      }
    ]
  }

ISSUE CODES:
  Errors (from configured `mtag rules`):
    - missing_required_dimension
    - duplicate_single_dimension
    - invalid_tag_value
  Warnings (built-in library integrity checks):
    - missing_file (pass `--verify-disk` to also stat every file on disk)
    - unprobed_media
    - redundant_file_tag

EXAMPLES:
  mtag check --root 1
  mtag --json check --root 1 --verify-disk
  mtag check --root 1 --strict";

const RULES_AFTER_LONG_HELP: &str = "\
EXAMPLES:
  mtag rules list --root 1
  mtag rules set 1 quality --required --single --allow good,normal
  mtag rules set 4 character --required
  mtag rules remove 1 quality";

#[derive(Parser, Debug)]
#[command(
    name = "mtag",
    version,
    about = "Minimal cross-platform, non-destructive multi-dimensional media tagger and explorer",
    after_long_help = MAIN_AFTER_LONG_HELP
)]
pub struct Cli {
    /// Custom data directory (stores SQLite database and thumbnails outside your media folders)
    #[arg(long, global = true)]
    pub data_dir: Option<PathBuf>,

    /// Output JSON for scripts and AI agents
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Start the local web explorer and REST API server
    Serve {
        /// Listen host override (defaults to 0.0.0.0 when LAN sharing is enabled, otherwise 127.0.0.1)
        #[arg(long)]
        host: Option<String>,
        /// Listen port (defaults to the first available port from 18470)
        #[arg(short, long)]
        port: Option<u16>,
        /// Automatically open the web UI in your default browser
        #[arg(long)]
        open: bool,
    },

    /// Scan a directory read-only (rescans all mounted roots if no path is provided)
    Scan {
        /// Directory path to mount and scan
        path: Option<PathBuf>,
        /// Compute full MD5 checksums during scan (slower on large video libraries)
        #[arg(long)]
        md5: bool,
        /// Pre-generate video thumbnails during scan (otherwise generated lazily on demand)
        #[arg(long)]
        thumbs: bool,
    },

    /// List all mounted root directories
    Roots,

    /// Rename a mounted root's display alias in mtag (does not rename the folder on disk)
    RenameRoot {
        /// Target root (numeric ID, current alias, or path)
        root: String,
        /// New display alias
        name: String,
    },

    /// View or update per-root options (auto-aspect facet, tag dimension display order)
    RootConfig {
        /// Target root (numeric ID, current alias, or path)
        root: String,
        /// Enable or disable built-in virtual aspect-ratio facet (`@aspect:landscape|portrait|square`)
        #[arg(long)]
        auto_aspect: Option<bool>,
        /// Custom tag dimension display order, comma-separated (e.g. `studio,work,character,actor`; pass empty string `""` to reset)
        #[arg(long)]
        dim_order: Option<String>,
    },

    /// Manage per-root tag validation rules (required, single-value, allowed values)
    #[command(after_long_help = RULES_AFTER_LONG_HELP)]
    Rules {
        #[command(subcommand)]
        action: RulesAction,
    },

    /// Check library against tag rules and integrity constraints (like `cargo check`)
    #[command(after_long_help = CHECK_AFTER_LONG_HELP)]
    Check {
        /// Scope check to a single mounted root (numeric ID, alias, or path)
        #[arg(long)]
        root: Option<String>,
        /// Also verify every indexed file still exists on disk
        #[arg(long)]
        verify_disk: bool,
        /// Automatically fix safe issues (prune missing files, empty folders, and redundant file tags)
        #[arg(long)]
        fix: bool,
        /// Print all issues instead of capping terminal output (default limit: 50)
        #[arg(long)]
        all: bool,
        /// Maximum number of issues to print in human-readable mode
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Exit with non-zero code (1) if any errors are found
        #[arg(long)]
        strict: bool,
    },

    /// List all folders in the library tree (with series flags, counts, and tags)
    #[command(after_long_help = FOLDERS_AFTER_LONG_HELP)]
    Folders {
        /// Scope to a single mounted root (numeric ID, root name, or path)
        #[arg(long)]
        root: Option<String>,
    },

    /// Apply batch file/folder tag and series updates from JSON (stdin or --file) in one transaction
    #[command(after_long_help = BATCH_AFTER_LONG_HELP)]
    Batch {
        /// Optional JSON file path (reads from stdin if omitted)
        #[arg(short, long)]
        file: Option<PathBuf>,
    },

    /// Query files using multi-dimensional tags (order-independent)
    #[command(after_long_help = LIST_AFTER_LONG_HELP)]
    List {
        /// Scope to a single mounted root (numeric ID, root name, or path)
        #[arg(long)]
        root: Option<String>,
        /// Filter by filename, path, or tag keyword
        #[arg(short, long)]
        query: Option<String>,
        /// Include files matching dimension:name (repeatable, AND logic)
        #[arg(short = 't', long = "tag")]
        tags: Vec<String>,
        /// Exclude files matching dimension:name (repeatable, NOT logic)
        #[arg(short = 'T', long = "no-tag")]
        no_tags: Vec<String>,
        /// Include files having any tag in this dimension (repeatable, AND logic)
        #[arg(short = 'd', long = "dim")]
        dims: Vec<String>,
        /// Exclude files having any tag in this dimension (repeatable, NOT logic)
        #[arg(short = 'D', long = "no-dim")]
        no_dims: Vec<String>,
        /// Only show files without any effective tags (useful for AI pipelines)
        #[arg(long)]
        untagged: bool,
        /// Minimum duration (seconds, or with suffix like 90s / 5m / 1.5h / mm:ss; uses total duration when series are collapsed)
        #[arg(long)]
        min_duration: Option<String>,
        /// Maximum duration (seconds, or with suffix like 600s / 30m / 2h / mm:ss; uses total duration when series are collapsed)
        #[arg(long)]
        max_duration: Option<String>,
        /// Collapse folders marked as series into single entries
        #[arg(long)]
        collapse_series: bool,
        /// Sort order: episode | name | mtime | size | duration
        #[arg(long, default_value = "episode")]
        sort: String,
        /// Maximum number of files to return
        #[arg(short, long)]
        limit: Option<usize>,
    },

    /// Add or remove tags on a single file
    #[command(after_long_help = TAG_AFTER_LONG_HELP)]
    Tag {
        /// Target file ID
        file_id: i64,
        /// Tags to add (dimension:name, repeatable)
        #[arg(short, long = "add")]
        add: Vec<String>,
        /// Tags to remove (dimension:name, repeatable)
        #[arg(short, long = "remove")]
        remove: Vec<String>,
        /// Tag provenance: manual | ai
        #[arg(long, default_value = "manual")]
        source: String,
    },

    /// Tag an entire folder (inherited by child files) or toggle series mode
    #[command(after_long_help = FOLDER_TAG_AFTER_LONG_HELP)]
    FolderTag {
        /// Folder ID or absolute path
        target: String,
        /// Tags to add (dimension:name, repeatable)
        #[arg(short, long = "add")]
        add: Vec<String>,
        /// Tags to remove (dimension:name, repeatable)
        #[arg(short, long = "remove")]
        remove: Vec<String>,
        /// Mark or unmark folder as a series (true / false)
        #[arg(long)]
        series: Option<bool>,
        /// Tag provenance: manual | ai
        #[arg(long, default_value = "manual")]
        source: String,
    },

    /// List all dimensions and tags with file counts
    Tags {
        /// Scope to a single mounted root (numeric ID, root name, or path)
        #[arg(long)]
        root: Option<String>,
    },

    /// Show library overview statistics
    Stats {
        /// Scope to a single mounted root (numeric ID, root name, or path)
        #[arg(long)]
        root: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum RulesAction {
    /// List configured tag rules
    List {
        /// Optional root filter (numeric ID, alias, or path)
        #[arg(long)]
        root: Option<String>,
    },
    /// Create or update a dimension validation rule on a root
    Set {
        /// Target root (numeric ID, alias, or path)
        root: String,
        /// Tag dimension name (e.g. quality, work, character)
        dimension: String,
        /// Require every file to have at least one tag in this dimension
        #[arg(long, default_value_t = false)]
        required: bool,
        /// Allow at most one tag in this dimension per file
        #[arg(long, default_value_t = false)]
        single: bool,
        /// Comma-separated whitelist of allowed tag values (empty = unrestricted)
        #[arg(long, value_delimiter = ',')]
        allow: Vec<String>,
    },
    /// Remove a dimension validation rule from a root
    Remove {
        /// Target root (numeric ID, alias, or path)
        root: String,
        /// Tag dimension name to remove
        dimension: String,
    },
}
