// Builds the website into site/dist: node site/build.mjs
// SITE_URL sets the address it will be served from.
import { createHash } from 'node:crypto'
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import ru from './text/ru.mjs'
import en from './text/en.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const out = join(here, 'dist')
const SITE = process.env.SITE_URL || 'https://user110611.github.io/nyxar/'
const REPO = 'https://github.com/user110611/nyxar'
const RAW = 'https://raw.githubusercontent.com/user110611/nyxar/main'
// Bing, Yandex and others accept news about pages signed with this public key.
const INDEXNOW = 'ca95dfcb6333dd88bc6f5743037aab85'
const version = readFileSync(join(here, '../Cargo.toml'), 'utf8').match(/^version = "(.+)"/m)[1]
const read = f => readFileSync(join(here, f))
const tag = f => createHash('sha256').update(read(f)).digest('hex').slice(0, 8)
const esc = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')

const commands = {
  windows: ['Windows', `irm ${RAW}/install.ps1 | iex`],
  unix: ['macOS, Linux', `curl -fsSL ${RAW}/install.sh | sh`],
  source: [null, `cargo install --git ${REPO} nyxar --locked`],
}

// What each stop of the tour points at, in cells of the 104-column picture:
// column, row, width, height; then where Yux sits along the top edge and what he does.
const spots = {
  chat: [[1, 11, 101, 1, 0.94, 'watch'], [1, 13, 60, 5, 0.9, 'read'], [1, 19, 100, 8, 0.8, 'write'], [1, 28, 60, 2, 0.9, 'work'], [0, 37, 104, 1, 0.55, 'talk']],
  permission: [[4, 17, 76, 5, 0.9, 'watch'], [5, 23, 60, 3, 0.9, 'ask']],
  models: [[4, 6, 88, 5, 0.6, 'hop'], [4, 11, 88, 3, 0.6, 'swing'], [4, 4, 40, 1, 0.9, 'think']],
  attach: [[1, 9, 82, 4, 0.5, 'watch'], [1, 9, 82, 4, 0.12, 'read']],
  limit: [[1, 20, 62, 2, 0.9, 'limit']],
  settings: [[10, 3, 66, 9, 0.7, 'love'], [10, 13, 66, 9, 0.7, 'write']],
}
const rows = { chat: 38, permission: 30, models: 30, attach: 14, limit: 26, settings: 30 }

const install = (t, id) => `
<div class="install" data-install>
  <div class="os" role="tablist" aria-label="${esc(t.nav.install)}">
    ${Object.entries(commands).map(([os, [name]], i) => `<button role="tab" id="${id}-${os}" aria-controls="${id}-cmd" aria-selected="${i === 0}" tabindex="${i ? -1 : 0}" data-cmd="${esc(commands[os][1])}" data-os="${os}">${name ?? t.source}</button>`).join('\n    ')}
  </div>
  <div class="cmd" role="tabpanel" id="${id}-cmd">
    <code tabindex="0">${esc(commands.windows[1])}</code>
    <button class="btn" data-copy>${t.copy}</button>
  </div>
</div>`

