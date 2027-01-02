#![allow(clippy::unwrap_used)]

//! Reading what other apps keep. Everything here is invented.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use saganak_domain::import::{App, SecretKind, SettingKey, Unsupported};
use saganak_domain::torrent::{FilePriority, PieceOrder};
use saganak_import::{
    Bundle, HttpState, Place, ReadError, Roots, TorrentSource, read, read_bytes, recognise, torrents,
};
use saganak_tempdir::TempDir;
use saganak_testkit::import::{QbProfile, Resume, written};
use saganak_testkit::swarm::{Content, PIECE, hex, make_content};
use serde_json::json;

fn nowhere(dir: &Path) -> Roots {
    Roots {
        config: dir.join("no-config"),
        data: dir.join("no-data"),
        home: dir.join("no-home"),
        programs: Vec::new(),
    }
}

fn open(path: &Path, dir: &Path) -> Result<Bundle, ReadError> {
    let found = recognise(path, &nowhere(dir)).unwrap();
    read(&found, &dir.join("scratch"), &|| false)
}

fn profile() -> (TempDir, QbProfile) {
    let dir = saganak_tempdir::tempdir().unwrap();
    let profile = QbProfile::new(dir.path());
    (dir, profile)
}

fn bundle(dir: &TempDir, profile: &QbProfile) -> Bundle {
    open(&profile.base, dir.path()).unwrap()
}

/// A torrent of three pieces.
fn three_pieces() -> Content {
    make_content(&[("a.bin", 40_000)], PIECE, &["http://first.example/announce".into()])
}

fn setting(of: &Bundle, key: SettingKey) -> Option<&serde_json::Value> {
    of.settings.iter().find(|s| s.key == key)?.fields.values().next()
}

#[test]
fn both_piece_formats_give_the_same_map() {
    let content = three_pieces();
    for older in [false, true] {
        let (dir, profile) = profile();
        let resume = Resume::of(&content, dir.path());
        let resume = if older {
            // One byte for each piece; its other bits say other things.
            resume.int("file-version", 1).bytes("pieces", &[1, 2, 3])
        } else {
            resume.have(&[true, false, true])
        };
        profile.add(&content, &resume);
        let all = bundle(&dir, &profile);
        assert_eq!(
            all.torrents[0].have.as_deref(),
            Some([0b1010_0000].as_slice()),
            "{older}"
        );
    }
}

#[test]
fn trackers_come_from_the_resume_file() {
    let content = three_pieces();
    let (dir, profile) = profile();
    let tiers: &[&[&str]] = &[&["http://a.example/x", "http://b.example/x"], &["udp://c.example:1"]];
    profile.add(&content, &Resume::of(&content, dir.path()).tiers("trackers", tiers));
    let all = bundle(&dir, &profile);
    assert_eq!(all.app, App::QBittorrent);
    assert_eq!(
        all.torrents[0].trackers.as_deref(),
        Some(
            [
                vec!["http://a.example/x".to_owned(), "http://b.example/x".to_owned()],
                vec!["udp://c.example:1".to_owned()]
            ]
            .as_slice()
        )
    );
}

#[test]
fn a_hybrid_torrent_is_known_by_its_short_v2_hash() {
    let content = three_pieces();
    let (dir, profile) = profile();
    let v2 = [7_u8; 32];
    let short: [u8; 20] = v2[..20].try_into().unwrap();
    let resume = Resume::of(&content, dir.path()).bytes("info-hash2", &v2);
    for name in [hex(&short), "f".repeat(40)] {
        fs::write(profile.backup(&format!("{name}.fastresume")), resume.encoded()).unwrap();
    }
    let all = bundle(&dir, &profile);
    let keys: Vec<&str> = all.torrents.iter().map(|t| t.key.as_str()).collect();
    assert_eq!(keys, [hex(&short)]);
    assert_eq!(all.damaged, [format!("{}.fastresume", "f".repeat(40))]);
}

