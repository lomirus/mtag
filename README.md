<div align="center">
  <img src="web/favicon.svg" width="64" height="64" alt="mtag logo" />
  <h1>mtag</h1>
  <p>A minimal, cross-platform (Windows / macOS / Linux), local-first, non-destructive multi-dimensional media tagger and explorer, built as a single Rust binary.</p>
</div>

## Design Principles

- **100% Read-Only on Source Files**: Never modifies a single byte of your original video/audio files (preserving MD5/SHA256 checksums) and never writes sidecar files into your media folders.
- **Standalone File System**: Your original directory structure remains completely intact and directly browsable in your OS file manager without `mtag`.
- **Per-Directory Isolated Libraries**: Each mounted root directory acts as an independent space with its own tag vocabulary, counts, folder tree, and search—so a video folder and a music folder never pollute each other's tags.
- **Folder Tree + Multi-Dimensional Tags Together**: Browse series folders (e.g., `Westworld/S01E01..S01E10`) like a classic file explorer with series collapsing and inherited folder tags, while filtering across all directories by any unordered combination of attributes (`genre:scifi`, `actor:A`, `actor:B`, etc.).
- **AI & Automation Friendly**: Complete CLI (all commands support `--json`) and local REST API, with tag provenance tracking (`manual` vs `ai`) so automated runs never overwrite manual edits.
- **Multi-Language Web UI**: Supports English (default), Simplified Chinese (`简体中文`), and Traditional Chinese (`繁體中文`) in Settings.

## Quick Start

Requires `ffmpeg` / `ffprobe` in `PATH` for reading resolution/duration metadata and generating video thumbnails.

```bash
# Build single self-contained binary (embeds SQLite and the web UI)
cargo build --release

# 1. Scan a directory (read-only)
mtag scan "/path/to/videos"

# 2. Start the local web explorer (automatically picks an available port starting at 18470)
mtag serve --open
```

## CLI Usage (Scripting & AI Automation)

Run `mtag --help` or `mtag <command> --help` for full examples and JSON schemas.

```bash
# List mounted roots, optionally rename a display alias, and scope queries to one root (--root accepts ID, alias, or path)
mtag --json roots
mtag rename-root 1 "AI Dramas"
mtag --json folders --root 1
mtag --json tags --root 1

# List untagged files as JSON for AI workflows
mtag --json list --root 1 --untagged --limit 20

# Combine arbitrary multi-dimensional tags (order-independent)
mtag list --tag genre:historical --tag actor:A --exclude orientation:landscape

# Tag a file (marked with source=ai)
mtag tag 12 --add genre:historical --add actor:A --add actor:B --source ai

# Mark a folder as a series and attach inherited folder-level tags
mtag folder-tag "/path/to/videos/Westworld" --series true --add genre:scifi --add actor:A

# Apply hundreds of tag/series updates in a single transaction (see `mtag batch --help`)
mtag --json batch --file updates.json

# Show library summary
mtag stats
```

## REST API Overview

- `GET /api/settings`, `PUT /api/settings` — Read/update UI settings (e.g., `{"language": "en" | "zh-CN" | "zh-TW"}`)
- `GET /api/stats`, `GET /api/roots`, `POST /api/roots/scan`, `PATCH /api/roots/{id}`, `DELETE /api/roots/{id}`
- `GET /api/folders`, `POST /api/folders/{id}/series`, `POST /api/folders/{id}/tags`
- `GET /api/tags`, `GET /api/browse`, `GET /api/files/{id}`, `POST /api/files/{id}/tags`
- `GET /api/thumbs/{id}`, `GET /api/stream/{id}` (HTTP Range streaming)
