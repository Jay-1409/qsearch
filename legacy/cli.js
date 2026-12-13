import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdir, realpath, stat } from 'node:fs/promises';
import { availableParallelism } from 'node:os';
import { basename, join, resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { Worker } from 'node:worker_threads';
import { createCatalog } from './catalog.js';

const usage = `Usage: npm start -- <image-folder> [options]

  --workers <n>      Parallel OCR workers, up to 32 (default: up to 4)
  --max-edge <px>    Longest edge for OCR (default: 2200, range: 640–6000)
  --data-dir <path>  Location for indexes (default: .qsearch)
  --port <n>         Local HTTP port (default: 4040; use 0 for any free port)
  --no-open          Skip opening the browser
  --index-only       Scan and exit without starting the browser UI
  --help             Show usage`;

function number(value, label, min, max) {
  const parsed = Number(value);
  if (!/^\d+$/.test(value) || !Number.isInteger(parsed) || parsed < min || parsed > max) {
    throw new Error(`${label} must be an integer from ${min} to ${max}.`);
  }
  return parsed;
}

function openBrowser(url) {
  const commands = {
    darwin: ['open', url],
    win32: ['rundll32.exe', 'url.dll,FileProtocolHandler', url],
  };
  const [command, ...args] = commands[process.platform] ?? ['xdg-open', url];
  const browser = spawn(command, args, { detached: true, stdio: 'ignore' });
  browser.on('error', () => console.error(`Open ${url} in your browser.`));
  browser.unref();
}

async function main() {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      workers: { type: 'string', default: String(Math.min(4, Math.max(1, availableParallelism() - 1))) },
      'max-edge': { type: 'string', default: '2200' },
      'data-dir': { type: 'string', default: '.qsearch' },
      port: { type: 'string', default: '4040' },
      'no-open': { type: 'boolean' },
      'index-only': { type: 'boolean' },
      help: { type: 'boolean' },
    },
  });
  if (values.help) return console.log(usage);
  if (positionals.length !== 1) throw new Error(usage);

  const workers = number(values.workers, '--workers', 1, 32);
  const maxEdge = number(values['max-edge'], '--max-edge', 640, 6000);
  const port = number(values.port, '--port', 0, 65535);
  const root = await realpath(resolve(positionals[0]));
  if (!(await stat(root)).isDirectory()) throw new Error('Pass a directory containing images.');
  const folder = basename(root) || root;
  const cache = resolve(values['data-dir']);
  await mkdir(cache, { recursive: true });
  const dataDir = await realpath(cache);
  const key = createHash('sha256').update(root).digest('hex').slice(0, 24);
  const database = join(dataDir, `${key}.sqlite`);
  const db = createCatalog(database);
  let progress = { state: 'indexing', indexed: 0, reused: 0, failed: 0, removed: 0, seconds: 0 };
  let server;
  if (values['index-only']) {
    db.close();
  } else {
    const { listen } = await import('./server.js');
    server = await listen({ root, folder, db, port, getStatus: () => progress });
    const url = `http://127.0.0.1:${server.address().port}/`;
    console.log(`QSearch is running at ${url}`);
    if (!values['no-open']) openBrowser(url);
  }

  console.log(`Scanning ${root} with up to ${workers} OCR workers`);
  const worker = new Worker(new URL('./indexer.js', import.meta.url), {
    workerData: { root, database, dataDir, workers, maxEdge },
  });

  function fail(error) {
    if (progress.state === 'error') return;
    progress = { ...progress, state: 'error', error };
    console.error(error);
    if (values['index-only']) process.exitCode = 1;
    void worker.terminate();
  }

  let lastReport = -2;
  worker.on('message', (data) => {
    if (data.warning) return console.warn(data.warning);
    if (data.state === 'error') return fail(data.error);
    progress = data;
    if (data.state === 'complete' || data.seconds - lastReport >= 2) {
      console.log(`${data.indexed} indexed, ${data.reused} reused, ${data.failed} failed, ${data.removed} removed in ${data.seconds.toFixed(1)} s`);
      lastReport = data.seconds;
    }
    if (values['index-only'] && data.state === 'complete' && data.failed) process.exitCode = 1;
  });
  worker.on('error', (error) => fail(error.message));
  worker.on('exit', (code) => {
    if (progress.state === 'indexing') fail(`Indexing worker exited unexpectedly (${code}).`);
  });
}

main().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
