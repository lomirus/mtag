mod cli;
mod config;
mod db;
mod media;
mod opener;
mod scanner;
mod server;

use anyhow::{Result, anyhow};
use clap::Parser;
use cli::{Cli, Commands, RulesAction};
use config::{AppPaths, normalize_abs_path};
use db::{BatchOp, Database, FileFilter};
use scanner::{ScanOptions, scan_directory};
use std::io::Read;
use std::path::PathBuf;

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let paths = AppPaths::resolve(cli.data_dir.as_deref())?;

    match cli.command {
        Commands::Serve { host, port, open } => {
            server::run_server(paths, host.as_deref(), port, open).await?;
        }

        Commands::Scan { path, md5, thumbs } => {
            let db_mutex = std::sync::Mutex::new(Database::open(&paths.db_path)?);
            let opts = ScanOptions {
                compute_md5: md5,
                generate_thumbs: thumbs,
            };
            let targets: Vec<PathBuf> = match path {
                Some(p) => vec![p],
                None => db_mutex
                    .lock()
                    .unwrap()
                    .list_roots()?
                    .into_iter()
                    .map(|r| PathBuf::from(r.path))
                    .collect(),
            };
            if targets.is_empty() {
                return Err(anyhow!(
                    "No mounted roots yet. Specify a directory to scan, e.g.: mtag scan /path/to/videos"
                ));
            }
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let mut reports = Vec::new();
            for dir in targets {
                let rep = scan_directory(&db_mutex, &dir, &paths.thumbs_dir, opts, &cancel, None)?;
                reports.push(rep);
            }
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&reports)?);
            } else {
                for r in reports {
                    println!(
                        "Scanned [{}] -> added: {}, relocated: {}, unchanged: {}, pruned_folders: {}",
                        r.root_path, r.added, r.relocated, r.unchanged, r.pruned_folders
                    );
                }
            }
        }

        Commands::Roots => {
            let db = Database::open(&paths.db_path)?;
            let roots = db.list_roots()?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&roots)?);
            } else if roots.is_empty() {
                println!("No mounted roots yet. Use `mtag scan <directory>` to add one.");
            } else {
                for r in roots {
                    let aa = if r.auto_aspect { " [auto-aspect]" } else { "" };
                    println!(
                        "[#{}] {}  ({} files){}  {}",
                        r.id, r.name, r.file_count, aa, r.path
                    );
                }
            }
        }

        Commands::RenameRoot { root, name } => {
            let db = Database::open(&paths.db_path)?;
            let root_id = db.resolve_root_spec(&root)?;
            let updated = db.rename_root(root_id, &name)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&updated)?);
            } else {
                println!("[#{}] Renamed to \"{}\"  ({})", updated.id, updated.name, updated.path);
            }
        }

        Commands::RootConfig {
            root,
            auto_aspect,
            dim_order,
        } => {
            let db = Database::open(&paths.db_path)?;
            let root_id = db.resolve_root_spec(&root)?;
            let parsed_order: Option<Vec<String>> = dim_order.map(|raw| {
                raw.split(|c| matches!(c, ',' | '，' | ';' | '；'))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            });
            let updated = if auto_aspect.is_some() || parsed_order.is_some() {
                db.update_root(root_id, None, auto_aspect, parsed_order.as_deref())?
            } else {
                db.get_root(root_id)?
                    .ok_or_else(|| anyhow!("Root ID {} not found", root_id))?
            };
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&updated)?);
            } else {
                let order_str = if updated.dim_order.is_empty() {
                    "(default)".to_string()
                } else {
                    updated.dim_order.join(", ")
                };
                println!(
                    "[#{}] {}  auto_aspect={}  dim_order=[{}]  ({})",
                    updated.id, updated.name, updated.auto_aspect, order_str, updated.path
                );
            }
        }

        Commands::Rules { action } => {
            let db = Database::open(&paths.db_path)?;
            match action {
                RulesAction::List { root } => {
                    let root_id = match root.as_deref() {
                        Some(spec) => Some(db.resolve_root_spec(spec)?),
                        None => None,
                    };
                    let rules = db.list_root_rules(root_id)?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&rules)?);
                    } else if rules.is_empty() {
                        println!("No tag validation rules configured.");
                    } else {
                        for r in rules {
                            let mut flags = Vec::new();
                            if r.required {
                                flags.push("required");
                            }
                            if r.single {
                                flags.push("single");
                            }
                            let allow_str = if r.allowed_values.is_empty() {
                                String::new()
                            } else {
                                format!("  allow=[{}]", r.allowed_values.join(", "))
                            };
                            println!(
                                "[root #{}] {}  ({}){}",
                                r.root_id,
                                r.dimension,
                                flags.join(", "),
                                allow_str
                            );
                        }
                    }
                }
                RulesAction::Set {
                    root,
                    dimension,
                    required,
                    single,
                    allow,
                } => {
                    let root_id = db.resolve_root_spec(&root)?;
                    let rule = db.upsert_root_rule(root_id, &dimension, required, single, &allow)?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&rule)?);
                    } else {
                        println!(
                            "Saved rule on root #{}: {} (required={}, single={}, allow=[{}])",
                            rule.root_id,
                            rule.dimension,
                            rule.required,
                            rule.single,
                            rule.allowed_values.join(", ")
                        );
                    }
                }
                RulesAction::Remove { root, dimension } => {
                    let root_id = db.resolve_root_spec(&root)?;
                    let removed = db.delete_root_rule(root_id, &dimension)?;
                    if cli.json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "root_id": root_id,
                                "dimension": dimension,
                                "removed": removed
                            })
                        );
                    } else if removed {
                        println!("Removed rule '{}' from root #{}", dimension, root_id);
                    } else {
                        println!("No rule '{}' found on root #{}", dimension, root_id);
                    }
                }
            }
        }

        Commands::Check {
            root,
            verify_disk,
            fix,
            all,
            limit,
            strict,
        } => {
            let mut db = Database::open(&paths.db_path)?;
            let root_id = match root.as_deref() {
                Some(spec) => Some(db.resolve_root_spec(spec)?),
                None => None,
            };
            let report = if fix {
                let fix_report = db.fix_library(
                    root_id,
                    db::FixOptions {
                        prune_missing: true,
                        remove_redundant: true,
                        verify_disk,
                    },
                    Some(&paths.thumbs_dir),
                )?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&fix_report)?);
                } else {
                    println!(
                        "Auto-fixed: pruned {} missing file(s), removed {} redundant file tag(s), pruned {} empty folder(s), pruned {} orphan tag(s)",
                        fix_report.pruned_missing_files,
                        fix_report.removed_redundant_tags,
                        fix_report.pruned_folders,
                        fix_report.pruned_orphan_tags
                    );
                }
                fix_report.remaining
            } else {
                let r = db.check_library(root_id, verify_disk)?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&r)?);
                }
                r
            };
            if !cli.json {
                let shown = if all {
                    report.issues.len()
                } else {
                    report.issues.len().min(limit)
                };
                for issue in report.issues.iter().take(shown) {
                    println!(
                        "{}[{}]: [{}] {} — {}",
                        issue.severity,
                        issue.code,
                        issue.root_name,
                        issue.rel_path,
                        issue.detail
                    );
                }
                if report.issues.len() > shown {
                    println!(
                        "... and {} more issues (pass `--all` or `--json` to inspect everything)",
                        report.issues.len() - shown
                    );
                }
                println!(
                    "Checked {} files: {} error(s), {} warning(s)",
                    report.checked_files, report.error_count, report.warning_count
                );
            }
            if strict && report.error_count > 0 {
                std::process::exit(1);
            }
        }

        Commands::Folders { root } => {
            let db = Database::open(&paths.db_path)?;
            let root_id = match root.as_deref() {
                Some(spec) => Some(db.resolve_root_spec(spec)?),
                None => None,
            };
            let folders = db.list_folder_tree(root_id)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&folders)?);
            } else if folders.is_empty() {
                println!("No folders yet.");
            } else {
                for f in folders {
                    let s = if f.is_series { "[series]" } else { "        " };
                    let t: Vec<&str> = f.tags.iter().map(|b| b.full.as_str()).collect();
                    let label = if f.rel_path.is_empty() { &f.name } else { &f.rel_path };
                    println!(
                        "[#{}] {} ({:>4}) {}  tags: {}",
                        f.id,
                        s,
                        f.file_count,
                        label,
                        if t.is_empty() { "-".to_string() } else { t.join(", ") }
                    );
                }
            }
        }

        Commands::Batch { file } => {
            let raw = match file {
                Some(p) => std::fs::read_to_string(&p)?,
                None => {
                    let mut buf = String::new();
                    std::io::stdin().read_to_string(&mut buf)?;
                    buf
                }
            };
            let op: BatchOp = serde_json::from_str(&raw)?;
            let mut db = Database::open(&paths.db_path)?;
            let res = db.apply_batch(&op)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "Batch applied -> folders_updated: {}, files_updated: {}",
                    res.folders_updated, res.files_updated
                );
            }
        }

        Commands::List {
            root,
            query,
            tags,
            no_tags,
            dims,
            no_dims,
            untagged,
            min_duration,
            max_duration,
            collapse_series,
            sort,
            limit,
        } => {
            let db = Database::open(&paths.db_path)?;
            let root_id = match root.as_deref() {
                Some(spec) => Some(db.resolve_root_spec(spec)?),
                None => None,
            };
            let min_duration_sec = match min_duration.as_deref() {
                Some(raw) => Some(parse_duration_arg(raw)?),
                None => None,
            };
            let max_duration_sec = match max_duration.as_deref() {
                Some(raw) => Some(parse_duration_arg(raw)?),
                None => None,
            };
            let filter = FileFilter {
                root_id,
                recursive: true,
                query,
                tags_all: tags,
                tags_exclude: no_tags,
                has_dims: dims,
                missing_dims: no_dims,
                untagged_only: untagged,
                min_duration_sec,
                max_duration_sec,
                collapse_series,
                sort_by: Some(sort),
                limit,
                ..Default::default()
            };
            let res = db.browse(&filter, &paths.thumbs_dir)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                if !res.series_cards.is_empty() {
                    println!("=== Series ({}) ===", res.series_cards.len());
                    for s in &res.series_cards {
                        let t: Vec<&str> = s.tags.iter().map(|b| b.full.as_str()).collect();
                        println!(
                            "[Series #{}] {} ({} items)  tags: {}",
                            s.folder_id,
                            s.name,
                            s.episode_count,
                            if t.is_empty() {
                                "-".to_string()
                            } else {
                                t.join(", ")
                            }
                        );
                    }
                }
                println!("=== Files ({}) ===", res.files.len());
                for f in &res.files {
                    let dim = match (f.width, f.height) {
                        (Some(w), Some(h)) => format!("{}x{}", w, h),
                        _ => "-".to_string(),
                    };
                    let t: Vec<&str> = f.tags.iter().map(|b| b.full.as_str()).collect();
                    println!(
                        "[#{}] {}  | {} | {} | tags: {}",
                        f.id,
                        f.rel_path,
                        dim,
                        format_size(f.size),
                        if t.is_empty() {
                            "-".to_string()
                        } else {
                            t.join(", ")
                        }
                    );
                }
            }
        }

        Commands::Tag {
            file_id,
            add,
            remove,
            source,
        } => {
            let db = Database::open(&paths.db_path)?;
            for rem in &remove {
                db.remove_file_tag(file_id, rem)?;
            }
            if !add.is_empty() {
                db.add_file_tags(file_id, &add, &source)?;
            }
            if !remove.is_empty() {
                let _ = db.delete_unused_tags();
            }
            let updated = db
                .get_file_by_id(file_id, &paths.thumbs_dir)?
                .ok_or_else(|| anyhow!("File ID {} not found", file_id))?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&updated)?);
            } else {
                let t: Vec<&str> = updated.tags.iter().map(|b| b.full.as_str()).collect();
                println!(
                    "Updated [#{}] {} -> tags: {}",
                    updated.id,
                    updated.filename,
                    if t.is_empty() {
                        "-".to_string()
                    } else {
                        t.join(", ")
                    }
                );
            }
        }

        Commands::FolderTag {
            target,
            add,
            remove,
            series,
            source,
        } => {
            let db = Database::open(&paths.db_path)?;
            let folder_id = if let Ok(id) = target.parse::<i64>() {
                id
            } else {
                let abs = normalize_abs_path(std::path::Path::new(&target))?;
                db.find_folder_by_abs_path(&abs)?
                    .ok_or_else(|| anyhow!("Folder path has not been scanned yet: {}", abs))?
            };

            if let Some(is_series) = series {
                db.set_folder_series(folder_id, is_series)?;
            }
            for rem in &remove {
                db.remove_folder_tag(folder_id, rem)?;
            }
            if !add.is_empty() {
                db.add_folder_tags(folder_id, &add, &source)?;
            }
            if !remove.is_empty() {
                let _ = db.delete_unused_tags();
            }

            if cli.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "folder_id": folder_id,
                        "series": series,
                        "added": add,
                        "removed": remove
                    })
                );
            } else {
                println!("Updated folder #{}", folder_id);
            }
        }

        Commands::Tags { root } => {
            let db = Database::open(&paths.db_path)?;
            let root_id = match root.as_deref() {
                Some(spec) => Some(db.resolve_root_spec(spec)?),
                None => None,
            };
            let tags = db.list_tags_with_counts(root_id)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&tags)?);
            } else if tags.is_empty() {
                println!("No tags yet.");
            } else {
                for t in tags {
                    println!("{}  ({})", t.full, t.file_count);
                }
            }
        }

        Commands::Stats { root } => {
            let db = Database::open(&paths.db_path)?;
            let root_id = match root.as_deref() {
                Some(spec) => Some(db.resolve_root_spec(spec)?),
                None => None,
            };
            let stats = db.stats(root_id)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&stats)?);
            } else {
                println!("Roots: {}", stats.root_count);
                println!("Folders: {}", stats.folder_count);
                println!("Files: {}", stats.file_count);
                println!("Untagged: {}", stats.untagged_count);
            }
        }
    }

    Ok(())
}

