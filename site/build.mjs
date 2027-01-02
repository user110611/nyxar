// Builds the website into site/dist: node site/build.mjs
// SITE_URL sets the address it will be served from.
import { createHash } from 'node:crypto'
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { glyph, plain, tint } from './glyphs.js'

const here = dirname(fileURLToPath(import.meta.url))
// The languages of the site as the list shows them. Russian lies at the root, the others in folders of their own.
const LANGS = {
  en: 'English', ru: 'Русский', zh: '简体中文', es: 'Español', hi: 'हिन्दी', ar: 'العربية', pt: 'Português', fr: 'Français',
  de: 'Deutsch', ja: '日本語', ko: '한국어', id: 'Bahasa Indonesia', tr: 'Türkçe', it: 'Italiano', pl: 'Polski', uk: 'Українська',
}
const EXACT = { zh: 'zh-Hans', pt: 'pt-BR' }
const folder = lang => (lang === 'ru' ? '' : `${lang}/`)
const texts = {}
for (const lang of Object.keys(LANGS)) texts[lang] = (await import(`./text/${lang}.mjs`)).default
const { ru, en } = texts
// Every language has to say everything: a gap stops the build and not the reader.
const same = (a, b, at) => {
  if (typeof a !== typeof b || Array.isArray(a) !== Array.isArray(b)) throw new Error(`${at}: missing or of another kind`)
  if (Array.isArray(a) && a.length !== b.length) throw new Error(`${at}: ${b.length} instead of ${a.length}`)
  if (a && typeof a === 'object') for (const k of Object.keys(a)) same(a[k], b[k], `${at}.${k}`)
  if (typeof b === 'string' && !b.trim()) throw new Error(`${at}: empty`)
}
for (const [lang, t] of Object.entries(texts)) {
  t.demo.keys ??= en.demo.keys
  t.config.file ??= en.config.file
  t.missing ??= en.missing
  same(en, t, lang)
  if (t.lang !== lang) throw new Error(`${lang}: lang says ${t.lang}`)
}
// nyxar itself speaks three languages, so the recordings do too.
const SPOKEN = ['ru', 'en', 'it']
const shown = t => (SPOKEN.includes(t.lang) ? t.lang : 'en')
const out = join(here, 'dist')
const SITE = process.env.SITE_URL || 'https://nyxar-project.github.io/nyxar/'
const REPO = 'https://github.com/nyxar-project/nyxar'
const RAW = 'https://raw.githubusercontent.com/nyxar-project/nyxar/main'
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

