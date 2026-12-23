import { glyph, plain, tint } from './glyphs.js'
const $ = (s, el = document) => el.querySelector(s)
const $$ = (s, el = document) => [...el.querySelectorAll(s)]
const D = JSON.parse($('#data').textContent)
const still = matchMedia('(prefers-reduced-motion: reduce)')
const clamp = (v, a, b) => Math.max(a, Math.min(b, v))
const seen = (el, f, margin = '0px') => new IntersectionObserver(es => f(es.at(-1).isIntersecting), { rootMargin: margin }).observe(el)
const store = { get(k) { try { return sessionStorage[k] } catch { return undefined } }, set(k, v) { try { sessionStorage[k] = v } catch { /* private window */ } } }

/* ---- Yux ---- */

const now = new Date(), winter = (now.getMonth() === 11 && now.getDate() >= 20) || (now.getMonth() === 0 && now.getDate() <= 10)
const yuxFilm = fetch(winter ? D.hatFile : D.yuxFile).then(r => (r.ok ? r.json() : Promise.reject(r.status)))
yuxFilm.catch(() => {})
const ONCE = { greet: 2400, love: 2700, startle: 1200, hop: 2160, done: 2800 }
const BODY = ['', 'f2f2f2', '8c8c8c', '00d84a', 'ffd000', 'ff3b30']

function drawYux(g, frame, x, y, w, h, ink, mask) {
  const [px, ...letters] = frame.split(' '), kind = '.#+owe'
  for (let i = 0; i < px.length; i++) {
    const k = kind.indexOf(px[i]), a = i % 19, b = Math.floor(i / 19)
    if (k < 1 || (mask && mask[(b >> 1) * 19 + a] === '.')) continue
    g.fillStyle = '#' + ink[k]
    g.fillRect(x + a * w, y + b * h, w, h)
  }
  g.fillStyle = '#' + ink[2]
  g.textAlign = 'left'
  for (const l of letters) {
    const [a, b, c] = l.split(',')
    if (!mask || mask[b * 19 + +a] !== '.') g.fillText(c, x + a * w, y + b * h * 2 + h * 1.6)
  }
}

class Bat {
  constructor(canvas, base) {
    Object.assign(this, { canvas, base, act: null, since: performance.now(), look: null, drawn: -1 })
    yuxFilm.then(film => { this.film = film; this.draw() }, () => {})
    seen(canvas, on => { clearInterval(this.timer); if (on) { this.draw(); if (!still.matches) this.timer = setInterval(() => this.draw(), 90) } })
  }
  set(mood) { if (mood !== this.base || this.act) { this.base = mood; this.act = null; this.since = performance.now(); this.draw() } }
  play(mood) { this.act = { mood, until: performance.now() + (ONCE[mood] ?? 3000) }; this.since = performance.now(); this.draw() }
  draw() {
    if (!this.film) return
    const t = performance.now()
    if (this.act && t > this.act.until) { this.act = null; this.since = t }
    const mood = this.act?.mood ?? this.base, list = this.film.moods[mood]
    const n = mood === 'idle' && this.look !== null ? this.film.moods.look[this.look] : list[still.matches ? 0 : Math.floor(Math.max(0, t - this.since) / 90) % list.length]
    if (n === this.drawn) return
    this.drawn = n
    const g = this.canvas.getContext('2d')
    g.clearRect(0, 0, 152, 64)
    g.font = '700 15px Mono, monospace'
    drawYux(g, this.film.frames[n], 0, 0, 8, 8, BODY)
  }
}

const bats = $$('[data-bat]').map(el => {
  const canvas = el.matches('canvas') ? el : $('canvas', el)
  const bat = new Bat(canvas, el.dataset.bat === 'greet' ? 'idle' : el.dataset.bat)
  if (el.dataset.bat === 'greet' && !still.matches) bat.play('greet')
  if (el.matches('button')) el.addEventListener('click', () => { bat.play('love'); if (el.closest('.dock')) petted() })
  return { el, canvas, bat }
})
addEventListener('pointermove', e => {
  for (const { canvas, bat } of bats) {
    if (bat.base !== 'idle' || !canvas.offsetParent) continue
    const r = canvas.getBoundingClientRect(), dx = e.clientX - r.left - r.width / 2, dy = e.clientY - r.top
    bat.look = dy < -200 && Math.abs(dx) < -dy ? 3 : dx < -r.width ? 0 : dx > r.width ? 2 : 1
  }
}, { passive: true })

