#!/usr/bin/env node
// Writes the animated terminal demos in assets/demo-*.svg that the README shows.
// The sessions are made up, but each report is laid out like src/cli/render.rs prints it, and the
// real CLI prints plain text, so nothing here is coloured. Run it again after a report's format or a
// command's name changes:  node scripts/make-demos.mjs
import { writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const out = join(dirname(fileURLToPath(import.meta.url)), '..', 'assets')

// ---- the text of each report, as render.rs prints it ----
const size = b => {
  if (b < 1000) return `${b} B`
  let v = b / 1000
  let u = 'KB'
  for (const next of ['MB', 'GB', 'TB']) if (v >= 999.95) (v /= 1000), (u = next)
  return `${v.toFixed(1)} ${u}`
}
const num = n => String(n).replace(/\B(?=(\d{3})+$)/g, ',')
const files = n => `${num(n)} ${n === 1 ? 'file' : 'files'}`
const sum = list => list.reduce((a, f) => a + f.size, 0)

const MARKS = [['+', 'added'], ['~', 'changed']]
const report = (sources, dry) =>
  sources.flatMap(s => {
    const counts = MARKS.filter(([, k]) => s[k]?.length).map(([, k]) => `${num(s[k].length)} ${k}`)
    const list = dry ? MARKS.flatMap(([m, k]) => (s[k] ?? []).map(f => `  ${m} ${size(f.size).padStart(10)}  ${f.path}`)) : []
    return [`${s.name}: ${counts.join(', ')}`, ...list]
  })
const all = sources => sources.flatMap(s => MARKS.flatMap(([, k]) => s[k] ?? []))
const total = (verb, list) => `${verb}: ${files(list.length)}, ${size(sum(list))} (history ${size(sum(list))}, current only 0 B)`

const versionRows = rows => [
  `  ${'ver'.padEnd(4)} ${'snapshot'.padEnd(18)} ${'change'.padEnd(20)} ${'size'.padEnd(10)} ${'modified'.padEnd(18)} hash`,
  ...rows.map(r => `  ${r.ver.padEnd(4)} ${r.snap.padEnd(18)} ${r.change.padEnd(20)} ${size(r.size).padEnd(10)} ${r.mod.padEnd(18)} ${r.hash}`),
]

const snapshotRows = rows => [
  `${''.padEnd(5)} ${'snapshot'.padEnd(21)} ${'local time'.padEnd(17)} ${'files'.padStart(9)} ${'size'.padStart(10)} ${'new'.padStart(10)}`,
  ...rows.map(r => `${r.ver.padEnd(5)} ${r.id.padEnd(21)} ${r.time.padEnd(17)} ${num(r.files).padStart(9)} ${size(r.bytes).padStart(10)} ${size(r.fresh).padStart(10)}`),
]

const GB = 1e9, MB = 1e6, KB = 1e3

// ---- the sessions ----
const backupSources = [
  { name: 'dev',
    added: [{ path: 'app/src/auth/session.ts', size: 4.1 * KB }],
    changed: [{ path: 'app/pnpm-lock.yaml', size: 142 * KB }, { path: 'app/src/routes/login.svelte', size: 18.3 * KB }] },
  { name: 'docs',
    added: [{ path: 'photos/IMG_0412.jpg', size: 3.2 * MB }],
    changed: [{ path: 'budget.xlsx', size: 412.6 * KB }] },
]
const copied = all(backupSources)
// progress goes by bytes, in path order within each source
const queue = backupSources.flatMap(s => all([s]).map(f => ({ ...f, key: `${s.name}/${f.path}` }))).sort((a, b) => a.key.localeCompare(b.key))
let done = 0
const progress = queue.map(f => `[${String(Math.round(((done += f.size) / sum(copied)) * 100)).padStart(3)}%] ${size(f.size).padStart(9)}  ${f.key}`)

const snaps = [
  { ver: '~4', id: '2026-12-17T08-12-40Z', time: '2026-12-17 09:12', files: 48031, bytes: 42.9 * GB, fresh: 42.9 * GB },
  { ver: '~3', id: '2026-12-18T16-02-11Z', time: '2026-12-18 17:02', files: 48512, bytes: 43.4 * GB, fresh: 2.1 * GB },
  { ver: '~2', id: '2026-12-19T08-31-55Z', time: '2026-12-19 09:31', files: 49102, bytes: 43.8 * GB, fresh: 3.2 * GB },
  { ver: '~1', id: '2026-12-20T17-20-37Z', time: '2026-12-20 18:20', files: 49874, bytes: 44.1 * GB, fresh: 6.4 * GB },
  { ver: '~0', id: '2026-12-21T09-14-02Z', time: '2026-12-21 10:14', files: 50096, bytes: 44.1 * GB, fresh: 3.8 * MB },
]

const nas = '/Volumes/backup/chronocopy'
const statusLines = (() => {
  const src = [
    { name: 'dev', path: '~/Development', files: 41882, bytes: 12.4 * GB, pending: 'none' },
    { name: 'docs', path: '~/Documents', files: 8216, bytes: 31.7 * GB, pending: `${files(2)}, ${size(1.1 * MB)}` },
  ]
  const names = 5, paths = Math.max(...src.map(s => s.path.length)), width = names + paths + 1
  const row = (label, value) => `  ${label.padEnd(30)} ${value}`
  const gap = ''.padEnd(18)
  return [
    `${'Local sources'.padEnd(width + 2)} ${'files'.padStart(9)} ${'size'.padStart(10)}   pending`,
    ...src.map(s => `  ${s.name.padEnd(names)} ${s.path.padEnd(paths)} ${num(s.files).padStart(9)} ${size(s.bytes).padStart(10)}   ${s.pending}`),
    `  ${'total'.padEnd(width)} ${num(sum(src.map(s => ({ size: s.files })))).padStart(9)} ${size(sum(src.map(s => ({ size: s.bytes })))).padStart(10)}`,
    '',
    `NAS  ${nas}  (host my-mac)`,
    row('latest snapshot', `${'2026-12-21 10:14'.padEnd(18)} ${size(44.1 * GB)}`),
    row('older versions (history)', `${gap} ${size(9.3 * GB)}`),
    row('deleted files (kept)', `${gap} ${size(1.2 * GB)}`),
    row('other hosts', `${gap} ${size(18.6 * GB)}`),
    row('repository total', `${gap} ${size(73.2 * GB)}`),
    row('NAS free space', `${gap} ${size(1.8e12)}`),
    row('oldest snapshot', '2026-12-17 (4 days)'),
    '',
    'Scheduler  installed and loaded  (~/Library/LaunchAgents/com.chronocopy.backup.plist)',
  ]
})()

const deleted = [
  { size: 1_904_000, mod: '2026-12-14 15:48', key: 'dev/spike/bench.log', at: '2026-12-20 18:20' },
  { size: 86_300, mod: '2026-12-12 17:22', key: 'docs/old-notes.md', at: '2026-12-19 09:31' },
  { size: 24_812_000, mod: '2026-11-30 11:05', key: 'docs/slides/pitch-v1.key', at: '2026-12-20 18:20' },
]

// `kind`: `type` is a typed command, `out` is output shown at once, `stream` is output that trickles in.
const demos = [
  { file: 'demo-backup.svg', title: 'chronocopy diff, then backup',
    desc: 'A terminal session: chronocopy diff lists what changed since the last backup, and chronocopy backup copies it and writes a snapshot.',
    steps: [
      ['type', 'chronocopy diff'],
      ['out', [...report(backupSources, true), total('To transfer', copied)]],
      ['type', 'chronocopy backup'],
      ['stream', ['Scanning sources…', ...progress]],
      ['out', [...report(backupSources, false), total('Copied', copied), 'Snapshot 2026-12-21T09-14-02Z written.']],
    ] },
  { file: 'demo-restore.svg', title: 'chronocopy versions, then restore',
    desc: 'A terminal session: chronocopy versions lists the versions of budget.xlsx, and chronocopy restore brings back the one before the newest into a folder.',
    steps: [
      ['type', "chronocopy versions 'docs/budget.xlsx'"],
      ['out', ['docs/budget.xlsx', ...versionRows([
        { ver: '~0', snap: '2026-12-21 10:14', change: 'modified', size: 412.6 * KB, mod: '2026-12-21 09:57', hash: '9f3ac1e0' },
        { ver: '~1', snap: '2026-12-19 09:31', change: 'modified', size: 398.1 * KB, mod: '2026-12-19 09:20', hash: '5b21d7a4' },
        { ver: '~2', snap: '2026-12-17 09:12', change: 'added', size: 371.9 * KB, mod: '2026-12-12 16:40', hash: 'c07e44b9' },
      ])]],
      ['type', "chronocopy restore --version '~1' --to ~/Restore 'docs/budget.xlsx'"],
      ['out', [`Restored 1 file, ${size(398.1 * KB)} into /Users/me/Restore.`]],
      ['type', 'ls ~/Restore/docs'],
      ['out', ['budget.xlsx']],
    ] },
  { file: 'demo-status.svg', title: 'chronocopy snapshots, then status',
    desc: 'A terminal session: chronocopy snapshots lists the backups made on this Mac, and chronocopy status compares the size of the local folders with what is stored on the NAS.',
    steps: [
      ['type', 'chronocopy snapshots'],
      ['out', snapshotRows(snaps)],
      ['type', 'chronocopy status'],
      ['out', statusLines],
    ] },
  { file: 'demo-deleted.svg', title: 'chronocopy ls --deleted, then restore',
    desc: 'A terminal session: chronocopy ls --deleted lists files that were deleted from the Mac but are still kept on the NAS, and chronocopy restore --deleted brings one folder back.',
    steps: [
      ['type', 'chronocopy ls --deleted'],
      ['out', ['Snapshot 2026-12-21T09-14-02Z',
        ...deleted.map(f => `${size(f.size).padStart(10)}  ${f.mod}  ${f.key}  deleted ${f.at}`),
        `${files(deleted.length)}, ${size(sum(deleted))}`]],
      ['type', "chronocopy restore --deleted --to ~/Restore 'docs/slides'"],
      ['out', [`Restored 1 file, ${size(24_812_000)} into /Users/me/Restore.`]],
      ['type', 'ls ~/Restore/docs/slides'],
      ['out', ['pitch-v1.key']],
    ] },
]

// ---- drawing ----
const FONT = 13, CW = 7.8, LH = 20, PAD = 22, BAR = 38, PROMPT = '$ '
const BG = '#16191F', FG = '#F4F1EA', DIM = '#9AA0AA', AMBER = '#F0A43A'
const esc = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
const pct = (t, total) => +((t / total) * 100).toFixed(3)

const timeline = steps => {
  // rows: [{ text, at, kind, typeStart, typeEnd, outStart }]; times in seconds
  const rows = []
  let t = 0.6
  for (const [kind, data] of steps)
    if (kind === 'type') {
      const row = { text: data, kind, at: t, typeStart: t + 0.25, typeEnd: t + 0.25 + data.length * 0.035 }
      rows.push(row)
      t = row.typeEnd + 0.45
      row.outStart = t
    } else {
      const gap = kind === 'stream' ? 0.28 : 0.05
      data.forEach((text, i) => rows.push({ text, kind: 'out', at: t + i * gap }))
      t += data.length * gap + 1.1
    }
  rows.push({ text: '', kind: 'last', at: t })
  return { rows, end: t + 6 }
}

// every demo is as wide as the longest row of all of them needs, so that they line up in the README
const COLS = Math.max(...demos.flatMap(d => timeline(d.steps).rows).map(r => (r.kind === 'type' ? PROMPT.length : 0) + r.text.length))
const W = Math.ceil((COLS + 2) * CW + PAD * 2)

const render = ({ title, desc, steps }) => {
  const { rows, end } = timeline(steps)
  const H = BAR + PAD * 2 + rows.length * LH - 4
  const css = [], body = []
  const key = (name, at, on = 1) => (css.push(`@keyframes ${name}{0%{opacity:${1 - on}}${pct(at, end)}%{opacity:${on}}}`), `style="animation-name:${name}"`)
  const x0 = PAD, textX = x0 + PROMPT.length * CW

  rows.forEach((r, i) => {
    const y = BAR + PAD + i * LH, base = y + LH - 6, id = `r${i}`
    if (r.kind === 'type') {
      const n = r.text.length, w = n * CW
      css.push(`@keyframes m${i}{0%,${pct(r.typeStart, end)}%{transform:translateX(0);animation-timing-function:steps(${n},start)}${pct(r.typeEnd, end)}%,100%{transform:translateX(${w}px)}}`)
      css.push(`@keyframes c${i}{0%{opacity:0}${pct(r.at, end)}%{opacity:1}${pct(r.outStart, end)}%{opacity:0}}`)
      body.push(
        `<g class="a" ${key(id, r.at)}>`,
        `<text x="${x0}" y="${base}" class="p" textLength="${PROMPT.length * CW}" xml:space="preserve">${esc(PROMPT)}</text>`,
        `<text x="${textX}" y="${base}" class="c" textLength="${w}" xml:space="preserve">${esc(r.text)}</text>`,
        `<g class="a" style="transform:translateX(${w}px);animation-name:m${i}"><rect x="${textX}" y="${y + 2}" width="${w + 4}" height="${LH - 2}" fill="${BG}"/>`,
        `<rect class="a" x="${textX}" y="${y + 3}" width="${CW}" height="${LH - 4}" fill="${AMBER}" style="opacity:0;animation-name:c${i}"/></g>`,
        '</g>')
    } else if (r.kind === 'last') {
      body.push(`<g class="a" ${key(id, r.at)}><text x="${x0}" y="${base}" class="p" xml:space="preserve">${esc(PROMPT)}</text>`,
        `<rect class="blink" x="${textX}" y="${y + 3}" width="${CW}" height="${LH - 4}" fill="${AMBER}"/></g>`)
    } else if (r.text)
      body.push(`<text x="${x0}" y="${base}" class="o a" textLength="${r.text.length * CW}" xml:space="preserve" ${key(id, r.at)}>${esc(r.text)}</text>`)
  })

  return `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" role="img" aria-labelledby="t d">
<title id="t">${esc(title)}</title>
<desc id="d">${esc(desc)}</desc>
<style>
text{font:${FONT}px ui-monospace,SFMono-Regular,Menlo,Consolas,'DejaVu Sans Mono',monospace;white-space:pre}
.o{fill:${FG}}.c{fill:${FG};font-weight:600}.p{fill:${AMBER}}.t{fill:${DIM};font-size:12px}
.a{animation-duration:${end}s;animation-iteration-count:infinite;animation-timing-function:step-end}
.blink{animation:blink 1.1s step-end infinite}
@keyframes blink{50%{opacity:0}}
${css.join('\n')}
@media (prefers-reduced-motion:reduce){.a,.blink{animation:none!important}}
</style>
<rect width="${W}" height="${H}" rx="10" fill="${BG}"/>
<rect x=".5" y=".5" width="${W - 1}" height="${H - 1}" rx="10" fill="none" stroke="#2C323C"/>
<circle cx="20" cy="19" r="6" fill="#FF5F57"/><circle cx="40" cy="19" r="6" fill="#FEBC2E"/><circle cx="60" cy="19" r="6" fill="#28C840"/>
<text x="${W / 2}" y="23" class="t" text-anchor="middle">my-mac — zsh</text>
${body.join('\n')}
</svg>
`
}

for (const demo of demos) {
  const svg = render(demo)
  writeFileSync(join(out, demo.file), svg)
  console.log(`${demo.file}  ${(svg.length / 1024).toFixed(1)} KB`)
}
