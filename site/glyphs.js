// Characters a font would leave gaps between, as filled paths of a cell.
export function glyph(c, x, y, w, h) {
  const box = (a, b, p, q) => `M${x + a * w} ${y + b * h}h${p * w}v${q * h}h${-p * w}z`
  const t = Math.max(1, w * .11), cx = x + w / 2, cy = y + h / 2, r = w / 2
  // A round corner that leaves to the side `sx` and up or down by `sy`.
  const turn = (sx, sy) => {
    const X = sx > 0 ? x + w : x, Y = sy > 0 ? y + h : y, a = t / 2
    return `M${cx - sx * a} ${Y}V${cy + sy * r}Q${cx - sx * a} ${cy - sy * a} ${cx + sx * r} ${cy - sy * a}H${X}v${sy * t}H${cx + sx * r}Q${cx + sx * a} ${cy + sy * a} ${cx + sx * a} ${cy + sy * r}V${Y}z`
  }
  switch (c) {
    case '█': return box(0, 0, 1, 1)
    case '▀': return box(0, 0, 1, .5)
    case '▄': return box(0, .5, 1, .5)
    case '▌': return box(0, 0, .5, 1)
    case '▐': return box(.5, 0, .5, 1)
    case '─': return `M${x} ${cy - t / 2}h${w}v${t}h${-w}z`
    case '│': return `M${cx - t / 2} ${y}h${t}v${h}h${-t}z`
    case '╭': return turn(1, 1)
    case '╮': return turn(-1, 1)
    case '╰': return turn(1, -1)
    case '╯': return turn(-1, -1)
    case '⎿': return `M${cx - t / 2} ${y}h${t}V${cy - t / 2}H${x + w}v${t}H${cx - t / 2}z`
    case '●': return `M${cx - w * .34} ${cy}a${w * .34} ${w * .34} 0 1 0 ${w * .68} 0a${w * .34} ${w * .34} 0 1 0 ${-w * .68} 0z`
    case '▸': return `M${x + w * .2} ${cy - w * .36}L${x + w * .85} ${cy}L${x + w * .2} ${cy + w * .36}z`
    case '▶': return `M${x + w * .05} ${cy - w * .46}L${x + w * .95} ${cy}L${x + w * .05} ${cy + w * .46}z`
    case '■': return `M${x + w * .08} ${cy - w * .42}h${w * .84}v${w * .84}h${-w * .84}z`
  }
  const dots = c.codePointAt(0) - 0x2800
  if (dots > 0 && dots < 256) {
    const at = [[0, 0], [0, 1], [0, 2], [1, 0], [1, 1], [1, 2], [0, 3], [1, 3]], d = w * .2
    return at.map(([a, b], i) => (dots >> i & 1 ? `M${x + w * (.18 + a * .44)} ${cy + w * (b - 1.5) * .42}h${d}v${d}h${-d}z` : '')).join('')
  }
  return null
}
// The bar of the context meter is a tint, not a shape.
export const tint = c => ({ '░': .22, '▒': .45, '▓': .7 })[c]
// Whether the font of the page has it; anything else is centered in its cell.
export const plain = c => /[\x20-\x7e\u00a0-\u00ff\u0400-\u045f\u2026\u2013\u2014]/.test(c)
