const $ = (s, el = document) => el.querySelector(s)
const $$ = (s, el = document) => [...el.querySelectorAll(s)]
const D = JSON.parse($('#data').textContent)
const T = JSON.parse($('#play-text').textContent)
const still = matchMedia('(prefers-reduced-motion: reduce)')
const clamp = (v, a, b) => Math.max(a, Math.min(b, v))
const nap = ms => new Promise(r => setTimeout(r, ms))
document.documentElement.classList.add('js')

/* ---- Sky: flat colors mixed by ordered dithering ---- */

const INK = [6, 32, 42], PETROL = [14, 74, 87], LAGOON = [91, 166, 160], LEMON = [246, 237, 181], EMBER = [242, 121, 91], MINT = [207, 230, 228]
const CELL = 5
const bayer = (x, y) => {
  let v = 0
  for (let b = 2, k = 1; b >= 0; b--, k *= 4) v += ((((x >> b) ^ (y >> b)) & 1) * 2 + ((y >> b) & 1)) * k
  return (v + .5) / 64
}
const dice = seed => () => ((seed = (seed * 16807) % 2147483647) - 1) / 2147483646

function sky(c) {
  const dusk = c.dataset.sky === 'dusk'
  const tall = dusk ? c.parentElement.offsetHeight : 540
  const w = Math.ceil(c.parentElement.offsetWidth / CELL), h = Math.ceil(tall / CELL)
  c.width = w
  c.height = h
  c.style.height = h * CELL + 'px'
  const g = c.getContext('2d'), img = g.createImageData(w, h)
  const at = dusk
    ? [[0, PETROL], [h - 270 / CELL, PETROL], [h - 175 / CELL, LAGOON], [h - 95 / CELL, LEMON], [h - 25 / CELL, EMBER]]
    : [[0, INK], [150 / CELL, PETROL], [270 / CELL, LAGOON], [350 / CELL, EMBER], [420 / CELL, LEMON], [h, MINT]]
  for (let y = 0; y < h; y++) {
    let i = at.findIndex(s => s[0] > y)
    if (i < 0) i = at.length
    const a = at[Math.max(0, i - 1)], b = at[Math.min(at.length - 1, i)]
    const f = b[0] > a[0] ? (y - a[0]) / (b[0] - a[0]) : 0
    for (let x = 0; x < w; x++) img.data.set([...(f > bayer(x & 7, y & 7) ? b[1] : a[1]), 255], (y * w + x) * 4)
  }
  g.putImageData(img, 0, 0)
  if (!dusk) return
  // Roofs of a town where someone is still at work.
  const r = dice(77), box = (x, y, bw, bh) => g.fillRect(x, y, bw, bh)
  for (let x = -3; x < w;) {
    const bw = 9 + Math.floor(r() * 13), bh = 13 + Math.floor(r() * r() * 24)
    g.fillStyle = `rgb(${INK})`
    box(x, h - bh, bw, bh)
    if (r() < .35) for (let k = 0; k < bw / 2; k++) box(x + k, h - bh - k, bw - 2 * k, 1)
    else if (r() < .5) box(x + 2 + Math.floor(r() * (bw - 4)), h - bh - 5, 1, 5)
    for (let wy = h - bh + 3; wy < h - 3; wy += 5) for (let wx = x + 2; wx < x + bw - 3; wx += 4) if (r() < .24) {
      g.fillStyle = r() < .8 ? `rgb(${LEMON})` : `rgb(${EMBER})`
      box(wx, wy, 2, 2)
    }
    x += bw + (r() < .25 ? 2 : 0)
  }
}

function stars() {
  const n = 220, c = document.createElement('canvas'), g = c.getContext('2d'), r = dice(4242)
  c.width = c.height = n
  for (let i = 0; i < 60; i++) {
    g.fillStyle = r() < .2 ? '#a9c3c6' : r() < .5 ? '#2f5a66' : '#173b46'
    g.fillRect(Math.floor(r() * n), Math.floor(r() * n), 1, 1)
  }
  const el = $('.night')
  el.style.backgroundImage = `url(${c.toDataURL()})`
  el.style.backgroundSize = n * CELL + 'px'
}