/* ---- The light on the wordmark follows the pointer ---- */

for (const el of $$('[data-hero]')) {
  const name = $('.name > i', el), at = { x: .24, y: .35 }, to = { x: .24, y: .35 }
  let raf = 0, touched = -9999, on = false
  const paint = () => {
    const r = el.getBoundingClientRect(), n = name.getBoundingClientRect()
    el.style.setProperty('--x', at.x * r.width + 'px')
    el.style.setProperty('--y', at.y * r.height + 'px')
    el.style.setProperty('--nx', at.x * r.width + r.left - n.left + 'px')
    el.style.setProperty('--ny', at.y * r.height + r.top - n.top + 'px')
  }
  const step = t => {
    // Nobody leads it: the light wanders over the letters.
    if (t - touched > 3500) {
      const r = el.getBoundingClientRect(), n = name.getBoundingClientRect()
      to.x = .5 + .36 * Math.sin(t / 3400)
      to.y = (n.top - r.top + n.height * (.5 + .35 * Math.cos(t / 2300))) / r.height
    }
    at.x += (to.x - at.x) * .07
    at.y += (to.y - at.y) * .07
    paint()
    if (on) raf = requestAnimationFrame(step)
  }
  el.addEventListener('pointermove', e => {
    if (e.pointerType === 'touch') return
    const r = el.getBoundingClientRect()
    to.x = (e.clientX - r.left) / r.width
    to.y = (e.clientY - r.top) / r.height
    touched = performance.now()
  }, { passive: true })
  if (still.matches) continue
  seen(el, v => { on = v; cancelAnimationFrame(raf); if (v) raf = requestAnimationFrame(step) })
}

/* ---- Installing ---- */

const flash = (button, text) => {
  button.textContent = text
  clearTimeout(button.timer)
  button.timer = setTimeout(() => { button.textContent = D.copy }, 2200)
}
async function copy(button, text, from) {
  try {
    await navigator.clipboard.writeText(text)
    flash(button, D.copied)
  } catch {
    getSelection().selectAllChildren(from)
    flash(button, D.copyFailed)
  }
}
const tabKeys = (e, tabs, pick) => {
  const by = { ArrowRight: 1, ArrowLeft: -1 }[e.key], i = tabs.indexOf(document.activeElement)
  if (!by || i < 0) return
  e.preventDefault()
  const next = tabs[(i + by + tabs.length) % tabs.length]
  pick(next)
  next.focus()
}
const installs = $$('[data-install]')
const pickOs = os => {
  for (const box of installs) {
    for (const b of $$('[data-os]', box)) {
      const on = b.dataset.os === os
      b.setAttribute('aria-selected', on)
      b.tabIndex = on ? 0 : -1
      if (on) { $('code', box).textContent = b.dataset.cmd; $('code', box).scrollLeft = 0 }
    }
  }
}
for (const box of installs) {
  const tabs = $$('[data-os]', box)
  tabs.forEach(b => b.addEventListener('click', () => pickOs(b.dataset.os)))
  $('.os', box).addEventListener('keydown', e => tabKeys(e, tabs, b => pickOs(b.dataset.os)))
  $('[data-copy]', box).addEventListener('click', e => copy(e.currentTarget, $('code', box).textContent, $('code', box)))
}
if (/mac|linux|x11|android|iphone|ipad/i.test(navigator.userAgent)) pickOs('unix')

/* ---- Screens: recorded frames of nyxar on a canvas ---- */

const loaded = new Map()
function load(scene, narrow) {
  const url = D.films[scene][+narrow]
  if (!loaded.has(url)) {
    const film = fetch(url).then(r => (r.ok ? r.json() : Promise.reject(r.status)))
    film.catch(() => loaded.delete(url))
    loaded.set(url, film)
  }
  return loaded.get(url)
}
const text = (film, s) => film.states[s].r.map(r => film.rows[r].filter((_, i) => i % 2).join(''))