// The look of the page is the same as in nyxar: one wordmark in blocks.
const NAME = ['█▄  █  ▀▄ ▄▀  ▀▄ ▄▀  ▄▀▀▀▄  █▀▀▀▄', '█ ▀▄█    █     ▄▀▄   █▀▀▀█  █▀▀█ ', '▀   ▀    ▀    ▀   ▀  ▀   ▀  ▀   ▀']
const wordmark = NAME.flatMap((row, y) => [...row].map((c, x) => {
  const top = '█▀'.includes(c), low = '█▄'.includes(c)
  return top || low ? `M${x} ${y * 2 + (top ? 0 : 1)}h1v${top && low ? 2 : 1}h-1z` : ''
})).join('')
const mark = `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 33 5"><path d="${wordmark}"/></svg>`)}`

const SCENES = ['fix', 'model', 'command', 'attach', 'limit', 'rewind', 'plan', 'sessions', 'settings']
const films = {}
const film = (lang, scene, size = 'wide') => films[lang + scene + size] ??= JSON.parse(read(`film/${lang}-${size}/${scene}.json`))
const lines = (f, s) => s.r.map(r => f.rows[r].filter((_, i) => i % 2).join(''))

// Pictures of the interface: a part of a recorded frame, drawn as SVG.
const W = 10, H = 20.5
function picture(f, s, [x0, y0, cols, rows], label) {
  const paths = new Map(), text = []
  const add = (color, d) => paths.set(color, (paths.get(color) ?? '') + d)
  const n = v => +v.toFixed(2)
  for (let y = y0; y < y0 + rows; y++) {
    let x = 0
    const row = f.rows[s.r[y]]
    for (let i = 0; i < row.length; i += 2) {
      let [fg, bg, mod] = f.styles[row[i]]
      if (mod & 64) [fg, bg] = [bg ?? '000000', fg ?? 'e5e5e5']
      fg ??= 'e5e5e5'
      const chars = [...row[i + 1]], look = `fill="#${fg}"${mod & 1 ? ' font-weight="700"' : ''}${mod & 2 ? ' opacity=".6"' : ''}`
      let run = '', start = 0
      const flush = () => { if (run.trim()) { const lead = run.length - run.trimStart().length; text.push(`<text x="${(start + lead) * W}" y="${n((y - y0) * H + 15)}" ${look}>${esc(run.trim())}</text>`) } run = '' }
      for (const c of chars) {
        const at = x++ - x0
        if (at < 0 || at >= cols) continue
        const px = at * W, py = (y - y0) * H
        if (bg) add('#' + bg, `M${px} ${n(py)}h${W}v${H}h-${W}z`)
        const d = glyph(c, px, py, W, H)
        if (c !== ' ' && plain(c) || c === ' ' && run) { if (!run) start = at; run += c; continue }
        flush()
        if (d) add('#' + fg, d.replace(/-?\d+\.\d{3,}/g, v => n(+v)))
        else if (tint(c)) add('#333', `M${px} ${n(py)}h${W}v${H}h-${W}z`)
        else if (c !== ' ') text.push(`<text x="${px + W / 2}" y="${n(py + 15)}" text-anchor="middle" ${look}>${esc(c)}</text>`)
      }
      flush()
    }
  }
  return `<svg class="shot" viewBox="0 0 ${cols * W} ${rows * H}" role="img" aria-label="${esc(label)}" style="--cols:${cols}">${[...paths].map(([c, d]) => `<path fill="${c}" d="${d}"/>`).join('')}${text.join('')}</svg>`
}
// What the pictures show: the scene, the frame in it, the row they start at and the part of the row.
const stills = {
  diff: ['fix', (s, t) => t.includes(' 14 + '), t => t.includes('Update('), 0, 8, 0, 66],
  ask: ['fix', s => s.p?.[3] === 'ask', t => t.includes('Bash  cargo test'), -1, 12, 3, 56],
  model: ['model', () => true, t => t.includes('╭'), 0, 17, 6, 92],
  limit: ['limit', (s, t, n) => s.p?.[3] === 'limit' && n > 40, t => t.includes('⚠'), -3, 8, 0, 60],
  attach: ['attach', (s, t) => t.includes('⇲'), t => t.includes('╭'), 0, 4, 0, 88],
  rewind: ['rewind', (s, t) => t.includes('⌕'), t => t.includes('╭'), 0, 8, 6, 82],
  plan: ['plan', (s, t) => t.includes('Bash(cargo test)') && t.includes('2/4'), t => t.includes('Cargo.toml'), 0, 9, 0, 52],
}
const place = (t, id) => {
  const [scene, frame, row, up, rows, x, cols] = stills[id], f = film(shown(t), scene)
  const n = f.states.findIndex((s, n) => frame(s, lines(f, s).join('\n'), n)), s = f.states[n]
  return { f, s, n, scene, crop: [x, lines(f, s).findIndex(row) + up, cols, rows] }
}
const still = (t, id) => { const { f, s, crop } = place(t, id); return picture(f, s, crop, `Nyxar CLI: ${t.features.list[id][0]}`) }
// The pictures come alive: keys to press from the still frame, or how many frames to play before and after it.
const lives = {
  diff: [16, 7], limit: [12, 26], attach: [16, 3], plan: [8, 22],
  ask: ['down', 'down', 'up', 'up'], model: ['down', 'down', 'right', 'down', 'up', 'left', 'up', 'up'], rewind: ['down', 'down', 'up', 'up'],
}
const live = (t, id) => {
  const { f, n, scene, crop } = place(t, id), plan = lives[id]
  let reel
  if (typeof plan[0] === 'string') {
    let at = n
    reel = [[n, 1400], ...plan.map(k => [at = f.states[at].k[k], 1000])].slice(0, -1)
  } else {
    const chain = []
    for (let k = 0; k !== undefined && !chain.includes(k); k = f.states[k].a?.[0]) chain.push(k)
    const at = chain.indexOf(n)
    reel = chain.slice(Math.max(0, at - plan[0]), at + plan[1] + 1).map(k => [k, f.states[k].a?.[1] ?? 1000])
    reel.at(-1)[1] = 3200
  }
  return { scene, crop, reel }
}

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

const PALETTES = { traffic: ['00d84a', 'ffd000', 'ff3b30'], neon: ['00ff66', 'ffea00', 'ff1f44'], acid: ['a6ff00', 'fff200', 'ff2e88'], amber: ['1fe07a', 'ff9f0a', 'ff3347'], classic: ['00ff00', 'ffff00', 'ff0000'], soft: ['6ec87d', 'e6be55', 'f26969'] }
const PROVIDERS = {
  anthropic: ['Anthropic', 'claude-opus-5-5', 'claude-sonnet-5-5', 'claude-haiku-5-5', 'claude-fable-5-2'],
  openai: ['OpenAI', 'gpt-5.1'],
  gemini: ['Google Gemini', 'gemini-2.5-pro'],
  openrouter: ['OpenRouter', 'anthropic/claude-sonnet-5-5'],
  ollama: ['Ollama', 'qwen2.5-coder:32b', 'llama3.1:8b'],
  lmstudio: ['LM Studio', 'qwen2.5-coder-32b'],
}
const icon = {
  play: '<svg viewBox="0 0 20 20" aria-hidden="true"><path d="M6 3.5v13l10.5-6.5z"/></svg>',
  pause: '<svg viewBox="0 0 20 20" aria-hidden="true"><path d="M5 4h3.5v12H5zM11.5 4H15v12h-3.5z"/></svg>',
  again: '<svg viewBox="0 0 20 20" aria-hidden="true"><path d="M10 3.5V.8L5.6 4.5 10 8.2V5.5a4.8 4.8 0 1 1-4.8 4.8h-2A6.8 6.8 0 1 0 10 3.5z"/></svg>',
}

// The root picks the language of the browser, unless one has been chosen in the list. Search engines read the page as it is.
const choose = `<script>(function(){if(/bot|crawl|spider|slurp|lighthouse/i.test(navigator.userAgent))return;var all=${JSON.stringify(Object.keys(LANGS))},to;try{to=localStorage.getItem('lang')}catch(e){}if(all.indexOf(to)<0){to=(navigator.languages||[navigator.language||'']).map(function(l){return l.toLowerCase().split('-')[0]}).filter(function(l){return all.indexOf(l)>=0})[0]||'en'}if(to!=='ru')location.replace(to+'/'+location.search+location.hash)})()</script>`
const page = (t, path) => {
  const up = path ? '../' : ''
  const url = SITE + path
  const a = f => `${up}${f}?v=${tag(f)}`
  const d = t.demo
  const data = {
    copy: t.copy, copied: t.copied, copyFailed: t.copyFailed,
    demo: { play: d.play, pause: d.pause, focus: d.focus, focused: d.focused, failed: d.failed, keys: d.keys, names: d.names, notes: Object.fromEntries(SCENES.map(s => [s, d.scenes[s].notes])) },
    yux: { love: t.yux.love, tips: t.yux.tips },
    films: Object.fromEntries([...SCENES, 'themes'].map(s => [s, ['wide', 'narrow'].map(w => a(`film/${shown(t)}-${w}/${s}.json`))])),
    providers: PROVIDERS, yuxFile: a('yux.json'),
    lives: Object.fromEntries(Object.keys(lives).map(id => [id, live(t, id)])),
  }
  const ld = [
    {
      '@context': 'https://schema.org', '@type': 'SoftwareApplication', name: 'Nyxar CLI', alternateName: ['nyxar', 'Nyxar'],
      description: t.description, url, image: SITE + 'og.png', softwareVersion: version,
      applicationCategory: 'DeveloperApplication', operatingSystem: 'Windows, macOS, Linux',
      offers: { '@type': 'Offer', price: '0', priceCurrency: 'USD' }, license: `${REPO}/blob/main/LICENSE`,
      downloadUrl: `${REPO}/releases/latest`, sameAs: [REPO], inLanguage: t.lang,
    },
    {
      '@context': 'https://schema.org', '@type': 'FAQPage', inLanguage: t.lang,
      mainEntity: t.faq.list.map(([q, x]) => ({ '@type': 'Question', name: q, acceptedAnswer: { '@type': 'Answer', text: x } })),
    },
  ]
  const links = ['demo', 'features', 'themes', 'yux', 'config']
  const tile = id => `<article class="tile ${id}" data-say="${id}" data-rise>
      <div class="about"><h3>${t.features.list[id][0]}</h3><p>${t.features.list[id][1]}</p><a href="#demo" data-open="${stills[id][0]}">${t.features.open}</a></div>
      <div class="view"><div class="reel" data-live="${id}">${still(t, id)}</div></div>
    </article>`
  // Questions stand beside the picture they are about and come along with the scrolling.
  const beside = (side, asked, body) => `<div class="beside ${side}" data-beside>
      <div class="main">${body}</div>
      <aside><div class="asked">${asked.map(i => `<div class="qa"><h3>${t.faq.list[i][0].replace(/\S+-\S+/g, '<span class="whole">$&</span>')}</h3><p>${t.faq.list[i][1]}</p></div>`).join('')}</div></aside>
    </div>`
  const head = (title, intro) => `<div class="head"><h2 data-lit>${title}</h2>${intro ? `<p class="intro" data-rise>${intro}</p>` : ''}</div>`
  const radio = (name, value, text, on) => `<label><input type="radio" name="${name}" value="${value}"${on ? ' checked' : ''}><span>${text}</span></label>`
  const swatch = p => PALETTES[p].map(c => `<i style="background:#${c}"></i>`).join('')
  const select = (name, list) => `<select name="${name}">${list.map(([v, x]) => `<option value="${v}">${x}</option>`).join('')}</select>`
  return `<!DOCTYPE html>