function moon() {
  const c = $('[data-moon]'), n = 84, g = c.getContext('2d'), R = n / 2 - 1
  c.width = c.height = n
  for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) {
    const dx = x - n / 2 + .5, dy = y - n / 2 + .5
    if (dx * dx + dy * dy > R * R) continue
    const spot = [[24, 22, 9], [56, 16, 6], [62, 66, 11], [22, 66, 6], [44, 74, 4]].some(([a, b, q]) => (x - a) ** 2 + (y - b) ** 2 < q * q)
    const shade = (dx + dy) / (R * 2) + .12 > bayer(x & 7, y & 7)
    g.fillStyle = spot ? '#bcd3d2' : shade ? '#cfe0de' : '#eef4f0'
    g.fillRect(x, y, 1, 1)
  }
}

let skyWidth = 0
function paint() {
  if (innerWidth === skyWidth) return
  skyWidth = innerWidth
  $$('[data-sky]').forEach(sky)
}
paint()
stars()
moon()
document.fonts?.ready.then(() => { skyWidth = 0; paint() })

/* ---- Yux ---- */

const NIGHT = { '#': '#f1f6f3', '+': '#8fa3a6', o: '#00d84a', w: '#ffd000', e: '#ff3b30' }
const INKY = { '#': '#03141c', '+': '#4d6a70', o: '#00b83f', w: '#ffb700', e: '#ff3b30' }
const ONCE = { greet: 2400, wake: 700, done: 2800, fail: 5000, startle: 1200, love: 2700, loop: 2880, dance: 3600, party: 5000, hunt: 5400, hop: 2160 }