const page = (t, path) => {
  const up = path ? '../' : ''
  const other = path ? '../' : 'en/'
  const url = SITE + path
  const a = f => `${up}${f}?v=${tag(f)}`
  const data = {
    copy: t.copy, copied: t.copied, copyFailed: t.copyFailed, yux: t.yux, tour: { next: t.tour.next, again: t.tour.again }, base: up,
    yuxFile: a('yux.json'), hatFile: a('yux-hat.json'),
  }
  const ld = [
    {
      '@context': 'https://schema.org', '@type': 'SoftwareApplication', name: 'Nyxar CLI', alternateName: ['nyxar', 'Nyxar'],
      description: t.description, url, image: SITE + 'og.png', softwareVersion: version,
      applicationCategory: 'DeveloperApplication', operatingSystem: 'Windows, macOS, Linux',
      offers: { '@type': 'Offer', price: '0', priceCurrency: 'USD' }, license: 'https://opensource.org/licenses/MIT',
      downloadUrl: `${REPO}/releases/latest`, sameAs: [REPO], inLanguage: t.lang,
    },
    {
      '@context': 'https://schema.org', '@type': 'FAQPage', inLanguage: t.lang,
      mainEntity: t.faq.list.map(([q, x]) => ({ '@type': 'Question', name: q, acceptedAnswer: { '@type': 'Answer', text: x } })),
    },
  ]
  return `<!DOCTYPE html>
<html lang="${t.lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${esc(t.title)}</title>
<meta name="description" content="${esc(t.description)}">
<link rel="canonical" href="${url}">
<link rel="alternate" hreflang="ru" href="${SITE}">
<link rel="alternate" hreflang="en" href="${SITE}en/">
<link rel="alternate" hreflang="x-default" href="${SITE}en/">
<meta property="og:type" content="website">
<meta property="og:site_name" content="Nyxar CLI">
<meta property="og:title" content="${esc(t.title)}">
<meta property="og:description" content="${esc(t.description)}">
<meta property="og:url" content="${url}">
<meta property="og:image" content="${SITE}og.png">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta name="twitter:card" content="summary_large_image">
<meta name="theme-color" content="#0e4a57">
<!-- verification -->
<link rel="icon" href="${a('icon.png')}" type="image/png">
<link rel="preload" href="${up}fonts/handjet-latin.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="${a('style.css')}">
<script type="application/ld+json">${JSON.stringify(ld).replace(/</g, '\\u003c')}</script>
</head>
<body>
<header class="top">
  <nav>
    <a href="#tour">${t.nav.tour}</a>
    <a href="#play">${t.nav.play}</a>
    <a href="#install">${t.nav.install}</a>
    <span class="gap"></span>
    <a href="${REPO}">GitHub</a>
    <a href="${other}" hreflang="${path ? 'ru' : 'en'}" lang="${path ? 'ru' : 'en'}">${t.nav.other}</a>
  </nav>
</header>

<main>
<section class="hero" data-stop="hero">
  <canvas class="sky" data-sky="dusk" aria-hidden="true"></canvas>
  <div class="wrap">
    <h1><span data-perch="hero" data-at="0.8">Nyxar CLI</span></h1>
    <p class="lede">${t.lede}</p>
    ${install(t, 'a')}
    <p class="small">${t.version(version)}</p>
  </div>
</section>

<div class="night">
<section class="tour" id="tour" data-stop="tour">
  <div class="wrap">
    <h2>${t.tour.title}</h2>
    <p class="intro">${t.tour.intro}</p>
    <div class="guide">
      <div class="frame" data-frame>
        ${t.tour.shots.map((s, i) => `<div class="shot"${i ? ' hidden' : ''} data-shot="${s.id}" data-rows="${rows[s.id]}"><img src="${a(`shots/${t.lang}/${s.id}.svg`)}" width="980" height="${rows[s.id] * 19 + 44}" alt="${esc(s.alt)}"${i ? ' loading="lazy"' : ''}><i class="mark"></i></div>`).join('\n        ')}
      </div>
      <div class="stops">
        ${t.tour.shots.map(s => `<h3>${s.title}</h3>
        <ul>
          ${s.stops.map(([name, text], k) => `<li><button data-stop-shot="${s.id}" data-spot="${spots[s.id][k].join(',')}"><b>${name}</b></button><p>${text}</p></li>`).join('\n          ')}
        </ul>`).join('\n        ')}
        <button class="btn next" data-next>${t.tour.next}</button>
      </div>
    </div>
  </div>
</section>

<section class="play" id="play" data-stop="play">
  <div class="wrap">
    <h2>${t.play.title}</h2>
    <p class="intro">${t.play.intro}</p>
    <div class="tasks">${Object.entries(t.play.tasks).map(([k, v]) => `<button class="btn" data-task="${k}">${v}</button>`).join('')}</div>
    <div class="term" data-perch="play" data-at="0.85">
      <div class="log" data-log role="log" aria-label="${esc(t.play.label)}" tabindex="0"></div>
      <div class="ask" data-ask hidden></div>
      <form class="prompt" data-form><label><span aria-hidden="true">›</span><input data-input autocomplete="off" autocapitalize="off" spellcheck="false" enterkeyhint="send" placeholder="${esc(t.play.placeholder)}" aria-label="${esc(t.play.placeholder)}"></label><button>${t.play.send}</button></form>
      <div class="status"><b>nyxar</b> <span data-model>claude-opus-5-5</span> <span>auto-edit</span> <span class="cost" data-cost>$0.00</span></div>
    </div>
  </div>
</section>

<section class="moods" data-stop="moods">
  <div class="wrap">
    <div class="stage"><canvas class="moon" data-moon aria-hidden="true"></canvas><i class="branch" data-perch="moods" data-at="0.5" data-size="big" data-tone="ink"></i></div>
    <div>
      <h2>${t.moods.title}</h2>
      <p class="intro">${t.moods.intro}</p>
      <div class="moodlist">${t.moods.list.map(([m, name]) => `<button data-mood="${m}" aria-pressed="false">${name}</button>`).join('')}</div>
    </div>
  </div>
</section>

<section class="more" data-stop="more">
  <div class="wrap">
    <h2><span data-perch="more" data-at="0.85">${t.more.title}</span></h2>
    <dl>
      ${t.more.list.map(([k, v]) => `<div><dt>${k}</dt><dd>${esc(v)}</dd></div>`).join('\n      ')}
    </dl>
  </div>
</section>
</div>

<div class="day">
<canvas class="sky" data-sky="dawn" aria-hidden="true"></canvas>
<section class="setup" id="install" data-stop="install">
  <div class="wrap">
    <h2><span data-perch="install" data-at="0.8" data-tone="ink">${t.install.title}</span></h2>
    ${install(t, 'b')}
    <ol>
      ${t.install.steps.map(([k, v]) => `<li><b>${k}</b><p>${v}</p></li>`).join('\n      ')}
    </ol>
    <p>${t.install.files} <a href="${REPO}/releases/latest">${t.install.filesLink}</a>.</p>
  </div>
</section>
<section class="faq">
  <div class="wrap">
    <h2>${t.faq.title}</h2>
    <div>
    ${t.faq.list.map(([q, x], i) => `<details${i ? '' : ' open'}><summary>${q}</summary><p>${x}</p></details>`).join('\n    ')}
    </div>
  </div>
</section>
<footer data-stop="foot">
  <i class="wire" data-perch="foot" data-at="0.5" data-tone="ink" data-hang></i>
  <div class="wrap">
    <p>${t.foot.night}</p>
    <nav>
      <a href="${REPO}">GitHub</a>
      <a href="${REPO}/blob/main/CHANGELOG.md">${t.foot.changes}</a>
      <a href="${REPO}/issues">${t.foot.issues}</a>
      <a href="${REPO}/blob/main/LICENSE">${t.foot.license}</a>
      <a href="${other}" hreflang="${path ? 'ru' : 'en'}">${t.nav.other}</a>
    </nav>
  </div>
</footer>
</div>
</main>

<button class="yux" data-yux aria-label="${esc(t.yux.pet)}" hidden><canvas width="152" height="64"></canvas></button>
<p class="say" data-say hidden aria-hidden="true"></p>
<script type="application/json" id="data">${JSON.stringify(data).replace(/</g, '\\u003c')}</script>
<script type="application/json" id="play-text">${JSON.stringify(t.play.t, (k, v) => (typeof v === 'function' ? v('{}') : v)).replace(/</g, '\\u003c')}</script>
<script type="module" src="${a('site.js')}"></script>
</body>
</html>
`
}

