import { test } from 'node:test'
import assert from 'node:assert/strict'
import { formatArgs, parseArgs } from '../src/startupArgs.ts'

test('saving a launch configuration preserves argument boundaries', () => {
  const args = ['-jar', 'my server.jar', '', 'one "two"', "O'Brien", 'D:\\Game Server\\', 'a\tb', '\\\\host\\share']
  assert.deepEqual(parseArgs(formatArgs(args)), args)
  assert.deepEqual(parseArgs(''), [])
})

test('quoted portions may occur inside an option and paths keep their backslashes', () => {
  assert.deepEqual(parseArgs('  -Ddir="D:\\My Server"  -jar D:\\mc\\main.jar  "" '),
    ['-Ddir=D:\\My Server', '-jar', 'D:\\mc\\main.jar', ''])
  assert.throws(() => parseArgs('-jar "server.jar'), /双引号/)
})