class Screen {
  constructor(term) {
    Object.assign(this, { term, canvas: $('[data-screen]', term), rows: [], since: 0, mood: '' })
    this.g = this.canvas.getContext('2d')
    new ResizeObserver(() => { if (this.film) { this.fit(); this.show(this.state) } }).observe(term)
  }
  get narrow() { return this.term.clientWidth < 680 }
  use(film) { this.film = film; this.rows = []; this.fit() }
  fit() {
    const css = getComputedStyle(this.term), { w, h } = this.film, dpr = Math.min(devicePixelRatio || 1, 3)
    const room = this.term.clientWidth - parseFloat(css.paddingLeft) * 2, key = room + ' ' + dpr + ' ' + w
    if (this.key === key) return
    this.key = key
    // Whole pixels, or lines appear between the blocks.
    this.cw = Math.max(1, Math.floor(room * dpr / w))
    this.ch = Math.round(this.cw * 2.05 / 2) * 2
    this.canvas.width = this.cw * w
    this.canvas.height = this.ch * h
    this.canvas.style.width = this.cw * w / dpr + 'px'
    this.canvas.style.height = this.ch * h / dpr + 'px'
    this.term.style.setProperty('--ratio', `${this.term.clientWidth} / ${this.ch * h / dpr + parseFloat(css.paddingTop) * 2}`)
    this.rows = []
  }
  show(n) {
    const { film, g, cw, ch } = this, s = film.states[n]
    this.state = n
    const ink = s.n ?? 0
    if (ink !== this.ink) { this.ink = ink; this.rows = [] }
    this.term.classList.toggle('light', film.inks[ink][0] === 'ffffff')
    this.term.classList.add('live')
    const pet = s.p?.join()
    s.r.forEach((r, y) => {
      const near = p => p && y >= p[1] && y < p[1] + 4
      const cursor = s.i?.[1] === y ? s.i[0] : -1
      const key = r + ' ' + cursor + (pet !== this.pet && (near(s.p) || near(this.petAt)) ? Math.random() : '')
      if (this.rows[y] === key) return
      this.rows[y] = key
      this.row(film.rows[r], y, cursor)
    })
    if (s.p?.[3] !== this.mood) { this.mood = s.p?.[3]; this.since = performance.now() }
    this.pet = pet
    this.petAt = s.p
    this.bat(true)
  }
  row(row, y, cursor) {
    const { g, cw, ch, film } = this, [back, body] = film.inks[this.ink]
    g.clearRect(0, y * ch, this.canvas.width, ch)
    const size = cw / .6, base = y * ch + ch * .72
    for (let i = 0, x = 0; i < row.length; i += 2) {
      let [fg, bg, mod] = film.styles[row[i]]
      fg ??= body
      if (mod & 64) [fg, bg] = [bg ?? back, fg]
      const chars = [...row[i + 1]]
      if (bg) { g.fillStyle = '#' + bg; g.fillRect(x * cw, y * ch, chars.length * cw, ch) }
      g.fillStyle = '#' + fg
      g.globalAlpha = mod & 2 ? .6 : 1
      g.font = `${mod & 4 ? 'italic ' : ''}${mod & 1 ? 700 : 400} ${size}px Mono, "Cascadia Mono", Consolas, Menlo, monospace`
      for (const c of chars) {
        const px = x++ * cw
        if (c === ' ') continue
        const d = glyph(c, px, y * ch, cw, ch), a = tint(c)
        if (d) g.fill(new Path2D(d))
        else if (a) { g.globalAlpha = a; g.fillRect(px, y * ch, cw, ch); g.globalAlpha = 1 }
        else if (plain(c)) { g.textAlign = 'left'; g.fillText(c, px, base) }
        else { g.textAlign = 'center'; g.fillText(c + '\uFE0E', px + cw / 2, base) }
        if (mod & 8) g.fillRect(px, base + ch * .12, cw, Math.max(1, ch * .05))
      }
      g.globalAlpha = 1
    }
    if (cursor >= 0) { g.fillStyle = '#' + body; g.globalAlpha = .75; g.fillRect(cursor * cw, y * ch + ch * .1, Math.max(2, cw * .16), ch * .8); g.globalAlpha = 1 }
  }
  // He moves on his own, in the cells that menus leave to him.
  bat(force) {
    const at = this.film?.states[this.state]?.p
    if (!at) return
    yuxFilm.then(yux => {
      if (this.film.states[this.state].p !== at) return
      const list = yux.moods[at[3]] ?? yux.moods.idle, n = list[still.matches ? 0 : Math.floor(Math.max(0, performance.now() - this.since) / 90) % list.length]
      if (!force && n === this.batDrawn) return
      this.batDrawn = n
      const { g, cw, ch } = this, mask = this.film.masks[at[2]]
      for (let i = 0; i < mask.length; i++) if (mask[i] === '#') g.clearRect((at[0] + i % 19) * cw, (at[1] + Math.floor(i / 19)) * ch, cw, ch)
      g.font = `700 ${cw / .6}px Mono, monospace`
      drawYux(g, yux.frames[n], at[0] * cw, at[1] * ch, cw, ch / 2, this.film.inks[this.ink], mask)
    }, () => {})
  }
}

