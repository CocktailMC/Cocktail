// With a local signed stage, exercise only the launch gate on a disposable copy.
// With no arguments, build and sign an isolated fixture and run the Rust suite.
import { generateKeyPairSync } from 'node:crypto'
import { spawnSync } from 'node:child_process'
import { appendFileSync, copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { strict as assert } from 'node:assert'

const [source, installer] = process.argv.slice(2)
const env = { ...process.env }
for (const name of Object.keys(env)) {
  if (/^COCKTAIL_(SIGNING_|WEB_ROOT|PLUGIN_DIR|INIT_PATH|RUNTIME_PATH|DATA_DIR)/i.test(name)) delete env[name]
}
const suffix = process.platform === 'win32' ? '.exe' : ''
const roles = ['control','init','runtime','agent'].map(role => 'cocktail-' + role + suffix)
const packages = ['-p','cocktail-control','-p','cocktail-init']
const tmp = mkdtempSync(join(tmpdir(), 'cocktail-sign-test-'))
const stage = join(tmp,'app')
const data = join(tmp,'data')
const app = name => join(stage,name)
const run = (file,args,vars=env) => {
  const r = spawnSync(file,args,{env:vars,stdio:'inherit',windowsHide:true})
  if (r.error) throw r.error
  assert.equal(r.status,0,file + ' failed')
}

function prepare() {
  const {privateKey,publicKey} = generateKeyPairSync('ed25519')
  env.COCKTAIL_SIGNING_PUBLIC_KEY = Buffer.from(publicKey.export({format:'jwk'}).x,'base64url').toString('hex')
  run('cargo',['build','--locked','--bins',...packages])
  const target = resolve(env.CARGO_TARGET_DIR || 'target','debug')
  mkdirSync(app('web'),{recursive:true})
  writeFileSync(app('web/index.html'),'Test UI')
  for (const role of roles) copyFileSync(join(target,role),app(role))
  run(process.execPath,['scripts/sign-components.mjs','bundle',stage],{
    ...env, COCKTAIL_SIGNING_KEY_PEM:privateKey.export({type:'pkcs8',format:'pem'})
  })
}

function probe(role, expected, extra={}) {
  const result = spawnSync(app(role),['--verify-components'],{
    cwd:tmp, windowsHide:true, timeout:60000, encoding:'utf8',
    env:{...env,COCKTAIL_DATA_DIR:data,...extra}
  })
  if (result.error) throw result.error
  assert.equal(result.status,expected,role + ' ' + result.stderr)
  if (!expected) assert.match(result.stdout,/verified \d+ signed files/)
}

function exercise() {
  const control = roles[0]
  const host = app('cocktail-host' + suffix)
  if (installer) copyFileSync(installer,host)
  for (const role of roles) probe(role,0)
  assert.equal(existsSync(data),false)
  console.log('All four entry points accepted the signed set without creating data')
  for (const name of roles) {
    const other = name === control ? roles[1] : control
    renameSync(app(name),app(name+'.missing'))
    probe(other,78)
    renameSync(app(name+'.missing'),app(name))
    const bytes = readFileSync(app(name))
    appendFileSync(app(name),'modified')
    probe(other,78)
    writeFileSync(app(name),bytes)
  }
  for (const name of ['cocktail.manifest.json','cocktail.manifest.sig','web/index.html']) {
    const bytes = readFileSync(app(name))
    bytes[0] ^= 1
    writeFileSync(app(name),bytes)
    for (const role of roles) probe(role,78)
    bytes[0] ^= 1
    writeFileSync(app(name),bytes)
  }
  probe(control,78,{COCKTAIL_WEB_ROOT:tmp})
  probe(control,78,{COCKTAIL_RUNTIME_PATH:app(roles[1])})
  const plugin = app('plugins/test-unsigned-component')
  mkdirSync(plugin,{recursive:true})
  writeFileSync(join(plugin,'plugin.json'),'{}')
  writeFileSync(join(plugin,'plugin.wasm'),'invalid')
  probe(control,78)
  rmSync(plugin,{recursive:true})
  probe(control,0)
  if (installer) {
    appendFileSync(host,'modified')
    probe(control,78)
    const r = spawnSync(host,['--help'],{env,cwd:tmp,windowsHide:true,timeout:30000})
    assert.equal(r.status,78)
    rmSync(host)
  }
  assert.equal(existsSync(data),false)
  if (suffix || (process.platform === 'linux' && ['x64', 'arm64'].includes(process.arch))) {
    mkdirSync(join(data,'runtime/7z'),{recursive:true})
    writeFileSync(join(data,'runtime/7z',suffix ? '7za.exe' : '7zzs'),'modified')
    probe(control,78)
  }
  console.log('Missing, modified, unsigned and redirected components rejected')
}

try {
  if (source) cpSync(source,stage,{recursive:true})
  else prepare()
  exercise()
  if (!source) run('cargo',['test','--locked',...packages,'-p','cocktail-shared','-p','cocktail-unit'],{
    ...env, COCKTAIL_TEST_BUNDLE:stage
  })
} finally {
  rmSync(tmp,{recursive:true,force:true,maxRetries:5})
}
