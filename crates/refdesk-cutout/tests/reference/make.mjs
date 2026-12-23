// Makes the reference pictures of the tests from the web version of Refdesk:
//   node tests/reference/make.mjs <web-app folder>
// Needs node 22 and ffmpeg. The network runs in the ONNX Runtime the web version ships, and the edge and plain colour
// code is its own `cutout.js`. There is no canvas here, so pictures are scaled by the triangle filter below, which is
// what the Rust code does; a browser's own scaling gives slightly different numbers.
import { readFileSync, writeFileSync } from 'node:fs'; import { execFileSync } from 'node:child_process'; import { createRequire } from 'node:module'; import { fileURLToPath, pathToFileURL } from 'node:url'; import { dirname, join, resolve } from 'node:path'; import { deflateSync, crc32 } from 'node:zlib';

const web = resolve(process.argv[2] || '.'), vendor = join(web, 'web/vendor/cutout/'), fixtures = join(dirname(fileURLToPath(import.meta.url)), '../fixtures'), require = createRequire(import.meta.url);
globalThis.RD = {}; require(join(web, 'web/js/cutout.js')); const { refine, plainColor, plainMask } = globalThis.RD.CUTOUT;
const ort = new Function('require', '__dirname', '__filename', readFileSync(vendor + 'ort.js', 'utf8') + ';return ort;')(require, vendor, vendor + 'ort.js');

function png(file, w, h, data, channels) {
  const chunk = (name, body) => { const b = Buffer.concat([Buffer.from(name), body]), out = Buffer.alloc(b.length + 8); out.writeUInt32BE(body.length, 0); b.copy(out, 4); out.writeUInt32BE(crc32(b), b.length + 4); return out; };
  const head = Buffer.alloc(13); head.writeUInt32BE(w, 0); head.writeUInt32BE(h, 4); head[8] = 8; head[9] = channels === 4 ? 6 : 0;
  const rows = []; for (let y = 0; y < h; y++) rows.push(Buffer.from([0]), Buffer.from(data.subarray(y * w * channels, (y + 1) * w * channels)));
  writeFileSync(join(fixtures, file), Buffer.concat([Buffer.from('\x89PNG\r\n\x1a\n', 'latin1'), chunk('IHDR', head), chunk('IDAT', deflateSync(Buffer.concat(rows), { level: 9 })), chunk('IEND', Buffer.alloc(0))]));
}
function resize(src, W, H, w, h) {
  const taps = (n, m) => Array.from({ length: m }, (_, i) => { const s = n / m, sup = Math.max(1, s), c = (i + .5) * s - .5, t = []; let sum = 0; for (let j = Math.max(0, Math.ceil(c - sup)); j <= Math.min(n - 1, Math.floor(c + sup)); j++) { const k = Math.max(0, 1 - Math.abs(j - c) / sup); t.push([j, k]); sum += k; } return t.map(([j, k]) => [j, k / sum]); });
  const X = taps(W, w), Y = taps(H, h), out = new Uint8ClampedArray(w * h * 4);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) { let r = 0, g = 0, b = 0, a = 0; for (const [j, q] of Y[y]) for (const [i, p] of X[x]) { const n = (j * W + i) * 4, k = p * q * src[n + 3] / 255; r += src[n] * k; g += src[n + 1] * k; b += src[n + 2] * k; a += k; } const n = (y * w + x) * 4; if (a > 0) out.set([r / a, g / a, b / a, a * 255], n); }
  return out;
}
/** What `cut` in cutout.js does after the alpha is known. */
function finish(d, alpha, w, h) {
  let l = w, r = -1, u = h, b = -1; for (let y = 0, n = 0; y < h; y++) for (let x = 0; x < w; x++, n++) { const a = alpha[n] * d[n * 4 + 3] / 255; d[n * 4 + 3] = a; if (!d[n * 4 + 3]) d.fill(0, n * 4, n * 4 + 4); if (a > 24) { l = Math.min(l, x); r = Math.max(r, x); u = Math.min(u, y); b = Math.max(b, y); } }
  const pad = Math.round(Math.max(w, h) * .012); l = Math.max(0, l - pad); u = Math.max(0, u - pad); r = Math.min(w, r + 1 + pad); b = Math.min(h, b + 1 + pad); return [l, u, r - l, b - u];
}

