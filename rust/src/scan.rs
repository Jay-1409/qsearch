use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use cap_std::fs::Dir;
use crossbeam_channel::{RecvTimeoutError, Sender};
use rusqlite::{Connection, ErrorCode, params};
use serde::Serialize;
use walkdir::WalkDir;

use crate::{catalog, ocr::Ocr, pictures};

#[derive(Clone, Serialize)]
pub struct Progress {
    pub state: &'static str,
    pub indexed: usize,
    pub reused: usize,
    pub failed: usize,
    pub removed: usize,
    pub seconds: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            state: "indexing",
            indexed: 0,
            reused: 0,
            failed: 0,
            removed: 0,
            seconds: 0.0,
            error: None,
        }
    }
}

pub type Status = Arc<Mutex<Progress>>;

pub struct Scan {
    pub root: PathBuf,
    pub dir: Arc<Dir>,
    pub data: PathBuf,
    pub database: PathBuf,
    pub workers: usize,
    pub max_edge: u32,
}

struct Row {
    path: String,
    change: Change,
}

enum Change {
    Cached,
    Failed(String),
    Update {
        stamp: String,
        text: String,
        error: Option<String>,
    },
}

impl Scan {
    pub fn run(&self, status: &Status) -> Result<bool> {
        let mut lock_path: OsString = self.database.clone().into_os_string();
        lock_path.push(".lock");
        let lock = catalog::open(Path::new(&lock_path))?;
        lock.busy_timeout(Duration::ZERO)?;
        if let Err(error) = lock.execute_batch("BEGIN IMMEDIATE") {
            if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) {
                bail!("This folder is already being indexed.");
            }
            return Err(error.into());
        }

        let mut db = catalog::open(&self.database)?;
        db.execute_batch(
            "PRAGMA synchronous = NORMAL;
             CREATE TEMP TABLE seen (path TEXT PRIMARY KEY) WITHOUT ROWID",
        )?;
        let started = Instant::now();
        let interval = Duration::from_millis(300);
        let mut last_commit = started;
        let mut last_report = None;
        let mut progress = Progress::default();
        // This profile also identifies cached OCR in the legacy indexer.
        let profile = format!("eng-sparse-v1:{}", self.max_edge);
        let paths = Mutex::new(
            WalkDir::new(&self.root)
                .into_iter()
                .filter_entry(|entry| entry.depth() == 0 || entry.path() != self.data),
        );
        let (send, receive) = crossbeam_channel::bounded(self.workers * 2);

        thread::scope(|scope| -> Result<()> {
            for _ in 0..self.workers {
                let (send, paths, profile) = (send.clone(), &paths, &profile);
                scope.spawn(move || {
                    if let Err(error) = self.lane(|| paths.lock().unwrap().next(), profile, &send) {
                        let _ = send.send(Err(error));
                    }
                });
            }
            drop(send);

            let mut pending = Vec::with_capacity(64);
            let completion = loop {
                match receive.recv_deadline(last_commit + interval) {
                    Ok(Ok(row)) => pending.push(row),
                    Ok(Err(error)) => break Err(error),
                    Err(RecvTimeoutError::Disconnected) => break Ok(()),
                    Err(RecvTimeoutError::Timeout) => {}
                }
                if pending.len() == 64 || last_commit.elapsed() >= interval {
                    if !pending.is_empty() {
                        flush(&mut db, &mut pending, &profile, &mut progress)?;
                        publish(status, &mut progress, started, &mut last_report);
                    }
                    last_commit = Instant::now();
                }
            };
            drop(receive);
            if !pending.is_empty() {
                flush(&mut db, &mut pending, &profile, &mut progress)?;
                publish(status, &mut progress, started, &mut last_report);
            }
            completion
        })?;

