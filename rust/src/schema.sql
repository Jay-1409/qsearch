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
