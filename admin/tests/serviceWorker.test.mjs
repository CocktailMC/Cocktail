import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { runInNewContext } from 'node:vm'

const source = readFileSync(new URL('../public/sw.js', import.meta.url), 'utf8')
const origin = 'https://example.invalid'

function worker(caches, fetch) {
  const listeners = {}
  const self = {
    location: { origin },
    clients: { claim() {} },
    addEventListener: (name, fn) => { listeners[name] = fn },
  }
  runInNewContext(source, { self, caches, fetch, URL, Response })
  return listeners
}

test('activation only removes previous Cocktail caches', async () => {
  const deleted = []
  const sw = worker({
    keys: async () => ['cocktail-v1', 'cocktail-v2', 'other-app', 'cocktail-exports'],
    delete: async key => { deleted.push(key) },
  })
  let done
  sw.activate({ waitUntil: promise => { done = promise } })
  await done
  assert.deepEqual(deleted, ['cocktail-v1'])
})

test('offline navigation uses the latest successful shell and API requests bypass cache', async () => {
  const cache = new Map()
  let offline = false
  const sw = worker({
    open: async () => ({ put: (key, value) => cache.set(key, value) }),
    match: (key, opts) => {
      assert.equal(opts.cacheName, 'cocktail-v2')
      return Promise.resolve(cache.get(key))
    },
  }, async () => {
    if (offline) throw new Error('offline')
    return new Response('updated shell')
  })
  const request = path => {
    let result
    sw.fetch({
      request: { url: origin + path, method: 'GET', mode: 'navigate' },
      respondWith: promise => { result = promise },
    })
    return result
  }
  assert.equal(await (await request('/')).text(), 'updated shell')
  offline = true
  assert.equal(await (await request('/')).text(), 'updated shell')
  assert.equal(request('/api/v1/instances'), undefined)
})