#[test]
fn a_portable_profile_resolves_from_its_own_folder() {
    let content = three_pieces();
    let (dir, profile) = profile();
    let resume = Resume::of(&content, dir.path())
        .text("save_path", "downloads/iso")
        .text("qBt-savePath", "");
    profile.add(&content, &resume);
    let all = bundle(&dir, &profile);
    let folder = PathBuf::from(all.torrents[0].folder.clone().unwrap());
    assert_eq!(folder, profile.base.join("downloads").join("iso"));
}

#[test]
fn a_category_gives_the_folder() {
    let content = three_pieces();
    let (dir, profile) = profile();
    let root = dir.path().join("Torrents");
    let now = dir.path().join("unfinished");
    let ini = format!("[BitTorrent]\nSession\\DefaultSavePath={}\n", written(&root));
    fs::write(profile.ini(false), ini).unwrap();
    fs::write(
        profile.base.join("config/categories.json"),
        r#"{"Diziler":{"save_path":""}}"#,
    )
    .unwrap();
    let resume = Resume::of(&content, &now)
        .text("qBt-savePath", "")
        .text("qBt-category", "Diziler");
    profile.add(&content, &resume);
    let all = bundle(&dir, &profile);
    let item = &all.torrents[0];
    assert_eq!(PathBuf::from(item.folder.clone().unwrap()), now);
    assert_eq!(PathBuf::from(item.later.clone().unwrap()), root.join("Diziler"));
    assert_eq!(item.queue.as_deref(), Some("Diziler"));
    assert!(all.queues.iter().all(|q| q.from_category) && all.queues.len() == 1);
}

#[test]
fn the_new_settings_file_wins_after_a_crash() {
    let (dir, profile) = profile();
    fs::write(profile.ini(false), "[BitTorrent]\nSession\\GlobalDLSpeedLimit=10\n").unwrap();
    assert_eq!(
        setting(&bundle(&dir, &profile), SettingKey::DownLimit),
        Some(&json!(10 * 1024))
    );
    fs::write(profile.ini(true), "[BitTorrent]\nSession\\GlobalDLSpeedLimit=20\n").unwrap();
    assert_eq!(
        setting(&bundle(&dir, &profile), SettingKey::DownLimit),
        Some(&json!(20 * 1024))
    );
}

#[test]
fn limits_count_only_while_queueing_is_on() {
    for on in [true, false] {
        let (dir, profile) = profile();
        let ini = format!("[BitTorrent]\nSession\\QueueingSystemEnabled={on}\nSession\\MaxActiveDownloads=7\n");
        fs::write(profile.ini(false), ini).unwrap();
        let all = bundle(&dir, &profile);
        assert_eq!(setting(&all, SettingKey::MaxDownloads), on.then(|| json!(7)).as_ref());
    }
}

#[test]
fn qt_escapes_are_read() {
    let (dir, profile) = profile();
    let ini = concat!(
        "[BitTorrent]\n",
        "Session\\ExcludedFileNamesEnabled=true\n",
        "Session\\ExcludedFileNames=*.url, \"bir, iki.txt\", \\x130lk*\n",
    );
    fs::write(profile.ini(false), ini).unwrap();
    assert_eq!(
        setting(&bundle(&dir, &profile), SettingKey::ExcludedNames),
        Some(&json!(["*.url", "bir, iki.txt", "İlk*"]))
    );
}

/// Every file under `dir` with its size, time and bytes.
fn all_of(dir: &Path) -> BTreeMap<PathBuf, (SystemTime, Vec<u8>)> {
    let mut out = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(all_of(&path));
        } else {
            let modified = fs::metadata(&path).unwrap().modified().unwrap();
            out.insert(path.clone(), (modified, fs::read(&path).unwrap()));
        }
    }
    out
}