        progress.removed = db.execute(
            "DELETE FROM images WHERE path NOT IN (SELECT path FROM seen)",
            [],
        )?;
        progress.state = "complete";
        publish(status, &mut progress, started, &mut last_report);
        Ok(progress.failed == 0)
    }

    fn lane(
        &self,
        mut next: impl FnMut() -> Option<walkdir::Result<walkdir::DirEntry>>,
        profile: &str,
        send: &Sender<Result<Row>>,
    ) -> Result<()> {
        let db = catalog::open(&self.database)?;
        let mut existing = db.prepare(
            "SELECT EXISTS(SELECT 1 FROM images
                           WHERE path = ? AND stamp = ? AND profile = ? AND error IS NULL)",
        )?;
        let mut ocr = None;
        while let Some(entry) = next() {
            let entry = entry.context("Walk the image folder")?;
            let file = entry.path();
            if !entry.file_type().is_file() || pictures::media_type(file).is_none() {
                continue;
            }
            let relative = file.strip_prefix(&self.root)?;
            let path = relative.to_str().with_context(|| {
                format!(
                    "Image path cannot be represented in the index: {}",
                    file.display()
                )
            })?;
            let row = match pictures::stamp_path(file) {
                Ok(Some(stamp)) => {
                    if existing.query_row(params![path, stamp, profile], |row| row.get(0))? {
                        Change::Cached
                    } else {
                        let result = match pictures::open_image(&self.dir, &self.root, relative) {
                            Ok(image) => {
                                if pictures::stamp_file(&image)?.as_deref() != Some(&stamp) {
                                    if send
                                        .send(Ok(Row {
                                            path: path.into(),
                                            change: Change::Failed(
                                                "Image changed during indexing.".into(),
                                            ),
                                        }))
                                        .is_err()
                                    {
                                        return Ok(());
                                    }
                                    continue;
                                }
                                let engine = match &mut ocr {
                                    Some(engine) => engine,
                                    None => ocr.insert(Ocr::new()?),
                                };
                                pictures::prepare(&image, relative, self.max_edge, self.max_edge)
                                    .and_then(|pixels| engine.recognize(&pixels.into_luma8()))
                            }
                            Err(error) => Err(error.into()),
                        };
                        match pictures::stamp_path(file) {
                            Ok(current) if current.as_deref() == Some(&stamp) => match result {
                                Ok(text) => Change::Update {
                                    stamp,
                                    text,
                                    error: None,
                                },
                                Err(error) => Change::Update {
                                    stamp,
                                    text: String::new(),
                                    error: Some(error.to_string()),
                                },
                            },
                            Err(error) if pictures::missing(&error) => continue,
                            Err(error) => Change::Failed(error.to_string()),
                            Ok(_) => Change::Failed("Image changed during indexing.".into()),
                        }
                    }
                }
                Ok(None) => continue,
                Err(error) if pictures::missing(&error) => continue,
                Err(error) => Change::Failed(error.to_string()),
            };
            if send
                .send(Ok(Row {
                    path: path.into(),
                    change: row,
                }))
                .is_err()
            {
                break;
            }
        }
        Ok(())
    }
}

fn flush(
    db: &mut Connection,
    pending: &mut Vec<Row>,
    profile: &str,
    progress: &mut Progress,
) -> Result<()> {
    let transaction = db.transaction()?;
    {
        let mut seen = transaction.prepare_cached("INSERT INTO seen VALUES (?)")?;
        let mut save = transaction.prepare_cached(
            "INSERT INTO images (path, stamp, profile, text, error) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(path) DO UPDATE SET stamp = excluded.stamp, profile = excluded.profile,
                 text = excluded.text, error = excluded.error",
        )?;
        for Row { path, change } in pending.drain(..) {
            seen.execute([&path])?;
            let error = match change {
                Change::Cached => {
                    progress.reused += 1;
                    None
                }
                Change::Failed(error) => Some(error),
                Change::Update { stamp, text, error } => {
                    save.execute(params![path, stamp, profile, text, error])?;
                    if error.is_none() {
                        progress.indexed += 1;
                    }
                    error
                }
            };
            if let Some(error) = error {
                if progress.failed < 8 {
                    eprintln!("{path}: {error}");
                }
                progress.failed += 1;
            }
        }
    }
    transaction.commit()?;
    Ok(())
}

fn publish(
    status: &Status,
    progress: &mut Progress,
    started: Instant,
    last_report: &mut Option<Instant>,
) {
    progress.seconds = started.elapsed().as_secs_f64();
    *status.lock().unwrap() = progress.clone();
    if progress.state == "complete" || last_report.is_none_or(|last| last.elapsed().as_secs() >= 2)
    {
        let Progress {
            indexed,
            reused,
            failed,
            removed,
            seconds,
            ..
        } = progress;
        println!(
            "{indexed} indexed, {reused} reused, {failed} failed, {removed} removed in {seconds:.1} s"
        );
        *last_report = Some(Instant::now());
    }
}

pub fn record_error(status: &Status, error: anyhow::Error) {
    eprintln!("{error:#}");
    let mut progress = status.lock().unwrap();
    progress.state = "error";
    progress.error = Some(format!("{error:#}"));
}
