use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "mtag",
    version,
    about = "Minimal cross-platform, non-destructive multi-dimensional media tagger and explorer"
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
        /// Listen host
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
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

    /// List all folders in the library tree (with series flags, counts, and tags)
    Folders,

    /// Apply batch file/folder tag and series updates from JSON (stdin or --file) in one transaction
    Batch {
        /// Optional JSON file path (reads from stdin if omitted)
        #[arg(short, long)]
        file: Option<PathBuf>,
    },

    /// Query files using multi-dimensional tags (order-independent)
    List {
        /// Filter by filename, path, or tag keyword
        #[arg(short, long)]
        query: Option<String>,
        /// Required tag in dimension:name format (repeatable, AND logic)
        #[arg(short = 't', long = "tag")]
        tags: Vec<String>,
        /// Excluded tag in dimension:name format (repeatable, NOT logic)
        #[arg(short = 'x', long = "exclude")]
        exclude: Vec<String>,
        /// Only show files without any effective tags (useful for AI pipelines)
        #[arg(long)]
        untagged: bool,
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
    Tags,

    /// Show library overview statistics
    Stats,
}
