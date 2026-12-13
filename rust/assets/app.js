const byId = (id) => document.getElementById(id);
const form = byId('search');
let pending;
let current = new URLSearchParams(location.search).get('q') || '';

async function load(params, append = false) {
  pending?.abort();
  const request = new AbortController();
  pending = request;
  byId('note').hidden = false;
  byId('note').textContent = 'Searching…';
  try {
    const response = await fetch(`/fragments/search?${params}`, { signal: request.signal });
    const fragment = document.createElement('template');
    fragment.innerHTML = await response.text();
    if (pending !== request) return;
    if (!fragment.content.querySelector('#note')) throw new Error('Search failed.');
    if (!append || !response.ok) {
      byId('results').replaceChildren(fragment.content);
      return;
    }
    const cards = fragment.content.querySelector('#cards');
    const first = cards.querySelector('a');
    byId('cards').append(...cards.children);
    byId('more')?.remove();
    const next = fragment.content.querySelector('#more');
    if (next) byId('results').append(next);
    const count = byId('cards').childElementCount;
    byId('shown').textContent = `${count.toLocaleString()} shown`;
    byId('note').hidden = true;
    first?.focus();
  } catch (error) {
    if (pending === request && error.name !== 'AbortError') byId('note').textContent = error.message;
  }
}

form.addEventListener('submit', (event) => {
  event.preventDefault();
  current = byId('query').value.trim();
  if (current) void load(new URLSearchParams({ q: current }));
});

byId('results').addEventListener('click', (event) => {
  if (event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  const more = event.target.closest('#more');
  if (!more) return;
  event.preventDefault();
  void load(new URL(more.href).searchParams, true);
});

byId('results').addEventListener('error', (event) => {
  if (event.target instanceof HTMLImageElement) event.target.parentElement.textContent = 'Preview unavailable';
}, true);

async function refresh() {
  try {
    const response = await fetch('/fragments/status');
    if (!response.ok) throw new Error('Status unavailable');
    const fragment = document.createElement('template');
    fragment.innerHTML = await response.text();
    const state = fragment.content.querySelector('#state');
    if (state.dataset.state === 'indexing') byId('state').textContent = state.textContent;
    else byId('state').replaceWith(state);
    byId('library').replaceWith(fragment.content.querySelector('#library'));
    if (state.dataset.state !== 'indexing') {
      if (current) void load(new URLSearchParams({ q: current }));
      return;
    }
  } catch {
    byId('state').textContent = 'Reconnecting';
  }
  setTimeout(refresh, 1000);
}

if (byId('state').dataset.state === 'indexing') setTimeout(refresh, 1000);
