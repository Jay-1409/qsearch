import { opendir, access } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { dirname, join, relative } from 'node:path';
import { parentPort, workerData } from 'node:worker_threads';
import sharp from 'sharp';
import tesseract from 'tesseract.js';
import { fileStamp, imageType, openDatabase } from './catalog.js';

const { root, database, dataDir, workers, maxEdge } = workerData;
const { createWorker, OEM, PSM } = tesseract;
const require = createRequire(import.meta.url);
const langPath = join(dirname(require.resolve('@tesseract.js-data/eng/package.json')), '4.0.0_best_int');
const profile = `eng-sparse-v1:${maxEdge}`;
const missing = (error) => error.code === 'ENOENT' || error.code === 'ENOTDIR';
const message = (error) => error.message ?? String(error);

sharp.concurrency(1);

async function* walk(directory) {
  const entries = await opendir(directory);
  for await (const entry of entries) {
    const path = join(directory, entry.name);
    if (entry.isDirectory() && path !== dataDir) {
      yield* walk(path);
    } else if (entry.isFile() && imageType(path)) {
      yield path;
    }
  }
}

async function makeOcr() {
  await access(join(langPath, 'eng.traineddata.gz'));
  let failInitialization;
  const failure = new Promise((_, reject) => { failInitialization = reject; });
  const ocr = await Promise.race([failure, createWorker('eng', OEM.LSTM_ONLY, {
    langPath,
    cacheMethod: 'none',
    errorHandler: (error) => failInitialization?.(new Error(message(error))),
  })]);
  failInitialization = null;
  return ocr;
}

async function scan() {
  const lock = openDatabase(`${database}.lock`);
  try {
    lock.exec('PRAGMA busy_timeout = 0; BEGIN IMMEDIATE');
  } catch (error) {
    lock.close();
    if (error.errcode === 5) throw new Error('This folder is already being indexed.');
    throw error;
  }

  const db = openDatabase(database);
  db.exec('PRAGMA synchronous = NORMAL; CREATE TEMP TABLE seen (path TEXT PRIMARY KEY) WITHOUT ROWID');
  const existing = db.prepare('SELECT stamp, profile, error FROM images WHERE path = ?');
  const markSeen = db.prepare('INSERT INTO seen VALUES (?)');
  const save = db.prepare(`
    INSERT INTO images (path, stamp, profile, text, error) VALUES (?, ?, ?, ?, ?)
    ON CONFLICT(path) DO UPDATE SET stamp = excluded.stamp, profile = excluded.profile,
      text = excluded.text, error = excluded.error
  `);

  const stats = { state: 'indexing', indexed: 0, reused: 0, failed: 0, removed: 0, seconds: 0 };
  const started = performance.now();
  const pending = [];
  let lastCommit = started;
  let stopped = false;
  let logCount = 0;

  function publish() {
    stats.seconds = (performance.now() - started) / 1000;
    parentPort.postMessage(stats);
  }

  function flush() {
    if (!pending.length) return;
    db.exec('BEGIN');
    try {
      for (const row of pending) {
        markSeen.run(row.path);
        if (row.stamp) save.run(row.path, row.stamp, profile, row.text, row.error);
      }
      db.exec('COMMIT');
    } catch (error) {
      db.exec('ROLLBACK');
      throw error;
    }
    pending.length = 0;
    lastCommit = performance.now();
    publish();
  }

  function record(row) {
    pending.push(row);
    if (pending.length >= 64 || performance.now() - lastCommit >= 300) flush();
  }

  function failed(path, error) {
    stats.failed++;
    if (logCount++ < 8) parentPort.postMessage({ warning: `${path}: ${message(error)}` });
  }

  const paths = walk(root);
  async function lane() {
    let ocr;
    try {
      while (!stopped) {
        const { value: file, done } = await paths.next();
        if (done || stopped) break;
        const path = relative(root, file);
        let stamp;
        try {
          stamp = await fileStamp(file);
        } catch (error) {
          if (!missing(error)) {
            failed(path, error);
            record({ path });
          }
        }
        if (stamp) {
          const old = existing.get(path);
          if (old?.stamp === stamp && old.profile === profile && old.error === null) {
            stats.reused++;
            record({ path });
          } else {
            ocr ??= await makeOcr();
            let text = '';
            let error = null;
            try {
              // shortcut: first frame/page only, extend if multi-frame text is needed
              const image = await sharp(file, { limitInputPixels: 64_000_000 })
                .autoOrient().flatten({ background: '#fff' }).resize(maxEdge, maxEdge, {
                  fit: 'inside', withoutEnlargement: true,
                }).toColourspace('b-w').png({ compressionLevel: 0 }).toBuffer();
              const result = await ocr.recognize(image, { tessedit_pageseg_mode: PSM.SPARSE_TEXT });
              text = result.data.text.trim().normalize('NFC');
            } catch (cause) {
              error = message(cause);
            }
            try {
              if (stamp !== await fileStamp(file)) throw new Error('Image changed during indexing.');
            } catch (cause) {
              if (missing(cause)) continue;
              failed(path, cause);
              record({ path });
              continue;
            }
            if (error !== null) failed(path, error);
            else stats.indexed++;
            record({ path, stamp, text, error });
          }
        }
      }
    } catch (error) {
      stopped = true;
      throw error;
    } finally {
      await ocr?.terminate();
    }
  }

  try {
    const results = await Promise.allSettled(Array.from({ length: workers }, lane));
    flush();
    const rejected = results.find((result) => result.status === 'rejected');
    if (rejected) throw rejected.reason;
    stats.removed = db.prepare('DELETE FROM images WHERE path NOT IN (SELECT path FROM seen)').run().changes;
    stats.state = 'complete';
    publish();
  } finally {
    await paths.return();
    db.close();
    lock.close();
  }
}

scan().catch((error) => parentPort.postMessage({ state: 'error', error: message(error) }));