#[test]
fn reading_leaves_the_source_as_it_was() {
    let content = three_pieces();
    for database in [false, true] {
        let (dir, profile) = profile();
        let resume = Resume::of(&content, dir.path());
        if database {
            fs::write(
                profile.ini(false),
                "[BitTorrent]\nSession\\ResumeDataStorageType=SQLite\n",
            )
            .unwrap();
            let db = rusqlite::Connection::open(profile.base.join("data/torrents.db")).unwrap();
            db.execute_batch(
                "CREATE TABLE torrents (torrent_id TEXT, name TEXT, libtorrent_resume_data BLOB, metadata BLOB)",
            )
            .unwrap();
            let row = (
                hex(&content.info_hash),
                "From the database",
                resume.encoded(),
                &content.torrent,
            );
            db.execute("INSERT INTO torrents VALUES (?1, ?2, ?3, ?4)", row).unwrap();
        } else {
            profile.add(&content, &resume);
        }
        let before = all_of(&profile.base);
        let all = bundle(&dir, &profile);
        assert_eq!(all.torrents.len(), 1);
        assert_eq!(all.torrents[0].name == "From the database", database);
        assert_eq!(all_of(&profile.base), before);
        let left = fs::read_dir(dir.path().join("scratch")).map_or(0, Iterator::count);
        assert_eq!(left, 0, "the copy of the database is gone");
    }
}

#[test]
fn a_damaged_entry_is_named_and_skipped() {
    let content = three_pieces();
    let (dir, profile) = profile();
    profile.add(&content, &Resume::of(&content, dir.path()));
    fs::write(profile.backup("broken.fastresume"), b"d4:name").unwrap();
    let all = bundle(&dir, &profile);
    assert_eq!(all.torrents.len(), 1);
    assert_eq!(all.damaged, ["broken.fastresume"]);
}

/// Writes the app's list and reads it.
fn mister(dir: &TempDir, list: &str) -> Result<Bundle, ReadError> {
    let folder = dir.path().join("misterdownloadmanager");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("downloads.json"), list).unwrap();
    open(&folder, dir.path())
}

#[test]
fn a_list_from_the_future_is_refused() {
    let dir = saganak_tempdir::tempdir().unwrap();
    assert!(matches!(
        mister(&dir, r#"{"version":4,"items":[]}"#),
        Err(ReadError::TooNew(4))
    ));
}

#[test]
fn a_damaged_list_is_read_from_its_copy() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let folder = dir.path().join("misterdownloadmanager");
    fs::create_dir_all(&folder).unwrap();
    let copy = r#"{"version":3,"items":[{"id":1,"url":"https://files.example/a.zip","file_name":"a.zip"}]}"#;
    fs::write(folder.join("downloads.json.bak"), copy).unwrap();
    assert_eq!(mister(&dir, "{\"version\":3,").unwrap().downloads.len(), 1);
}

#[test]
fn dates_are_in_this_computers_time() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let list = r#"{"version":3,"items":[
        {"id":1,"url":"https://files.example/a.zip","file_name":"a.zip","added":"Dec 11 23:10:00 2026"}]}"#;
    let here = jiff::civil::date(2026, 12, 11).at(23, 10, 0, 0);
    let here = here.to_zoned(jiff::tz::TimeZone::system()).unwrap();
    assert_eq!(
        mister(&dir, list).unwrap().downloads[0].added,
        Some(here.timestamp().as_millisecond())
    );
}

#[test]
fn an_id_that_comes_twice_gives_two_keys() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let magnet = format!("magnet:?xt=urn:btih:{}", "a".repeat(40));
    let list = format!(
        r#"{{"version":3,"items":[
            {{"id":1,"url":"https://files.example/a.zip","file_name":"a.zip"}},
            {{"id":"1","url":"https://files.example/b.zip","file_name":"b.zip",
                "own":{{"headers":{{"Cookie":"b=gizli"}}}}}},
            {{"id":1,"url":"{magnet}","file_name":"c","torrent":{{"files":null}}}}]}}"#
    );
    let all = mister(&dir, &list).unwrap();
    let keys: Vec<&str> = all.downloads.iter().map(|d| d.key.as_str()).collect();
    assert_eq!(keys, ["1", "1 #1"]);
    assert_eq!(all.torrents[0].key, "1 #2");
    assert_eq!(all.secrets[0].of, "1 #1", "the cookies stay with their download");
}

