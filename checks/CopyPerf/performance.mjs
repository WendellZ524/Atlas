import { readFileSync, writeFileSync } from 'node:fs'
import { pathToFileURL } from 'node:url'

export function normalize(source) {
  const rows = source.observations ?? source.measurements
  if (!Array.isArray(rows)) throw Error('Expected CopyPerf observations or directory scan measurements')
  const records = rows.map((r, index) => {
    const drive = r.drive ?? r.volume ?? null
    const engine = r.engine ?? r.program ?? null
    const cache = typeof r.standbyCleared === 'boolean'
      ? (r.standbyCleared ? 'cold' : 'rescan') : source.cache ?? null
    const workload = source.workload ?? (source.measurements ? 'directory-scan' : null)
    const verify = r.verify ?? null
    return {
      index, engine, drive, cache, workload, verify,
      machine: r.machine ?? source.machine ?? null,
      disk: source.volumes?.[drive] ?? null,
      administrator: source.administrator ?? null,
      commit: source.gitBase ?? null,
      sha256: source.binaries?.[engine] ?? (engine === 'Atlas' ? source.atlasExeSha256 : null) ?? null,
      sample: r.manifest ?? null, files: r.files ?? null, bytes: r.bytes ?? null,
      position: r.position ?? null, round: r.round ?? null,
      pair: r.round == null ? null : JSON.stringify([drive, workload, verify, cache, r.round]),
      wallMs: r.wallMs ?? (typeof r.seconds === 'number' ? r.seconds * 1000 : null)
    }
  })
  return { schema: 1, source, records }
}

function read(file) {
  const data = JSON.parse(readFileSync(file, 'utf8').replace(/^\uFEFF/, ''))
  return normalize(data.schema === 1 ? data.source : data)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [, , command, output, ...files] = process.argv
  if (command === 'normalize' && files.length === 1) {
    writeFileSync(output, JSON.stringify(read(files[0]), null, 2), { flag: 'wx' })
  } else if (command === 'compare' && files.length) {
    const groups = files.flatMap(file => compare(read(file)).map(g => ({ file, ...g })))
    writeFileSync(output + '.json', JSON.stringify(groups, null, 2), { flag: 'wx' })
    writeFileSync(output + '.md', markdown(groups), { flag: 'wx' })
  } else throw Error('Usage: node performance.mjs normalize output.json input.json | compare prefix input.json ...')
}

function median(values) {
  const sorted = values.toSorted((a,b) => a-b)
  const i = Math.floor(sorted.length / 2)
  return sorted.length % 2 ? sorted[i] : (sorted[i-1] + sorted[i]) / 2
}

export function compare({ source, records }) {
  const groups = Object.groupBy(records, r =>
    JSON.stringify([r.machine,r.drive,r.disk,r.workload,r.sample,r.files,r.bytes,
      r.verify,r.cache,r.administrator]))
  return Object.values(groups).map(rows => {
    const { workload, drive, verify, cache, sample, machine } = rows[0]
    const result = {
      workload, drive, verify, cache, sample, machine, observations: rows.length,
      correctness: source.candidateMetadataMatched === false ? 'FAIL'
        : source.complete && source.candidateMetadataMatched === true ? 'PASS' : 'UNKNOWN',
      status: 'INCONCLUSIVE', pairs: 0
    }
    const native = [], sibling = [], deltas = [], improvements = []
    for (const pair of Object.values(Object.groupBy(rows, r => r.pair))) {
      const a = pair.find(r => r.engine === 'Native')
      const b = pair.find(r => r.engine === 'Sibling')
      if (pair.length !== 2 || !a || !b || !a.pair || a.round !== b.round ||
          !Number.isInteger(a.round) || a.round < 1 || a.round > source.rounds ||
          !pair.every(r => Number.isFinite(r.wallMs) && r.wallMs > 0)) continue
      native.push(a.wallMs)
      sibling.push(b.wallMs)
      deltas.push(b.wallMs - a.wallMs)
      improvements.push(100 * (a.wallMs - b.wallMs) / a.wallMs)
    }
    const n = deltas.length
    if (!n) return result
    const deltaMs = median(deltas)
    const improvementPct = median(improvements)
    if (n >= 10 && n === source.rounds && rows.length === 2*n && source.complete &&
        drive && rows[0].disk?.disk && sample && cache && typeof verify === 'boolean' &&
        (workload === 'mixed' ? source.inputType === 'directory'
          : ['bulk','tiny'].includes(workload) && source.inputType === 'file')) {
      const pass = workload === 'mixed' ? improvementPct >= 20 : deltaMs <= 5
      result.status = pass ? 'PASS' : 'REGRESSION'
    }
    return { ...result, pairs: n, nativeMs: median(native), siblingMs: median(sibling),
      winPct: 100 * deltas.filter(v => v < 0).length / n, deltaMs, improvementPct,
      p95DeltaMs: n >= 20 ? deltas.toSorted((a,b) => a-b)[Math.ceil(.95*n)-1] : null }
  })
}

export function markdown(groups) {
  const fields = ['file','workload','drive','verify','pairs','nativeMs','siblingMs',
    'deltaMs','improvementPct','winPct','p95DeltaMs','status','correctness']
  const format = v => typeof v === 'number' && !Number.isInteger(v)
    ? v.toFixed(2) : String(v ?? '-').replaceAll('|','&#124;')
  return [fields.join(' | '), fields.map(() => '---').join(' | '),
    ...groups.map(g => fields.map(k => format(g[k])).join(' | ')), ''].join('\n')
}
