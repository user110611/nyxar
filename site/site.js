import { glyph, plain, tint } from './glyphs.js'
const $ = (s, el = document) => el.querySelector(s)
const $$ = (s, el = document) => [...el.querySelectorAll(s)]
const D = JSON.parse($('#data').textContent)
const still = matchMedia('(prefers-reduced-motion: reduce)')
const clamp = (v, a, b) => Math.max(a, Math.min(b, v))
const seen = (el, f, margin = '0px') => new IntersectionObserver(es => f(es.at(-1).isIntersecting), { rootMargin: margin }).observe(el)
const store = { get(k) { try { return sessionStorage[k] } catch { return undefined } }, set(k, v) { try { sessionStorage[k] = v } catch { /* private window */ } } }

const ease = t => (t < .5 ? 4 * t ** 3 : 1 - (2 - 2 * t) ** 3 / 2)
const EASE = 'cubic-bezier(.22, .8, .24, 1)'
// How much of the way to go in dt ms, the same on a slow and on a fast screen.
const part = (dt, tau) => 1 - Math.exp(-dt / tau)

// New words come in after the old ones have gone.
const swaps = new WeakMap()
function swap(el, put) {
  if (still.matches) return put()
  const mine = {}
  swaps.set(el, mine)
  el.animate({ opacity: 0 }, { duration: 140, easing: 'ease-out', fill: 'forwards' }).finished.then(out => {
    if (swaps.get(el) !== mine) return
    put()
    out.cancel()
    el.animate([{ opacity: 0, transform: 'translateY(5px)' }, { opacity: 1, transform: 'none' }], { duration: 420, easing: EASE })
  }, () => {})
}
// The box takes its new height without a jump.
function grow(el, change) {
  const from = el.offsetHeight
  change()
  const to = el.offsetHeight
  if (from !== to && !still.matches) el.animate([{ height: from + 'px', overflow: 'hidden' }, { height: to + 'px', overflow: 'hidden' }], { duration: 480, easing: EASE })
}
// One mark glides to whatever is chosen in the box.
function glide(box, chosen) {
  const ink = Object.assign(document.createElement('i'), { className: 'ink' })
  let shown = false, was = ''
  box.classList.add('inked')
  box.append(ink)
  const place = jump => {
    const on = $(chosen, box)
    ink.style.opacity = on ? 1 : 0
    if (on) {
      const to = [on.offsetLeft, on.offsetTop, on.offsetWidth, on.offsetHeight]
      if (to.join() !== was) {
        was = to.join()
        if (jump || !shown) ink.style.transition = 'opacity .3s'
        Object.assign(ink.style, { transform: `translate(${to[0]}px, ${to[1]}px)`, width: to[2] + 'px', height: to[3] + 'px' })
        if (jump || !shown) { ink.offsetWidth; ink.style.transition = '' }
      }
      if (box.matches('.seg')) {
        const last = $('label:last-of-type', box)
        const wide = Math.max(...$$('label', box).map(l => l.offsetLeft + l.offsetWidth))
        box.style.setProperty('--sw', wide + 'px')
        box.style.setProperty('--sh', last.offsetTop + last.offsetHeight - $('label', box).offsetTop + 'px')
      }
    }
    shown = !!on
  }
  new MutationObserver(() => place()).observe(box, { subtree: true, attributes: true, attributeFilter: ['aria-selected', 'aria-pressed', 'aria-current'] })
  box.addEventListener('change', () => place())
  const resized = new ResizeObserver(() => place(true))
  resized.observe(box)
  for (const el of box.children) if (el !== ink) resized.observe(el)
  place(true)
}
for (const box of $$('.links')) glide(box, 'a[aria-current]')
for (const box of $$('.tabs, .os')) glide(box, '[aria-selected=true]')
for (const box of $$('.moods, .acts')) glide(box, '[aria-pressed=true]')
for (const box of $$('.seg, .dots')) glide(box, 'label:has(input:checked)')

/* ---- Yux ---- */

const yuxFilm = fetch(D.yuxFile).then(r => (r.ok ? r.json() : Promise.reject(r.status)))
yuxFilm.catch(() => {})
const ONCE = { greet: 2400, love: 2700, startle: 1200, hop: 2160, done: 2800 }
const KIND = '.#+owe', BODY = ['', 'f2f2f2', '8c8c8c', '00d84a', 'ffd000', 'ff3b30']