const yux = {
  el: $('[data-yux]'), say: $('[data-say]'), film: null,
  x: innerWidth + 200, y: 160, size: 5,
  base: 'idle', act: null, since: 0, perch: null, flight: null, tone: NIGHT, solid: false, drawn: '', pointer: 0, active: performance.now(),

  play(mood, ms = ONCE[mood] ?? 3000) { this.act = { mood, until: performance.now() + ms }; this.since = performance.now() },
  rest(mood) { this.act = null; if (this.base !== mood) { this.base = mood; this.since = performance.now() } },
  mood(now) {
    if (this.flight) return 'work'
    if (this.act && now < this.act.until) return this.act.mood
    if (this.act) { this.act = null; this.since = now }
    if (this.base === 'idle' && now - this.active > 60000) return 'sleep'
    return this.base
  },
  frame(now) {
    const mood = this.mood(now), m = this.film.moods
    if (mood === 'idle' && now - this.pointer.at < 2500) return m.look[this.pointer.dir]
    const list = m[mood]
    return still.matches ? m[mood === 'greet' || mood === 'work' ? 'idle' : mood][0] : list[Math.floor(Math.max(0, now - this.since) / 90) % list.length]
  },
  draw(now) {
    const n = this.frame(now), key = n + (this.tone === INKY) + this.solid
    if (key === this.drawn) return
    this.drawn = key
    const { w } = this.film, [px, ...letters] = this.film.frames[n].split(' ')
    const g = $('canvas', this.el).getContext('2d')
    g.clearRect(0, 0, 152, 64)
    const each = f => { for (let i = 0; i < px.length; i++) if (px[i] !== '.') f(i % w * 8, Math.floor(i / w) * 8, px[i]) }
    // Over a screenshot he needs a dark edge, or he melts into the letters.
    if (this.solid) { g.fillStyle = '#0c0c0c'; each((x, y) => g.fillRect(x - 8, y - 8, 24, 24)) }
    each((x, y, c) => { g.fillStyle = this.tone[c]; g.fillRect(x, y, 8, 8) })
    g.fillStyle = this.tone['+']
    g.font = '700 15px Mono, monospace'
    for (const l of letters) { const [x, y, c] = l.split(','); g.fillText(c, x * 8, y * 16 + 13) }
  },
  place() {
    const s = this.size
    this.el.style.width = 19 * s + 'px'
    this.el.style.height = 8 * s + 'px'
    this.el.style.transform = `translate(${Math.round(this.x - 9.5 * s)}px, ${Math.round(this.y - 8 * s)}px)`
  },
  // Where he stands: the middle of his feet, in page coordinates.
  target(p) {
    const small = innerWidth < 940
    if (p.spot) return { ...p.spot(), size: small ? 4 : 5 }
    const r = p.el.getBoundingClientRect(), top = r.top + scrollY
    const size = p.el.dataset.size === 'big' ? r.width * .92 / 19 : p.name === 'hero' ? clamp(innerWidth / 130, 5, 11) : small ? 4 : 6
    const x = clamp(r.left + r.width * p.el.dataset.at, 10 * size, document.documentElement.clientWidth - 10 * size)
    // The box of a heading is taller than its letters.
    const lift = p.el.tagName === 'SPAN' ? parseFloat(getComputedStyle(p.el).fontSize) * .24 : 0
    return { x, y: 'hang' in p.el.dataset ? r.bottom + scrollY + 8 * size : top + lift, size }
  },
  fly(p) {
    const same = this.perch === p
    this.perch = p
    this.hush()
    const to = this.target(p)
    this.solid = !!p.spot
    if (still.matches || (same && Math.hypot(to.x - this.x, to.y - this.y) < 4)) { Object.assign(this, to); this.land(); return this.tick() }
    // He comes from the edge of the window, not from three screens away.
    const y0 = clamp(this.y, scrollY - 60, scrollY + innerHeight + 90)
    const far = Math.hypot(to.x - this.x, to.y - y0)
    this.flight = { from: { x: this.x, y: y0, size: this.size }, start: performance.now(), ms: clamp(far * 1.3, 450, 1500), arc: Math.min(110, far * .22) }
    this.since = performance.now()
    this.tick()
  },
  land() {
    this.flight = null
    this.tone = this.perch.el?.dataset.tone ? INKY : NIGHT
    this.since = performance.now()
    this.place()
    this.perch.landed?.()
  },
  hush() { this.say.hidden = true },
  speak(text) {
    if (!text) return
    this.say.textContent = text
    this.say.hidden = false
    const s = this.size, w = this.say.offsetWidth, h = this.say.offsetHeight, view = document.documentElement.clientWidth
    const left = this.x - 9.5 * s - w - 10, right = this.x + 9.5 * s + 10
    let x = right + w < view - 12 ? right : left, y = Math.min(this.y - 4 * s - h / 2 - 6, this.y - h - 8)
    // No room on either side: above his head.
    if (x < 12) { x = clamp(this.x - w / 2, 12, view - w - 12); y = this.y - 8 * s - h - 8 }
    this.say.style.transform = `translate(${Math.round(x)}px, ${Math.round(y)}px)`
  },
  tick() {
    cancelAnimationFrame(this.raf)
    const now = performance.now()
    if (this.flight) {
      const { from, start, ms, arc } = this.flight, k = Math.min(1, (now - start) / ms), e = k < .5 ? 2 * k * k : 1 - (2 - 2 * k) ** 2 / 2
      const to = this.target(this.perch)
      this.x = from.x + (to.x - from.x) * e
      this.y = from.y + (to.y - from.y) * e - Math.sin(Math.PI * k) * arc
      this.size = from.size + (to.size - from.size) * e
      if (k === 1) this.land()
    } else if (this.perch) {
      const to = this.target(this.perch)
      if (Math.abs(to.x - this.x) + Math.abs(to.y - this.y) > 1) { Object.assign(this, to); this.hush() }
    }
    this.place()
    this.draw(now)
    // Only a flight and the sticky screenshots need every frame.
    clearTimeout(this.timer)
    const next = () => { this.raf = requestAnimationFrame(() => this.tick()) }
    this.flight || this.perch?.spot ? next() : this.timer = setTimeout(next, 80)
  },
}

