// Offline release tooling. Never run this from a service or at app startup.
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify } from 'node:crypto'
import { closeSync, lstatSync, openSync, readFileSync, readSync, readdirSync, writeFileSync, appendFileSync, realpathSync } from 'node:fs'
import { join, resolve, dirname, relative, isAbsolute } from 'node:path'
import { fileURLToPath } from 'node:url'
import { isDeepStrictEqual } from 'node:util'

function check(ok, msg) {
  if (!ok) throw new Error(msg)
}

function publicHex(key) {
  const pub = createPublicKey(key)
  check(pub.asymmetricKeyType === 'ed25519', 'Expected Ed25519 signing key')
  return Buffer.from(pub.export({ format: 'jwk' }).x, 'base64url').toString('hex')
}

function regular(path) {
  const stat = lstatSync(path)
  check(stat.isFile() && stat.size > 0 && !stat.isSymbolicLink(), 'Expected regular non-empty file: ' + path)
}

function digest(path) {
  const hash = createHash('sha256')
  const block = Buffer.allocUnsafe(128 * 1024)
  const fd = openSync(path, 'r')
  try {
    for (;;) {
      const n = readSync(fd, block, 0, block.length, null)
      if (!n) return hash.digest('hex')
      hash.update(block.subarray(0, n))
    }
  } finally { closeSync(fd) }
}

function inventory(root, share) {
  const files = Object.create(null)
  let remaining = 512 * 1024 * 1024
  const suffix = readdirSync(root).includes('cocktail-control.exe') ? '.exe' : ''
  for (const role of ['control', 'agent', 'init', 'runtime']) {
    const name = 'cocktail-' + role + suffix
    regular(join(root, name))
    files[name] = digest(join(root, name))
  }
  function walk(path, prefix) {
    check(prefix.split('/').length <= 48 && Buffer.byteLength(prefix) < 1024, 'Directory too deep')
    const stat = lstatSync(path)
    check(stat.isDirectory() && !stat.isSymbolicLink(), 'Invalid component directory: ' + path)
    for (const name of readdirSync(path).sort()) {
      check(!/[\\:\x00-\x1f]/.test(name), 'Invalid component name')
      const full = join(path, name)
      const key = prefix + '/' + name
      const meta = lstatSync(full)
      check(!meta.isSymbolicLink(), 'Linked component: ' + key)
      if (meta.isDirectory()) walk(full, key)
      else {
        check(meta.isFile(), 'Special file: ' + key)
        remaining -= meta.size
        check(remaining >= 0, 'Assets exceed the startup limit')
        files[key] = digest(full)
      }
    }
  }
  walk(join(share, 'web'), 'web')
  regular(join(share, 'web/index.html'))
  if (readdirSync(root).includes('plugins')) {
    const plugins = join(root, 'plugins')
    walk(plugins, 'plugins')
    const ids = new Set()
    for (const dir of readdirSync(plugins)) {
      const path = join(plugins, dir)
      regular(join(path, 'plugin.json'))
      regular(join(path, 'plugin.wasm'))
      const {id} = JSON.parse(readFileSync(join(path, 'plugin.json'), 'utf8'))
      check(typeof id === 'string' && /^[a-zA-Z0-9_-][a-zA-Z0-9_.-]*$/.test(id) && !ids.has(id.toLowerCase()), 'Invalid or duplicate plugin ID')
      ids.add(id.toLowerCase())
    }
  }
  return {format: 'cocktail-bundle-v1', files: {...files}}
}

function main() {
  const [cmd, target, sharePath] = process.argv.slice(2)
  const file = process.env.COCKTAIL_SIGNING_KEY_FILE
  if (cmd === 'verify') {
    const hex = process.env.COCKTAIL_SIGNING_PUBLIC_KEY
    check(/^[0-9a-f]{64}$/.test(hex), 'Provide a trusted release public key')
    const pub = createPublicKey({format:'jwk',key:{
      kty:'OKP', crv:'Ed25519', x:Buffer.from(hex,'hex').toString('base64url')
    }})
    const root = resolve(target)
    const read = (name,limit) => {
      const path = join(root,name)
      regular(path)
      check(lstatSync(path).size <= limit, 'Oversized ' + name)
      return readFileSync(path)
    }
    const raw = read('cocktail.manifest.json',4*1024*1024)
    check(verify(null,raw,pub,read('cocktail.manifest.sig',64)), 'Invalid release signature')
    check(isDeepStrictEqual(JSON.parse(raw),inventory(root,resolve(sharePath || target))), 'Component inventory mismatch')
    console.log('Verified Cocktail bundle: ' + root)
    return
  }
  if (cmd === 'keygen') {
    check(target, 'keygen requires a NEW private key file outside the workspace')
    const rel = relative(resolve(dirname(fileURLToPath(import.meta.url)), '..'), realpathSync(dirname(target)))
    check(isAbsolute(rel) || rel === '..' || rel.startsWith('../') || rel.startsWith('..\\'), 'Store private keys outside the repository')
    const {privateKey} = generateKeyPairSync('ed25519')
    writeFileSync(target, privateKey.export({format:'pem',type:'pkcs8'}), {flag:'wx', mode:0o600})
    console.log(publicHex(privateKey))
    return
  }
  const key = createPrivateKey(file ? readFileSync(file) : (process.env.COCKTAIL_SIGNING_KEY_PEM || ''))
  const pub = publicHex(key)
  if (cmd === 'public') { console.log(pub); return }
  check(process.env.COCKTAIL_SIGNING_PUBLIC_KEY === pub, 'Signing key does not match build public key')
  if (cmd === 'installer') {
    regular(target)
    const bytes = readFileSync(target)
    const payload = Buffer.from('cocktail-installer-v1:' + createHash('sha256').update(bytes).digest('hex'))
    appendFileSync(target, sign(null, payload, key))
    return
  }
  check(cmd === 'bundle' && target, 'Use keygen <file>, public, installer <file> or bundle <bin-dir> [share-dir]')
  const root = resolve(target)
  const manifest = Buffer.from(JSON.stringify(inventory(root, resolve(sharePath || target))) + '\n')
  check(manifest.length <= 4 * 1024 * 1024, 'Manifest too large')
  const sig = sign(null, manifest, key)
  check(verify(null, manifest, createPublicKey(key), sig), 'Invalid signature')
  for (const [name, bytes] of [['cocktail.manifest.json',manifest],['cocktail.manifest.sig',sig]]) {
    writeFileSync(join(root, name), bytes, {flag:'wx'})
  }
  console.log('Signed Cocktail bundle: ' + root)
}

try { main() } catch (err) {
  console.error('Signing failed: ' + err.message)
  process.exitCode = 1
}