async function astronaut() {
  const W = 512, H = 512, d = new Uint8ClampedArray(execFileSync('ffmpeg', ['-v', 'error', '-i', join(fixtures, 'astronaut.jpg'), '-f', 'rawvideo', '-pix_fmt', 'rgba', '-'], { maxBuffer: 1 << 26 }));
  if (plainColor(d, W, H)) throw new Error('the astronaut should not look plain');
  const e = resize(d, W, H, 320, 320), M = 320 * 320, input = new Float32Array(3 * M), MEAN = [.485, .456, .406], DEV = [.229, .224, .225]; let top = 1; for (let n = 0; n < e.length; n += 4) top = Math.max(top, e[n], e[n + 1], e[n + 2]); for (let n = 0; n < M; n++) for (let k = 0; k < 3; k++) input[k * M + n] = (e[n * 4 + k] / top - MEAN[k]) / DEV[k];
  ort.env.wasm.numThreads = 1; ort.env.wasm.wasmPaths = { mjs: pathToFileURL(vendor + 'ort-wasm.js').href }; ort.env.wasm.wasmBinary = readFileSync(vendor + 'ort.wasm');
  const s = await ort.InferenceSession.create(new Uint8Array(readFileSync(vendor + 'subject.onnx')), { executionProviders: ['wasm'] }), raw = (await s.run({ [s.inputNames[0]]: new ort.Tensor('float32', input, [1, 3, 320, 320]) }, [s.outputNames[0]]))[s.outputNames[0]].data;
  let lo = Infinity, hi = -Infinity; for (const v of raw) { lo = Math.min(lo, v); hi = Math.max(hi, v); } const rough = Float32Array.from(raw, v => (v - lo) / (hi - lo));
  const alpha = refine(rough, 320, 320, resize(d, W, H, W, H), W, H, d, W, H), rect = finish(d, alpha, W, H);
  const small = new Uint8Array(128 * 128); for (let y = 0; y < 128; y++) for (let x = 0; x < 128; x++) { let sum = 0; for (let j = 0; j < 4; j++) for (let i = 0; i < 4; i++) sum += d[((y * 4 + j) * W + x * 4 + i) * 4 + 3]; small[y * 128 + x] = Math.round(sum / 16); }
  png('astronaut-mask.png', 128, 128, small, 1); console.log('astronaut rect', rect);
}

/** The case of the test in src/plain.rs. */
function plain() {
  const w = 97, h = 83, d = new Uint8ClampedArray(w * h * 4), int = Math.trunc, clamp = (v, a, b) => Math.min(b, Math.max(a, v));
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    const ground = [240 - (x * 7 + y * 13) % 5, 238, 235 - x % 3], square = (x - 48) ** 2 + (y - 41) ** 2;
    let cover = Math.min(clamp((625 - square) * 4 + 128, 0, 256), clamp((square - 64) * 12 + 128, 0, 256)); if (y > 6 && y < 41 && (x + int(y / 3)) % 9 === 0 && x > 30 && x < 66) cover = Math.max(cover, 150);
    const ink = [190, 50 + y, 30]; d.set([...ink.map((c, n) => int((c * cover + ground[n] * (256 - cover)) / 256)), 255], (y * w + x) * 4);
  }
  const bg = plainColor(d, w, h); if (!bg) throw new Error('the case should look plain'); const rect = finish(d, plainMask(d, w, h, bg), w, h); png('plain-js.png', w, h, d, 4); console.log('plain', bg, rect);
}

/** The case of the test in src/refine.rs. */
function edge() {
  const W = 120, H = 80, gw = 60, gh = 40, d = new Uint8ClampedArray(W * H * 4), guide = new Uint8ClampedArray(gw * gh * 4), rough = new Float32Array(32 * 32);
  for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) { const noise = (x * 7 + y * 13) % 11; d.set((x - 60) ** 2 + (y - 40) ** 2 < 900 ? [180 + noise, 90, 40, 255] : [30, 60 + noise, 110, 255], (y * W + x) * 4); }
  for (let y = 0; y < gh; y++) for (let x = 0; x < gw; x++) guide.set(d.subarray((y * 2 * W + x * 2) * 4, (y * 2 * W + x * 2) * 4 + 4), (y * gw + x) * 4);
  for (let y = 0; y < 32; y++) for (let x = 0; x < 32; x++) { const q = Math.trunc((x * 4 - 64) ** 2 * 10 / 16) + Math.trunc((y * 4 - 64) ** 2 * 10 / 25); rough[y * 32 + x] = Math.min(1, Math.max(0, (1000 - q) / 500)); }
  finish(d, refine(rough, 32, 32, guide, gw, gh, d, W, H), W, H); png('refine-js.png', W, H, d, 4);
}

plain(); edge(); await astronaut();
