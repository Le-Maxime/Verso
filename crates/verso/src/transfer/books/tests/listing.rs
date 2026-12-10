//! The Books tab list, search, downloads and deletes, matching the book menu.

use super::*;

#[test]
fn list_search_download_and_delete_parity_with_book_menu() {
    let mut env = Env::new();
    let sub = env.library_dir.join("Russian");
    std::fs::create_dir(&sub).unwrap();
    let bytes1 = fixture_bytes("library3.epub");
    let tmp = tempfile::NamedTempFile::new().unwrap();
    fixture(
        tmp.path(),
        r#"<package><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Война и мир</dc:title><dc:creator>Лев Толстой</dc:creator><meta name="calibre:series" content="Epopee"/></metadata></package>"#,
        &[],
    )
    .unwrap();
    let bytes2 = std::fs::read(tmp.path()).unwrap();

    let (_, b1) = env.upload(&env.library_dir, "First.epub", &bytes1);
    let (_, b2) = env.upload(&sub, "War.epub", &bytes2);
    let id1 = b1["id"].as_str().unwrap().to_owned();
    let id2 = b2["id"].as_str().unwrap().to_owned();

    // Generate a cover for b1, give b1 reading state, a KOReader sidecar, and an annotation.
    env._pause = None;
    let started = Instant::now();
    let cover_key = loop {
        if let Some(Cover::Ready(key)) = env.worker.current().books.iter().find(|b| b.id == id1).map(|b| &b.cover) {
            break key.clone();
        }
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(15));
    };
    assert!(env.store.cover_path(&cover_key).exists());
    env._pause = Some(env.worker.pause_covers());

    env.store
        .save_book(
            &id1,
            &BookState { position: Position("/p[1]".into()), progress: 4120, last_opened: 100, ..Default::default() },
        )
        .unwrap();
    std::fs::create_dir(env.library_dir.join("First.sdr")).unwrap();
    std::fs::write(env.library_dir.join("First.sdr/metadata.epub.lua"), b"progress").unwrap();

    let ann_id = env.worker.current().books.iter().find(|b| b.id == id1).unwrap().annotation_id.clone();
    let mut col = Collection::load(&env.store, &ann_id).unwrap();
    col.add(Annotation {
        version: 1,
        kind: crate::annotations::Kind::Highlight,
        style: Default::default(),
        color: Default::default(),
        id: "ann1".into(),
        book: ann_id.clone(),
        fingerprint: "fp".into(),
        range: TextRange { start: Position("a".into()), end: Position("b".into()) },
        quotation: "quote".into(),
        created: "2026-11-20".into(),
        chapter: "Ch 1".into(),
        note: None,
        provenance: None,
    });
    col.commit(&env.store, &ann_id).unwrap();

    // List returns both books, progress, highlights flag and folders.
    let (status, list) = env.json("GET", "/api/books", b"");
    assert_eq!(status, 200);
    let books = list["books"].as_array().unwrap();
    assert_eq!(books.len(), 2);
    let first = books.iter().find(|b| b["id"] == id1).unwrap();
    assert_eq!(first["progress"], 41);
    assert_eq!(first["has_highlights"], true);
    assert_eq!((&first["group"], &first["loose"]), (&json!("Loose books"), &json!(true)), "the page sorts by the flag");
    let second = books.iter().find(|b| b["id"] == id2).unwrap();
    assert!(second["progress"].is_null());
    assert_eq!(second["has_highlights"], false);
    assert_eq!((&second["group"], &second["loose"]), (&json!("Russian"), &json!(false)));

    // Search filters Unicode title/author case-insensitively, and by series.
    for q in ["ТОЛСТОЙ", "epopee"] {
        let (status, filtered) = env.json("GET", &format!("/api/books?q={}", encode(q)), b"");
        assert_eq!(status, 200);
        assert_eq!(filtered["books"].as_array().unwrap().len(), 1, "{q}");
        assert_eq!(filtered["books"][0]["id"], id2);
        assert_eq!(filtered["books"][0]["series"], "Epopee");
    }

    // Download streams the exact EPUB bytes with safe download headers.
    let (status, head, downloaded) = env.req("GET", &format!("/api/books/{id1}"), b"");
    assert_eq!(status, 200);
    assert_eq!(downloaded, bytes1);
    assert!(head.contains("Content-Type: application/octet-stream"));
    assert!(head.contains("Content-Disposition: attachment;"));
    assert!(head.contains("Content-Security-Policy: sandbox"));
    assert!(head.contains("X-Content-Type-Options: nosniff"));

    // Delete removes file, KOReader sidecar, reading state, cached cover and
    // index entry — while leaving annotations in place (exact book-menu parity).
    let (status, res) = env.json("DELETE", &format!("/api/books/{id1}"), b"");
    assert_eq!(status, 200);
    assert_eq!(res["ok"], true);
    assert!(!env.library_dir.join("First.epub").exists());
    assert!(!env.library_dir.join("First.sdr").exists());
    assert_eq!(env.store.book(&id1).progress, 0);
    assert!(!env.store.cover_path(&cover_key).exists());
    assert!(!env.worker.current().books.iter().any(|b| b.id == id1));
    assert!(!env.store.library().books.iter().any(|b| b.id == id1));
    assert_eq!(Collection::load(&env.store, &ann_id).unwrap().records.len(), 1, "annotations stay in place");

    // Deleting the last book in a subfolder marks that subfolder as empty.
    let (status, _) = env.json("DELETE", &format!("/api/books/{id2}"), b"");
    assert_eq!(status, 200);
    assert!(env.worker.current().empty_folders.contains(&sub));
    assert_eq!(env.req("GET", &format!("/api/books/{id2}"), b"").0, 404);
}