<html lang="${EXACT[t.lang] ?? t.lang}"${t.lang === 'ar' ? ' dir="rtl"' : ''}>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
${path ? '' : choose + '\n'}<title>${esc(t.title)}</title>
<meta name="description" content="${esc(t.description)}">
<link rel="canonical" href="${url}">
${Object.keys(LANGS).map(l => `<link rel="alternate" hreflang="${l}" href="${SITE}${folder(l)}">`).join('\n')}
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
<meta name="theme-color" content="#000000">
<meta name="color-scheme" content="dark">
<!-- verification -->
<link rel="icon" href="${a('icon.png')}" type="image/png">
<link rel="preload" href="${up}fonts/geologica-${['ru', 'uk'].includes(t.lang) ? 'cyrillic' : 'latin'}.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="${a('style.css')}">
<style>:root{--mark:url("${mark}")}</style>
<script type="application/ld+json">${JSON.stringify(ld).replace(/</g, '\\u003c')}</script>
</head>
<body>
<header class="bar" data-bar>
  <nav aria-label="Nyxar CLI">
    <a class="logo" href="#top" aria-label="Nyxar CLI"><i></i></a>
    <div class="links" id="links">${links.map(k => `<a href="#${k}">${t.nav[k]}</a>`).join('')}<a href="${REPO}">GitHub</a></div>
    <div class="tongue">
      <button class="lang" aria-expanded="false" aria-controls="langs" aria-label="${t.language}: ${LANGS[t.lang]}"><svg viewBox="0 0 20 20" aria-hidden="true"><path d="M10 2.2a7.8 7.8 0 1 0 0 15.6 7.8 7.8 0 0 0 0-15.6zM2.5 10h15M10 2.2c4.4 4.6 4.4 11 0 15.6M10 2.2c-4.4 4.6-4.4 11 0 15.6"/></svg><span>${t.lang.toUpperCase()}</span><i></i></button>
      <div class="langs" id="langs">${Object.entries(LANGS).map(([l, name]) => `<a href="${up + folder(l) || './'}" hreflang="${l}" lang="${EXACT[l] ?? l}" dir="${l === 'ar' ? 'rtl' : 'ltr'}" data-lang="${l}"${l === t.lang ? ' aria-current="page"' : ''}>${name}</a>`).join('')}</div>
    </div>
    <a class="go" href="#install">${t.nav.install}</a>
    <button class="burger" aria-expanded="false" aria-controls="links" aria-label="${t.menu}"><i></i></button>
  </nav>
