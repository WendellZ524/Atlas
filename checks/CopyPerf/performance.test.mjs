import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import * as perf from './performance.mjs'

const load = name => JSON.parse(readFileSync(new URL('../../docs/' + name + '.json', import.meta.url)))
test('legacy reports preserve raw observations and separate cache states', () => {
  const raw = load('directory-scan-1.3.1')
  const { records, source } = perf.normalize(raw)
  assert.deepEqual(source, raw)
  assert.equal(records.length, 24)
  assert.equal(records[0].machine, null)
  assert.deepEqual(records.slice(0,2).map(r => r.cache), ['cold','rescan'])
  const copy = perf.normalize(load('copy-desktop-bulk')).records
  assert.equal(copy.length, 80)
  assert.equal(copy[0].pair, copy[1].pair)
  assert.equal(copy[1].position, 2)
  assert.equal(copy[0].verify, false)
})

const reports = () => ['tiny','bulk','mixed'].map(w => perf.normalize(load('copy-desktop-' + w)))
test('desktop acceptance reproduces 240 timed samples and separate metadata verdict', () => {
  const results = reports().flatMap(perf.compare)
  assert.equal(results.length, 12)
  assert.ok(results.every(g => g.pairs === 10 && g.p95DeltaMs === null))
  assert.equal(results.filter(g => g.status === 'PASS').length, 10)
  assert.deepEqual(results.filter(g => g.status === 'REGRESSION')
    .map(g => [g.workload,g.drive,g.verify,g.deltaMs.toFixed(2)]),
    [['bulk','Q',false,'18.02'],['bulk','D',false,'16.06']])
  assert.equal(results.at(-1).correctness, 'FAIL')
})

test('mismatches or partial runs cannot pass and 20 pairs report nearest-rank P95', () => {
  const run = reports()[0]
  run.records[0].machine = 'another'
  assert.equal(perf.compare(run).filter(g => g.status === 'INCONCLUSIVE').length, 2)
  const full = reports()[0]
  full.source.rounds = 20
  full.records.push(...full.records.map(r => ({ ...r, round: r.round + 10, pair: r.pair + '-repeat' })))
  assert.ok(perf.compare(full).every(g => Number.isFinite(g.p95DeltaMs)))
  full.source.complete = false
  assert.ok(perf.compare(full).every(g => g.status === 'INCONCLUSIVE'))
})

test('markdown identifies the report and displays verdicts', () => {
  const md = perf.markdown([{file:'bulk.json', ...perf.compare(reports()[1])[0]}])
  assert.match(md, /bulk.json.*18.02.*REGRESSION.*PASS/)
})

test('a missing round replaced by an out-of-range pair cannot pass', () => {
  const raw = load('copy-desktop-tiny')
  for (const r of raw.observations) if (r.round === 1) r.round = 11
  assert.ok(perf.compare(perf.normalize(raw)).every(g => g.status === 'INCONCLUSIVE'))
})

test('a drive letter alone cannot establish disk identity', () => {
  const raw = load('copy-desktop-tiny')
  delete raw.volumes
  assert.ok(perf.compare(perf.normalize(raw)).every(g => g.status === 'INCONCLUSIVE'))
})
