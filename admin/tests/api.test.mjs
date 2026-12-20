import { test } from 'node:test'
import assert from 'node:assert/strict'
import { api, clearSession, eventsWsUrl, getPermissions, hasSession, logsWsUrl, setSession, setUnauthorizedHandler } from '../src/api.ts'

const storage = new Map()
Object.defineProperty(globalThis, 'localStorage', {
  configurable: true,
  value: {
    getItem: key => storage.get(key) ?? null,
    setItem: (key, value) => storage.set(key, value),
    removeItem: key => storage.delete(key),
  },
})
globalThis.document = { cookie: '' }

test('an old 401 cannot invalidate the next login, a current 401 still signs out', async t => {
  let expired = 0
  setUnauthorizedHandler(() => expired++)
  t.after(() => setUnauthorizedHandler(null))
  let respond
  t.mock.method(globalThis, 'fetch', () => new Promise(resolve => { respond = resolve }))
  const reject = () => respond(Response.json({ error: 'expired' }, { status: 401 }))
  setSession({ token: 'first', permissions: ['settings'] })
  const old = api.listInstances()
  setSession({ token: 'next', permissions: ['view'] })
  reject()
  await assert.rejects(old, /expired/)
  assert.equal(expired, 0)
  assert.equal(hasSession(), true)
  assert.deepEqual(getPermissions(), ['view'])
  const current = api.listInstances()
  reject()
  await assert.rejects(current, /expired/)
  assert.equal(expired, 1)
  assert.equal(hasSession(), false)
  assert.deepEqual(getPermissions(), [])
})

test('logout reports a failed revocation and allows a retry', async t => {
  t.after(clearSession)
  setSession({ token: 'current', csrf_token: 'csrf', permissions: ['view'] })
  let attempts = 0
  t.mock.method(globalThis, 'fetch', async (path, init) => {
    assert.equal(path, '/api/v1/auth/logout')
    assert.equal(init.method, 'POST')
    assert.equal(init.headers['X-Cocktail-CSRF'], 'csrf')
    assert.equal(init.headers.Authorization, undefined)
    if (++attempts === 1) return Response.json({ error: 'unavailable' }, { status: 503 })
    return new Response(null, { status: 204 })
  })
  await assert.rejects(api.logout(), /unavailable/)
  assert.equal(hasSession(), true)
  await api.logout()
  assert.equal(attempts, 2)
})

test('browser download and socket URLs never carry the login token', t => {
  t.after(clearSession)
  globalThis.location = { protocol: 'https:', host: 'localhost:11011' }
  t.after(() => { delete globalThis.location })
  setSession({ token: 'private-session', csrf_token: 'csrf', permissions: ['view'] })
  assert.equal(api.downloadUrl('a', 'a & b'), '/api/v1/instances/a/files/download?path=a%20%26%20b')
  assert.equal(api.worldDownloadUrl('a', 'my world'), '/api/v1/instances/a/worlds/my%20world/download')
  assert.equal(eventsWsUrl(), 'wss://localhost:11011/api/v1/events/ws')
  assert.equal(logsWsUrl('a'), 'wss://localhost:11011/api/v1/instances/a/logs/ws')
  assert.equal([...storage.values()].includes('private-session'), false)
})

test('archive import encodes the same argv as instance creation', async t => {
  const args = ['-jar', 'server & tools.jar', '']
  t.mock.method(globalThis, 'fetch', async url => {
    const params = new URL(url, 'http://localhost').searchParams
    assert.deepEqual(JSON.parse(params.get('args_json')), args)
    return Response.json({})
  })
  await api.importArchive('test', new File([], 'server.zip'), { command: 'java', args })
})

test('reset confirms the exact world name independently of URL encoding', async t => {
  t.mock.method(globalThis, 'fetch', async (path, init) => {
    assert.equal(path, '/api/v1/instances/a/worlds/my%20world/reset')
    assert.deepEqual(JSON.parse(init.body), { confirm: 'my world' })
    return new Response(null, { status: 204 })
  })
  await api.resetWorld('a', 'my world')
})