</header>

<main id="top">
<section class="hero" data-sec="top" data-yux>
  <canvas class="dust" data-dust aria-hidden="true"></canvas>
  <div class="wrap">
    <div class="pitch">
      <h1>${t.h1}</h1>
      <p class="lede">${t.lede}</p>
    </div>
    <div class="start">
      <button class="bat perch" data-bat="greet" aria-label="${t.yux.pet}"><canvas width="152" height="64"></canvas></button>
      ${install(t, 'a')}
      <p class="small">${t.version(version)} <a href="${REPO}">GitHub</a></p>
    </div>
  </div>
</section>

<section class="demo" id="demo" data-sec="demo" data-say="demo">
  <div class="wrap">
    ${head(d.title, d.intro)}
    ${beside('right', [0, 5], `<div class="player" data-player>
      <div class="tabs" role="tablist" aria-label="${d.screen}">${SCENES.map((s, i) => `<button role="tab" id="tab-${s}" aria-controls="screen" aria-selected="${!i}" tabindex="${i ? -1 : 0}" data-scene="${s}">${d.scenes[s].tab}</button>`).join('')}</div>
      <div class="window" data-tilt>
        <div class="term" id="screen" role="tabpanel" aria-labelledby="tab-fix" tabindex="0" data-term><canvas data-screen role="img" aria-label="${d.screen}"></canvas>${picture(film(shown(t), 'fix'), film(shown(t), 'fix').states[0], [0, 0, 108, 30], d.screen)}</div>
        <div class="deck" data-deck>
          <p class="note" data-note aria-live="polite">${d.scenes.fix.notes[0]}</p>
          <div class="pad" data-pad></div>
          <button class="more" data-next>${d.next}</button>
          <div class="run">
            <button class="round" data-toggle aria-label="${d.pause}">${icon.play}${icon.pause}</button>
            <button class="round" data-again aria-label="${d.again}">${icon.again}</button>
            <input type="range" data-seek min="0" max="200" value="0" aria-label="${d.seek}">
          </div>
        </div>
      </div>
      <p class="hint" data-hint>${d.focus}</p>
    </div>`)}
  </div>