/* ---- Tour over the screenshots ---- */

const frame = $('[data-frame]')
const stops = $$('[data-stop-shot]').map(button => {
  const [x, y, w, h, at, mood] = button.dataset.spot.split(',')
  return { button, li: button.closest('li'), shot: $(`[data-shot=${button.dataset.stopShot}]`), box: { x: 22 + x * 9 - 5, y: 22 + y * 19 - 3, w: w * 9 + 10, h: h * 19 + 6 }, at: +at, mood }
})
let stop = 0
const tourPerch = {
  name: 'tour',
  spot() {
    const { at } = stops[stop], m = marked(stops[stop]), f = frame.getBoundingClientRect()
    const x = clamp(m.x + m.w * at, 48, f.width - 48)
    return { x: f.left + x, y: f.top + scrollY + Math.max(44, m.y - 2) }
  },
  landed() { yux.rest(stops[stop].mood) },
}
const camera = s => {
  const W = frame.clientWidth, H = frame.clientHeight, k = Math.max(W / 980, .66), h = $('img', s.shot).height
  const x = s.box.w * k > W ? 14 - s.box.x * k : W / 2 - (s.box.x + s.box.w / 2) * k
  return {
    k, x: clamp(x, W - 980 * k, 0),
    y: h * k < H ? (H - h * k) / 2 : clamp(H * .52 - (s.box.y + s.box.h / 2) * k, H - h * k, 0),
  }
}
const marked = s => { const c = camera(s); return { x: c.x + s.box.x * c.k, y: c.y + s.box.y * c.k, w: s.box.w * c.k, h: s.box.h * c.k } }
function aim() {
  const s = stops[stop], c = camera(s), mark = $('.mark', s.shot)
  s.shot.style.transform = `translate(${c.x}px, ${c.y}px) scale(${c.k})`
  Object.assign(mark.style, { left: s.box.x + 'px', top: s.box.y + 'px', width: s.box.w + 'px', height: s.box.h + 'px' })
}
function show(n, fly = true) {
  stop = n
  const s = stops[n]
  for (const o of stops) {
    o.shot.hidden = o.shot !== s.shot
    o.shot.classList.toggle('on', o.shot === s.shot)
    o.li.classList.toggle('on', o === s)
    o.button.setAttribute('aria-expanded', o === s)
  }
  aim()
  $('[data-next]').textContent = n === stops.length - 1 ? D.tour.again : D.tour.next
  if (fly) yux.fly(tourPerch)
}
stops.forEach((s, n) => s.button.addEventListener('click', () => show(n)))
$('[data-next]').addEventListener('click', () => show((stop + 1) % stops.length))
show(0, false)

/* ---- He follows the reader from section to section ---- */

