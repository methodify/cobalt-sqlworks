// Search, the small-screen page list, and the download links. Every page reads without it.
(() => {
  const box = document.querySelector('dialog.search'), input = box.querySelector('input'), list = box.querySelector('ol');
  let index;
  const open = async () => {
    box.showModal(); input.select();
    if (!index) { try { index = await (await fetch('/docs/search.json')).json(); } catch { list.innerHTML = '<li>The search index could not be loaded. Reload the page to try again.</li>'; } show(); }
  };
  const esc = s => s.replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
  const show = () => {
    const words = input.value.toLowerCase().split(/\s+/).filter(Boolean);
    if (!index || !words.length) { list.innerHTML = ''; return; }
    const found = index.map(e => {
      const p = e.p.toLowerCase(), h = e.h.toLowerCase(), t = e.t.toLowerCase();
      let score = 0;
      for (const w of words) { const s = (h.includes(w) ? 8 : 0) + (p.includes(w) ? (e.h ? 2 : 10) : 0) + (t.includes(w) ? 1 : 0); if (!s) return null; score += s; }
      return { e, score };
    }).filter(Boolean).sort((a, b) => b.score - a.score).slice(0, 12);
    list.innerHTML = found.map(({ e }) => {
      const at = Math.max(0, e.t.toLowerCase().indexOf(words[0]) - 50);
      let text = esc((at ? '\u2026' : '') + e.t.slice(at, at + 170));
      for (const w of words) text = text.replace(new RegExp(w.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'gi'), '<mark>$&</mark>');
      return `<li><a href="${e.u}"><strong>${esc(e.h || e.p)}</strong>${e.h ? `<span>${esc(e.p)}</span>` : ''}<p>${text}</p></a></li>`;
    }).join('') || '<li class="none">Nothing in the guide has all of those words. Try fewer.</li>';
  };
  document.querySelectorAll('[data-search]').forEach(b => b.addEventListener('click', open));
  input.addEventListener('input', show);
  list.addEventListener('click', e => { if (e.target.closest('a')) box.close(); });
  box.addEventListener('click', e => { if (e.target === box) box.close(); });
  box.querySelector('form').addEventListener('submit', e => { if (e.submitter === null || document.activeElement === input) { const a = list.querySelector('a'); if (a) { e.preventDefault(); box.close(); location.href = a.href; } } });
  document.addEventListener('keydown', e => {
    if ((e.key === '/' || (e.key === 'k' && (e.ctrlKey || e.metaKey))) && !/INPUT|TEXTAREA/.test(document.activeElement.tagName)) { e.preventDefault(); open(); }
  });

  const side = document.querySelector('.side');
  if (side && matchMedia('(max-width: 60rem)').matches) side.open = false;
  const here = document.querySelector('.side [aria-current]');
  if (here && side.open) { const s = side.querySelector('nav'); s.scrollTop = here.offsetTop - s.clientHeight / 2; }

  const dl = document.querySelector('#downloads');
  if (dl) (async () => {
    const kinds = [
      [/setup\.exe$/i, 'Windows', 'Installer', 'win'], [/windows.*\.zip$/i, 'Windows', 'Portable zip'],
      [/\.deb$/i, 'Linux', 'Debian and Ubuntu package', 'linux'], [/\.AppImage$/i, 'Linux', 'AppImage'], [/linux.*\.tar\.gz$/i, 'Linux', 'Tarball'],
      [/\.dmg$/i, 'macOS', 'Disk image for Apple silicon, not notarized', 'mac']];
    try {
      const r = await fetch('https://api.github.com/repos/methodify/cobalt-sqlworks/releases/latest', { headers: { Accept: 'application/vnd.github+json' } });
      if (!r.ok) throw r.status;
      const rel = await r.json(), rows = [];
      for (const [re, os, what, main] of kinds) { const a = rel.assets.find(a => re.test(a.name)); if (a) rows.push({ os, what, main, a }); }
      if (!rows.length) throw 'no files';
      let last;
      dl.querySelector('tbody').innerHTML = rows.map(({ os, what, a }) => { const th = os === last ? '' : os; last = os; return `<tr><th scope="row">${th}</th><td><a href="${esc(a.browser_download_url)}">${what}</a></td><td>${(a.size / 1048576).toFixed(0)} MB</td></tr>`; }).join('');
      const sums = rel.assets.find(a => /SHA256SUMS/.test(a.name));
      document.querySelector('#dl-note').innerHTML = `Version ${esc(rel.tag_name.replace(/^v/, ''))}, released ${rel.published_at.slice(0, 10)}.${sums ? ` <a href="${esc(sums.browser_download_url)}">SHA-256 checksums</a>.` : ''}`;
      const ua = navigator.userAgent, me = /Windows/.test(ua) ? 'win' : /Mac/.test(ua) ? 'mac' : /Linux/.test(ua) && !/Android/.test(ua) ? 'linux' : null;
      const mine = rows.find(x => x.main === me), b = document.querySelector('#dl-main');
      if (mine) { b.href = mine.a.browser_download_url; b.textContent = `Download for ${mine.os}`; document.querySelector('#dl-version').textContent = `Version ${rel.tag_name.replace(/^v/, '')}, ${(mine.a.size / 1048576).toFixed(0)} MB. Free, and no account needed.`; }
    } catch { /* the page's own links go to the releases page */ }
  })();
})();
