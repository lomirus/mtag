use super::*;
use crate::scanner::{ScanOptions, scan_directory};
use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

#[test]
fn settings_lan_share_persists_round_trip() {
    let mut path = std::env::temp_dir();
    let unique = format!(
        "mtag_test_settings_{}_{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    path.push(unique);

    {
        let db = Database::open(&path).unwrap();
        let initial = db.get_settings().unwrap();
        assert!(!initial.lan_share);

        let mut updated = initial.clone();
        updated.lan_share = true;
        let saved = db.update_settings(&updated).unwrap();
        assert!(saved.lan_share);
    }

    {
        let db = Database::open(&path).unwrap();
        let reloaded = db.get_settings().unwrap();
        assert!(reloaded.lan_share);

        let mut disabled = reloaded;
        disabled.lan_share = false;
        let saved = db.update_settings(&disabled).unwrap();
        assert!(!saved.lan_share);
    }

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
}

#[test]
fn quick_hash_relocates_renamed_folder_and_preserves_tags() {
    let uniq = format!(
        "mtag_test_reloc_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let base = std::env::temp_dir().join(&uniq);
    let lib_dir = base.join("library");
    let thumbs_dir = base.join("thumbs");
    let db_path = base.join("mtag.sqlite");
    std::fs::create_dir_all(lib_dir.join("studio_a").join("old_album")).unwrap();
    std::fs::create_dir_all(&thumbs_dir).unwrap();

    let sample_bytes = vec![0x42u8; 256 * 1024];
    std::fs::write(
        lib_dir.join("studio_a").join("old_album").join("clip_01.mp4"),
        &sample_bytes,
    )
    .unwrap();

    let db_mutex = Mutex::new(Database::open(&db_path).unwrap());
    let cancel = AtomicBool::new(false);

    let r1 = scan_directory(&db_mutex, &lib_dir, &thumbs_dir, ScanOptions::default(), &cancel, None).unwrap();
    assert_eq!(r1.added, 1);

    let (orig_file_id, old_folder_id) = {
        let mut db = db_mutex.lock().unwrap();
        let folders = db.list_folder_tree(Some(r1.root_id)).unwrap();
        let album_fid = folders
            .iter()
            .find(|f| f.rel_path == "studio_a/old_album")
            .unwrap()
            .id;
        let browse = db
            .browse(
                &FileFilter {
                    root_id: Some(r1.root_id),
                    limit: Some(50),
                    ..Default::default()
                },
                &thumbs_dir,
            )
            .unwrap();
        let fid = browse.files[0].id;
        db.apply_batch(&BatchOp {
            folder_tags: vec![BatchFolderTagOp {
                folder_id: album_fid,
                add: vec!["series:demo".to_string()],
                remove: vec![],
                is_series: Some(true),
                source: "manual".to_string(),
            }],
            file_tags: vec![BatchFileTagOp {
                file_id: fid,
                add: vec!["rating:high".to_string()],
                remove: vec![],
                source: "manual".to_string(),
            }],
        })
        .unwrap();
        (fid, album_fid)
    };

    // Rename both the folder and the file on disk (no full MD5 enabled)
    std::fs::rename(
        lib_dir.join("studio_a").join("old_album"),
        lib_dir.join("studio_a").join("new_album"),
    )
    .unwrap();
    std::fs::rename(
        lib_dir.join("studio_a").join("new_album").join("clip_01.mp4"),
        lib_dir.join("studio_a").join("new_album").join("clip_renamed.mp4"),
    )
    .unwrap();

    let r2 = scan_directory(&db_mutex, &lib_dir, &thumbs_dir, ScanOptions::default(), &cancel, None).unwrap();
    assert_eq!(r2.added, 0);
    assert_eq!(r2.relocated, 1);

    {
        let db = db_mutex.lock().unwrap();
        let browse = db
            .browse(
                &FileFilter {
                    root_id: Some(r1.root_id),
                    limit: Some(50),
                    ..Default::default()
                },
                &thumbs_dir,
            )
            .unwrap();
        assert_eq!(browse.files.len(), 1);
        let f = &browse.files[0];
        assert_eq!(f.id, orig_file_id);
        assert_eq!(f.rel_path, "studio_a/new_album/clip_renamed.mp4");
        let full_tags: HashSet<String> = f.tags.iter().map(|t| t.full.clone()).collect();
        assert!(full_tags.contains("rating:high"));
        assert!(full_tags.contains("series:demo"));

        let folders = db.list_folder_tree(Some(r1.root_id)).unwrap();
        assert!(!folders.iter().any(|fo| fo.id == old_folder_id));
        let new_fo = folders
            .iter()
            .find(|fo| fo.rel_path == "studio_a/new_album")
            .unwrap();
        assert!(new_fo.is_series);

        let check = db.check_library(Some(r1.root_id), false).unwrap();
        assert_eq!(check.error_count, 0);
        assert!(
            !check
                .issues
                .iter()
                .any(|i| i.code == "missing_file" || i.code == "redundant_file_tag")
        );
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn fix_library_prunes_missing_and_redundant_tags() {
    let uniq = format!(
        "mtag_test_fix_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let base = std::env::temp_dir().join(&uniq);
    let lib_dir = base.join("library");
    let thumbs_dir = base.join("thumbs");
    let db_path = base.join("mtag.sqlite");
    std::fs::create_dir_all(lib_dir.join("cat_a")).unwrap();
    std::fs::create_dir_all(&thumbs_dir).unwrap();

    std::fs::write(lib_dir.join("cat_a").join("keep.mp4"), b"video_keep_data").unwrap();
    std::fs::write(lib_dir.join("cat_a").join("gone.mp4"), b"video_gone_data").unwrap();

    let db_mutex = Mutex::new(Database::open(&db_path).unwrap());
    let cancel = AtomicBool::new(false);
    let r1 = scan_directory(&db_mutex, &lib_dir, &thumbs_dir, ScanOptions::default(), &cancel, None).unwrap();
    assert_eq!(r1.added, 2);

    {
        let mut db = db_mutex.lock().unwrap();
        let folders = db.list_folder_tree(Some(r1.root_id)).unwrap();
        let cat_fid = folders.iter().find(|f| f.rel_path == "cat_a").unwrap().id;
        let browse = db
            .browse(
                &FileFilter {
                    root_id: Some(r1.root_id),
                    limit: Some(50),
                    ..Default::default()
                },
                &thumbs_dir,
            )
            .unwrap();
        let keep_id = browse.files.iter().find(|f| f.filename == "keep.mp4").unwrap().id;
        // Deliberately add redundant file-level tag already on folder
        db.apply_batch(&BatchOp {
            folder_tags: vec![BatchFolderTagOp {
                folder_id: cat_fid,
                add: vec!["group:alpha".to_string()],
                remove: vec![],
                is_series: None,
                source: "manual".to_string(),
            }],
            file_tags: vec![BatchFileTagOp {
                file_id: keep_id,
                add: vec!["group:alpha".to_string()],
                remove: vec![],
                source: "manual".to_string(),
            }],
        })
        .unwrap();
    }

    // Delete gone.mp4 and rescan -> creates 1 missing_file + 1 redundant_file_tag
    std::fs::remove_file(lib_dir.join("cat_a").join("gone.mp4")).unwrap();
    scan_directory(&db_mutex, &lib_dir, &thumbs_dir, ScanOptions::default(), &cancel, None).unwrap();

    {
        let mut db = db_mutex.lock().unwrap();
        let before = db.check_library(Some(r1.root_id), false).unwrap();
        assert!(before.issues.iter().any(|i| i.code == "missing_file"));
        assert!(before.issues.iter().any(|i| i.code == "redundant_file_tag"));

        let fixed = db
            .fix_library(Some(r1.root_id), FixOptions::default(), Some(&thumbs_dir))
            .unwrap();
        assert_eq!(fixed.pruned_missing_files, 1);
        assert_eq!(fixed.removed_redundant_tags, 1);
        assert!(!fixed.remaining.issues.iter().any(|i| i.code == "missing_file"));
        assert!(!fixed.remaining.issues.iter().any(|i| i.code == "redundant_file_tag"));
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn inherited_badges_report_source_folder_metadata() {
    let uniq = format!(
        "mtag_test_inh_src_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let base = std::env::temp_dir().join(&uniq);
    let lib_dir = base.join("library");
    let thumbs_dir = base.join("thumbs");
    let db_path = base.join("mtag.sqlite");
    std::fs::create_dir_all(lib_dir.join("group_a").join("album_b")).unwrap();
    std::fs::create_dir_all(&thumbs_dir).unwrap();
    std::fs::write(
        lib_dir.join("group_a").join("album_b").join("sample_01.mp4"),
        b"synthetic_video_bytes",
    )
    .unwrap();

    let db_mutex = Mutex::new(Database::open(&db_path).unwrap());
    let cancel = AtomicBool::new(false);
    let scan = scan_directory(&db_mutex, &lib_dir, &thumbs_dir, ScanOptions::default(), &cancel, None).unwrap();

    {
        let mut db = db_mutex.lock().unwrap();
        let folders = db.list_folder_tree(Some(scan.root_id)).unwrap();
        let group_id = folders.iter().find(|f| f.rel_path == "group_a").unwrap().id;
        let album_id = folders.iter().find(|f| f.rel_path == "group_a/album_b").unwrap().id;
        let browse = db
            .browse(
                &FileFilter {
                    root_id: Some(scan.root_id),
                    limit: Some(50),
                    ..Default::default()
                },
                &thumbs_dir,
            )
            .unwrap();
        let file_id = browse.files[0].id;

        db.apply_batch(&BatchOp {
            folder_tags: vec![
                BatchFolderTagOp {
                    folder_id: group_id,
                    add: vec!["creator:studio_x".to_string()],
                    remove: vec![],
                    is_series: None,
                    source: "manual".to_string(),
                },
                BatchFolderTagOp {
                    folder_id: album_id,
                    add: vec!["topic:alpha".to_string()],
                    remove: vec![],
                    is_series: None,
                    source: "manual".to_string(),
                },
            ],
            file_tags: vec![BatchFileTagOp {
                file_id,
                add: vec!["rating:good".to_string()],
                remove: vec![],
                source: "manual".to_string(),
            }],
        })
        .unwrap();

        let file = db.get_file_by_id(file_id, &thumbs_dir).unwrap().unwrap();
        let creator = file.tags.iter().find(|t| t.full == "creator:studio_x").unwrap();
        assert!(creator.inherited);
        assert_eq!(creator.inherited_from_folder_id, Some(group_id));
        assert_eq!(creator.inherited_from_folder_name.as_deref(), Some("group_a"));

        let topic = file.tags.iter().find(|t| t.full == "topic:alpha").unwrap();
        assert!(topic.inherited);
        assert_eq!(topic.inherited_from_folder_id, Some(album_id));
        assert_eq!(topic.inherited_from_folder_name.as_deref(), Some("album_b"));

        let rating = file.tags.iter().find(|t| t.full == "rating:good").unwrap();
        assert!(!rating.inherited);
        assert_eq!(rating.inherited_from_folder_id, None);
        assert_eq!(rating.inherited_from_folder_name, None);

        // Folder badges also report ancestor source folder for inherited tags
        let updated_folders = db.list_folder_tree(Some(scan.root_id)).unwrap();
        let album = updated_folders.iter().find(|f| f.id == album_id).unwrap();
        let album_creator = album.tags.iter().find(|t| t.full == "creator:studio_x").unwrap();
        assert!(album_creator.inherited);
        assert_eq!(album_creator.inherited_from_folder_id, Some(group_id));
        assert_eq!(album_creator.inherited_from_folder_name.as_deref(), Some("group_a"));

        let album_topic = album.tags.iter().find(|t| t.full == "topic:alpha").unwrap();
        assert!(!album_topic.inherited);
        assert_eq!(album_topic.inherited_from_folder_id, None);
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn recursive_folder_browse_flattens_files_and_collapses_only_descendant_series() {
    let uniq = format!(
        "mtag_test_flat_browse_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let base = std::env::temp_dir().join(&uniq);
    let lib_dir = base.join("library");
    let thumbs_dir = base.join("thumbs");
    let db_path = base.join("mtag.sqlite");
    std::fs::create_dir_all(lib_dir.join("cat_a").join("sub_plain")).unwrap();
    std::fs::create_dir_all(lib_dir.join("cat_a").join("series_x").join("season_1")).unwrap();
    std::fs::create_dir_all(&thumbs_dir).unwrap();
    std::fs::write(lib_dir.join("cat_a").join("direct.mp4"), b"synthetic_1").unwrap();
    std::fs::write(
        lib_dir.join("cat_a").join("sub_plain").join("nested.mp4"),
        b"synthetic_2",
    )
    .unwrap();
    std::fs::write(
        lib_dir
            .join("cat_a")
            .join("series_x")
            .join("season_1")
            .join("ep01.mp4"),
        b"synthetic_3",
    )
    .unwrap();
    std::fs::write(
        lib_dir
            .join("cat_a")
            .join("series_x")
            .join("season_1")
            .join("ep02.mp4"),
        b"synthetic_4",
    )
    .unwrap();

    let db_mutex = Mutex::new(Database::open(&db_path).unwrap());
    let cancel = AtomicBool::new(false);
    let scan = scan_directory(
        &db_mutex,
        &lib_dir,
        &thumbs_dir,
        ScanOptions::default(),
        &cancel,
        None,
    )
    .unwrap();

    {
        let db = db_mutex.lock().unwrap();
        let folders = db.list_folder_tree(Some(scan.root_id)).unwrap();
        let cat_id = folders.iter().find(|f| f.rel_path == "cat_a").unwrap().id;
        let series_id = folders
            .iter()
            .find(|f| f.rel_path == "cat_a/series_x")
            .unwrap()
            .id;
        let season_id = folders
            .iter()
            .find(|f| f.rel_path == "cat_a/series_x/season_1")
            .unwrap()
            .id;
        db.set_folder_series(series_id, true).unwrap();
        db.set_folder_series(season_id, false).unwrap();

        // Parent folder (recursive + collapse): no subfolders, descendant series collapsed, plain files flattened
        let res_cat = db
            .browse(
                &FileFilter {
                    root_id: Some(scan.root_id),
                    folder_id: Some(cat_id),
                    recursive: true,
                    collapse_series: true,
                    ..Default::default()
                },
                &thumbs_dir,
            )
            .unwrap();
        assert!(res_cat.subfolders.is_empty());
        assert_eq!(res_cat.series_cards.len(), 1);
        assert_eq!(res_cat.series_cards[0].folder_id, series_id);
        assert_eq!(res_cat.series_cards[0].episode_count, 2);
        let mut file_names: Vec<&str> = res_cat.files.iter().map(|f| f.filename.as_str()).collect();
        file_names.sort();
        assert_eq!(file_names, vec!["direct.mp4", "nested.mp4"]);

        // Parent folder (recursive + uncollapsed): all 4 files flattened, no series cards or subfolders
        let res_cat_flat = db
            .browse(
                &FileFilter {
                    root_id: Some(scan.root_id),
                    folder_id: Some(cat_id),
                    recursive: true,
                    collapse_series: false,
                    ..Default::default()
                },
                &thumbs_dir,
            )
            .unwrap();
        assert!(res_cat_flat.subfolders.is_empty());
        assert!(res_cat_flat.series_cards.is_empty());
        assert_eq!(res_cat_flat.files.len(), 4);

        let direct = res_cat_flat
            .files
            .iter()
            .find(|f| f.filename == "direct.mp4")
            .unwrap();
        assert_eq!(direct.series_folder_id, None);
        assert_eq!(direct.series_name, None);

        let nested = res_cat_flat
            .files
            .iter()
            .find(|f| f.filename == "nested.mp4")
            .unwrap();
        assert_eq!(nested.series_folder_id, None);
        assert_eq!(nested.series_name, None);

        let ep01 = res_cat_flat
            .files
            .iter()
            .find(|f| f.filename == "ep01.mp4")
            .unwrap();
        assert_eq!(ep01.series_folder_id, Some(series_id));
        assert_eq!(ep01.series_name.as_deref(), Some("series_x"));

        let ep01_by_id = db.get_file_by_id(ep01.id, &thumbs_dir).unwrap().unwrap();
        assert_eq!(ep01_by_id.series_folder_id, Some(series_id));
        assert_eq!(ep01_by_id.series_name.as_deref(), Some("series_x"));

        // Entering the series folder shows its nested episodes flattened
        let res_series = db
            .browse(
                &FileFilter {
                    root_id: Some(scan.root_id),
                    folder_id: Some(series_id),
                    recursive: true,
                    collapse_series: true,
                    ..Default::default()
                },
                &thumbs_dir,
            )
            .unwrap();
        assert!(res_series.subfolders.is_empty());
        assert!(res_series.series_cards.is_empty());
        assert_eq!(res_series.files.len(), 2);

        // Entering a non-series subfolder inside a series must NOT collapse back into its ancestor series
        let res_season = db
            .browse(
                &FileFilter {
                    root_id: Some(scan.root_id),
                    folder_id: Some(season_id),
                    recursive: true,
                    collapse_series: true,
                    ..Default::default()
                },
                &thumbs_dir,
            )
            .unwrap();
        assert!(res_season.subfolders.is_empty());
        assert!(res_season.series_cards.is_empty());
        assert_eq!(res_season.files.len(), 2);
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn duration_filter_uses_total_duration_for_series_and_file_duration_for_standalone() {
    let uniq = format!(
        "mtag_test_dur_filter_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let base = std::env::temp_dir().join(&uniq);
    let lib_dir = base.join("library");
    let thumbs_dir = base.join("thumbs");
    let db_path = base.join("mtag.sqlite");
    std::fs::create_dir_all(&lib_dir).unwrap();
    std::fs::create_dir_all(&thumbs_dir).unwrap();

    let db = Database::open(&db_path).unwrap();
    let root_id = db
        .add_or_get_root(&lib_dir.to_string_lossy(), Some("library"))
        .unwrap()
        .id;
    let root_folder_id = db.ensure_folder(root_id, None, "", "library").unwrap();
    let series_long_id = db
        .ensure_folder(root_id, Some(root_folder_id), "series_long", "series_long")
        .unwrap();
    let series_short_id = db
        .ensure_folder(root_id, Some(root_folder_id), "series_short", "series_short")
        .unwrap();
    let series_nested_id = db
        .ensure_folder(root_id, Some(root_folder_id), "series_nested", "series_nested")
        .unwrap();
    let season1_id = db
        .ensure_folder(
            root_id,
            Some(series_nested_id),
            "series_nested/season_1",
            "season_1",
        )
        .unwrap();
    let season2_id = db
        .ensure_folder(
            root_id,
            Some(series_nested_id),
            "series_nested/season_2",
            "season_2",
        )
        .unwrap();
    let series_images_id = db
        .ensure_folder(root_id, Some(root_folder_id), "series_images", "series_images")
        .unwrap();

    db.set_folder_series(series_long_id, true).unwrap();
    db.set_folder_series(series_short_id, true).unwrap();
    db.set_folder_series(series_nested_id, true).unwrap();
    db.set_folder_series(season1_id, false).unwrap();
    db.set_folder_series(season2_id, false).unwrap();
    db.set_folder_series(series_images_id, true).unwrap();

    db.add_folder_tags(series_long_id, &["genre:drama".to_string()], "manual")
        .unwrap();
    db.add_folder_tags(series_short_id, &["genre:comedy".to_string()], "manual")
        .unwrap();

    let add_file = |folder_id: i64, rel: &str, name: &str, media_type: &str, dur: Option<f64>| {
        let ext = name.rsplit('.').next().unwrap_or("mp4");
        db.upsert_file(&UpsertFileInput {
            root_id,
            folder_id,
            rel_path: rel.to_string(),
            filename: name.to_string(),
            ext: ext.to_string(),
            media_type: media_type.to_string(),
            size: 1024,
            mtime: 1000,
            md5: None,
            quick_hash: None,
            width: Some(1920),
            height: Some(1080),
            duration_sec: dur,
            video_codec: None,
            audio_codec: None,
            episode_num: None,
        })
        .unwrap()
    };

    // Standalone files: 120s, 900s, 3600s, plus an image with no duration
    add_file(root_folder_id, "short_clip.mp4", "short_clip.mp4", "video", Some(120.0));
    add_file(root_folder_id, "mid_clip.mp4", "mid_clip.mp4", "video", Some(900.0));
    add_file(root_folder_id, "long_movie.mp4", "long_movie.mp4", "video", Some(3600.0));
    add_file(root_folder_id, "poster.jpg", "poster.jpg", "image", None);

    // series_long: 3 episodes (400s + 600s + 800s = 1800s total)
    add_file(series_long_id, "series_long/ep01.mp4", "ep01.mp4", "video", Some(400.0));
    add_file(series_long_id, "series_long/ep02.mp4", "ep02.mp4", "video", Some(600.0));
    add_file(series_long_id, "series_long/ep03.mp4", "ep03.mp4", "video", Some(800.0));

    // series_short: 2 episodes x 100s = 200s total
    add_file(series_short_id, "series_short/ep01.mp4", "ep01.mp4", "video", Some(100.0));
    add_file(series_short_id, "series_short/ep02.mp4", "ep02.mp4", "video", Some(100.0));

    // series_nested: season_1 (2 x 500s) + season_2 (2 x 500s) = 2000s total
    add_file(season1_id, "series_nested/season_1/ep01.mp4", "ep01.mp4", "video", Some(500.0));
    add_file(season1_id, "series_nested/season_1/ep02.mp4", "ep02.mp4", "video", Some(500.0));
    add_file(season2_id, "series_nested/season_2/ep01.mp4", "ep01.mp4", "video", Some(500.0));
    add_file(season2_id, "series_nested/season_2/ep02.mp4", "ep02.mp4", "video", Some(500.0));

    // series_images: no duration
    add_file(series_images_id, "series_images/img01.jpg", "img01.jpg", "image", None);

    // 1. Collapsed browse with min=1500s: matches long_movie (3600s), series_long (1800s), series_nested (2000s)
    let res = db
        .browse(
            &FileFilter {
                root_id: Some(root_id),
                recursive: true,
                collapse_series: true,
                min_duration_sec: Some(1500.0),
                ..Default::default()
            },
            &thumbs_dir,
        )
        .unwrap();
    // Duration bounds stay at full pre-duration-filter range (short_clip 120s .. long_movie 3600s)
    assert_eq!(res.duration_min_sec, Some(120.0));
    assert_eq!(res.duration_max_sec, Some(3600.0));
    let series_ids: HashSet<i64> = res.series_cards.iter().map(|s| s.folder_id).collect();
    assert_eq!(series_ids, HashSet::from([series_long_id, series_nested_id]));
    let file_names: Vec<&str> = res.files.iter().map(|f| f.filename.as_str()).collect();
    assert_eq!(file_names, vec!["long_movie.mp4"]);
    // Facets exclude series_short's genre:comedy because series_short (200s) was filtered out
    let facet_fulls: HashSet<&str> = res.facets.iter().map(|f| f.full.as_str()).collect();
    assert!(facet_fulls.contains("genre:drama"));
    assert!(!facet_fulls.contains("genre:comedy"));

    // 1b. Filtering by a tag in collapsed mode narrows bounds to that tag's series total (1800s)
    let res_drama = db
        .browse(
            &FileFilter {
                root_id: Some(root_id),
                recursive: true,
                collapse_series: true,
                tags_all: vec!["genre:drama".to_string()],
                ..Default::default()
            },
            &thumbs_dir,
        )
        .unwrap();
    assert_eq!(res_drama.duration_min_sec, Some(1800.0));
    assert_eq!(res_drama.duration_max_sec, Some(1800.0));

    // 1c. Image-only folder reports None bounds
    let res_images = db
        .browse(
            &FileFilter {
                root_id: Some(root_id),
                folder_id: Some(series_images_id),
                recursive: true,
                collapse_series: true,
                ..Default::default()
            },
            &thumbs_dir,
        )
        .unwrap();
    assert_eq!(res_images.duration_min_sec, None);
    assert_eq!(res_images.duration_max_sec, None);

    // 2. Max duration filter (<= 300s) when collapsed: excludes images, includes short_clip (120s) & series_short (200s)
    let res_short = db
        .browse(
            &FileFilter {
                root_id: Some(root_id),
                recursive: true,
                collapse_series: true,
                max_duration_sec: Some(300.0),
                ..Default::default()
            },
            &thumbs_dir,
        )
        .unwrap();
    let short_series: Vec<i64> = res_short.series_cards.iter().map(|s| s.folder_id).collect();
    assert_eq!(short_series, vec![series_short_id]);
    let short_files: Vec<&str> = res_short.files.iter().map(|f| f.filename.as_str()).collect();
    assert_eq!(short_files, vec!["short_clip.mp4"]);

    // 3. Uncollapsed browse uses each file's own duration (and per-file bounds 100s .. 3600s)
    let res_flat = db
        .browse(
            &FileFilter {
                root_id: Some(root_id),
                recursive: true,
                collapse_series: false,
                min_duration_sec: Some(550.0),
                max_duration_sec: Some(950.0),
                ..Default::default()
            },
            &thumbs_dir,
        )
        .unwrap();
    assert!(res_flat.series_cards.is_empty());
    assert_eq!(res_flat.duration_min_sec, Some(100.0));
    assert_eq!(res_flat.duration_max_sec, Some(3600.0));
    // Matches mid_clip (900s) + series_long/ep02 (600s) + series_long/ep03 (800s)
    let mut flat_rels: Vec<&str> = res_flat.files.iter().map(|f| f.rel_path.as_str()).collect();
    flat_rels.sort();
    assert_eq!(
        flat_rels,
        vec!["mid_clip.mp4", "series_long/ep02.mp4", "series_long/ep03.mp4"]
    );

    // 4. Inside a series folder, episodes are uncollapsed so each episode uses its own duration
    let res_in_series = db
        .browse(
            &FileFilter {
                root_id: Some(root_id),
                folder_id: Some(series_long_id),
                recursive: true,
                collapse_series: true,
                min_duration_sec: Some(500.0),
                ..Default::default()
            },
            &thumbs_dir,
        )
        .unwrap();
    assert_eq!(res_in_series.duration_min_sec, Some(400.0));
    assert_eq!(res_in_series.duration_max_sec, Some(800.0));
    let mut in_series_names: Vec<&str> = res_in_series
        .files
        .iter()
        .map(|f| f.filename.as_str())
        .collect();
    in_series_names.sort();
    assert_eq!(in_series_names, vec!["ep02.mp4", "ep03.mp4"]);

    // 5. Inverted bounds (min > max) return empty cleanly
    let res_empty = db
        .browse(
            &FileFilter {
                root_id: Some(root_id),
                recursive: true,
                collapse_series: true,
                min_duration_sec: Some(2000.0),
                max_duration_sec: Some(1000.0),
                ..Default::default()
            },
            &thumbs_dir,
        )
        .unwrap();
    assert!(res_empty.series_cards.is_empty());
    assert!(res_empty.files.is_empty());

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn inherited_tag_delete_minimal_cover_and_folder_scope() {
    let uniq = format!(
        "mtag_test_inh_del_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let base = std::env::temp_dir().join(&uniq);
    let lib_dir = base.join("library");
    let thumbs_dir = base.join("thumbs");
    let db_path = base.join("mtag.sqlite");
    std::fs::create_dir_all(&lib_dir).unwrap();
    std::fs::create_dir_all(&thumbs_dir).unwrap();

    let mut db = Database::open(&db_path).unwrap();
    let root_id = db
        .add_or_get_root(&lib_dir.to_string_lossy(), Some("library"))
        .unwrap()
        .id;
    let root_fid = db.ensure_folder(root_id, None, "", "library").unwrap();
    let folder_a = db.ensure_folder(root_id, Some(root_fid), "folder_a", "folder_a").unwrap();
    let folder_b = db.ensure_folder(root_id, Some(folder_a), "folder_a/folder_b", "folder_b").unwrap();
    let folder_c = db.ensure_folder(root_id, Some(folder_a), "folder_a/folder_c", "folder_c").unwrap();
    let folder_c_deep = db
        .ensure_folder(root_id, Some(folder_c), "folder_a/folder_c/deep", "deep")
        .unwrap();
    let folder_d = db
        .ensure_folder(root_id, Some(folder_b), "folder_a/folder_b/folder_d", "folder_d")
        .unwrap();

    let add_file = |db: &Database, folder_id: i64, rel: &str, name: &str| {
        db.upsert_file(&UpsertFileInput {
            root_id,
            folder_id,
            rel_path: rel.to_string(),
            filename: name.to_string(),
            ext: "mp4".to_string(),
            media_type: "video".to_string(),
            size: 1024,
            mtime: 1000,
            md5: None,
            quick_hash: None,
            width: Some(1920),
            height: Some(1080),
            duration_sec: Some(60.0),
            video_codec: None,
            audio_codec: None,
            episode_num: None,
        })
        .unwrap()
    };

    let f_direct = add_file(&db, folder_a, "folder_a/direct.mp4", "direct.mp4");
    let f_target = add_file(&db, folder_b, "folder_a/folder_b/target.mp4", "target.mp4");
    let f_sibling = add_file(&db, folder_b, "folder_a/folder_b/sibling.mp4", "sibling.mp4");
    let f_deep = add_file(&db, folder_c_deep, "folder_a/folder_c/deep/deep.mp4", "deep.mp4");
    let f_d = add_file(&db, folder_d, "folder_a/folder_b/folder_d/d.mp4", "d.mp4");

    let tag_ids = db
        .add_folder_tags(folder_a, &["topic:alpha".to_string(), "mood:calm".to_string()], "manual")
        .unwrap();
    let topic_tag_id = tag_ids[0];
    let mood_tag_id = tag_ids[1];

    // 1. Delete topic:alpha with scope="item" on f_target -> minimal cover push-down
    db.apply_inherited_tag_action(&InheritedTagActionRequest {
        target_type: "file".to_string(),
        target_id: f_target,
        source_folder_id: folder_a,
        tag_id: topic_tag_id,
        scope: "item".to_string(),
        new_value: None,
        source: "manual".to_string(),
    })
    .unwrap();

    // Target file must NOT have topic:alpha anymore, but still inherits mood:calm
    let target_entry = db.get_file_by_id(f_target, &thumbs_dir).unwrap().unwrap();
    assert!(!target_entry.tags.iter().any(|t| t.full == "topic:alpha"));
    assert!(target_entry.tags.iter().any(|t| t.full == "mood:calm" && t.inherited));

    // Direct sibling files & sibling folders keep topic:alpha via minimal cover
    let direct_entry = db.get_file_by_id(f_direct, &thumbs_dir).unwrap().unwrap();
    assert!(direct_entry.tags.iter().any(|t| t.full == "topic:alpha" && !t.inherited));

    let sibling_entry = db.get_file_by_id(f_sibling, &thumbs_dir).unwrap().unwrap();
    assert!(sibling_entry.tags.iter().any(|t| t.full == "topic:alpha" && !t.inherited));

    // deep.mp4 inherits from folder_c (NOT directly tagged on deep_folder or deep.mp4!)
    let deep_entry = db.get_file_by_id(f_deep, &thumbs_dir).unwrap().unwrap();
    let deep_topic = deep_entry.tags.iter().find(|t| t.full == "topic:alpha").unwrap();
    assert!(deep_topic.inherited);
    assert_eq!(deep_topic.inherited_from_folder_id, Some(folder_c));

    // d.mp4 inherits from folder_d (NOT directly tagged on d.mp4!)
    let d_entry = db.get_file_by_id(f_d, &thumbs_dir).unwrap().unwrap();
    let d_topic = d_entry.tags.iter().find(|t| t.full == "topic:alpha").unwrap();
    assert!(d_topic.inherited);
    assert_eq!(d_topic.inherited_from_folder_id, Some(folder_d));

    // folder_a and folder_b no longer own topic:alpha; folder_c and folder_d own it directly
    let folders = db.list_folder_tree(Some(root_id)).unwrap();
    let by_id = |id: i64| folders.iter().find(|f| f.id == id).unwrap();
    assert!(!by_id(folder_a).tags.iter().any(|t| t.full == "topic:alpha"));
    assert!(!by_id(folder_b).tags.iter().any(|t| t.full == "topic:alpha"));
    assert!(by_id(folder_c).tags.iter().any(|t| t.full == "topic:alpha" && !t.inherited));
    assert!(by_id(folder_c_deep).tags.iter().any(|t| t.full == "topic:alpha" && t.inherited));
    assert!(by_id(folder_d).tags.iter().any(|t| t.full == "topic:alpha" && !t.inherited));

    // 2. Delete mood:calm with scope="folder" -> removes from folder_a and all descendants
    db.apply_inherited_tag_action(&InheritedTagActionRequest {
        target_type: "file".to_string(),
        target_id: f_target,
        source_folder_id: folder_a,
        tag_id: mood_tag_id,
        scope: "folder".to_string(),
        new_value: None,
        source: "manual".to_string(),
    })
    .unwrap();

    for fid in [f_direct, f_target, f_sibling, f_deep, f_d] {
        let entry = db.get_file_by_id(fid, &thumbs_dir).unwrap().unwrap();
        assert!(!entry.tags.iter().any(|t| t.full == "mood:calm"));
    }

    let check = db.check_library(Some(root_id), false).unwrap();
    assert_eq!(check.error_count, 0);
    assert_eq!(check.warning_count, 0);

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn inherited_single_select_switch_and_conflict_prevention() {
    let uniq = format!(
        "mtag_test_single_inh_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let base = std::env::temp_dir().join(&uniq);
    let lib_dir = base.join("library");
    let thumbs_dir = base.join("thumbs");
    let db_path = base.join("mtag.sqlite");
    std::fs::create_dir_all(&lib_dir).unwrap();
    std::fs::create_dir_all(&thumbs_dir).unwrap();

    let mut db = Database::open(&db_path).unwrap();
    let root_id = db
        .add_or_get_root(&lib_dir.to_string_lossy(), Some("library"))
        .unwrap()
        .id;
    db.upsert_root_rule(
        root_id,
        "quality",
        true,
        true,
        &["low".to_string(), "normal".to_string(), "high".to_string()],
    )
    .unwrap();

    let root_fid = db.ensure_folder(root_id, None, "", "library").unwrap();
    let folder_a = db.ensure_folder(root_id, Some(root_fid), "folder_a", "folder_a").unwrap();
    let folder_b = db.ensure_folder(root_id, Some(folder_a), "folder_a/folder_b", "folder_b").unwrap();
    let folder_c = db.ensure_folder(root_id, Some(folder_a), "folder_a/folder_c", "folder_c").unwrap();
    let folder_x = db.ensure_folder(root_id, Some(root_fid), "folder_x", "folder_x").unwrap();
    let folder_x_sub = db
        .ensure_folder(root_id, Some(folder_x), "folder_x/sub", "sub")
        .unwrap();

    let add_file = |db: &Database, folder_id: i64, rel: &str, name: &str| {
        db.upsert_file(&UpsertFileInput {
            root_id,
            folder_id,
            rel_path: rel.to_string(),
            filename: name.to_string(),
            ext: "mp4".to_string(),
            media_type: "video".to_string(),
            size: 1024,
            mtime: 1000,
            md5: None,
            quick_hash: None,
            width: Some(1920),
            height: Some(1080),
            duration_sec: Some(60.0),
            video_codec: None,
            audio_codec: None,
            episode_num: None,
        })
        .unwrap()
    };

    let f_a = add_file(&db, folder_a, "folder_a/a.mp4", "a.mp4");
    let f_b1 = add_file(&db, folder_b, "folder_a/folder_b/b1.mp4", "b1.mp4");
    let f_b2 = add_file(&db, folder_b, "folder_a/folder_b/b2.mp4", "b2.mp4");
    let f_c1 = add_file(&db, folder_c, "folder_a/folder_c/c1.mp4", "c1.mp4");
    let f_x = add_file(&db, folder_x_sub, "folder_x/sub/x.mp4", "x.mp4");

    // Adding two values of a single-select dimension at once must fail
    assert!(
        db.add_folder_tags(
            folder_a,
            &["quality:normal".to_string(), "quality:high".to_string()],
            "manual"
        )
        .is_err()
    );

    let normal_tag_id = db
        .add_folder_tags(folder_a, &["quality:normal".to_string()], "manual")
        .unwrap()[0];

    // Conflict prevention: child file / subfolder / same folder cannot add another or duplicate single-select value
    assert!(db.add_file_tags(f_b1, &["quality:high".to_string()], "manual").is_err());
    assert!(db.add_file_tags(f_b1, &["quality:normal".to_string()], "manual").is_err());
    assert!(db.add_folder_tags(folder_b, &["quality:high".to_string()], "manual").is_err());
    assert!(db.add_folder_tags(folder_a, &["quality:high".to_string()], "manual").is_err());
    assert!(
        db.apply_batch(&BatchOp {
            folder_tags: vec![],
            file_tags: vec![BatchFileTagOp {
                file_id: f_b1,
                add: vec!["quality:high".to_string()],
                remove: vec![],
                source: "manual".to_string(),
            }],
        })
        .is_err()
    );

    // Conflict prevention: parent folder cannot receive single-select tag when descendant file/folder has one
    db.add_file_tags(f_x, &["quality:low".to_string()], "manual").unwrap();
    assert!(db.add_folder_tags(folder_x_sub, &["quality:normal".to_string()], "manual").is_err());
    assert!(db.add_folder_tags(folder_x, &["quality:normal".to_string()], "manual").is_err());

    // 1. Switch inherited single-select tag on folder_b with scope="folder" -> updates folder_a
    db.apply_inherited_tag_action(&InheritedTagActionRequest {
        target_type: "folder".to_string(),
        target_id: folder_b,
        source_folder_id: folder_a,
        tag_id: normal_tag_id,
        scope: "folder".to_string(),
        new_value: Some("high".to_string()),
        source: "manual".to_string(),
    })
    .unwrap();

    for fid in [f_a, f_b1, f_b2, f_c1] {
        let entry = db.get_file_by_id(fid, &thumbs_dir).unwrap().unwrap();
        let q = entry.tags.iter().find(|t| t.dimension == "quality").unwrap();
        assert_eq!(q.name, "high");
        assert!(q.inherited);
        assert_eq!(q.inherited_from_folder_id, Some(folder_a));
    }
    let high_tag_id = db
        .get_file_by_id(f_b1, &thumbs_dir)
        .unwrap()
        .unwrap()
        .tags
        .iter()
        .find(|t| t.full == "quality:high")
        .unwrap()
        .id;

    // 2. Switch inherited single-select tag on subfolder folder_b with scope="item" -> minimal cover split
    db.apply_inherited_tag_action(&InheritedTagActionRequest {
        target_type: "folder".to_string(),
        target_id: folder_b,
        source_folder_id: folder_a,
        tag_id: high_tag_id,
        scope: "item".to_string(),
        new_value: Some("low".to_string()),
        source: "manual".to_string(),
    })
    .unwrap();

    // folder_b owns quality:low; b1 & b2 inherit quality:low from folder_b
    for fid in [f_b1, f_b2] {
        let entry = db.get_file_by_id(fid, &thumbs_dir).unwrap().unwrap();
        let q = entry.tags.iter().find(|t| t.dimension == "quality").unwrap();
        assert_eq!(q.name, "low");
        assert!(q.inherited);
        assert_eq!(q.inherited_from_folder_id, Some(folder_b));
    }
    // folder_c owns quality:high; c1 inherits quality:high from folder_c
    let c1_entry = db.get_file_by_id(f_c1, &thumbs_dir).unwrap().unwrap();
    let c1_q = c1_entry.tags.iter().find(|t| t.dimension == "quality").unwrap();
    assert_eq!(c1_q.name, "high");
    assert!(c1_q.inherited);
    assert_eq!(c1_q.inherited_from_folder_id, Some(folder_c));
    // f_a directly owns quality:high
    let a_entry = db.get_file_by_id(f_a, &thumbs_dir).unwrap().unwrap();
    let a_q = a_entry.tags.iter().find(|t| t.dimension == "quality").unwrap();
    assert_eq!(a_q.name, "high");
    assert!(!a_q.inherited);

    // 3. Switch inherited single-select tag on f_b1 with scope="item" -> splits folder_b
    let low_tag_id = db
        .get_file_by_id(f_b1, &thumbs_dir)
        .unwrap()
        .unwrap()
        .tags
        .iter()
        .find(|t| t.full == "quality:low")
        .unwrap()
        .id;
    db.apply_inherited_tag_action(&InheritedTagActionRequest {
        target_type: "file".to_string(),
        target_id: f_b1,
        source_folder_id: folder_b,
        tag_id: low_tag_id,
        scope: "item".to_string(),
        new_value: Some("normal".to_string()),
        source: "manual".to_string(),
    })
    .unwrap();

    let b1_entry = db.get_file_by_id(f_b1, &thumbs_dir).unwrap().unwrap();
    assert!(b1_entry.tags.iter().any(|t| t.full == "quality:normal" && !t.inherited));
    assert_eq!(
        b1_entry.tags.iter().filter(|t| t.dimension == "quality").count(),
        1
    );
    let b2_entry = db.get_file_by_id(f_b2, &thumbs_dir).unwrap().unwrap();
    assert!(b2_entry.tags.iter().any(|t| t.full == "quality:low" && !t.inherited));

    // Entire library passes check with 0 errors and 0 warnings!
    let check = db.check_library(Some(root_id), false).unwrap();
    assert_eq!(check.error_count, 0);
    assert_eq!(check.warning_count, 0);

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn sort_by_name_groups_series_by_series_name_then_filename() {
    let uniq = format!(
        "mtag_test_name_sort_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let base = std::env::temp_dir().join(&uniq);
    let lib_dir = base.join("library");
    let thumbs_dir = base.join("thumbs");
    let db_path = base.join("mtag.sqlite");
    std::fs::create_dir_all(&lib_dir).unwrap();
    std::fs::create_dir_all(&thumbs_dir).unwrap();

    let db = Database::open(&db_path).unwrap();
    let root_id = db
        .add_or_get_root(&lib_dir.to_string_lossy(), Some("library"))
        .unwrap()
        .id;
    let root_folder = db.ensure_folder(root_id, None, "", "library").unwrap();

    // Two top-level series, a non-series subfolder, and two distinct series sharing the same name
    let series_alpha = db
        .ensure_folder(root_id, Some(root_folder), "alpha_series", "alpha_series")
        .unwrap();
    let series_gamma = db
        .ensure_folder(root_id, Some(root_folder), "gamma_series", "gamma_series")
        .unwrap();
    let gamma_s1 = db
        .ensure_folder(
            root_id,
            Some(series_gamma),
            "gamma_series/season_1",
            "season_1",
        )
        .unwrap();
    let plain_sub = db
        .ensure_folder(root_id, Some(root_folder), "misc_folder", "misc_folder")
        .unwrap();
    let dup_parent_a = db
        .ensure_folder(root_id, Some(root_folder), "group_1", "group_1")
        .unwrap();
    let dup_parent_b = db
        .ensure_folder(root_id, Some(root_folder), "group_2", "group_2")
        .unwrap();
    let dup_series_1 = db
        .ensure_folder(root_id, Some(dup_parent_a), "group_1/delta_series", "delta_series")
        .unwrap();
    let dup_series_2 = db
        .ensure_folder(root_id, Some(dup_parent_b), "group_2/delta_series", "delta_series")
        .unwrap();

    db.set_folder_series(series_alpha, true).unwrap();
    db.set_folder_series(series_gamma, true).unwrap();
    db.set_folder_series(gamma_s1, false).unwrap();
    db.set_folder_series(plain_sub, false).unwrap();
    db.set_folder_series(dup_series_1, true).unwrap();
    db.set_folder_series(dup_series_2, true).unwrap();

    let add_file = |folder_id: i64, rel: &str, name: &str| {
        db.upsert_file(&UpsertFileInput {
            root_id,
            folder_id,
            rel_path: rel.to_string(),
            filename: name.to_string(),
            ext: "mp4".to_string(),
            media_type: "video".to_string(),
            size: 1024,
            mtime: 1000,
            md5: None,
            quick_hash: None,
            width: Some(1920),
            height: Some(1080),
            duration_sec: Some(60.0),
            video_codec: None,
            audio_codec: None,
            episode_num: None,
        })
        .unwrap()
    };

    // Standalone files
    add_file(root_folder, "beta_movie.mp4", "beta_movie.mp4");
    add_file(plain_sub, "misc_folder/zeta_clip.mp4", "zeta_clip.mp4");

    // alpha_series: includes natural numbers and mixed filenames (a_2 vs b_1 to verify filename order)
    add_file(series_alpha, "alpha_series/10.mp4", "10.mp4");
    add_file(series_alpha, "alpha_series/2.mp4", "2.mp4");
    add_file(series_alpha, "alpha_series/1.mp4", "1.mp4");
    add_file(series_alpha, "alpha_series/b_1.mp4", "b_1.mp4");
    add_file(series_alpha, "alpha_series/a_2.mp4", "a_2.mp4");

    // gamma_series (including nested non-series subfolder season_1)
    add_file(gamma_s1, "gamma_series/season_1/ep10.mp4", "ep10.mp4");
    add_file(gamma_s1, "gamma_series/season_1/ep2.mp4", "ep2.mp4");
    add_file(series_gamma, "gamma_series/ep1.mp4", "ep1.mp4");

    // Two separate series both named "delta_series"
    add_file(dup_series_1, "group_1/delta_series/2.mp4", "2.mp4");
    add_file(dup_series_1, "group_1/delta_series/1.mp4", "1.mp4");
    add_file(dup_series_2, "group_2/delta_series/1.mp4", "1.mp4");

    // 1. Uncollapsed sort by name (ASC):
    //    alpha_series -> beta_movie.mp4 -> group_1/delta_series -> group_2/delta_series -> gamma_series -> zeta_clip.mp4
    let res_asc = db
        .browse(
            &FileFilter {
                root_id: Some(root_id),
                recursive: true,
                collapse_series: false,
                sort_by: Some("name".to_string()),
                sort_dir: Some("asc".to_string()),
                ..Default::default()
            },
            &thumbs_dir,
        )
        .unwrap();
    let rels_asc: Vec<&str> = res_asc.files.iter().map(|f| f.rel_path.as_str()).collect();
    assert_eq!(
        rels_asc,
        vec![
            "alpha_series/1.mp4",
            "alpha_series/2.mp4",
            "alpha_series/10.mp4",
            "alpha_series/a_2.mp4",
            "alpha_series/b_1.mp4",
            "beta_movie.mp4",
            "group_1/delta_series/1.mp4",
            "group_1/delta_series/2.mp4",
            "group_2/delta_series/1.mp4",
            "gamma_series/ep1.mp4",
            "gamma_series/season_1/ep2.mp4",
            "gamma_series/season_1/ep10.mp4",
            "misc_folder/zeta_clip.mp4",
        ]
    );

    // 2. Uncollapsed sort by name (DESC) is the exact reverse
    let res_desc = db
        .browse(
            &FileFilter {
                root_id: Some(root_id),
                recursive: true,
                collapse_series: false,
                sort_by: Some("name".to_string()),
                sort_dir: Some("desc".to_string()),
                ..Default::default()
            },
            &thumbs_dir,
        )
        .unwrap();
    let rels_desc: Vec<&str> = res_desc.files.iter().map(|f| f.rel_path.as_str()).collect();
    let mut expected_desc = rels_asc.clone();
    expected_desc.reverse();
    assert_eq!(rels_desc, expected_desc);

    // 3. Inside a single series folder, sort by name sorts by filename (ASC & DESC)
    let res_inside_asc = db
        .browse(
            &FileFilter {
                root_id: Some(root_id),
                folder_id: Some(series_alpha),
                recursive: true,
                collapse_series: true,
                sort_by: Some("name".to_string()),
                sort_dir: Some("asc".to_string()),
                ..Default::default()
            },
            &thumbs_dir,
        )
        .unwrap();
    let names_inside_asc: Vec<&str> = res_inside_asc
        .files
        .iter()
        .map(|f| f.filename.as_str())
        .collect();
    assert_eq!(
        names_inside_asc,
        vec!["1.mp4", "2.mp4", "10.mp4", "a_2.mp4", "b_1.mp4"]
    );

    // 4. Episode sort also groups by series name first, then sorts by episode number within each series
    let res_ep = db
        .browse(
            &FileFilter {
                root_id: Some(root_id),
                recursive: true,
                collapse_series: false,
                sort_by: Some("episode".to_string()),
                sort_dir: Some("asc".to_string()),
                ..Default::default()
            },
            &thumbs_dir,
        )
        .unwrap();
    let rels_ep: Vec<&str> = res_ep.files.iter().map(|f| f.rel_path.as_str()).collect();
    assert_eq!(
        rels_ep,
        vec![
            "alpha_series/1.mp4",
            "alpha_series/b_1.mp4",
            "alpha_series/2.mp4",
            "alpha_series/a_2.mp4",
            "alpha_series/10.mp4",
            "beta_movie.mp4",
            "group_1/delta_series/1.mp4",
            "group_1/delta_series/2.mp4",
            "group_2/delta_series/1.mp4",
            "gamma_series/ep1.mp4",
            "gamma_series/season_1/ep2.mp4",
            "gamma_series/season_1/ep10.mp4",
            "misc_folder/zeta_clip.mp4",
        ]
    );

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn rename_and_delete_root_tag_are_root_scoped_and_handle_merge_and_rules() {
    let uniq = format!(
        "mtag_test_root_tag_ops_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let base = std::env::temp_dir().join(&uniq);
    std::fs::create_dir_all(&base).unwrap();
    let db_path = base.join("mtag.sqlite");
    let thumbs_dir = base.join("thumbs");
    std::fs::create_dir_all(&thumbs_dir).unwrap();

    let mut db = Database::open(&db_path).unwrap();
    let root_a = db.add_or_get_root("/virtual/lib_a", Some("LibA")).unwrap().id;
    let root_b = db.add_or_get_root("/virtual/lib_b", Some("LibB")).unwrap().id;

    let root_a_dir = db.ensure_folder(root_a, None, "", "LibA").unwrap();
    let folder_a = db.ensure_folder(root_a, Some(root_a_dir), "album_a", "album_a").unwrap();
    let root_b_dir = db.ensure_folder(root_b, None, "", "LibB").unwrap();
    let folder_b = db.ensure_folder(root_b, Some(root_b_dir), "album_b", "album_b").unwrap();

    let insert_clip = |db: &Database, root_id: i64, folder_id: i64, rel: &str, name: &str| {
        db.upsert_file(&UpsertFileInput {
            root_id,
            folder_id,
            rel_path: rel.to_string(),
            filename: name.to_string(),
            ext: "mp4".to_string(),
            media_type: "video".to_string(),
            size: 1024,
            mtime: 100,
            md5: None,
            quick_hash: None,
            width: Some(1920),
            height: Some(1080),
            duration_sec: Some(60.0),
            video_codec: Some("h264".to_string()),
            audio_codec: Some("aac".to_string()),
            episode_num: None,
        })
        .unwrap()
    };

    let fa1 = insert_clip(&db, root_a, folder_a, "album_a/clip_1.mp4", "clip_1.mp4");
    let fa2 = insert_clip(&db, root_a, root_a_dir, "clip_2.mp4", "clip_2.mp4");
    let fa3 = insert_clip(&db, root_a, root_a_dir, "clip_3.mp4", "clip_3.mp4");
    let fb1 = insert_clip(&db, root_b, folder_b, "album_b/clip_1.mp4", "clip_1.mp4");

    // Configure validation rule on root_a and root_b
    db.upsert_root_rule(
        root_a,
        "quality",
        true,
        true,
        &["standard".to_string(), "high".to_string()],
    )
    .unwrap();
    db.upsert_root_rule(
        root_b,
        "quality",
        true,
        true,
        &["standard".to_string(), "high".to_string()],
    )
    .unwrap();

    // Attach shared tags across both roots
    db.add_folder_tags(
        folder_a,
        &["genre:draft".to_string(), "quality:standard".to_string()],
        "manual",
    )
    .unwrap();
    db.add_file_tags(fa2, &["genre:draft".to_string(), "topic:alpha".to_string()], "manual")
        .unwrap();
    db.add_file_tags(fa3, &["topic:alpha".to_string()], "manual").unwrap();
    db.add_file_tags(fa3, &["topic:beta".to_string()], "ai").unwrap();

    db.add_folder_tags(
        folder_b,
        &["genre:draft".to_string(), "quality:standard".to_string()],
        "manual",
    )
    .unwrap();
    db.add_file_tags(fb1, &["topic:alpha".to_string()], "manual").unwrap();

    // 1. Rename genre:draft -> genre:final in root_a only
    let tags_a = db.list_tags_with_counts(Some(root_a)).unwrap();
    let draft_id = tags_a.iter().find(|t| t.full == "genre:draft").unwrap().id;
    let res = db.rename_root_tag(root_a, draft_id, "genre:final").unwrap();
    assert_eq!(res.old_full, "genre:draft");
    assert_eq!(res.new_full.as_deref(), Some("genre:final"));
    assert_eq!(res.files_updated, 1);
    assert_eq!(res.folders_updated, 1);
    assert!(!res.merged);

    let tags_a_after = db.list_tags_with_counts(Some(root_a)).unwrap();
    assert!(!tags_a_after.iter().any(|t| t.full == "genre:draft"));
    let final_tag = tags_a_after.iter().find(|t| t.full == "genre:final").unwrap();
    assert_eq!(final_tag.file_count, 2); // fa1 (inherited) + fa2 (direct)

    // root_b must remain completely untouched
    let tags_b_after = db.list_tags_with_counts(Some(root_b)).unwrap();
    assert!(tags_b_after.iter().any(|t| t.full == "genre:draft"));
    assert!(!tags_b_after.iter().any(|t| t.full == "genre:final"));

    // 2. Rename quality:standard -> quality:normal in root_a updates root_a rule allowed_values only
    let std_id = tags_a_after.iter().find(|t| t.full == "quality:standard").unwrap().id;
    let res_q = db.rename_root_tag(root_a, std_id, "normal").unwrap();
    assert!(res_q.rule_updated);
    let rules_a = db.list_root_rules(Some(root_a)).unwrap();
    assert_eq!(rules_a[0].allowed_values, vec!["normal", "high"]);
    let rules_b = db.list_root_rules(Some(root_b)).unwrap();
    assert_eq!(rules_b[0].allowed_values, vec!["standard", "high"]);

    // 3. Rename topic:alpha -> topic:beta in root_a merges cleanly and preserves manual provenance
    let alpha_id = tags_a_after.iter().find(|t| t.full == "topic:alpha").unwrap().id;
    let res_merge = db.rename_root_tag(root_a, alpha_id, "beta").unwrap();
    assert!(res_merge.merged);
    assert_eq!(res_merge.files_updated, 2);
    let fa3_entry = db.get_file_by_id(fa3, &thumbs_dir).unwrap().unwrap();
    let beta_badge = fa3_entry.tags.iter().find(|b| b.full == "topic:beta").unwrap();
    assert_eq!(beta_badge.source, "manual");
    assert!(!db
        .list_tags_with_counts(Some(root_a))
        .unwrap()
        .iter()
        .any(|t| t.full == "topic:alpha"));
    assert!(db
        .list_tags_with_counts(Some(root_b))
        .unwrap()
        .iter()
        .any(|t| t.full == "topic:alpha"));

    // 4. Delete genre:final in root_a removes both direct file_tags and folder_tags
    let final_id = db
        .list_tags_with_counts(Some(root_a))
        .unwrap()
        .iter()
        .find(|t| t.full == "genre:final")
        .unwrap()
        .id;
    let res_del = db.delete_root_tag(root_a, final_id).unwrap();
    assert_eq!(res_del.files_updated, 1);
    assert_eq!(res_del.folders_updated, 1);
    assert!(!db
        .list_tags_with_counts(Some(root_a))
        .unwrap()
        .iter()
        .any(|t| t.full == "genre:final"));
    let fa1_entry = db.get_file_by_id(fa1, &thumbs_dir).unwrap().unwrap();
    assert!(!fa1_entry.tags.iter().any(|b| b.dimension == "genre"));

    // 5. Delete topic:alpha in root_b leaves root_b without it and prunes orphan global tag row
    let alpha_b_id = db
        .list_tags_with_counts(Some(root_b))
        .unwrap()
        .iter()
        .find(|t| t.full == "topic:alpha")
        .unwrap()
        .id;
    db.delete_root_tag(root_b, alpha_b_id).unwrap();
    assert!(!db
        .list_tags_with_counts(None)
        .unwrap()
        .iter()
        .any(|t| t.full == "topic:alpha"));

    // 6. Guardrails reject invalid / built-in tag operations
    assert!(db.rename_root_tag(root_a, -1, "wide").is_err());
    assert!(db.delete_root_tag(root_a, -1).is_err());
    let beta_id = db
        .list_tags_with_counts(Some(root_a))
        .unwrap()
        .iter()
        .find(|t| t.full == "topic:beta")
        .unwrap()
        .id;
    assert!(db.rename_root_tag(root_a, beta_id, "   ").is_err());

    let _ = std::fs::remove_dir_all(&base);
}
