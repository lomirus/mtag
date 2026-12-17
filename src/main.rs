mod cli;
mod config;
mod db;
mod media;
mod opener;
mod scanner;
mod server;

use anyhow::{Result, anyhow};
use clap::Parser;
use cli::{Cli, Commands};
use config::{AppPaths, normalize_abs_path};
use db::{Database, FileFilter};
use scanner::{ScanOptions, scan_directory};
use std::path::PathBuf;

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let paths = AppPaths::resolve(cli.data_dir.as_deref())?;

    match cli.command {
        Commands::Serve { host, port, open } => {
            server::run_server(paths, &host, port, open).await?;
        }

        Commands::Scan {
            path,
            no_md5,
            no_thumbs,
        } => {
            let db = Database::open(&paths.db_path)?;
            let opts = ScanOptions {
                compute_md5: !no_md5,
                generate_thumbs: !no_thumbs,
            };
            let targets: Vec<PathBuf> = match path {
                Some(p) => vec![p],
                None => db
                    .list_roots()?
                    .into_iter()
                    .map(|r| PathBuf::from(r.path))
                    .collect(),
            };
            if targets.is_empty() {
                return Err(anyhow!("尚无已挂载根目录，请指定要扫描的路径，例如: mtag scan E:\\Videos"));
            }
            let mut reports = Vec::new();
            for dir in targets {
                let rep = scan_directory(&db, &dir, &paths.thumbs_dir, opts)?;
                reports.push(rep);
            }
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&reports)?);
            } else {
                for r in reports {
                    println!(
                        "扫描完成 [{}] -> 新增: {}, 移动认回: {}, 未变动: {}, 清理空目录: {}",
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
                println!("尚无根目录。使用 `mtag scan <目录>` 添加。");
            } else {
                for r in roots {
                    println!("[#{}] {}  ({} 个文件)  {}", r.id, r.name, r.file_count, r.path);
                }
            }
        }

        Commands::List {
            query,
            tags,
            exclude,
            untagged,
            collapse_series,
            sort,
            limit,
        } => {
            let db = Database::open(&paths.db_path)?;
            let filter = FileFilter {
                recursive: true,
                query,
                tags_all: tags,
                tags_exclude: exclude,
                untagged_only: untagged,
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
                    println!("=== 剧集 ({}) ===", res.series_cards.len());
                    for s in &res.series_cards {
                        let t: Vec<&str> = s.tags.iter().map(|b| b.full.as_str()).collect();
                        println!(
                            "[剧集 #{}] {} ({} 集)  标签: {}",
                            s.folder_id,
                            s.name,
                            s.episode_count,
                            if t.is_empty() { "-".to_string() } else { t.join(", ") }
                        );
                    }
                }
                println!("=== 文件 ({}) ===", res.files.len());
                for f in &res.files {
                    let dim = match (f.width, f.height) {
                        (Some(w), Some(h)) => format!("{}x{}", w, h),
                        _ => "-".to_string(),
                    };
                    let t: Vec<&str> = f.tags.iter().map(|b| b.full.as_str()).collect();
                    println!(
                        "[#{}] {}  | {} | {} | 标签: {}",
                        f.id,
                        f.rel_path,
                        dim,
                        format_size(f.size),
                        if t.is_empty() { "-".to_string() } else { t.join(", ") }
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
            if !add.is_empty() {
                db.add_file_tags(file_id, &add, &source)?;
            }
            for rem in &remove {
                db.remove_file_tag(file_id, rem)?;
            }
            if !remove.is_empty() {
                let _ = db.delete_unused_tags();
            }
            let updated = db
                .get_file_by_id(file_id, &paths.thumbs_dir)?
                .ok_or_else(|| anyhow!("未找到文件 ID {}", file_id))?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&updated)?);
            } else {
                let t: Vec<&str> = updated.tags.iter().map(|b| b.full.as_str()).collect();
                println!(
                    "已更新 [#{}] {} -> 标签: {}",
                    updated.id,
                    updated.filename,
                    if t.is_empty() { "-".to_string() } else { t.join(", ") }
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
                    .ok_or_else(|| anyhow!("该路径尚未被扫描入库: {}", abs))?
            };

            if let Some(is_series) = series {
                db.set_folder_series(folder_id, is_series)?;
            }
            if !add.is_empty() {
                db.add_folder_tags(folder_id, &add, &source)?;
            }
            for rem in &remove {
                db.remove_folder_tag(folder_id, rem)?;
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
                println!("已更新文件夹 #{}", folder_id);
            }
        }

        Commands::Tags => {
            let db = Database::open(&paths.db_path)?;
            let tags = db.list_tags_with_counts()?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&tags)?);
            } else if tags.is_empty() {
                println!("暂无标签。");
            } else {
                for t in tags {
                    println!("{}  ({})", t.full, t.file_count);
                }
            }
        }

        Commands::Stats => {
            let db = Database::open(&paths.db_path)?;
            let stats = db.stats()?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&stats)?);
            } else {
                println!("根目录: {}", stats.root_count);
                println!("文件夹: {}", stats.folder_count);
                println!("总文件: {}", stats.file_count);
                println!("未打标: {}", stats.untagged_count);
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