</section>

<section class="features" id="features" data-sec="features">
  <div class="wrap">
    ${head(t.features.title)}
    ${beside('left', [2], `<div class="tiles">${['diff', 'ask', 'model', 'limit'].map(tile).join('\n    ')}</div>`)}
    ${beside('right', [3], `<div class="tiles">${['attach', 'rewind', 'plan'].map(tile).join('\n    ')}</div>`)}
    <dl data-say="more">
      ${t.features.more.map(([k, v]) => `<div data-rise><dt>${k}</dt><dd>${esc(v)}</dd></div>`).join('\n      ')}
    </dl>
  </div>
</section>

<section class="themes" id="themes" data-sec="themes" data-say="themes">
  <div class="wrap">
    ${head(t.themes.title, t.themes.intro)}
    <form class="stage" data-themes>
      <div class="picks" data-rise>
        <fieldset class="seg"><legend>${t.themes.theme}</legend>${radio('look', 'dark', t.themes.dark, true)}${radio('look', 'light', t.themes.light)}</fieldset>
        <fieldset class="dots"><legend>${t.themes.palette}</legend>${Object.keys(PALETTES).map((p, i) => radio('colors', p, `${swatch(p)}<b>${t.themes.palettes[p]}</b>`, !i)).join('')}</fieldset>
      </div>
      ${beside('left', [4], `<div class="window" data-tilt><div class="term"><canvas data-screen role="img" aria-label="${d.screen}"></canvas></div></div>`)}
    </form>
  </div>