#[test]
fn delete_parity_with_book_menu_preserves_shared_sidecar_and_annotations() {
    let mut env = Env::new();
    let dir_web = env.library_dir.join("Web");
    let dir_menu = env.library_dir.join("Menu");
    std::fs::create_dir(&dir_web).unwrap();
    std::fs::create_dir(&dir_menu).unwrap();
    let bytes = fixture_bytes("library3.epub");

    let (_, web_book) = env.upload(&dir_web, "Shared.epub", &bytes);
    let (_, menu_book) = env.upload(&dir_menu, "Shared.epub", &bytes);
    let web_id = web_book["id"].as_str().unwrap().to_owned();
    let menu_id = menu_book["id"].as_str().unwrap().to_owned();

    // Generate covers for both, then pause again.
    env._pause = None;
    let started = Instant::now();
    loop {
        let idx = env.worker.current();
        if idx.books.iter().filter(|b| matches!(b.cover, Cover::Ready(_))).count() == 2 {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(15));
    }
    env._pause = Some(env.worker.pause_covers());

    let idx = env.worker.current();
    let setup = |dir: &Path, id: &str| -> (String, String) {
        let book = idx.books.iter().find(|b| b.id == id).unwrap();
        let Cover::Ready(cover_key) = &book.cover else { panic!("cover missing") };
        env.store
            .save_book(
                id,
                &BookState { position: Position("/p[2]".into()), progress: 5000, last_opened: 7, ..Default::default() },
            )
            .unwrap();
        // Shared KOReader sidecar alongside a PDF with the same stem.
        std::fs::write(dir.join("Shared.pdf"), b"pdf").unwrap();
        std::fs::create_dir(dir.join("Shared.sdr")).unwrap();
        std::fs::write(dir.join("Shared.sdr/metadata.epub.lua"), b"epub progress").unwrap();
        std::fs::write(dir.join("Shared.sdr/metadata.pdf.lua"), b"pdf progress").unwrap();
        let mut col = Collection::load(&env.store, &book.annotation_id).unwrap();
        col.add(Annotation {
            version: 1,
            kind: crate::annotations::Kind::Highlight,
            style: Default::default(),
            color: Default::default(),
            id: format!("note-{id}"),
            book: book.annotation_id.clone(),
            fingerprint: "fp".into(),
            range: TextRange { start: Position("a".into()), end: Position("b".into()) },
            quotation: "q".into(),
            created: "2026-11-20".into(),
            chapter: "Ch".into(),
            note: None,
            provenance: None,
        });
        col.commit(&env.store, &book.annotation_id).unwrap();
        (cover_key.clone(), book.annotation_id.clone())
    };
    let (web_cover, web_ann) = setup(&dir_web, &web_id);
    let (menu_cover, menu_ann) = setup(&dir_menu, &menu_id);

    // Delete one through the web API, and the other through the book menu's shared function.
    assert_eq!(env.json("DELETE", &format!("/api/books/{web_id}"), b"").0, 200);
    let menu_del = files::delete_book(&menu_id, &dir_menu.join("Shared.epub"), &env.store).unwrap();
    assert!(menu_del.sidecar_error.is_none());
    env.worker.apply_sync(menu_del.changes);

    for (dir, id, cover, ann) in
        [(&dir_web, &web_id, &web_cover, &web_ann), (&dir_menu, &menu_id, &menu_cover, &menu_ann)]
    {
        assert!(!dir.join("Shared.epub").exists());
        assert!(dir.join("Shared.pdf").exists(), "sibling PDF stays");
        assert!(!dir.join("Shared.sdr/metadata.epub.lua").exists(), "EPUB sidecar removed");
        assert!(dir.join("Shared.sdr/metadata.pdf.lua").exists(), "PDF sidecar preserved");
        assert_eq!(env.store.book(id).progress, 0);
        assert!(!env.store.cover_path(cover).exists());
        assert!(!env.worker.current().books.iter().any(|b| &b.id == id));
        assert_eq!(Collection::load(&env.store, ann).unwrap().records.len(), 1);
    }
}

#[test]
fn books_tab_is_read_only_after_live_data_edits() {
    let env = Env::new();
    let (status, book) = env.upload(&env.library_dir, "Kept.epub", &epub_bytes("Kept", "Author", &[]));
    assert_eq!(status, 201, "{book}");
    let id = book["id"].as_str().unwrap().to_owned();
    env.store.note_live_data_edit();
    let (status, body) = env.upload(&env.library_dir, "New.epub", &epub_bytes("New", "Author", &[]));
    assert_eq!((status, body["restart"].clone()), (409, json!(true)), "{body}");
    assert!(!env.library_dir.join("New.epub").exists());
    let mkdir = json!({ "parent": env.library_dir.to_str().unwrap(), "name": "Shelf" });
    assert_eq!(env.json("POST", "/api/books/mkdir", mkdir.to_string().as_bytes()).0, 409);
    assert!(!env.library_dir.join("Shelf").exists());
    assert_eq!(env.json("DELETE", &format!("/api/books/{id}"), b"").0, 409);
    assert!(env.library_dir.join("Kept.epub").exists());
    // Reading is still fine.
    assert_eq!(env.json("GET", "/api/books", b"").0, 200);
    assert_eq!(env.req("GET", &format!("/api/books/{id}"), b"").0, 200);
}
