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