/* ---- The terminal to play with ---- */

const player = $('[data-player]')
const demo = {
  screen: new Screen($('[data-term]', player)), term: $('[data-term]', player), tabs: $$('[data-scene]', player),
  note: $('[data-note]', player), pad: $('[data-pad]', player), seek: $('[data-seek]', player), toggle: $('[data-toggle]', player), hint: $('[data-hint]', player),
  scene: 'fix', state: 0, chain: [], playing: !still.matches, visible: false, asked: 0,

  async open(scene) {
    this.scene = scene
    for (const b of this.tabs) {
      const on = b.dataset.scene === scene
      b.setAttribute('aria-selected', on)
      b.tabIndex = on ? 0 : -1
      if (on) {
        this.term.setAttribute('aria-labelledby', b.id)
        const row = b.parentElement
        row.scrollTo({ left: b.offsetLeft - row.offsetLeft - row.clientWidth / 2 + b.offsetWidth / 2, behavior: still.matches ? 'auto' : 'smooth' })
      }
    }
    clearTimeout(this.timer)
    const ask = ++this.asked
    this.narrow = this.screen.narrow
    let film
    try { film = await load(scene, this.narrow) } catch { if (ask === this.asked) this.note.textContent = D.demo.failed; return }
    if (ask !== this.asked) return
    this.film = film
    this.reel = film.states.some(s => s.a)
    this.screen.use(film)
    this.playing = !still.matches
    this.chain = []
    this.buildPad()
    this.go(0)
  },
  go(n) {
    const s = this.film.states[n]
    this.state = n
    this.screen.show(n)
    if (!this.chain.includes(n)) {
      this.chain = []
      for (let k = n; k !== undefined && !this.chain.includes(k); k = this.film.states[k].a?.[0]) this.chain.push(k)
      this.seek.max = Math.max(1, this.chain.length - 1)
    }
    const at = this.chain.indexOf(n)
    this.seek.value = at
    this.seek.style.setProperty('--at', (this.chain.length > 1 ? at / (this.chain.length - 1) * 100 : 100) + '%')
    this.seek.parentElement.hidden = !this.reel
    const note = D.demo.notes[this.scene][s.c ?? 0]
    if (this.note.textContent !== note) this.note.textContent = note
    this.paintPad(s)
    this.plan()
  },
  plan() {
    clearTimeout(this.timer)
    const next = this.film?.states[this.state].a
    this.toggle.classList.toggle('off', !this.playing || !next)
    this.toggle.setAttribute('aria-label', this.playing && next ? D.demo.pause : D.demo.play)
    if (next && this.playing && this.visible) this.timer = setTimeout(() => this.go(next[0]), next[1])
  },
  press(key) {
    const to = this.film?.states[this.state].k?.[key]
    const b = $(`[data-k="${CSS.escape(key)}"]`, this.pad)
    if (b) { b.classList.add('hit'); setTimeout(() => b.classList.remove('hit'), 130) }
    if (to === undefined) return false
    this.playing = !still.matches || this.playing
    this.go(to)
    return true
  },
  buildPad() {
    const all = new Set(this.film.states.flatMap(s => Object.keys(s.k ?? {})))
    this.letters = [...all].filter(k => /^[a-z]$/.test(k))
    this.pad.replaceChildren(...['esc', 'up', 'down', 'left', 'right', 'tab', 'back', 'enter'].filter(k => all.has(k)).map(k => this.button(k, D.demo.keys[k])))
    this.pad.hidden = !this.pad.children.length
    this.row = this.letters.length ? Object.assign(document.createElement('span'), { className: 'letters' }) : null
    if (this.row) this.pad.append(this.row)
  },
  button(k, label) {
    const b = document.createElement('button')
    b.dataset.k = k
    b.textContent = label
    if (D.demo.names[k]) b.setAttribute('aria-label', D.demo.names[k])
    b.addEventListener('click', () => this.press(k))
    return b
  },
  paintPad(s) {
    if (this.row) this.row.replaceChildren(...this.letters.filter(k => s.k?.[k] !== undefined).map(k => this.button(k, k)))
    for (const b of $$('button', this.pad)) b.disabled = s.k?.[b.dataset.k] === undefined
    this.pad.classList.toggle('ask', this.reel && !!s.k && !s.a && s.p?.[3] === 'ask')
  },
  // A click on a row of a menu goes there with the arrows, a second one picks it.
  click(row) {
    const marked = n => text(this.film, n).findIndex(l => l.includes('▸'))
    if (marked(this.state) < 0) return
    if (marked(this.state) === row) return this.press(this.film.states[this.state].k?.enter !== undefined ? 'enter' : 'right')
    const from = new Set([this.state]), open = [this.state]
    while (open.length) {
      const n = open.shift()
      if (marked(n) === row) return this.go(n)
      for (const k of ['up', 'down']) {
        const to = this.film.states[n].k?.[k]
        if (to !== undefined && !from.has(to)) { from.add(to); open.push(to) }
      }
    }
  },
}
demo.tabs.forEach(b => b.addEventListener('click', () => demo.open(b.dataset.scene)))
demo.tabs[0].parentElement.addEventListener('keydown', e => tabKeys(e, demo.tabs, b => demo.open(b.dataset.scene)))
$('[data-next]', player).addEventListener('click', () => demo.open(demo.tabs[(demo.tabs.findIndex(b => b.dataset.scene === demo.scene) + 1) % demo.tabs.length].dataset.scene))
$('[data-again]', player).addEventListener('click', () => { if (demo.film) { demo.playing = !still.matches; demo.chain = []; demo.go(0) } })
demo.toggle.addEventListener('click', () => {
  if (!demo.film) return
  if (!demo.film.states[demo.state].a) { if (demo.film.states[demo.state].k?.enter === 0) { demo.playing = true; demo.chain = []; demo.go(0) } return }
  demo.playing = !demo.playing
  demo.plan()
})
demo.seek.addEventListener('input', () => { if (!demo.film) return; demo.playing = false; demo.go(demo.chain[demo.seek.value]) })
demo.term.addEventListener('click', e => {
  if (!demo.film) return
  const r = demo.screen.canvas.getBoundingClientRect()
  demo.click(Math.floor((e.clientY - r.top) / r.height * demo.film.h))
})
const TERM_KEYS = { ArrowUp: 'up', ArrowDown: 'down', ArrowLeft: 'left', ArrowRight: 'right', Enter: 'enter', Escape: 'esc', Backspace: 'back' }
const CYRILLIC = 'йцукенгшщзфывапролдячсмить', LATIN = 'qwertyuiopasdfghjklzxcvbnm'
demo.term.addEventListener('keydown', e => {
  if (e.ctrlKey || e.altKey || e.metaKey || !demo.film) return
  if (e.key === ' ') { e.preventDefault(); demo.toggle.click(); return }
  const low = e.key.toLowerCase(), i = CYRILLIC.indexOf(low)
  const key = TERM_KEYS[e.key] ?? (low.length === 1 ? (i >= 0 ? LATIN[i] : low) : null)
  if (!key) return
  if (demo.press(key) || key in D.demo.names || key === 'enter') e.preventDefault()
})
demo.term.addEventListener('focus', () => { demo.hint.textContent = D.demo.focused })
demo.term.addEventListener('blur', () => { demo.hint.textContent = D.demo.focus })
seen(demo.term, on => { demo.visible = on; if (demo.film) demo.plan(); clearInterval(demo.pet); if (on && !still.matches) demo.pet = setInterval(() => demo.screen.bat(), 90) })
addEventListener('resize', () => { if (demo.film && demo.narrow !== demo.screen.narrow) demo.open(demo.scene) })
const ready = document.fonts?.load ? Promise.race([Promise.all([document.fonts.load('16px Mono', 'a'), document.fonts.load('16px Mono', 'я')]), new Promise(r => setTimeout(r, 2500))]) : Promise.resolve()
ready.catch(() => {}).then(() => demo.open(demo.scene))
$$('[data-open]').forEach(a => a.addEventListener('click', () => demo.open(a.dataset.open)))

