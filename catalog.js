import { lstat } from 'node:fs/promises';
import { extname } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

const imageTypes = new Map([
  ['.jpg', 'image/jpeg'], ['.jpeg', 'image/jpeg'], ['.jfif', 'image/jpeg'],
  ['.png', 'image/png'], ['.webp', 'image/webp'], ['.avif', 'image/avif'],
  ['.gif', 'image/gif'], ['.tif', 'image/tiff'], ['.tiff', 'image/tiff'],
]);

export const imageType = (path) => imageTypes.get(extname(path).toLowerCase());

export async function fileStamp(path) {
  const info = await lstat(path, { bigint: true });
  return info.isFile() ? `${info.size}:${info.mtimeNs}:${info.ctimeNs}` : null;
}

export function openDatabase(path) {
  const db = new DatabaseSync(path);
  db.exec('PRAGMA busy_timeout = 5000');
  return db;
}

export function createCatalog(path) {
  const db = openDatabase(path);
  db.exec(`
    PRAGMA journal_mode = WAL;
    CREATE TABLE IF NOT EXISTS images (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      path TEXT UNIQUE NOT NULL,
      stamp TEXT NOT NULL,
      profile TEXT NOT NULL,
      text TEXT NOT NULL,
      error TEXT
    );
    CREATE VIRTUAL TABLE IF NOT EXISTS image_text USING fts5(
      text, content='images', content_rowid='id'
    );
    CREATE TRIGGER IF NOT EXISTS image_insert AFTER INSERT ON images BEGIN
      INSERT INTO image_text(rowid, text) VALUES (new.id, new.text);
    END;
    CREATE TRIGGER IF NOT EXISTS image_update AFTER UPDATE OF text ON images
    WHEN old.text <> new.text BEGIN
      INSERT INTO image_text(image_text, rowid, text) VALUES ('delete', old.id, old.text);
      INSERT INTO image_text(rowid, text) VALUES (new.id, new.text);
    END;
    CREATE TRIGGER IF NOT EXISTS image_delete AFTER DELETE ON images BEGIN
      INSERT INTO image_text(image_text, rowid, text) VALUES ('delete', old.id, old.text);
    END;
  `);
  return db;
}

export function makeSearch(db) {
  const pageSize = 24;
  const find = db.prepare(`
    SELECT i.id, i.path, snippet(image_text, 0, '', '', ' … ', 18) AS excerpt
    FROM image_text JOIN images AS i ON i.id = image_text.rowid
    WHERE image_text MATCH ? AND image_text.rowid < ?
    ORDER BY image_text.rowid DESC LIMIT ?
  `);
  return (query, before) => {
    const terms = query.normalize('NFC').match(/[\p{L}\p{N}\p{M}]+/gu);
    const matches = terms ? find.all(terms.map((term) => `"${term}"`).join(' AND '), before, pageSize + 1) : [];
    const results = matches.slice(0, pageSize);
    return { results, next: matches.length > pageSize ? results.at(-1).id : null };
  };
}
