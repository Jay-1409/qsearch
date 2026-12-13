use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};

use anyhow::{Context, Result};
use regex::Regex;
use rusqlite::{Connection, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    Ok(db)
}

pub fn index_path(data: &Path, root: &Path) -> Result<PathBuf> {
    let root = root
        .to_str()
        .context("The image folder path must be Unicode.")?;
    #[cfg(windows)]
    let root = if let Some(unc) = root.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        root.strip_prefix(r"\\?\").unwrap_or(root).to_owned()
    };
    let key = format!("{:x}", Sha256::digest(root.as_bytes()));
    Ok(data.join(format!("{}.sqlite", &key[..24])))
}

pub fn initialize(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(include_str!("schema.sql"))
}

#[derive(Serialize)]
pub struct Match {
    pub id: i64,
    pub path: String,
    pub excerpt: String,
}

#[derive(Serialize)]
pub struct Page {
    pub results: Vec<Match>,
    pub next: Option<i64>,
}

pub fn search(db: &Connection, query: &str, before: i64) -> rusqlite::Result<Page> {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}\p{M}]+").unwrap());
    const PAGE_SIZE: usize = 24;
    let normalized: String = query.nfc().collect();
    let terms = WORDS
        .find_iter(&normalized)
        .map(|word| format!("\"{}\"", word.as_str()))
        .collect::<Vec<_>>()
        .join(" AND ");
    let mut results = Vec::new();
    if !terms.is_empty() {
        let mut stmt = db.prepare_cached(
            "SELECT i.id, i.path, snippet(image_text, 0, '', '', ' … ', 18)
             FROM image_text JOIN images AS i ON i.id = image_text.rowid
             WHERE image_text MATCH ? AND image_text.rowid < ?
             ORDER BY image_text.rowid DESC LIMIT ?",
        )?;
        results = stmt
            .query_map(params![terms, before, PAGE_SIZE + 1], |row| {
                Ok(Match {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    excerpt: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
    }
    let next = if results.len() > PAGE_SIZE {
        results.truncate(PAGE_SIZE);
        results.last().map(|item| item.id)
    } else {
        None
    };
    Ok(Page { results, next })
}