/* ---- Themes ---- */

const themes = $('[data-themes]'), themeScreen = new Screen($('.term', themes))
let themeFilm = null, themeNarrow = null
const paintTheme = async () => {
  const look = themes.elements.look.value, key = `${look}:${themes.elements.colors.value}`
  themes.dataset.look = look
  themeScreen.term.classList.toggle('light', look === 'light')
  const narrow = themeScreen.narrow
  if (!themeFilm || narrow !== themeNarrow) {
    themeNarrow = narrow
    try { themeFilm = await load('themes', narrow) } catch { themeNarrow = null; return }
    themeScreen.use(themeFilm)
    return paintTheme()
  }
  const at = themeFilm.states[themeScreen.state ?? 0].k[key]
  themeScreen.show(at)
}
themes.addEventListener('change', paintTheme)
themes.addEventListener('submit', e => e.preventDefault())
let themesSeen = false
seen(themes, on => {
  if (on) { themesSeen = true; ready.catch(() => {}).then(paintTheme) }
  clearInterval(themes.pet)
  if (on && !still.matches) themes.pet = setInterval(() => themeScreen.bat(), 90)
}, '300px')
addEventListener('resize', () => { if (themesSeen && themeScreen.narrow !== themeNarrow) paintTheme() })

/* ---- Fireflies ---- */