rmSync(out, { recursive: true, force: true })
mkdirSync(join(out, 'en'), { recursive: true })
for (const f of ['fonts', 'shots', 'style.css', 'site.js', 'yux.json', 'yux-hat.json', 'og.png', 'icon.png']) cpSync(join(here, f), join(out, f), { recursive: true })
const extra = process.env.GOOGLE_SITE_VERIFICATION ? `<meta name="google-site-verification" content="${esc(process.env.GOOGLE_SITE_VERIFICATION)}">` : ''
const write = (f, s) => writeFileSync(join(out, f), s)
write('index.html', page(ru, '').replace('<!-- verification -->\n', extra))
write('en/index.html', page(en, 'en/').replace('<!-- verification -->\n', extra))
write('404.html', `<!DOCTYPE html><html lang="ru"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta name="robots" content="noindex"><title>404, Nyxar CLI</title><link rel="stylesheet" href="${SITE}style.css"></head><body class="missing"><main><h1>404</h1><p>${ru.missing.title}. ${ru.missing.text}</p><p lang="en">${en.missing.title}. ${en.missing.text}</p><p><a href="${SITE}">${ru.missing.home}</a> <a href="${SITE}en/" lang="en">${en.missing.home}</a></p></main></body></html>\n`)
const day = new Date().toISOString().slice(0, 10)
const alt = `<xhtml:link rel="alternate" hreflang="ru" href="${SITE}"/><xhtml:link rel="alternate" hreflang="en" href="${SITE}en/"/>`
write('sitemap.xml', `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:xhtml="http://www.w3.org/1999/xhtml">\n${['', 'en/'].map(p => `<url><loc>${SITE}${p}</loc><lastmod>${day}</lastmod>${alt}</url>`).join('\n')}\n</urlset>\n`)
write('robots.txt', `User-agent: *\nAllow: /\nSitemap: ${SITE}sitemap.xml\n`)
write(`${INDEXNOW}.txt`, INDEXNOW)
write('indexnow.json', JSON.stringify({ host: new URL(SITE).host, key: INDEXNOW, keyLocation: `${SITE}${INDEXNOW}.txt`, urlList: [SITE, `${SITE}en/`] }))
console.log(`nyxar ${version} -> ${out} for ${SITE}`)
