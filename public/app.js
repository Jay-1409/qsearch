const byId = (id) => document.getElementById(id);
const form = byId('search');
const input = byId('query');
const results = byId('results');
const note = byId('note');
const more = byId('more');
let query = '';
let cursor = null;
let pending;
let state = 'indexing';

function card({ id, path, excerpt }) {
  const item = document.createElement('li');
  item.className = 'card';
  const link = document.createElement('a');
  link.href = `/image/${id}?original=1`;
  link.target = '_blank';
  link.rel = 'noopener';
  link.setAttribute('aria-label', `Open original image: ${path} (new tab)`);
  const preview = document.createElement('div');
  preview.className = 'preview';
  const image = document.createElement('img');
  image.alt = '';
  image.loading = 'lazy';
  image.src = `/image/${id}`;
  image.addEventListener('error', () => { preview.textContent = 'Preview unavailable'; });
  preview.append(image);
  const body = document.createElement('div');
  body.className = 'card-body';
  const title = document.createElement('h3');
  title.textContent = path;
  const text = document.createElement('p');
  text.textContent = excerpt;
  body.append(title, text);
  link.append(preview, body);
  item.append(link);
  return item;
}

async function search(append = false) {
  pending?.abort();
  const request = new AbortController();
  pending = request;
  if (!append) {
    results.replaceChildren();
    cursor = null;
    more.hidden = true;
    byId('shown').textContent = '';
  }
  more.disabled = true;
  note.hidden = false;
  note.textContent = 'Searching…';
  try {
    const params = new URLSearchParams({ q: query });
    if (append) params.set('before', cursor);
    const response = await fetch(`/api/search?${params}`, { signal: request.signal });
    const data = await response.json();
    if (pending !== request) return;
    if (!response.ok) throw new Error(data.error);
    const cards = data.results.map(card);
    results.append(...cards);
    if (append) cards[0]?.querySelector('a').focus();
    cursor = data.next;
    more.hidden = !cursor;
    const count = results.childElementCount;
    byId('shown').textContent = count ? `${count.toLocaleString()} shown` : '';
    note.hidden = count > 0;
    note.textContent = state === 'indexing' ? 'No matches yet. Indexing is in progress.' : 'No images match this search.';
  } catch (error) {
    if (pending !== request || error.name === 'AbortError') return;
    note.textContent = error.message || 'Search failed.';
  } finally {
    if (pending === request) more.disabled = false;
  }
}

form.addEventListener('submit', (event) => {
  event.preventDefault();
  query = input.value.trim();
  if (query) void search();
});
more.addEventListener('click', () => { if (cursor) void search(true); });

async function refreshStatus() {
  try {
    const response = await fetch('/api/status');
    if (!response.ok) throw new Error('Status unavailable');
    const data = await response.json();
    const finished = state === 'indexing' && data.state !== 'indexing';
    state = data.state;
    const pill = byId('state');
    pill.dataset.state = state;
    pill.textContent = { indexing: 'Indexing', complete: 'Scan complete', error: 'Scan stopped' }[state];
    byId('folder').textContent = data.folder;
    for (const field of ['indexed', 'reused', 'failed']) byId(field).textContent = data[field].toLocaleString();
    byId('failures').hidden = data.failed === 0;
    byId('scan-error').hidden = !data.error;
    byId('scan-error').textContent = data.error ?? '';
    if (finished && query) void search();
    if (state !== 'indexing') return;
  } catch {
    byId('state').textContent = 'Reconnecting';
  }
  setTimeout(refreshStatus, 1000);
}

void refreshStatus();