{
  const field = $('[data-field]'), canvas = $('[data-hero-bat]'), score = $('[data-score]'), buttons = $$('[data-mood]')
  const bat = new Bat(canvas, 'idle')
  let W = 0, H = 0, size = 190, raf = 0, last = 0, lead = null, count = 0, on = false, placed = false
  const at = { x: 0, y: 0 }
  const flies = Array.from({ length: 6 }, () => {
    const el = Object.assign(document.createElement('i'), { className: 'fly' })
    field.append(el)
    return { el, x: 0, y: 0, a: Math.random() * 9, v: .6 + Math.random() * .7 }
  })
  const home = () => ({ x: W / 2, y: H * .52 })
  const spread = f => {
    // Never right under him, or they would catch themselves.
    for (let i = 0; i < 12; i++) {
      f.x = 40 + Math.random() * (W - 80)
      f.y = 36 + Math.random() * (H - 110)
      if (Math.hypot(f.x - at.x, f.y - at.y) > Math.min(220, W * .35)) return
    }
  }
  const measure = () => {
    const w = field.clientWidth, h = field.clientHeight
    if (w === W && h === H) return
    W = w; H = h
    size = clamp(W * .2, 114, 209)
    size -= size % 19
    field.style.setProperty('--size', size + 'px')
    if (!placed) { Object.assign(at, home()); placed = true }
    flies.forEach(spread)
    paint(performance.now())
  }
  const paint = t => {
    canvas.style.transform = `translate(${Math.round(at.x - size / 2)}px, ${Math.round(at.y - size * 8 / 38)}px)`
    field.style.setProperty('--x', at.x + 'px')
    field.style.setProperty('--y', at.y + 'px')
    for (const f of flies) f.el.style.transform = `translate(${f.x + Math.sin(t / 900 * f.v + f.a) * 16}px, ${f.y + Math.cos(t / 700 * f.v + f.a) * 12}px) scale(${.8 + .3 * Math.sin(t / 380 + f.a)})`
  }
  const step = t => {
    const dt = Math.min(.05, (t - last) / 1000)
    last = t
    const to = lead ?? home(), k = 1 - Math.exp(-dt * 4.2)
    const dx = to.x - at.x, dy = to.y - at.y, far = Math.hypot(dx, dy), most = 1500 * dt
    const go = Math.min(1, most / (far * k || 1)) * k
    at.x += dx * go
    at.y += dy * go
    if (!bat.act && !bat.mine) bat.set(far > 14 ? 'work' : 'idle')
    if (lead) for (const f of flies) if (Math.hypot(f.x - at.x, f.y - at.y) < size * .42) {
      score.textContent = ++count
      spread(f)
      if (count % 10 === 0) bat.play('done')
    }
    paint(t)
    if (on) raf = requestAnimationFrame(step)
  }
  const follow = e => {
    const r = field.getBoundingClientRect()
    lead = { x: clamp(e.clientX - r.left, 30, W - 30), y: clamp(e.clientY - r.top, 30, H - 50) }
    if (bat.mine) { bat.mine = false; buttons.forEach(b => b.setAttribute('aria-pressed', false)) }
    if (still.matches) { Object.assign(at, lead); step(performance.now()) }
  }
  field.addEventListener('pointerdown', follow)
  field.addEventListener('pointermove', follow)
  field.addEventListener('pointerleave', e => { if (e.pointerType !== 'touch') lead = null })
  buttons.forEach(b => b.addEventListener('click', () => {
    lead = null
    bat.mine = true
    bat.set(b.dataset.mood)
    buttons.forEach(x => x.setAttribute('aria-pressed', x === b))
    if (still.matches) { Object.assign(at, home()); paint(0) }
  }))
  new ResizeObserver(measure).observe(field)
  measure()
  seen(field, v => { on = v && !still.matches; cancelAnimationFrame(raf); if (on) { last = performance.now(); raf = requestAnimationFrame(step) } })
}