const perches = Object.fromEntries($$('[data-perch]').map(el => [el.dataset.perch, { name: el.dataset.perch, el }]))
perches.tour = tourPerch
const speech = name => D.yux[name]
perches.hero.landed = () => { yux.rest('idle'); yux.play('greet', 1); yux.speak(speech('hero')) }
perches.play.landed = () => { yux.rest(player.mood); if (!player.busy) yux.speak(speech('play')) }
perches.moods.landed = () => yux.rest(mood)
perches.more.landed = () => { yux.rest('idle'); yux.speak(speech('more')) }
perches.install.landed = () => { yux.rest('idle'); yux.speak(speech('install')) }
perches.foot.landed = () => yux.rest('sleep')
const sections = $$('[data-stop]')
function follow() {
  if (!yux.film) return
  const line = innerHeight * .6
  const at = sections.findLast(s => s.getBoundingClientRect().top < line) ?? sections[0]
  // The footer is short: the end of the page counts as it.
  const end = innerHeight + scrollY > document.documentElement.scrollHeight - 60
  const p = perches[end ? 'foot' : at.dataset.stop]
  if (p !== yux.perch) yux.fly(p)
}
const awake = () => {
  const now = performance.now()
  if (yux.base === 'idle' && now - yux.active > 60000 && !yux.act) yux.play('wake')
  yux.active = now
}
addEventListener('scroll', () => { awake(); follow() }, { passive: true })
addEventListener('keydown', awake)
addEventListener('pointermove', e => {
  awake()
  if (e.pointerType !== 'mouse') return
  const dx = e.pageX - yux.x, dy = e.pageY - yux.y
  yux.pointer = { at: performance.now(), dir: Math.abs(dx) < 70 ? (dy < -80 ? 3 : 1) : dx < 0 ? 0 : 2 }
})
addEventListener('resize', () => { paint(); aim(); yux.hush() })
let pets = 0
yux.el.addEventListener('click', () => {
  if (yux.flight) return
  yux.play('love')
  if (yux.perch !== perches.moods) yux.speak(D.yux.love[pets++ % D.yux.love.length])
})

/* ---- Moods on the moon ---- */

let mood = 'idle'
$$('[data-mood]').forEach(b => b.addEventListener('click', () => {
  mood = b.dataset.mood
  $$('[data-mood]').forEach(o => o.setAttribute('aria-pressed', o === b))
  yux.act = null
  if (yux.perch !== perches.moods) yux.fly(perches.moods)
  else if (!yux.flight) { yux.base = ''; yux.rest(mood) }
}))

/* ---- Install commands ---- */

const os = /Windows/.test(navigator.userAgent) ? 'windows' : /Mac|Linux|X11/.test(navigator.userAgent) && !/Android|iPhone|iPad/.test(navigator.userAgent) ? 'unix' : 'windows'
const boxes = $$('[data-install]')
const pick = os => boxes.forEach(box => {
  for (const tab of $$('[role=tab]', box)) {
    const on = tab.dataset.os === os
    tab.setAttribute('aria-selected', on)
    tab.tabIndex = on ? 0 : -1
    if (on) $('code', box).textContent = tab.dataset.cmd
  }
})
for (const box of boxes) {
  const tabs = $$('[role=tab]', box), copy = $('[data-copy]', box)
  tabs.forEach((tab, i) => {
    tab.addEventListener('click', () => pick(tab.dataset.os))
    tab.addEventListener('keydown', e => {
      const d = { ArrowRight: 1, ArrowLeft: -1 }[e.key]
      if (!d) return
      const next = tabs[(i + d + tabs.length) % tabs.length]
      pick(next.dataset.os)
      next.focus()
    })
  })
  copy.addEventListener('click', async () => {
    const code = $('code', box)
    try {
      await navigator.clipboard.writeText(code.textContent)
      copy.textContent = D.copied
      yux.play('party')
      yux.speak(D.yux.copied)
    } catch {
      getSelection().selectAllChildren(code)
      copy.textContent = D.copyFailed
    }
    setTimeout(() => { copy.textContent = D.copy }, 2500)
  })
}
pick(os)

/* ---- Trial terminal ---- */

