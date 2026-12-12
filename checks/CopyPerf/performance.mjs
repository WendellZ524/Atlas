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
  return normalize(JSON.parse(readFileSync(file, 'utf8').replace(/^\uFEFF/, '')))
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [, , command, output, ...files] = process.argv
  if (command === 'normalize' && files.length === 1) {
    writeFileSync(output, JSON.stringify(read(files[0]), null, 2), { flag: 'wx' })
  } else throw Error('Usage: node performance.mjs normalize output.json input.json')
}