/* ---- Keyboard ---- */

{
  const acts = $$('[data-act]'), caps = $$('[data-key]'), out = $('[data-act-text]')
  const combos = D.keys.map(([k]) => k.split('+'))
  const show = i => {
    acts.forEach((b, n) => b.setAttribute('aria-pressed', n === i))
    // One of two equal keys is enough: the first shift, ctrl or alt.
    const rest = new Set(combos[i])
    caps.forEach(c => { const hit = rest.delete(c.dataset.key); c.classList.toggle('on', hit) })
    const [combo, name, why] = D.keys[i], b = document.createElement('b')
    b.textContent = combo.replaceAll('+', ' + ').replace('shift + 2', '@').replace('shift + 1', '!') + '  '
    out.replaceChildren(b, `${name}. ${why}`)
  }
  let at = 0
  acts.forEach((b, i) => b.addEventListener('click', () => show(at = i)))
  caps.forEach(c => {
    const mine = combos.flatMap((k, i) => (k.includes(c.dataset.key) ? [i] : []))
    if (!mine.length) { c.disabled = true; return }
    c.classList.add('has')
    c.tabIndex = 0
    c.addEventListener('click', () => { const n = mine.indexOf(at); show(at = mine[(n + 1) % mine.length]) })
  })
  show(0)
}

/* ---- Config file ---- */