const log = $('[data-log]'), ask = $('[data-ask]'), input = $('[data-input]')
const player = {
  run: 0, busy: false, mood: 'idle', cost: 0, edited: false,
  feel(m) { this.mood = m; if (yux.perch === perches.play && !yux.flight) { yux.hush(); yux.act = null; yux.rest(m) } },
  cheer(m) { this.feel('idle'); if (yux.perch === perches.play) yux.play(m) },
}
const line = (html, cls = '') => {
  const d = document.createElement('div')
  d.className = cls
  d.innerHTML = html
  log.append(d)
  log.scrollTop = log.scrollHeight
  return d
}
const safe = s => s.replace(/[&<>]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' })[c])
const tool = (name, args, result, state = 'ok') => `<span class="${state}">●</span> <b>${name}</b><span class="d">(${safe(args)})</span>${result ? `<span class="sub">⎿ ${safe(result)}</span>` : ''}`
const diff = rows => `<span class="diff">${rows.map(([k, t]) => `<i class="${k === '-' ? 'del' : k === '+' ? 'add' : ''}">${k} ${safe(t)}</i>`).join('')}</span>`
class Stopped extends Error {}

function choose(title, text, options, calm) {
  ask.hidden = false
  ask.classList.toggle('calm', !!calm)
  ask.innerHTML = `<p><b>${title}</b>${text ? `  ${safe(text)}` : ''}</p>`
  const run = player.run
  return new Promise((done, fail) => {
    const close = v => { ask.hidden = true; ask.replaceChildren(); run === player.run ? done(v) : fail(new Stopped()) }
    ask.stop = () => close()
    options.forEach((o, i) => {
      const b = document.createElement('button')
      b.type = 'button'
      b.textContent = `${i + 1}. ${o}`
      b.addEventListener('click', () => { close(i); if (matchMedia('(hover: hover)').matches) input.focus({ preventScroll: true }) })
      b.addEventListener('keydown', e => {
        const d = { ArrowDown: 1, ArrowUp: -1 }[e.key]
        if (d) { e.preventDefault(); ask.querySelectorAll('button')[(i + d + options.length) % options.length].focus() }
        if (+e.key >= 1 && +e.key <= options.length) { e.preventDefault(); close(+e.key - 1) }
      })
      ask.append(b)
    })
    $('button', ask).focus({ preventScroll: true })
  })
}

async function perform(story) {
  const run = ++player.run
  ask.stop?.()
  player.busy = true
  const step = async ms => { await nap(still.matches ? 60 : ms); if (run !== player.run) throw new Stopped() }
  const spend = d => { player.cost += d; $('[data-cost]').textContent = '$' + player.cost.toFixed(2) }
  const use = async (m, name, args, result, ms = 1300, extra = '') => {
    player.feel(m)
    const d = line(tool(name, args, '', 'd'))
    await step(ms)
    d.innerHTML = tool(name, args, result) + extra
    log.scrollTop = log.scrollHeight
    spend(.01)
  }
  const think = async (ms = 1500) => { player.feel('think'); const d = line(T.thinking, 'd'); try { await step(ms) } finally { d.remove() } }
  const answer = async text => {
    player.feel('talk')
    const d = line('')
    const words = text.split(' ')
    for (let i = 1; i <= words.length; i++) { d.innerHTML = '● ' + safe(words.slice(0, i).join(' ')); log.scrollTop = log.scrollHeight; await step(55) }
    spend(.02)
  }
  try { await story({ step, use, think, answer, spend }) } catch (e) { if (!(e instanceof Stopped)) throw e }
  if (run === player.run) player.busy = false
}

let trusted = false
const stories = {
  fix: async ({ use, think, answer }) => {
    line('› ' + T.fixAsk, 'u')
    await think()
    await use('read', 'Search', '"fn parse_line" in src', '1 match in 1 file')
    await use('read', 'Read', 'src/parse.rs', 'Read 64 lines')
    await use('write', 'Update', 'src/parse.rs', 'Updated src/parse.rs with 1 addition and 1 removal', 1900, diff([
      [' ', 'fn parse_line(s: &str) -> Option<Line> {'],
      ['-', '    let first = s.chars().next().unwrap();'],
      ['+', '    let first = s.chars().next()?;'],
      [' ', '    match first {'],
    ]))
    player.edited = true
    if (!trusted) {
      player.feel('ask')
      const c = await choose(T.permission, 'Bash  cargo test', [T.once, T.session, T.deny])
      if (c === 2) { await answer(T.fixDenied); return player.cheer('done') }
      if (c === 1) { trusted = true; line('✓ ' + T.allowed, 'ok') }
    }
    await use('work', 'Bash', 'cargo test', 'test result: ok. 9 passed; 0 failed', 2200)
    await answer(T.fixDone)
    player.cheer('dance')
  },
  limit: async ({ step, use, think, answer }) => {
    line('› ' + T.limitAsk, 'u')
    await think()
    await use('read', 'Read', 'src/parse.rs', 'Read 912 lines')
    player.feel('limit')
    line('⚠ ' + T.limitWarn, 'warn')
    const d = line('')
    for (let n = 7; n > 0; n--) { d.textContent = T.wait.replace('{}', n); log.scrollTop = log.scrollHeight; await step(1000) }
    d.remove()
    for (const f of ['line', 'block', 'error']) await use('write', 'Write', `src/parse/${f}.rs`, `Wrote ${{ line: 310, block: 402, error: 96 }[f]} lines`, 800)
    player.edited = true
    await answer(T.limitDone)
    player.cheer('loop')
  },
  rewind: async ({ use, think, answer, step }) => {
    const from = log.childElementCount
    line('› ' + T.rewindAsk, 'u')
    await think(1100)
    await use('write', 'Update', 'src/parse.rs', 'Updated src/parse.rs with 1 addition and 2 removals', 1500, diff([
      ['-', '    let (key, value) = s.split_once(\'=\')?;'],
      ['-', '    Some(Line { key, value })'],
      ['+', '    LINE.captures(s).map(Line::from)'],
    ]))
    await answer(T.rewindDone)
    await step(500)
    line('› /rewind', 'u')
    await undo(from)
  },
}
async function undo(from) {
  player.feel('watch')
  const c = await choose(T.rewindTitle, '', [T.rewindBefore, T.rewindKeep], true)
  if (c === 1) { line(T.kept, 'd'); return player.feel('idle') }
  while (log.childElementCount > from) log.lastElementChild.remove()
  line('✓ ' + T.rewound, 'ok')
  player.edited = false
  player.cheer('done')
}
const MODELS = ['claude-opus-5-5', 'claude-haiku-5-5', 'qwen2.5-coder:32b']
const commands = {
  '/help': async () => { line(T.help, 'd') },
  '/clear': async () => { log.replaceChildren(); player.edited = false; player.feel('idle') },
  '/yux': async () => { line('♥ ' + T.yux, 'err'); player.cheer('love') },
  '/model': async () => {
    player.feel('watch')
    const m = MODELS[await choose(T.model, '', MODELS, true)]
    $('[data-model]').textContent = m
    line('✓ ' + T.modelSet.replace('{}', m), 'ok')
    player.cheer('hop')
  },
  '/rewind': async () => { if (!player.edited) { line(T.nothing, 'd'); return player.feel('idle') } await undo(0) },
}
const start = name => { if (log.childElementCount > 14) log.replaceChildren(); perform(stories[name]) }
$$('[data-task]').forEach(b => b.addEventListener('click', () => start(b.dataset.task)))
$('[data-form]').addEventListener('submit', e => {
  e.preventDefault()
  const text = input.value.trim()
  if (!text) return
  input.value = ''
  perform(async tools => {
    line('› ' + safe(text), 'u')
    const c = commands[text.toLowerCase()]
    if (c) return c()
    await tools.think(900)
    await tools.answer(T.unknown)
    player.feel('idle')
  })
})
line(T.help, 'd')

/* ---- Off he goes ---- */

const today = new Date(), md = (today.getMonth() + 1) * 100 + today.getDate()
fetch(md >= 1220 || md <= 110 ? D.hatFile : D.yuxFile).then(r => r.json()).then(film => {
  yux.film = film
  yux.el.hidden = false
  document.fonts.ready.then(follow)
})
