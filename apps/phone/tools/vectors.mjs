// Общие примеры для проверки: их считает Node, а сверяют Windows (wire.rs) и приложение (WireTest.kt).
// node tools/vectors.mjs > vectors.txt
import { createHash, createHmac, createECDH, createCipheriv, createPrivateKey, sign, verify, createPublicKey } from 'node:crypto'

const rep = (b, n) => Buffer.from(Array.from({ length: n }, (_, i) => (b + i * 7) & 255))
const sha = (...p) => createHash('sha256').update(Buffer.concat(p.map(x => Buffer.from(x)))).digest()
const mac = (k, ...p) => createHmac('sha256', k).update(Buffer.concat(p.map(x => Buffer.from(x)))).digest()
const out = (k, v) => console.log(`${k}=${Buffer.from(v).toString('hex')}`)

const key = rep(3, 32), secret = rep(9, 16)
out('key', key); out('secret', secret); out('pair_key', sha('mimi pair 1', secret))
const side = s => { const e = createECDH('prime256v1'); e.setPrivateKey(s); return e }
const cs = rep(17, 32), ss = rep(91, 32), c = side(cs), s = side(ss)
out('client_secret', cs); out('client_open', c.getPublicKey()); out('server_secret', ss); out('server_open', s.getPublicKey())
const x = c.computeSecret(s.getPublicKey())
out('shared', x)
const head = Buffer.concat([Buffer.from('MIMI'), Buffer.from([1, 0]), rep(200, 16), rep(40, 32), c.getPublicKey()])
const hello = Buffer.concat([head, mac(key, 'mimi hello 1', head)])
out('id', rep(200, 16)); out('client_nonce', rep(40, 32)); out('hello', hello)
const ns = rep(77, 32)
out('server_nonce', ns)
const th = sha('mimi th 1', hello, ns, s.getPublicKey()), prk = mac(key, 'mimi prk 1', x, th)
const f = l => mac(prk, l, th)
for (const [n, l] of [['c2s', 'c2s'], ['s2c', 's2c'], ['fin_s', 'fin s'], ['fin_c', 'fin c']]) out(n, f(l))
const n = String(f('code').readUInt32BE(0) % 1000000).padStart(6, '0')
out('code', `${n.slice(0, 3)} ${n.slice(3)}`)
const text = Buffer.from('{"op":"ping","n":1}')
out('text', text)
for (const i of [0, 1]) {
  const len = Buffer.alloc(4); len.writeUInt32BE(text.length + 17)
  const iv = Buffer.alloc(12); iv.writeBigUInt64BE(BigInt(i), 4)
  const g = createCipheriv('aes-256-gcm', f('c2s'), iv); g.setAAD(len)
  out(`frame${i}`, Buffer.concat([len, g.update(Buffer.concat([Buffer.from([1]), text])), g.final(), g.getAuthTag()]))
}
const an = rep(120, 32), port = Buffer.from([47115 >> 8, 47115 & 255])
out('ask', Buffer.concat([Buffer.from('MIM?'), an, mac(key, 'mimi find 1', an)]))
out('here', Buffer.concat([Buffer.from('MIM!'), port, mac(key, 'mimi here 1', an, port)]))
out('room', mac(key, 'mimi relay 1'))
// подпись «Разрешить»: у ECDSA она каждый раз новая, поэтому сверяется проверкой, а не побайтно
const sg = side(rep(55, 32)), pub = sg.getPublicKey()
const b = v => Buffer.from(v).toString('base64url')
const jwk = { kty: 'EC', crv: 'P-256', x: b(pub.subarray(1, 33)), y: b(pub.subarray(33)), d: b(rep(55, 32)) }
const face = 'setup_free.exe\nПробовала прочитать пароли браузера.\nC:\\Downloads\\setup_free.exe'
out('allow_ask', rep(5, 32)); out('allow_face', face)
const data = Buffer.concat([Buffer.from('mimi allow 1'), rep(5, 32), sha('allow\n', face)])
const pk = createPrivateKey({ key: jwk, format: 'jwk' })
const sig = sign('sha256', data, { key: pk, dsaEncoding: 'ieee-p1363' }), der = sign('sha256', data, pk)
if (!verify('sha256', data, { key: createPublicKey(pk), dsaEncoding: 'ieee-p1363' }, sig)) throw new Error('подпись')
// команда с телефона: тем же ключом, но другими словами в начале
const cmd = 'ipconfig /all & echo Привет', cd = Buffer.concat([Buffer.from('mimi cmd 1'), rep(5, 32), sha(cmd)])
out('cmd_text', cmd); out('cmd_data', cd); out('cmd_sign', sign('sha256', cd, { key: pk, dsaEncoding: 'ieee-p1363' }))
out('sign_open', pub); out('sign_data', data); out('sign', sig); out('sign_der', der)
