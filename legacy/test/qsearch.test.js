import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdtemp, mkdir, readdir, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Writable } from 'node:stream';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import sharp from 'sharp';
import { openDatabase } from '../catalog.js';
import { createHandler } from '../server.js';

const cli = fileURLToPath(new URL('../cli.js', import.meta.url));
const exec = promisify(execFile);

function wordImage(word) {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="960" height="320">
    <rect width="100%" height="100%" fill="white"/>
    <text x="480" y="186" text-anchor="middle" font-family="sans-serif" font-size="88" fill="black">${word}</text>
  </svg>`;
  return sharp(Buffer.from(svg)).png().toBuffer();
}

test('indexes real image text, serves results, and resumes across file changes', { timeout: 60_000 }, async () => {
  const temp = await realpath(await mkdtemp(join(tmpdir(), 'qsearch-')));
  const images = join(temp, 'collection');
  const storage = join(temp, 'catalog');
  await mkdir(join(images, 'nested'), { recursive: true });
  const photo = join(images, 'nested', 'photo.png');
  const remove = join(images, 'remove.png');
  const beautiful = await wordImage('beautiful');
  await writeFile(photo, beautiful);
  await writeFile(remove, await wordImage('waterfall'));
  await writeFile(join(images, 'ignored.mp4'), beautiful);
  const args = [cli, images, '--workers', '2', '--data-dir', storage];
  const run = () => exec(process.execPath, [...args, '--index-only'], { timeout: 30_000 });
  let db;
  try {
    assert.match((await run()).stdout, /2 indexed, 0 reused, 0 failed, 0 removed/);
    const database = (await readdir(storage)).find((name) => name.endsWith('.sqlite'));
    db = openDatabase(join(storage, database));
    const handler = await createHandler({
      root: images, folder: 'collection', db, getPort: () => 4040, getStatus: () => ({ state: 'complete' }),
    });
    const request = async (url, host = '127.0.0.1:4040') => {
      const chunks = [];
      const headers = new Headers();
      const response = new Writable({ write(chunk, _, done) { chunks.push(chunk); done(); } });
      response.setHeader = (key, value) => headers.set(key, value);
      response.writeHead = (status, values = {}) => {
        response.statusCode = status;
        for (const [key, value] of Object.entries(values)) headers.set(key, value);
        return response;
      };
      await handler({ method: 'GET', headers: { host }, url }, response);
      return new Response(Buffer.concat(chunks), { status: response.statusCode ?? 200, headers });
    };
    const json = async (path) => (await request(path)).json();
    const search = (term) => json(`/api/search?${new URLSearchParams({ q: term })}`);
    assert.deepEqual(await json('/api/status'), { folder: 'collection', state: 'complete' });
    assert.equal((await request('/', 'example.com')).status, 403);
    assert.match(await (await request('/')).text(), /QSearch/);
    const { results } = await search('BEAUTIFUL');
    assert.equal(results.length, 1);
    assert.match(results[0].path, /nested[\\/]photo\.png$/);
    assert.match(results[0].excerpt, /beautiful/i);
    assert.deepEqual((await search('photo')).results, []);
    assert.deepEqual((await search('beautiful" OR waterfall')).results, []);
    const preview = await request(`/image/${results[0].id}`);
    assert.equal(preview.headers.get('Content-Type'), 'image/jpeg');
    assert.equal((await sharp(Buffer.from(await preview.arrayBuffer())).metadata()).width, 560);
    const original = await request(`/image/${results[0].id}?original=1`);
    assert.deepEqual(Buffer.from(await original.arrayBuffer()), beautiful);

    assert.match((await run()).stdout, /0 indexed, 2 reused, 0 failed, 0 removed/);
    await writeFile(photo, await wordImage('sunshine'));
    assert.equal((await request(`/image/${results[0].id}`)).status, 404);
    await rm(remove);
    assert.match((await run()).stdout, /1 indexed, 0 reused, 0 failed, 1 removed/);
    assert.deepEqual((await search('beautiful')).results, []);
    assert.deepEqual((await search('waterfall')).results, []);
    assert.equal((await search('sunshine')).results[0].id, results[0].id);

    db.exec(`
      WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 25)
      INSERT INTO images (path, stamp, profile, text)
      SELECT 'fixture-' || i || '.jpg', 'stamp', 'test', 'sunshine' FROM n;
    `);
    const first = await search('sunshine');
    const second = await json(`/api/search?q=sunshine&before=${first.next}`);
    assert.equal(first.results.length, 24);
    assert.equal(second.results.length, 2);
    assert.equal(second.next, null);
    assert.equal(new Set([...first.results, ...second.results].map(({ id }) => id)).size, 26);

    const lock = openDatabase(join(storage, `${database}.lock`));
    try {
      lock.exec('BEGIN IMMEDIATE');
      await assert.rejects(run(), /This folder is already being indexed/);
    } finally {
      lock.close();
    }
  } finally {
    db?.close();
    await rm(temp, { recursive: true, force: true });
  }
});