fn format_size(bytes: i64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}

fn parse_duration_arg(raw: &str) -> Result<f64> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return Err(anyhow!("Duration cannot be empty"));
    }
    if s.contains(':') {
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() == 2 || parts.len() == 3 {
            let mut total = 0.0;
            for p in &parts {
                let v: f64 = p
                    .trim()
                    .parse()
                    .map_err(|_| anyhow!("Invalid duration '{}'", raw))?;
                if !v.is_finite() || v < 0.0 {
                    return Err(anyhow!("Invalid duration '{}'", raw));
                }
                total = total * 60.0 + v;
            }
            return Ok(total);
        }
        return Err(anyhow!("Invalid duration '{}'", raw));
    }
    let (num_str, mult) = if let Some(n) = s.strip_suffix("hr") {
        (n, 3600.0)
    } else if let Some(n) = s.strip_suffix('h') {
        (n, 3600.0)
    } else if let Some(n) = s.strip_suffix("min") {
        (n, 60.0)
    } else if let Some(n) = s.strip_suffix('m') {
        (n, 60.0)
    } else if let Some(n) = s.strip_suffix("sec") {
        (n, 1.0)
    } else if let Some(n) = s.strip_suffix('s') {
        (n, 1.0)
    } else {
        (s.as_str(), 1.0)
    };
    let val: f64 = num_str
        .trim()
        .parse()
        .map_err(|_| anyhow!("Invalid duration '{}' (expected e.g. 300, 5m, 1.5h, 01:30)", raw))?;
    if !val.is_finite() || val < 0.0 {
        return Err(anyhow!("Invalid duration '{}'", raw));
    }
    Ok(val * mult)
}

#[cfg(test)]
mod tests {
    use super::parse_duration_arg;

    #[test]
    fn parse_duration_arg_supports_units_and_clock_formats() {
        assert_eq!(parse_duration_arg("300").unwrap(), 300.0);
        assert_eq!(parse_duration_arg("90s").unwrap(), 90.0);
        assert_eq!(parse_duration_arg("5m").unwrap(), 300.0);
        assert_eq!(parse_duration_arg("1.5h").unwrap(), 5400.0);
        assert_eq!(parse_duration_arg("01:30").unwrap(), 90.0);
        assert_eq!(parse_duration_arg("1:02:03").unwrap(), 3723.0);
        assert!(parse_duration_arg("").is_err());
        assert!(parse_duration_arg("-5").is_err());
        assert!(parse_duration_arg("abc").is_err());
    }
}