/// A download with 1000 of its 3000 bytes, in two parts.
fn partly(dir: &TempDir, more: &str) -> Bundle {
    let file = written(&dir.path().join("a.zip"));
    let state = format!(
        r#"{{"version":1,"size":3000,"validators":{{"etag":"\"v1\""}}{more},
            "segments":[{{"start":0,"end":2000,"cursor":600}},{{"start":2000,"end":3000,"cursor":2400}}]}}"#
    );
    fs::write(format!("{file}.mdm.json"), state).unwrap();
    fs::write(format!("{file}.mdm.part"), [1_u8; 3000]).unwrap();
    let list = format!(
        r#"{{"version":3,"items":[{{"id":5,"url":"https://files.example/a.zip","file_name":"a.zip","dest":"{file}"}}]}}"#
    );
    mister(dir, &list).unwrap()
}

#[test]
fn an_exclusive_end_becomes_inclusive() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let all = partly(&dir, "");
    let item = &all.downloads[0];
    let HttpState::Unfinished(Some(partial)) = &item.state else {
        panic!("the partial file wasn't taken");
    };
    let parts: Vec<_> = partial.segments.iter().map(|s| (s.start, s.end, s.position)).collect();
    assert_eq!(parts, [(0, Some(1999), 600), (2000, Some(2999), 2400)]);
    assert_eq!(item.etag.as_deref(), Some("\"v1\""));
    assert_eq!(item.size, Some(3000));
}

#[test]
fn an_encoded_partial_file_starts_over() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let all = partly(&dir, r#","content_encoding":"gzip""#);
    assert!(matches!(all.downloads[0].state, HttpState::Unfinished(None)));
}

#[test]
fn names_from_private_windows_stay_out() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let list = r#"{"version":3,"items":[
        {"url":"https://files.example/a","file_name":"gizli-bir","private_window":true},
        {"id":"two","torrent":{"hash":"zz"},"file_name":"gizli-iki","private_window":true},
        {"id":"three","torrent":{"hash":"zz"},"file_name":"open-one"}]}"#;
    assert_eq!(mister(&dir, list).unwrap().damaged, ["", "two", "open-one"]);
}

const EF2: &str = "<\r\nhttps://files.example/rapor.pdf\r\nreferer: https://site.example/page\r\n\
    User-Agent: Invented/1.0\r\ncookie: session=gizli\r\nfilename: Rapor.pdf\r\nsomething: else\r\n>\r\n\
    <\r\nftp://files.example/old.bin\r\n>\r\n<\r\n>\r\n";

fn check_ef2(all: &Bundle) {
    assert_eq!(all.app, App::Files);
    assert_eq!(all.downloads.len(), 1);
    let item = &all.downloads[0];
    assert_eq!(item.url, "https://files.example/rapor.pdf");
    assert_eq!(item.path, "Rapor.pdf");
    assert_eq!(item.options.referer.as_deref(), Some("https://site.example/page"));
    assert_eq!(item.options.user_agent.as_deref(), Some("Invented/1.0"));
    assert_eq!(all.unsupported.get(&Unsupported::OtherLinks), Some(&1));
}

#[test]
fn an_ef2_list_is_read() {
    check_ef2(&read_bytes("list.EF2", EF2.as_bytes().to_vec(), &|| false).unwrap());
    let wide = [0xfeff]
        .into_iter()
        .chain(EF2.encode_utf16())
        .flat_map(u16::to_le_bytes);
    check_ef2(&read_bytes("list.ef2", wide.collect(), &|| false).unwrap());
}

#[test]
fn cookies_are_kept_apart() {
    let all = read_bytes("list.ef2", EF2.as_bytes().to_vec(), &|| false).unwrap();
    assert_eq!(all.downloads[0].options.cookies, None);
    assert_eq!(all.downloads[0].options.headers.len(), 0);
    let secret = &all.secrets[0];
    assert_eq!((secret.kind, secret.of.as_str()), (SecretKind::Cookies, "1"));
    assert_eq!(secret.value.reveal(), "session=gizli");
    assert!(!format!("{:?}", secret.value).contains("gizli"));
}