</section>

<section class="yux" id="yux" data-sec="yux" data-yux>
  <div class="wrap">
    ${head(t.yux.title, t.yux.intro)}
    <div class="den" data-rise>
      <div class="field" data-field tabindex="0" role="application" aria-label="${t.yux.stage}">
        <canvas data-hero-bat width="152" height="64"></canvas>
        <p class="score">${t.yux.score} <b data-score>0</b></p>
      </div>
      <div class="moods">${t.yux.moods.map(([m, name]) => `<button data-mood="${m}" aria-pressed="false">${name}</button>`).join('')}</div>
    </div>
  </div>
</section>

<section class="config" id="config" data-sec="config" data-say="config">
  <div class="wrap">
    ${head(t.config.title, t.config.intro)}
    <div class="split">
      <form data-config autocomplete="off" data-rise>
        <label class="f"><span>${t.config.provider}</span>${select('provider', Object.entries(PROVIDERS).map(([k, [name]]) => [k, name]))}</label>
        <label class="f"><span>${t.config.model}</span><input name="model" value="claude-opus-5-5" list="models" spellcheck="false"><datalist id="models"></datalist></label>
        <fieldset class="seg wide"><legend>${t.config.effort}</legend>${['low', 'medium', 'high', 'xhigh', 'max'].map(e => radio('effort', e, e, e === 'high')).join('')}</fieldset>
        <fieldset class="seg wide"><legend>${t.config.mode}</legend>${Object.entries(t.config.modes).map(([k, v], i) => radio('permission_mode', k, v, !i)).join('')}</fieldset>
        <fieldset class="seg"><legend>${t.config.theme}</legend>${radio('theme', 'mono_dark', t.config.dark, true)}${radio('theme', 'mono_light', t.config.light)}</fieldset>
        <fieldset class="seg"><legend>${t.config.language}</legend>${SPOKEN.map(l => radio('language', l, LANGS[l], shown(t) === l)).join('')}</fieldset>
        <label class="f"><span>${t.config.palette}</span>${select('palette', Object.entries(t.themes.palettes))}</label>
        <label class="f"><span>${t.config.budget}</span><input name="budget_usd" type="number" min="0" step="0.5" inputmode="decimal" placeholder="${t.config.noBudget}"></label>
        <label class="f full"><span>${t.config.allow}</span><input name="allow_commands" value="cargo test, git status" spellcheck="false"></label>
        <label class="switch full"><input type="checkbox" name="pet" checked><span>${t.config.pet}</span></label>
      </form>
      <div class="file" data-rise><p><b>${t.config.file}</b><button class="btn" data-copy="toml">${t.copy}</button></p><pre data-toml tabindex="0"></pre></div>
    </div>
  </div>
</section>

<section class="setup" id="install" data-sec="install" data-say="install">
  <div class="wrap">
    ${head(t.install.title)}
    ${beside('right', [1], `<div data-rise>${install(t, 'b')}</div>
    <ol>
      ${t.install.steps.map(([k, v]) => `<li data-rise><b>${k}</b><p>${v}</p></li>`).join('\n      ')}
    </ol>
    <p class="small">${t.install.files} <a href="${REPO}/releases/latest">${t.install.filesLink}</a>${t.install.end ?? '.'}</p>`)}
  </div>
