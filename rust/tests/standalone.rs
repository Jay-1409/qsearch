use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    time::Duration,
};

use rusqlite::Connection;
use serde_json::Value;

const PNG: &[u8] = include_bytes!("fixtures/beautiful.png");

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn request(port: &str, path: &str, headers: &str) -> (String, Vec<u8>) {
    let mut socket = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(socket, "GET {path} HTTP/1.0\r\n{headers}\r\n").unwrap();
    let mut response = Vec::new();
    socket.read_to_end(&mut response).unwrap();
    let split = response
        .windows(4)
        .position(|bytes| bytes == b"\r\n\r\n")
        .unwrap();
    let head = std::str::from_utf8(&response[..split])
        .unwrap()
        .to_lowercase();
    (head, response[split + 4..].to_vec())
}

fn output(output: Output, expected: &str, success: bool) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.success(), success, "{stdout}\n{stderr}");
    assert!(
        format!("{stdout}\n{stderr}").contains(expected),
        "{stdout}\n{stderr}"
    );
}

fn database(storage: &Path) -> PathBuf {
    fs::read_dir(storage)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.extension()
                .is_some_and(|extension| extension == "sqlite")
        })
        .unwrap()
}

#[test]
fn standalone_binary_indexes_all_formats_and_serves_a_resumable_index() {
    let temp = tempfile::tempdir().unwrap();
    let binary = temp
        .path()
        .join(format!("qsearch{}", std::env::consts::EXE_SUFFIX));
    fs::copy(env!("CARGO_BIN_EXE_qsearch"), &binary).unwrap();
    let images = temp.path().join("image collection");
    let storage = images.join(".qsearch");
    fs::create_dir_all(images.join("nested")).unwrap();
    fs::create_dir(&storage).unwrap();
    fs::write(storage.join("ignored.png"), b"not an image").unwrap();
    let photo = images.join("nested").join("beautiful.png");
    fs::write(&photo, PNG).unwrap();
    for (name, bytes) in [
        ("photo.jfif", &include_bytes!("fixtures/beautiful.jpeg")[..]),
        ("photo.webp", &include_bytes!("fixtures/beautiful.webp")[..]),
        ("photo.avif", &include_bytes!("fixtures/beautiful.avif")[..]),
        ("photo.gif", &include_bytes!("fixtures/beautiful.gif")[..]),
        ("photo.tiff", &include_bytes!("fixtures/beautiful.tiff")[..]),
    ] {
        fs::write(images.join(name), bytes).unwrap();
    }

    let command = || {
        let mut command = Command::new(&binary);
        command
            .current_dir(temp.path())
            .env("PATH", "")
            .args([
                images.as_os_str(),
                "--data-dir".as_ref(),
                storage.as_os_str(),
            ])
            .args(["--workers", "2", "--no-open"]);
        command
    };
    let run = || command().arg("--index-only").output().unwrap();
    output(run(), "6 indexed, 0 reused, 0 failed, 0 removed", true);
    output(run(), "0 indexed, 6 reused, 0 failed, 0 removed", true);

    let db_path = database(&storage);
    let mut lock_path = db_path.clone().into_os_string();
    lock_path.push(".lock");
    let lock = Connection::open(lock_path).unwrap();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();
    output(run(), "This folder is already being indexed.", false);
    drop(lock);

    let mut server = Server(
        command()
            .args(["--port", "0"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut stdout = BufReader::new(server.0.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let port = line
        .trim()
        .strip_prefix("QSearch is running at http://127.0.0.1:")
        .and_then(|url| url.strip_suffix('/'))
        .unwrap();
    let host = format!("Host: 127.0.0.1:{port}\r\n");
    let get = |path: &str| request(port, path, &host);
    let json = |path: &str| serde_json::from_slice::<Value>(&get(path).1).unwrap();
    let (head, page) = get("/");
    assert!(head.contains("200 ok") && head.contains("content-security-policy"));
    assert!(String::from_utf8_lossy(&page).contains("Find the words"));
    assert!(
        request(port, "/", "Host: example.com\r\n")
            .0
            .contains("403 forbidden")
    );
    assert!(
        get("/api/search?q=beautiful&before=-1")
            .0
            .contains("400 bad request")
    );
    let status = json("/api/status");
    assert_eq!(status["folder"], "image collection");

    let hits = json("/api/search?q=BEAUTIFUL")["results"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(hits.len(), 6);
    assert_eq!(
        json("/api/search?q=beautiful%22%20OR%20photo")["results"],
        serde_json::json!([])
    );
    let photo_row = hits
        .iter()
        .find(|hit| hit["path"].as_str().unwrap().contains("nested"))
        .unwrap();
    let id = photo_row["id"].as_i64().unwrap();
    let image = format!("/image/{id}");
    let (head, preview) = get(&image);
    assert!(head.contains("content-type: image/jpeg"), "{head}");
    assert_eq!(image::load_from_memory(&preview).unwrap().width(), 560);
    let etag = head
        .lines()
        .find_map(|line| line.strip_prefix("etag: "))
        .unwrap();
    assert!(
        request(port, &image, &format!("{host}If-None-Match: {etag}\r\n"))
            .0
            .contains("304 not modified")
    );
    assert_eq!(get(&format!("{image}?original=1")).1, PNG);
    assert!(String::from_utf8_lossy(&get("/?q=beautiful").1).contains("beautiful.png"));

    let db = Connection::open(&db_path).unwrap();
    db.execute_batch(
        "
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 24)
        INSERT INTO images (path, stamp, profile, text)
        SELECT 'fixture-' || i || '.jpg', 'stamp', 'test', 'beautiful' FROM n;
    ",
    )
    .unwrap();
    let first = json("/api/search?q=beautiful");
    assert_eq!(first["results"].as_array().unwrap().len(), 24);
    let second = json(&format!("/api/search?q=beautiful&before={}", first["next"]));
    assert_eq!(second["results"].as_array().unwrap().len(), 6);
    assert!(second["next"].is_null());

    fs::write(&photo, include_bytes!("fixtures/sunshine.png")).unwrap();
    assert!(get(&image).0.contains("404 not found"));
    drop(server);
    fs::remove_file(images.join("photo.jfif")).unwrap();
    let broken = images.join("invalid.png");
    fs::write(&broken, b"broken").unwrap();
    output(run(), "1 indexed, 4 reused, 1 failed, 25 removed", false);
    fs::write(&broken, PNG).unwrap();
    output(run(), "1 indexed, 5 reused, 0 failed, 0 removed", true);
    let updated = db
        .query_row("SELECT id, text FROM images WHERE id = ?", [id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap();
    assert_eq!(updated.0, id);
    assert!(updated.1.to_lowercase().contains("sunshine"), "{updated:?}");
}