function drawYux(g, frame, x, y, w, h, ink, mask) {
  const [px, ...letters] = frame.split(' ')
  for (let i = 0; i < px.length; i++) {
    const k = KIND.indexOf(px[i]), a = i % 19, b = Math.floor(i / 19)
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

// His frames are eleven a second. Between them every cell fades to its next color.
const RGB = BODY.map(c => (c ? [0, 2, 4].map(i => parseInt(c.slice(i, i + 2), 16)) : null))
class Bat {
  constructor(canvas, base) {
    Object.assign(this, { canvas, base, act: null, since: performance.now(), look: null, drawn: -1, cells: new Float32Array(19 * 8 * 4), signs: new Map(), last: 0 })
    this.g = canvas.getContext('2d')
    const loop = t => { this.draw(t); if (this.on) this.raf = requestAnimationFrame(loop) }
    yuxFilm.then(film => { this.film = film; this.draw(performance.now()) }, () => {})
    seen(canvas, on => { this.on = on && !still.matches; cancelAnimationFrame(this.raf); if (this.on) this.raf = requestAnimationFrame(loop); else this.draw(performance.now()) })
  }
  set(mood) { if (mood !== this.base || this.act) { this.base = mood; this.act = null; this.since = performance.now(); if (!this.on) this.draw(performance.now()) } }
  play(mood) { this.act = { mood, until: performance.now() + (ONCE[mood] ?? 3000) }; this.since = performance.now(); if (!this.on) this.draw(performance.now()) }
  draw(t) {
    if (!this.film) return
    if (this.act && t > this.act.until) { this.act = null; this.since = t }
    const mood = this.act?.mood ?? this.base, list = this.film.moods[mood]
    const n = mood === 'idle' && this.look !== null ? this.film.moods.look[this.look] : list[still.matches ? 0 : Math.floor(Math.max(0, t - this.since) / 90) % list.length]
    if (n !== this.drawn) {
      this.drawn = n
      const [px, ...signs] = this.film.frames[n].split(' ')
      this.px = px
      this.now = new Set(signs)
      for (const c of signs) if (!this.signs.has(c)) this.signs.set(c, 0)
      this.moving = true
    }
    if (!this.moving) { this.last = t; return }
    const k = this.on ? part(Math.min(60, t - this.last), 42) : 1, { g, cells } = this
    this.last = t
    let left = 0
    g.clearRect(0, 0, 152, 64)
    for (let i = 0; i < this.px.length; i++) {
      const to = RGB[KIND.indexOf(this.px[i])], at = i * 4
      if (to) for (let c = 0; c < 3; c++) cells[at + c] += (to[c] - cells[at + c]) * (cells[at + 3] < .02 ? 1 : k)
      const da = (to ? 1 : 0) - cells[at + 3]
      cells[at + 3] += Math.abs(da) < .01 ? da : da * k
      left = Math.max(left, Math.abs(da), to ? Math.abs(to[0] - cells[at]) / 255 : 0)
      if (cells[at + 3] <= 0) continue
      g.fillStyle = `rgb(${cells[at] | 0} ${cells[at + 1] | 0} ${cells[at + 2] | 0} / ${cells[at + 3]})`
      g.fillRect(i % 19 * 8, Math.floor(i / 19) * 8, 8, 8)
    }
    g.font = '700 15px Mono, monospace'
    g.fillStyle = '#' + BODY[2]
    for (const [sign, a] of this.signs) {
      const d = (this.now.has(sign) ? 1 : 0) - a, next = a + d * k
      left = Math.max(left, Math.abs(d))
      if (next < .02 && !this.now.has(sign)) { this.signs.delete(sign); continue }
      this.signs.set(sign, next)
      const [x, y, c] = sign.split(',')
      g.globalAlpha = next
      g.fillText(c, x * 8, y * 16 + 12.8)
      g.globalAlpha = 1
    }
    this.moving = left > .01
  }
}

const bats = $$('[data-bat]').map(el => {
  const canvas = $('canvas', el), bat = new Bat(canvas, 'idle')
  el.addEventListener('click', () => { bat.play('love'); if (el.closest('.dock')) petted() })
  return { el, canvas, bat }
})
addEventListener('pointermove', e => {
  for (const { canvas, bat } of bats) {
    if (!bat.on) continue
    const r = canvas.getBoundingClientRect(), dx = e.clientX - r.left - r.width / 2, dy = e.clientY - r.top
    bat.look = dy < -200 && Math.abs(dx) < -dy ? 3 : dx < -r.width ? 0 : dx > r.width ? 2 : 1
  }
}, { passive: true })

/* ---- Light: dust in the beam at the top, the wordmark at the bottom ---- */

// It follows the pointer softly: one point goes after it, the light goes after that point.
class Light {
  constructor(x, y) { this.to = { x, y }; this.mid = { x, y }; this.at = { x, y } }
  step(dt) {
    const k = part(dt, 260)
    for (const c of ['x', 'y']) { this.mid[c] += (this.to[c] - this.mid[c]) * k; this.at[c] += (this.mid[c] - this.at[c]) * k }
  }
}
const lead = (el, wander, paint) => {
  const light = new Light(-.2, .3)
  let raf = 0, on = false, last = 0, touched = -9999
  const step = t => {
    const dt = Math.min(50, t - last)
    last = t
    if (t - touched > 3500) wander(light.to, t)
    light.step(dt)
    paint(light.at, t, dt)
    if (on) raf = requestAnimationFrame(step)
  }
  el.addEventListener('pointermove', e => {
    if (e.pointerType === 'touch') return
    const r = el.getBoundingClientRect()
    light.to = { x: (e.clientX - r.left) / r.width, y: (e.clientY - r.top) / r.height }
    touched = performance.now()
  }, { passive: true })
  if (still.matches) { wander(light.to, 0); light.at = light.to; paint(light.at, 0, 0) }
  else seen(el, v => { on = v; cancelAnimationFrame(raf); if (v) { last = performance.now(); raf = requestAnimationFrame(step) } })
}
{
  const foot = $('footer'), name = $('.name > i', foot)
  lead(foot, (to, t) => { to.x = .5 + .34 * Math.sin(t / 3400); to.y = .75 + .12 * Math.cos(t / 2300) }, at => {
    const r = foot.getBoundingClientRect(), n = name.getBoundingClientRect()
    name.style.setProperty('--nx', at.x * r.width + r.left - n.left + 'px')
    name.style.setProperty('--ny', at.y * r.height + r.top - n.top + 'px')
  })
}
{
  const canvas = $('[data-dust]'), g = canvas.getContext('2d')
  let W = 0, H = 0, motes = []
  new ResizeObserver(() => {
    const dpr = Math.min(devicePixelRatio || 1, 2)
    W = canvas.clientWidth; H = canvas.clientHeight
    canvas.width = W * dpr; canvas.height = H * dpr
    g.setTransform(dpr, 0, 0, dpr, 0, 0)
    motes = Array.from({ length: clamp(Math.round(W / 16), 26, 110) }, () => ({ x: Math.random(), y: Math.random(), z: .35 + Math.random() * .65, a: Math.random() * 7 }))
  }).observe(canvas)
  lead($('.hero'), (to, t) => { to.x = .62 + .24 * Math.sin(t / 4100); to.y = .4 + .22 * Math.cos(t / 3100) }, (at, t) => {
    g.clearRect(0, 0, W, H)
    const x = at.x * W, y = at.y * H, far = Math.max(340, W * .32), beam = g.createRadialGradient(x, y, 0, x, y, far)
    beam.addColorStop(0, '#ffffff16'); beam.addColorStop(.5, '#ffffff09'); beam.addColorStop(1, '#fff0')
    g.fillStyle = beam
    g.fillRect(x - far, y - far, far * 2, far * 2)
    g.fillStyle = '#fff'
    for (const m of motes) {
      // They drift up, the near ones faster, and shine where the light falls.
      const px = ((m.x + Math.sin(t / 5200 + m.a) * .012 + 1) % 1) * W, py = (1 - (m.y + t * m.z * .0000135) % 1) * H
      const lit = Math.max(0, 1 - Math.hypot(px - x, py - y) / far), edge = Math.min(1, py / 60, (H - py) / 60)
      g.globalAlpha = Math.max(0, edge) * m.z * (.1 + .75 * lit * lit) * (.75 + .25 * Math.sin(t / 900 + m.a))
      g.beginPath()
      g.arc(px, py, .5 + m.z * .9, 0, 7)
      g.fill()
    }
    g.globalAlpha = 1
  })
}

/* ---- Installing ---- */

const flash = (button, text) => {
  swap(button, () => { button.textContent = text })
  clearTimeout(button.timer)
  button.timer = setTimeout(() => swap(button, () => { button.textContent = D.copy }), 2200)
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
for (const box of installs) box.dataset.os = 'windows'
const pickOs = os => {
  for (const box of installs) {
    for (const b of $$('[data-os]', box)) {
      const on = b.dataset.os === os
      b.setAttribute('aria-selected', on)
      b.tabIndex = on ? 0 : -1
      const code = $('code', box)
      if (on && box.dataset.os !== os) { box.dataset.os = os; swap(code, () => { code.textContent = b.dataset.cmd; code.scrollLeft = 0 }) }
    }
  }
}
for (const box of installs) {
  const tabs = $$('[data-os]', box)
  tabs.forEach(b => b.addEventListener('click', () => pickOs(b.dataset.os)))
  $('.os', box).addEventListener('keydown', e => tabKeys(e, tabs, b => pickOs(b.dataset.os)))
  $('[data-copy]', box).addEventListener('click', e => copy(e.currentTarget, $('[aria-selected=true]', box).dataset.cmd, $('code', box)))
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
  // The next frame is drawn aside, and every row of the picture fades to it.
  // crop: the part of the frame to show, as column, row, width and height.
  constructor(term, crop) {
    Object.assign(this, { term, crop, canvas: $('canvas', term), next: document.createElement('canvas'), rows: [], due: new Map(), since: 0, mood: '' })
    this.g = this.next.getContext('2d')
    this.out = this.canvas.getContext('2d')
    new ResizeObserver(() => { if (this.film) { this.fit(); this.show(this.state) } }).observe(term)
  }
  get narrow() { return this.term.clientWidth < 680 }
  use(film) { this.film = film; this.rows = []; this.fit() }
  fit() {
    const { crop } = this, [, , w, h] = crop ?? [0, 0, this.film.w, this.film.h], dpr = Math.min(devicePixelRatio || 1, 3)
    const css = getComputedStyle(this.term), shot = this.term.matches('[data-live]') && $('.shot', this.term), room = shot ? shot.getBoundingClientRect().width : this.term.clientWidth - parseFloat(css.paddingLeft) * 2
    const key = [room, dpr, w, h].join()
    if (this.key === key || room < w / dpr) return
    this.key = key
    // Whole pixels, or lines appear between the blocks.
    this.cw = Math.max(1, Math.floor(room * dpr / w))
    this.ch = Math.round(this.cw * 2.05 / 2) * 2
    for (const c of [this.canvas, this.next]) { c.width = this.cw * w; c.height = this.ch * h }
    this.g.setTransform(1, 0, 0, 1, -(crop?.[0] ?? 0) * this.cw, -(crop?.[1] ?? 0) * this.ch)
    this.canvas.style.width = this.cw * w / dpr + 'px'
    this.canvas.style.height = this.ch * h / dpr + 'px'
    if (!shot) this.term.style.setProperty('--ratio', `${this.term.clientWidth} / ${this.ch * h / dpr + parseFloat(css.paddingTop) * 2}`)
    this.rows = []
    this.due.clear()
    this.sharp = !!this.shown
  }
  // wave: the rows change one after another, from the top.
  show(n, wave = 0) {
    if (!this.key) return
    const { film } = this, s = film.states[n], [, y0, , rows] = this.crop ?? [0, 0, 0, film.h]
    this.state = n
    const ink = s.n ?? 0
    if (ink !== this.ink) { this.ink = ink; this.rows = [] }
    this.term.classList.toggle('light', film.inks[ink][0] === 'ffffff')
    const pet = s.p?.join()
    for (let y = y0; y < y0 + rows; y++) {
      const r = s.r[y], near = p => p && y >= p[1] && y < p[1] + 4
      const cursor = s.i?.[1] === y ? s.i[0] : -1
      const key = r + ' ' + cursor + (pet !== this.pet && (near(s.p) || near(this.petAt)) ? Math.random() : '')
      if (this.rows[y] === key) continue
      this.rows[y] = key
      this.row(film.rows[r], y, cursor)
      this.fade(y - y0, (y - y0) * wave)
    }
    if (s.p?.[3] !== this.mood) { this.mood = s.p?.[3]; this.since = performance.now() }
    this.pet = pet
    this.petAt = s.p
    this.bat(true)
    this.sharp = false
    this.shown = true
    this.term.classList.add('live', 'on')
  }
  fade(y, wait = 0) {
    const { out, next, ch } = this, w = next.width
    if (still.matches || this.sharp) { out.clearRect(0, y * ch, w, ch); out.drawImage(next, 0, y * ch, w, ch, 0, y * ch, w, ch); return }
    const now = performance.now(), was = this.due.get(y)
    this.due.set(y, { from: was && was.from < now ? was.from : now + wait, to: now + wait + 420 })
    if (!this.raf) { this.last = now; this.raf = requestAnimationFrame(t => this.blend(t)) }
  }
  blend(t) {
    const { out, next, ch } = this, w = next.width, k = part(Math.min(50, Math.max(4, t - this.last)), 62)
    this.last = t
    for (const [y, { from, to }] of this.due) {
      if (t < from) continue
      const done = t >= to, at = [0, y * ch, w, ch]
      // What was there loses as much light as the new picture gets.
      out.globalCompositeOperation = 'destination-out'
      out.globalAlpha = done ? 1 : k
      out.fillRect(...at)
      out.globalCompositeOperation = 'lighter'
      out.drawImage(next, ...at, ...at)
      if (done) this.due.delete(y)
    }
    out.globalAlpha = 1
    this.raf = this.due.size ? requestAnimationFrame(t => this.blend(t)) : 0
  }
  row(row, y, cursor) {
    const { g, cw, ch, film } = this, [back, body] = film.inks[this.ink]
    g.clearRect(0, y * ch, film.w * cw, ch)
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
    if (!at || (this.crop && at[0] >= this.crop[0] + this.crop[2])) return
    yuxFilm.then(yux => {
      if (this.film.states[this.state].p !== at) return
      const list = yux.moods[at[3]] ?? yux.moods.idle, n = list[still.matches ? 0 : Math.floor(Math.max(0, performance.now() - this.since) / 90) % list.length]
      if (!force && n === this.batDrawn) return
      this.batDrawn = n
      const { g, cw, ch } = this, mask = this.film.masks[at[2]]
      for (let i = 0; i < mask.length; i++) if (mask[i] === '#') g.clearRect((at[0] + i % 19) * cw, (at[1] + Math.floor(i / 19)) * ch, cw, ch)
      g.font = `700 ${cw / .6}px Mono, monospace`
      drawYux(g, yux.frames[n], at[0] * cw, at[1] * ch, cw, ch / 2, this.film.inks[this.ink], mask)
      const [, y0, , rows] = this.crop ?? [0, 0, 0, this.film.h]
      for (let y = at[1] - y0; y < at[1] - y0 + 4; y++) if (y >= 0 && y < rows && !(this.due.get(y)?.from > performance.now())) this.fade(y)
    }, () => {})
  }
}

/* ---- The terminal to play with ---- */

const player = $('[data-player]')
const demo = {
  screen: new Screen($('[data-term]', player)), term: $('[data-term]', player), tabs: $$('[data-scene]', player),
  note: $('[data-note]', player), pad: $('[data-pad]', player), seek: $('[data-seek]', player), toggle: $('[data-toggle]', player), deck: $('[data-deck]', player), hint: $('[data-hint]', player),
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
    try { film = await load(scene, this.narrow) } catch { if (ask === this.asked) swap(this.note, () => { this.note.textContent = D.demo.failed }); return }
    if (ask !== this.asked) return
    this.film = film
    this.reel = film.states.some(s => s.a)
    this.screen.use(film)
    this.playing = !still.matches
    this.chain = []
    grow(this.deck, () => { this.buildPad(); this.go(0, 11) })
  },
  go(n, wave) {
    const s = this.film.states[n]
    this.state = n
    this.screen.show(n, wave)
    const jump = !this.chain.includes(n) || this.chain.indexOf(n) !== this.at + 1
    if (!this.chain.includes(n)) {
      this.chain = []
      for (let k = n; k !== undefined && !this.chain.includes(k); k = this.film.states[k].a?.[0]) this.chain.push(k)
      // When every frame of the chain starts, for a slider that moves with time.
      this.starts = this.chain.map((_, i) => this.chain.slice(0, i).reduce((sum, k) => sum + this.film.states[k].a[1], 0))
      this.total = this.starts.at(-1) || 1
    }
    const at = this.at = this.chain.indexOf(n)
    this.seek.value = this.starts[at] / this.total * 200
    this.seek.setAttribute('aria-valuetext', `${at + 1} / ${this.chain.length}`)
    this.seek.parentElement.hidden = !this.reel
    const note = D.demo.notes[this.scene][s.c ?? 0]
    if (this.said !== note) { this.said = note; swap(this.note, () => { this.note.textContent = note }) }
    this.paintPad(s)
    this.plan(jump)
  },
  slide(to, ms) {
    this.seek.style.transition = still.matches ? 'none' : `--at ${ms}ms linear`
    this.seek.style.setProperty('--at', to)
  },
  plan(jump) {
    clearTimeout(this.timer)
    const next = this.film?.states[this.state].a
    this.toggle.classList.toggle('off', !this.playing || !next)
    this.toggle.setAttribute('aria-label', this.playing && next ? D.demo.pause : D.demo.play)
    if (!this.film) return
    const run = next && this.playing && this.visible
    // While it plays, the slider is on its way to the next frame.
    if (run) this.slide(this.starts[this.at + 1] / this.total, jump ? Math.max(350, next[1]) : next[1])
    else this.slide(this.chain.length > 1 ? this.starts[this.at] / this.total : 1, 250)
    if (run) this.timer = setTimeout(() => this.go(next[0]), next[1])
  },
  press(key) {
    const to = this.film?.states[this.state].k?.[key]
    const b = $(`[data-k="${CSS.escape(key)}"]`, this.pad)
    if (b) { b.classList.add('hit'); setTimeout(() => b.classList.remove('hit'), 180) }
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
    this.made = new Map()
    if (!still.matches) this.pad.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 500, easing: 'ease-out' })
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
    if (this.row) this.sort(this.letters.filter(k => s.k?.[k] !== undefined))
    for (const b of $$('button', this.pad)) b.disabled = s.k?.[b.dataset.k] === undefined
    this.pad.classList.toggle('ask', this.reel && !!s.k && !s.a && s.p?.[3] === 'ask')
  },
  // Letters that stay move to their new places, new ones fade in.
  sort(keys) {
    const was = new Map([...this.row.children].map(b => [b, [b.offsetLeft, b.offsetTop]]))
    this.row.replaceChildren(...keys.map(k => this.made.get(k) ?? this.made.set(k, this.button(k, k)).get(k)))
    if (still.matches) return
    for (const b of this.row.children) {
      const from = was.get(b)
      if (!from) b.animate([{ opacity: 0, transform: 'scale(.8)' }, { opacity: 1, transform: 'none' }], { duration: 380, easing: EASE })
      else if (from[0] !== b.offsetLeft || from[1] !== b.offsetTop) b.animate([{ transform: `translate(${from[0] - b.offsetLeft}px, ${from[1] - b.offsetTop}px)` }, { transform: 'none' }], { duration: 420, easing: EASE })
    }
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
$('[data-again]', player).addEventListener('click', () => { if (demo.film) { demo.playing = !still.matches; demo.chain = []; demo.go(0, 11) } })
demo.toggle.addEventListener('click', () => {
  if (!demo.film) return
  if (!demo.film.states[demo.state].a) { if (demo.film.states[demo.state].k?.enter === 0) { demo.playing = true; demo.chain = []; demo.go(0) } return }
  demo.playing = !demo.playing
  demo.plan()
})
demo.seek.addEventListener('input', () => {
  if (!demo.film) return
  const v = +demo.seek.value, time = v / 200 * demo.total
  demo.playing = false
  demo.go(demo.chain[demo.starts.findLastIndex(t => t <= time + 1)])
  demo.seek.value = v
  demo.slide(v / 200, 90)
})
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
demo.term.addEventListener('focus', () => swap(demo.hint, () => { demo.hint.textContent = D.demo.focused }))
demo.term.addEventListener('blur', () => swap(demo.hint, () => { demo.hint.textContent = D.demo.focus }))
seen(demo.term, on => { demo.visible = on; if (demo.film) demo.plan(); clearInterval(demo.pet); if (on && !still.matches) demo.pet = setInterval(() => demo.screen.bat(), 90) })
addEventListener('resize', () => { if (demo.film && demo.narrow !== demo.screen.narrow) demo.open(demo.scene) })
const ready = document.fonts?.load ? Promise.race([Promise.all([document.fonts.load('16px Mono', 'a'), document.fonts.load('16px Mono', 'я')]), new Promise(r => setTimeout(r, 2500))]) : Promise.resolve()
ready.catch(() => {}).then(() => demo.open(demo.scene))
$$('[data-open]').forEach(a => a.addEventListener('click', () => demo.open(a.dataset.open)))

/* ---- Pictures in the tiles play while they are in sight ---- */

for (const box of $$('[data-live]')) {
  const { scene, crop, reel } = D.lives[box.dataset.live]
  if (still.matches) break
  box.append(document.createElement('canvas'))
  const screen = new Screen(box, crop)
  let at = 0, timer = 0, on = false
  const step = () => {
    clearTimeout(timer)
    if (!on || !screen.film) return
    const [n, ms] = reel[at]
    screen.show(n, at ? 0 : 26)
    at = (at + 1) % reel.length
    timer = setTimeout(step, ms)
  }
  seen(box, async v => {
    on = v
    if (v && !screen.film) try { const film = await load(scene, false); await ready.catch(() => {}); screen.use(film) } catch { return }
    step()
  }, '80px')
}
for (const tile of $$('.tile')) tile.addEventListener('pointermove', e => {
  const r = tile.getBoundingClientRect()
  tile.style.setProperty('--mx', e.clientX - r.left + 'px')
  tile.style.setProperty('--my', e.clientY - r.top + 'px')
}, { passive: true })

/* ---- Themes ---- */

const themes = $('[data-themes]'), themeScreen = new Screen($('.term', themes))
let themeFilm = null, themeNarrow = null
const paintTheme = async () => {
  const look = themes.elements.look.value, key = `${look}:${themes.elements.colors.value}`
  const narrow = themeScreen.narrow
  if (!themeFilm || narrow !== themeNarrow) {
    themeNarrow = narrow
    try { themeFilm = await load('themes', narrow) } catch { themeNarrow = null; return }
    // From the line with the version on: the wordmark above it has scrolled half away.
    const top = text(themeFilm, 0).findIndex(l => l.includes('claude'))
    themeScreen.crop = [0, top, themeFilm.w, themeFilm.h - top]
    themeScreen.use(themeFilm)
    return paintTheme()
  }
  const at = themeFilm.states[themeScreen.state ?? 0].k[key]
  themeScreen.show(at, 9)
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
  const speed = { x: 0, y: 0 }
  const paint = t => {
    // He floats a little even when he has nowhere to go, and leans into a turn.
    const x = at.x, y = at.y + (still.matches ? 0 : Math.sin(t / 820) * 5)
    canvas.style.transform = `translate(${x - size / 2}px, ${y - size * 8 / 38}px) rotate(${clamp(speed.x * .016, -14, 14)}deg)`
    field.style.setProperty('--x', x + 'px')
    field.style.setProperty('--y', y + 'px')
    for (const f of flies) f.el.style.transform = `translate(${f.x + Math.sin(t / 900 * f.v + f.a) * 16}px, ${f.y + Math.cos(t / 700 * f.v + f.a) * 12}px) scale(${(.8 + .3 * Math.sin(t / 380 + f.a)) * (f.born ? ease(clamp((t - f.born) / 900, 0, 1)) : 1)})`
  }
  const burst = (x, y) => {
    for (let i = 0; i < 9; i++) {
      const el = Object.assign(document.createElement('i'), { className: 'spark' }), a = i / 9 * 6.283 + Math.random() * .5, far = 26 + Math.random() * 34
      field.append(el)
      el.animate([{ transform: `translate(${x}px, ${y}px)`, opacity: 1 }, { transform: `translate(${x + Math.cos(a) * far}px, ${y + Math.sin(a) * far}px) scale(.3)`, opacity: 0 }], { duration: 700 + Math.random() * 300, easing: 'cubic-bezier(.1, .7, .3, 1)' }).finished.then(() => el.remove(), () => {})
    }
  }
  const step = t => {
    const dt = Math.min(.034, (t - last) / 1000)
    last = t
    // A spring without a swing: he starts gently and stops gently.
    const to = lead ?? home(), w = 6.5
    for (const c of ['x', 'y']) {
      speed[c] += (w * w * (to[c] - at[c]) - 2 * w * speed[c]) * dt
      at[c] += speed[c] * dt
    }
    const fast = Math.hypot(speed.x, speed.y)
    if (!bat.act && !bat.mine) { if (fast > 90) bat.set('work'); else if (fast < 22) bat.set('idle') }
    if (lead) for (const f of flies) if (t - (f.born ?? 0) > 700 && Math.hypot(f.x - at.x, f.y - at.y) < size * .42) {
      score.textContent = ++count
      score.animate([{ transform: 'none' }, { transform: 'scale(1.35)' }, { transform: 'none' }], { duration: 450, easing: 'ease-in-out' })
      burst(f.x, f.y)
      spread(f)
      f.born = t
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
    const put = () => out.replaceChildren(b, `${name}. ${why}`)
    out.childNodes.length ? swap(out, put) : put()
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
  // Light runs over the board once when it comes into sight.
  if (!still.matches) {
    const board = $('.board'), eye = new IntersectionObserver(es => {
      if (!es.at(-1).isIntersecting) return
      eye.disconnect()
      const r = board.getBoundingClientRect()
      for (const c of caps) {
        const k = c.getBoundingClientRect()
        setTimeout(() => { c.classList.add('wave'); setTimeout(() => c.classList.remove('wave'), 950) }, 350 + (k.left - r.left + (k.top - r.top) * .7) / r.width * 1100)
      }
    }, { threshold: .4 })
    eye.observe(board)
  }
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

const bar = $('.bar'), links = $('#links'), burger = $('.burger')
const menu = open => { links.classList.toggle('open', open); burger.setAttribute('aria-expanded', open) }
burger.addEventListener('click', () => menu(!links.classList.contains('open')))
links.addEventListener('click', () => menu(false))
addEventListener('keydown', e => { if (e.key === 'Escape' && links.classList.contains('open')) { menu(false); burger.focus() } })
document.addEventListener('click', e => { if (!e.target.closest('.bar')) menu(false) })

const dock = $('[data-dock]'), tip = $('[data-tip]'), tipText = $('[data-tip-text]'), secs = $$('[data-sec]')
let here = secs[0], tipTimer = 0, loves = 0

/* There is one Yux: on the way down the page he flies from place to place. */
const nest = { top: $('.perch canvas'), yux: $('[data-hero-bat]'), foot: $('footer .bat canvas'), dock: $('canvas', dock) }
let home = nest.top, flight = null
const flyer = Object.assign(document.createElement('canvas'), { className: 'flyer away', width: 152, height: 64 })
if (!still.matches) {
  document.body.append(flyer)
  for (const c of Object.values(nest)) c.classList.add('away')
  yuxFilm.then(() => { if (home === nest.top) fly({ left: innerWidth + 40, top: -60, width: 150 }, home, 1700); else if (!flight) home.classList.remove('away') }, () => {})
}
const wings = new Bat(flyer, 'work')
function fly(from, to, ms) {
  cancelAnimationFrame(flight?.raf)
  const a = flight?.now ?? from, begin = performance.now(), end = to.getBoundingClientRect()
  // From far above or below he comes in at the edge of the window.
  const start = { left: a.left, top: clamp(a.top, -110, innerHeight + 50), width: a.width }
  const far = Math.hypot(end.left - start.left, end.top - start.top), time = ms ?? clamp(far * 1.25, 850, 1500)
  for (const c of Object.values(nest)) c.classList.add('away')
  flyer.classList.remove('away')
  wings.set('work')
  const mine = flight = { now: start }
  const step = t => {
    if (flight !== mine) return
    const p = clamp((t - begin) / time, 0, 1), k = ease(p), b = to.getBoundingClientRect()
    const x = start.left + (b.left - start.left) * k, width = start.width + (b.width - start.width) * k
    const y = start.top + (b.top - start.top) * k - Math.sin(p * Math.PI) * Math.min(90, far * .16)
    mine.now = { left: x, top: y, width }
    flyer.style.transform = `translate(${x}px, ${y}px) scale(${width / 152}) rotate(${Math.sin(p * Math.PI) * clamp((b.left - start.left) / 60, -10, 10)}deg)`
    if (p < 1) { mine.raf = requestAnimationFrame(step); return }
    flight = null
    to.classList.remove('away')
    flyer.classList.add('away')
    if (to === nest.top && ms) bats.find(x => x.canvas === to).bat.play('greet')
  }
  mine.raf = requestAnimationFrame(step)
}
const move = to => {
  if (!to || to === home) return
  const from = home.getBoundingClientRect()
  home = to
  if (!still.matches) yuxFilm.then(() => { if (home === to) fly(from, to) }, () => {})
}
const say = (words, ms, next = true) => {
  const put = () => { tipText.textContent = words; $('[data-tip-next]').hidden = !next }
  tip.hidden ? put() : swap(tipText, put)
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
  move(nest[id] ?? (dock.hidden ? null : nest.dock))
  // On a phone he speaks only when asked, there is no room to spare.
  if (!dock.hidden && D.yux.tips[id] && !store.get('quiet') && !store.get('tip-' + id) && innerWidth > 860 && id !== 'demo' && id !== 'themes') { store.set('tip-' + id, 1); say(D.yux.tips[id], 4500) }
}
const current = () => {
  const line = innerHeight * .45
  const read = scrollY / Math.max(1, document.documentElement.scrollHeight - innerHeight)
  bar.style.setProperty('--read', clamp(read, 0, 1))
  // On a tall screen the footer never gets up to the line.
  const sec = read > .998 ? secs.at(-1) : secs.findLast(s => s.getBoundingClientRect().top <= line) ?? secs[0]
  if (sec !== here) arrive(sec)
}
let queued = false
addEventListener('scroll', () => { if (!queued) { queued = true; requestAnimationFrame(() => { queued = false; current() }) } }, { passive: true })
addEventListener('resize', () => { arrive(here); current() })
current()
$('[data-tip-next]').addEventListener('click', () => { const next = secs[secs.indexOf(here) + 1]; if (next) next.scrollIntoView() })
$('[data-tip-close]').addEventListener('click', () => { tip.hidden = true; store.set('quiet', 1) })

/* ---- Coming into sight ---- */

if (!still.matches) {
  const eye = new IntersectionObserver(es => {
    es.filter(e => e.isIntersecting).forEach(({ target: el }, i) => {
      eye.unobserve(el)
      el.classList.remove('wait')
      if ('lit' in el.dataset) { el.classList.add('came'); return }
      el.animate([{ opacity: 0, transform: 'translateY(34px)' }, { opacity: 1, transform: 'none' }], { duration: 1000, delay: Math.min(i, 7) * 80, easing: EASE, fill: 'backwards' })
    })
  }, { rootMargin: '0px 0px -7% 0px' })
  // Only what the reader has not seen yet.
  for (const el of $$('[data-lit], [data-rise]')) if (el.getBoundingClientRect().top > innerHeight * .93) { el.classList.add('wait'); eye.observe(el) }

  // The windows lie back and stand up as they come closer.
  const tilts = $$('[data-tilt]').map(el => ({ el, at: null }))
  let raf = 0, last = 0
  const lean = t => {
    const k = part(Math.min(50, t - last), 110)
    let busy = false
    last = t
    for (const x of tilts) {
      const top = x.el.offsetParent.getBoundingClientRect().top + x.el.offsetTop
      const to = clamp((top - innerHeight * .3) / (innerHeight * .6), 0, 1)
      x.at = x.at === null ? to : x.at + (to - x.at) * k
      if (Math.abs(to - x.at) < .002) x.at = to; else busy = true
      x.el.style.transform = x.at ? `perspective(1600px) rotateX(${x.at * 14}deg) scale(${1 - x.at * .05})` : ''
    }
    raf = busy ? requestAnimationFrame(lean) : 0
  }
  const wake = () => { if (!raf) { last = performance.now(); raf = requestAnimationFrame(lean) } }
  addEventListener('scroll', wake, { passive: true })
  addEventListener('resize', wake)
  wake()
}

// Questions open and close at the pace of the eye.
for (const el of $$('details')) $('summary', el).addEventListener('click', e => {
  if (still.matches) return
  e.preventDefault()
  const from = el.offsetHeight, shut = el.open && !el.classList.contains('shut')
  el.going?.cancel()
  el.classList.toggle('shut', shut)
  el.open = true
  const to = shut ? $('summary', el).offsetHeight + el.offsetHeight - el.clientHeight : el.offsetHeight
  const going = el.going = el.animate([{ height: from + 'px' }, { height: to + 'px' }], { duration: 460, easing: EASE })
  going.finished.then(() => { if (shut) { el.open = false; el.classList.remove('shut') } }, () => {})
})
