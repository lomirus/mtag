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
