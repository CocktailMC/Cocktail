import assert from 'node:assert/strict'
import test from 'node:test'
import { active, problem, mergeTasks, includeRunning, states } from '../src/taskModel.ts'

const key = 'ui-' + 'a'.repeat(32)
const request = { key, targets: ['a'], title: '手动备份', started: 100, state: 'running' }
const job = {
  id: 'abc', unit: 'service:a', action: 'backup', state: 'running',
  idempotency_key: 'backup:service:a:2:client:' + key, created_at: new Date(101).toISOString(),
}

test('a server Job replaces only its own submission and keeps the expanded row key', () => {
  const [row, ...rest] = mergeTasks([request], [{ ...job, state: 'failed', error: 'no space' }])
  assert.equal(rest.length, 0)
  assert.equal(row.key, key)
  assert.equal(row.title, request.title)
  assert.equal(row.note, 'no space')
  assert.equal(row.state, 'failed')
  assert.equal(row.job.id, job.id)
})

test('another instance, another user or an untracked request stays independent', () => {
  for (const other of [{ ...job, unit: 'service:b' }, { ...job, idempotency_key: 'api#other' }]) {
    assert.equal(mergeTasks([request], [other]).length, 2)
  }
  assert.equal(mergeTasks([request], [])[0].job, undefined)
  assert.equal(mergeTasks([], [job])[0].title, '创建备份')
})

test('active work stays above recent failures and survives the recent page cutoff', () => {
  const done = { ...job, id: 'other', state: 'timed_out', created_at: new Date(200).toISOString() }
  const page = includeRunning([done], [job, { ...done, state: 'running' }])
  const rows = mergeTasks([], page)
  assert.deepEqual(rows.map(t => t.state), ['running', 'timed_out'])
  assert.deepEqual(rows[0].targets, ['a'])
})

test('classify all Job states including pending cancellation and unknown results', () => {
  assert.equal(Object.keys(states).length, 13)
  assert.ok(active('cancelling'))
  assert.ok(!active('cancelled'))
  assert.ok(!active('superseded'))
  assert.ok(problem('unknown'))
  assert.ok(problem('timed_out'))
  assert.ok(!problem('cancelled'))
})