{
  const form = $('[data-config]'), out = $('[data-toml]'), models = $('#models')
  const quote = s => `"${s.replace(/\\/g, '\\\\').replace(/"/g, '\\"')}"`
  let before = []
  const list = () => models.replaceChildren(...D.providers[form.elements.provider.value].slice(1).map(m => Object.assign(document.createElement('option'), { value: m })))
  const write = () => {
    const f = form.elements, lines = ['provider', 'model', 'effort', 'permission_mode', 'theme', 'palette', 'language'].map(k => `${k} = ${quote(f[k].value.trim())}`)
    const budget = parseFloat(f.budget_usd.value)
    if (budget > 0) lines.push(`budget_usd = ${Number.isInteger(budget) ? budget.toFixed(1) : budget}`)
    const allow = f.allow_commands.value.split(',').map(s => s.trim()).filter(Boolean)
    if (allow.length) lines.push(`allow_commands = [${allow.map(quote).join(', ')}]`)
    lines.push(`pet = ${f.pet.checked}`)
    out.replaceChildren(...lines.map(l => {
      const el = document.createElement('span'), [k, ...v] = l.split(' = '), name = document.createElement('i')
      name.textContent = k + ' = '
      el.append(name, v.join(' = '), '\n')
      if (before.length && !before.includes(l)) el.className = 'new'
      return el
    }))
    before = lines
  }
  form.addEventListener('input', e => {
    if (e.target.name === 'provider') { list(); form.elements.model.value = D.providers[e.target.value][1] }
    write()
  })
  form.addEventListener('submit', e => e.preventDefault())
  $('[data-copy=toml]').addEventListener('click', e => copy(e.currentTarget, before.join('\n') + '\n', out))
  list()
  write()
}

/* ---- Bar, and Yux in the corner ---- */

const links = $('#links'), burger = $('.burger')
const menu = open => { links.classList.toggle('open', open); burger.setAttribute('aria-expanded', open) }
burger.addEventListener('click', () => menu(!links.classList.contains('open')))
links.addEventListener('click', () => menu(false))
addEventListener('keydown', e => { if (e.key === 'Escape' && links.classList.contains('open')) { menu(false); burger.focus() } })
document.addEventListener('click', e => { if (!e.target.closest('.bar')) menu(false) })

const dock = $('[data-dock]'), tip = $('[data-tip]'), tipText = $('[data-tip-text]'), secs = $$('[data-sec]')
let here = secs[0], tipTimer = 0, loves = 0
const say = (words, ms, next = true) => {
  tipText.textContent = words
  $('[data-tip-next]').hidden = !next
  tip.hidden = false
  clearTimeout(tipTimer)
  tipTimer = setTimeout(() => { tip.hidden = true }, ms)
}
// Where there is something to press under him, he stays away unless the margin has room for him.
const busy = ['demo', 'themes', 'keys', 'config']
const petted = () => say(D.yux.love[loves++ % D.yux.love.length], 5000)
function arrive(sec) {
  here = sec
  const id = sec.dataset.sec
  for (const a of $$('a', links)) a.getAttribute('href') === '#' + id ? a.setAttribute('aria-current', 'true') : a.removeAttribute('aria-current')
  dock.hidden = 'yux' in sec.dataset || (innerWidth < 1370 && busy.includes(id))
  tip.hidden = true
  // On a phone he speaks only when asked, there is no room to spare.
  if (!dock.hidden && D.yux.tips[id] && !store.get('quiet') && !store.get('tip-' + id) && innerWidth > 860 && id !== 'demo' && id !== 'themes') { store.set('tip-' + id, 1); say(D.yux.tips[id], 4500) }
}
const current = () => {
  const line = innerHeight * .45
  const sec = secs.findLast(s => s.getBoundingClientRect().top <= line) ?? secs[0]
  if (sec !== here) arrive(sec)
}
let queued = false
addEventListener('scroll', () => { if (!queued) { queued = true; requestAnimationFrame(() => { queued = false; current() }) } }, { passive: true })
addEventListener('resize', () => { arrive(here); current() })
current()
$('[data-tip-next]').addEventListener('click', () => { const next = secs[secs.indexOf(here) + 1]; if (next) next.scrollIntoView() })
$('[data-tip-close]').addEventListener('click', () => { tip.hidden = true; store.set('quiet', 1) })