</section>

</main>

<footer data-hero data-sec="foot" data-yux>
  <div class="wrap">
    <nav>
      <a href="${REPO}">GitHub</a>
      <a href="${REPO}/blob/main/CHANGELOG.md">${t.foot.changes}</a>
      <a href="${REPO}/issues">${t.foot.issues}</a>
      <a href="${REPO}/blob/main/LICENSE">${t.foot.license}</a>
      <a href="#top">${t.foot.top}</a>
    </nav>
    <div class="name"><i aria-hidden="true"></i><button class="bat" data-bat="idle" aria-label="${t.yux.pet}"><canvas width="152" height="64"></canvas></button></div>
  </div>
</footer>

<aside class="dock" data-dock hidden>
  <div class="tip" data-tip hidden><p data-tip-text></p><button class="x" data-tip-close aria-label="${t.yux.close}"></button></div>
  <button class="bat" data-bat="idle" aria-label="${t.yux.pet}"><canvas width="152" height="64"></canvas></button>
</aside>
<script type="application/json" id="data">${JSON.stringify(data).replace(/</g, '\\u003c')}</script>
<script type="module" src="${up}site.js?v=${scriptTag}"></script>
</body>
</html>
`
}

// The glyphs go into the script, so that the page needs one request less.
const script = read('site.js').toString().replace(/^import .*glyphs\.js'\r?\n/m, () => read('glyphs.js').toString().replace(/^export /gm, ''))
const scriptTag = createHash('sha256').update(script).digest('hex').slice(0, 8)
rmSync(out, { recursive: true, force: true })
for (const lang of Object.keys(LANGS)) mkdirSync(join(out, folder(lang)), { recursive: true })
writeFileSync(join(out, 'site.js'), script)
for (const f of ['fonts', 'film', 'style.css', 'yux.json', 'og.png', 'icon.png']) cpSync(join(here, f), join(out, f), { recursive: true })
const extra = process.env.GOOGLE_SITE_VERIFICATION ? `<meta name="google-site-verification" content="${esc(process.env.GOOGLE_SITE_VERIFICATION)}">` : ''
const write = (f, s) => writeFileSync(join(out, f), s)
for (const [lang, t] of Object.entries(texts)) write(`${folder(lang)}index.html`, page(t, folder(lang)).replace('<!-- verification -->\n', extra))
write('404.html', `<!DOCTYPE html><html lang="ru"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta name="robots" content="noindex"><title>404, Nyxar CLI</title><link rel="stylesheet" href="${SITE}style.css"></head><body class="missing"><main><h1>404</h1><p>${ru.missing.title}. ${ru.missing.text}</p><p lang="en">${en.missing.title}. ${en.missing.text}</p><p><a href="${SITE}">${ru.missing.home}</a> <a href="${SITE}en/" lang="en">${en.missing.home}</a></p></main></body></html>\n`)
const day = new Date().toISOString().slice(0, 10)
const paths = Object.keys(LANGS).map(folder)
const alt = Object.keys(LANGS).map(l => `<xhtml:link rel="alternate" hreflang="${l}" href="${SITE}${folder(l)}"/>`).join('')
write('sitemap.xml', `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:xhtml="http://www.w3.org/1999/xhtml">\n${paths.map(p => `<url><loc>${SITE}${p}</loc><lastmod>${day}</lastmod>${alt}</url>`).join('\n')}\n</urlset>\n`)
write('robots.txt', `User-agent: *\nAllow: /\nSitemap: ${SITE}sitemap.xml\n`)
write(`${INDEXNOW}.txt`, INDEXNOW)
write('indexnow.json', JSON.stringify({ host: new URL(SITE).host, key: INDEXNOW, keyLocation: `${SITE}${INDEXNOW}.txt`, urlList: paths.map(p => SITE + p) }))
console.log(`nyxar ${version} -> ${out} for ${SITE}`)
