import { createReadStream } from 'node:fs';
import { readFile, realpath } from 'node:fs/promises';
import { createServer } from 'node:http';
import { isAbsolute, relative, resolve, sep } from 'node:path';
import { pipeline } from 'node:stream/promises';
import sharp from 'sharp';
import { fileStamp, imageType, makeSearch } from './catalog.js';

export async function createHandler({ root, folder, db, getStatus, getPort }) {
  const assets = new Map(await Promise.all([
    ['/', 'index.html', 'text/html; charset=utf-8'],
    ['/app.js', 'app.js', 'text/javascript; charset=utf-8'],
    ['/style.css', 'style.css', 'text/css; charset=utf-8'],
  ].map(async ([route, file, type]) => [route, { type, body: await readFile(new URL(`./public/${file}`, import.meta.url)) }])));
  const search = makeSearch(db);
  const image = db.prepare('SELECT path, stamp FROM images WHERE id = ? AND error IS NULL');

  return async (request, response) => {
    response.setHeader('X-Content-Type-Options', 'nosniff');
    response.setHeader('Content-Security-Policy', "default-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'");

    function send(status, body, type = 'text/plain; charset=utf-8') {
      response.writeHead(status, { 'Content-Type': type });
      response.end(body);
    }

    function json(data, status = 200) {
      response.setHeader('Cache-Control', 'no-store');
      send(status, JSON.stringify(data), 'application/json; charset=utf-8');
    }

    try {
      const port = getPort();
      if (![ `127.0.0.1:${port}`, `localhost:${port}`].includes(request.headers.host)) {
        return send(403, 'Open QSearch from its local address.');
      }
      if (request.method !== 'GET') return send(405, 'Method not allowed.');
      const { pathname, searchParams } = new URL(request.url, 'http://127.0.0.1');
      const asset = assets.get(pathname);
      if (asset) return send(200, asset.body, asset.type);
      if (pathname === '/api/status') return json({ folder, ...getStatus() });
      if (pathname === '/api/search') {
        const query = searchParams.get('q') ?? '';
        const before = Number(searchParams.get('before') ?? Number.MAX_SAFE_INTEGER);
        if (query.length > 160 || !Number.isSafeInteger(before) || before < 1) {
          return json({ error: 'Enter a search of up to 160 characters with a valid page cursor.' }, 400);
        }
        return json(search(query, before));
      }

      const match = /^\/image\/(\d+)$/.exec(pathname);
      const id = Number(match?.[1]);
      const record = Number.isSafeInteger(id) && image.get(id);
      if (!record) return send(404, 'Image not found.');
      const file = resolve(root, record.path);
      const fromRoot = relative(root, file);
      if (!imageType(file) || isAbsolute(fromRoot) || fromRoot === '..' || fromRoot.startsWith(`..${sep}`)) {
        return send(404, 'Image not found.');
      }
      if (await realpath(file) !== file || await fileStamp(file) !== record.stamp) {
        return send(404, 'Image has changed. Run a new scan.');
      }

      const original = searchParams.get('original') === '1';
      const etag = `"${record.stamp}-${original ? 'original' : 'preview'}"`;
      response.setHeader('Cache-Control', 'private, no-cache');
      response.setHeader('ETag', etag);
      if (request.headers['if-none-match'] === etag) return response.writeHead(304).end();
      if (original) {
        response.setHeader('Content-Type', imageType(file));
        return await pipeline(createReadStream(file), response);
      }
      const preview = await sharp(file, { limitInputPixels: 64_000_000 })
        .autoOrient().resize(560, 420, { fit: 'inside', withoutEnlargement: true })
        .flatten({ background: '#fff' }).jpeg({ quality: 76 }).toBuffer();
      return send(200, preview, 'image/jpeg');
    } catch (error) {
      if (response.destroyed) return;
      if (response.headersSent) return response.destroy();
      if (error.code === 'ENOENT' || error.code === 'ENOTDIR') return send(404, 'Image not found.');
      console.error(error.message);
      return json({ error: 'QSearch could not complete this request.' }, 500);
    }
  };
}

export async function listen({ port, ...options }) {
  const handler = await createHandler({ ...options, getPort: () => server.address().port });
  const server = createServer(handler);
  await new Promise((ready, reject) => {
    server.once('error', reject);
    server.listen(port, '127.0.0.1', ready);
  });
  return server;
}
