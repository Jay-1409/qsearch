import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { makeSearch, openDatabase } from '../../legacy/catalog.js';

const binary = resolve(process.argv[2] ?? `rust/target/debug/qsearch${process.platform === 'win32' ? '.exe' : ''}`);
const legacy = fileURLToPath(new URL('../../legacy/cli.js', import.meta.url));
const temp = mkdtempSync(join(tmpdir(), 'qsearch-compat-'));
const images = join(temp, 'collection with spaces');
const storage = join(temp, 'existing index');
const photo = join(images, 'nested', 'photo.png');
const fixture = (word) => readFileSync(new URL(`./fixtures/${word}.png`, import.meta.url));
const args = [images, '--data-dir', storage, '--index-only', '--workers', '1'];
const runLegacy = () => execFileSync(process.execPath, [legacy, ...args], { encoding: 'utf8', timeout: 30_000 });
const runRust = (...options) => execFileSync(binary, [...args, ...options], { encoding: 'utf8', timeout: 30_000 });

let db;
try {
  mkdirSync(join(images, 'nested'), { recursive: true });
  writeFileSync(photo, fixture('beautiful'));
  assert.match(runLegacy(), /1 indexed, 0 reused, 0 failed, 0 removed/);
  const databases = () => readdirSync(storage).filter((name) => name.endsWith('.sqlite'));
  const [database] = databases();
  db = openDatabase(join(storage, database));
  const search = makeSearch(db);
  const find = (word) => search(word, Number.MAX_SAFE_INTEGER).results;
  const [{ id }] = find('beautiful');
  const row = () => ({ ...db.prepare('SELECT * FROM images').get() });
  const before = row();
  assert.match(runRust(), /0 indexed, 1 reused, 0 failed, 0 removed/);
  assert.deepEqual(databases(), [database]);
  assert.deepEqual(row(), before);

  writeFileSync(photo, fixture('sunshine'));
  assert.match(runRust(), /1 indexed, 0 reused, 0 failed, 0 removed/);
  assert.deepEqual(find('beautiful'), []);
  assert.equal(find('sunshine')[0].id, id);
  assert.match(runLegacy(), /0 indexed, 1 reused, 0 failed, 0 removed/);

  assert.match(runRust('--max-edge', '640'), /1 indexed, 0 reused, 0 failed, 0 removed/);
  assert.equal(row().profile, 'eng-sparse-v1:640');
  const lock = openDatabase(join(storage, `${database}.lock`));
  try {
    lock.exec('BEGIN IMMEDIATE');
    assert.throws(runRust, /This folder is already being indexed/);
  } finally {
    lock.close();
  }
  console.log('Legacy and Rust reused and updated the same SQLite index and scan lock.');
} finally {
  db?.close();
  rmSync(temp, { recursive: true, force: true });
}