#[test]
fn a_text_list_holds_links_and_magnets() {
    let magnet = format!("magnet:?xt=urn:btih:{}", "a".repeat(40));
    let text = format!("\u{feff}https://files.example/a.iso\n\n  {magnet}\nnot a link\n");
    let all = read_bytes("links.txt", text.into_bytes(), &|| false).unwrap();
    assert_eq!(all.downloads[0].url, "https://files.example/a.iso");
    assert!(matches!(&all.torrents[0].source, TorrentSource::Magnet(link) if *link == magnet));
    assert_eq!(all.unsupported.get(&Unsupported::OtherLinks), Some(&1));
}

#[test]
fn only_lists_of_known_apps_are_taken() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let roots = nowhere(dir.path());
    let put = |name: &str, text: &str| {
        let path = dir.path().join(name);
        fs::write(&path, text).unwrap();
        recognise(&path, &roots)
    };
    assert!(put("other.json", r#"{"items":[]}"#).is_none());
    assert!(put("notes.md", "text").is_none());
    let list = put("list.json", r#"{"mdm_list_backup":1,"version":3,"items":[]}"#).unwrap();
    assert_eq!(list.app, App::Mdm);
    let links = put("links.txt", "").unwrap();
    assert!(links.app == App::Files && matches!(links.place, Place::File(_)));
    assert!(matches!(
        read_bytes("other.json", b"{}".to_vec(), &|| false),
        Err(ReadError::Damaged(name)) if name == "other.json"
    ));
}

#[test]
fn picked_torrent_files_are_looked_for_by_name() {
    let all = torrents(App::Flud, vec![("Ders.torrent".into(), vec![1]), ("b".into(), vec![2])]);
    let items: Vec<_> = all
        .torrents
        .iter()
        .map(|t| (t.key.as_str(), t.name.as_str(), t.loose))
        .collect();
    assert_eq!(items, [("1", "Ders", true), ("2", "b", true)]);
    assert_eq!(all.app, App::Flud);
}

#[test]
fn downloading_in_order_is_read() {
    let content = three_pieces();
    for (in_order, ends, expected, left_out) in [
        (0, 0, PieceOrder::Default, None),
        (1, 0, PieceOrder::Sequential { first_last: false }, None),
        (1, 1, PieceOrder::Sequential { first_last: true }, None),
        (0, 1, PieceOrder::Default, Some(1)),
    ] {
        let (dir, profile) = profile();
        let resume = Resume::of(&content, dir.path())
            .int("sequential_download", in_order)
            .int("qBt-firstLastPiecePriority", ends);
        profile.add(&content, &resume);
        let all = bundle(&dir, &profile);
        assert_eq!(all.torrents[0].pieces, expected, "{in_order} {ends}");
        assert_eq!(all.unsupported.get(&Unsupported::EndsFirst).copied(), left_out);
    }
}

#[test]
fn encryption_and_the_adapter_are_read() {
    for (number, expected) in [(0, "PREFER"), (1, "REQUIRE"), (2, "OFF")] {
        let (dir, profile) = profile();
        let ini = format!("[BitTorrent]\nSession\\Encryption={number}\nSession\\InterfaceName=Ethernet 2\n");
        fs::write(profile.ini(false), ini).unwrap();
        let all = bundle(&dir, &profile);
        assert_eq!(setting(&all, SettingKey::Encryption), Some(&json!(expected)));
        assert_eq!(setting(&all, SettingKey::Adapter), Some(&json!("Ethernet 2")));
    }
}

#[test]
fn priorities_are_read() {
    let content = three_pieces();
    let (dir, profile) = profile();
    profile.add(
        &content,
        &Resume::of(&content, dir.path()).ints("file_priority", &[0, 1, 6, 7]),
    );
    assert_eq!(
        bundle(&dir, &profile).torrents[0].priorities,
        [
            FilePriority::Skip,
            FilePriority::Normal,
            FilePriority::High,
            FilePriority::Maximum
        ]
    );
}
