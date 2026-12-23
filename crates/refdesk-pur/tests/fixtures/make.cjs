// Writes the fixtures the tests compare against:
//   made1.pur, made2.pur  boards covering what v1.pur and v2.pur (copied from the
//                         web version) do not: turns, flips, crops, groups, notes
//   *.json                the board the web version's pur.js and files.js make of each
//
//   node make.cjs /path/to/web-app
//
// Needs node 22 and python3 with html5lib, which stands in for the browser's
// DOMParser. Run it again only when the original changes.
const fs = require('node:fs'), path = require('node:path'), vm = require('node:vm'), zlib = require('node:zlib');
const { execFileSync } = require('node:child_process');

const app = path.resolve(process.argv[2] || '/tmp/rd-web/web-app'), here = __dirname;
globalThis.window = globalThis;
const load = (file, extra = '') => vm.runInThisContext(fs.readFileSync(path.join(app, file), 'utf8') + extra, { filename: file });
load('web/js/core.js');
load('web/js/pur.js');
const sqlJs = { exports: {} };
new Function('module', 'exports', 'require', '__dirname', '__filename', fs.readFileSync(path.join(app, 'web/vendor/sql.js'), 'utf8'))(sqlJs, sqlJs.exports, require, path.join(app, 'web/vendor'), path.join(app, 'web/vendor/sql.js'));
window.initSqlJs = sqlJs.exports;

const PARSE = `
import sys, html5lib
doc = html5lib.parse(sys.stdin.buffer.read().decode(), treebuilder="dom")
def text(n):
    return n.data if n.nodeType == n.TEXT_NODE else "".join(text(c) for c in n.childNodes)
sys.stdout.buffer.write(text(doc.getElementsByTagName("body")[0]).encode())
`;
globalThis.DOMParser = class { parseFromString(s) { return { body: { textContent: execFileSync('python3', ['-c', PARSE], { input: s, encoding: 'utf8' }) } }; } };

/* ---------- writing boards ---------- */
const be = (n, write) => { const b = Buffer.alloc(n); write(b); return b; };
const u8 = v => Buffer.from([v & 255]), u16 = v => be(2, b => b.writeUInt16BE(v)), u32 = v => be(4, b => b.writeUInt32BE(v >>> 0));
const u64 = v => be(8, b => b.writeBigUInt64BE(BigInt(v))), f64 = v => be(8, b => b.writeDoubleBE(v)), zero = n => Buffer.alloc(n);
const wide = s => Buffer.from(s, 'utf16le').swap16(), str = s => Buffer.concat([u32(wide(s).length), wide(s)]);
const cat = (...p) => Buffer.concat(p);

function png(w, h, rgb) {
  const chunk = (type, data) => { const body = cat(Buffer.from(type), data); return cat(u32(data.length), body, u32(zlib.crc32(body))); };
  const row = cat(u8(0), ...Array(w).fill(Buffer.from(rgb)));
  return cat(Buffer.from('89504e470d0a1a0a', 'hex'), chunk('IHDR', cat(u32(w), u32(h), Buffer.from([8, 2, 0, 0, 0]))), chunk('IDAT', zlib.deflateSync(cat(...Array(h).fill(row)))), chunk('IEND', zero(0)));
}

/** Rotate by `deg`, scale, then mirror across the vertical if `flip`: [a, b, c, d]. */
const linear = (deg, sx, sy = sx, flip = false) => { const a = deg * Math.PI / 180, c = Math.cos(a), s = Math.sin(a), f = flip ? -1 : 1; return [c * sx, s * sx, -s * sy * f, c * sy * f]; };
const matrix = ([a, b, c, d]) => cat(f64(a), f64(b), f64(0), f64(c), f64(d), f64(0));
const box = (x, y, w, h) => [[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]];

function version1() {
  const red = png(64, 48, [220, 40, 40]), green = png(33, 21, [30, 200, 60]);
  const header = cat(str('1.10'), zero(224 - 12));
  const starts = {}, blocks = [];
  let at = 224;
  const block = (name, bytes) => { starts[name] = at; blocks.push(bytes); at += bytes.length; };
  block('red', red);
  block('again', u32(1));
  block('green', green);
  block('gone', u32(0xffffffff));
  block('stray', u32(77));

  // Records hold the position where they end, so each is built at a known place.
  const items = [];
  const record = (cls, body) => { const head = wide(cls), end = at + 12 + head.length + body.length; items.push(cat(u64(end), u32(head.length), head, body)); at = end; };
  const image = ({ id, source, name, bare, m, x, y, z, crop = [], kids = 0 }) => record('GraphicsImageItem', cat(
    bare ? u32(0) : zero(0), source === null ? u32(0xffffffff) : str(source), bare ? zero(0) : name === null ? u32(0xffffffff) : str(name),
    zero(8), matrix(m), f64(x), f64(y), zero(8), u32(id), f64(z), matrix([1, 0, 0, 1]), zero(24),
    u32(crop.length), ...crop.map(([px, py]) => cat(u32(1), f64(px), f64(py))), zero(21), u32(kids)));
  const note = ({ text, m = [1, 0, 0, 1], x = 0, y = 0, z = 0, spec = 1, alpha = 0, rgb = [0, 0, 0], kids = 0 }) => record('GraphicsTextItem', cat(
    str(text), matrix(m), f64(x), f64(y), zero(12), f64(z), zero(11), u8(spec), u16(alpha), ...rgb.map(u16), zero(2), u32(kids)));

  image({ id: 1, source: '/a/b/red.png', name: 'C:\\pictures\\red one.png', m: linear(30, 1.5), x: 100, y: -40, z: 2, crop: box(-16, -12, 40, 20), kids: 2 });
  note({ text: 'on the red one', m: linear(15, 2), x: 10, y: 5, z: 2.5, alpha: 0xffff, rgb: [0x1234, 0xabcd, 0xff00], kids: 1 });
  note({ text: 'and on that note', m: linear(0, 0.5), x: 3, y: 4, z: 3.5 });
  note({ text: '   ', z: 9 });
  image({ id: 2, source: 'again.png', bare: true, m: linear(-72, 0.75, 0.75, true), x: -300.5, y: 12.25, z: 1, crop: box(-32, -24, 20, 30) });
  image({ id: 3, source: '/x/green.png', name: null, m: linear(90, 3, 2, true), x: 0, y: 500, z: 3, crop: box(-16.5, -10.5, 33, 21) });
  image({ id: 4, source: '/x/elsewhere.png', name: 'elsewhere', m: linear(0, 1), x: 0, y: 0, z: 4 });
  note({ text: '<!DOCTYPE HTML PUBLIC "-//W3C//DTD HTML 4.0//EN" "http://www.w3.org/TR/REC-html40/strict.dtd">\n<html><head><meta name="qrichtext" content="1" /><style type="text/css">\np, li { white-space: pre-wrap; }\n</style></head><body style=" font-family:\'Sans\';">\n<p style=" margin:0px;">Light from the <b>left</b> &amp; above</p>\n<p style="-qt-paragraph-type:empty;"><br /></p>\n<p>Keep &lt;edges&gt; &quot;soft&quot;</p></body></html>', m: linear(-20, 1), x: -50, y: -60, z: 0, spec: 1, alpha: 0, rgb: [0xffff, 0, 0] });
  note({ text: 'hsv', x: 1, y: 2, z: 2, spec: 2, alpha: 0xffff, rgb: [1, 2, 3] });

  const table = cat(str('/home/someone/board.pur'), ...[['red', 1], ['again', 2], ['green', 3], ['gone', 4]].map(([b, id]) => cat(u32(id), u64(starts[b]), zero(8))));
  return cat(header, ...blocks, ...items, table);
}

/** A Qt value as PureRef stores it: text with one character to a byte. */
const qtText = b => String.fromCharCode(...b);
const qtTransform = (m, x, y) => qtText(cat(u32(80), u8(0), ...[m[0], m[1], 0, m[2], m[3], 0, x, y, 1].map(f64)));
const userType = name => cat(u32(1024), u8(0), u32(name.length + 1), Buffer.from(name + '\0'));
const integer = v => { const limbs = []; for (let n = Math.abs(v); n > 0; n = Math.floor(n / 4294967296)) limbs.push(n % 4294967296); return cat(u32(v < 0 ? -1 : 1), u64(limbs.length), ...limbs.map(u32)); };
const rational = (a, b) => qtText(cat(userType('BigRational'), integer(a), integer(b)));
const path2 = points => qtText(cat(userType('QPainterPath'), u32(points.length), ...points.map(([x, y], n) => cat(u32(n ? 1 : 0), f64(x), f64(y))), zero(8)));

async function version2() {
  const SQL = await window.initSqlJs(), db = new SQL.Database();
  db.run(`CREATE TABLE images (width INTEGER,checksum TEXT,format TEXT,source TEXT,height INTEGER,data BLOB,source_type INTEGER,origin TEXT,id INTEGER PRIMARY KEY);
    CREATE TABLE items_groups (lock_mode INTEGER,background_color TEXT,id INTEGER PRIMARY KEY);
    CREATE TABLE items_drawings (strokes BLOB,id INTEGER PRIMARY KEY);
    CREATE TABLE items_notes (fixed_size TEXT,background_color TEXT,text_color TEXT,style INTEGER,text TEXT,id INTEGER PRIMARY KEY);
    CREATE TABLE items_images (playback_speed REAL,playback_frame INTEGER,playback_state INTEGER,image_bounds BLOB,image_transform BLOB,flags INTEGER,image INTEGER,id INTEGER PRIMARY KEY);
    CREATE TABLE items (comment INTEGER,opacity REAL,z REAL,locked INTEGER,parent INTEGER,sort_order BLOB,transform BLOB,name TEXT,id INTEGER PRIMARY KEY);`);
  const image = (id, source, data) => db.run('INSERT INTO images (id, source, data, source_type, format) VALUES (?,?,?,0,?)', [id, source, data, 'PNG']);
  image(1, '/refs/red.png', png(64, 48, [220, 40, 40]));
  image(2, 'D:\\refs\\tall one.png', png(20, 90, [20, 40, 230]));
  image(3, '/linked/file.png', null);
  image(4, '', png(5, 7, [1, 2, 3]));
  const item = (id, { name = '', z = 0, opacity = 1, parent = -1, locked = 0, order = [1, 1], m = [1, 0, 0, 1], x = 0, y = 0 }) =>
    db.run('INSERT INTO items (id, name, z, opacity, parent, locked, sort_order, transform) VALUES (?,?,?,?,?,?,?,?)', [id, name, z, opacity, parent, locked, rational(...order), qtTransform(m, x, y)]);
  const shows = (id, key, { m = [1, 0, 0, 1], x = 0, y = 0, crop = null }) =>
    db.run('INSERT INTO items_images (id, image, image_transform, image_bounds) VALUES (?,?,?,?)', [id, key, qtTransform(m, x, y), crop && path2(crop)]);
  const centred = (w, h) => ({ x: -w / 2, y: -h / 2, crop: box(-w / 2, -h / 2, w, h) });

  item(10, { m: linear(25, 1.25), x: 400, y: 300 });
  db.run('INSERT INTO items_groups (id) VALUES (10)');
  item(1, { name: 'first', z: 2, parent: 10, x: -50, y: 20, m: linear(-10, 0.5) }); shows(1, 1, centred(64, 48));
  item(2, { z: 1, order: [3, 2], opacity: 0.4, locked: 1, x: 30, y: 40, m: linear(0, 2, 2, true) }); shows(2, 1, { x: -32, y: -24, crop: box(-32, -20, 30, 25) });
  item(3, { z: 1, order: [1, 3], x: 900, y: -100, m: linear(135, 1, 1, true) }); shows(3, 2, { x: -10, y: -45, crop: box(-5, -45, 12, 60) });
  item(4, { z: 1, order: [-7, 5000000000], parent: 1, x: 5, y: 6, m: linear(45, 1) }); shows(4, 4, centred(5, 7));
  item(5, { z: 0, parent: 10 }); shows(5, 3, {});
  item(6, { z: 0 }); shows(6, 99, {});
  item(7, { z: 3, opacity: 1, x: -200, y: -200, m: linear(180, 1) }); shows(7, 2, { x: -10, y: -45 });

  const note = (id, text, background) => db.run('INSERT INTO items_notes (id, text, background_color) VALUES (?,?,?)', [id, text, background]);
  item(20, { z: 1.5, parent: 10, x: 7, y: 8, m: linear(5, 1.5) });
  note(20, '<html><head><style>p { a: b }</style></head><body>\n<p>Warm <span style="color:#f00">shadows</span></p>\n<p>cool lights &amp; 50&#37;</p></body></html>', '#FF102030');
  item(21, { z: 5, x: -80, y: 90 }); note(21, '  plain & simple <- as typed  ', '#aBcDeF');
  item(22, { z: 4, x: 1, y: 1, m: linear(0.005, 40) }); note(22, 'large', 'red');
  item(23, { z: 6 }); note(23, '   ', null);
  db.run('INSERT INTO items_drawings (id) VALUES (30), (31)');

  const bytes = Buffer.from(db.export());
  db.close();
  // PureRef's header takes the place of the database's first bytes, which go to the end.
  const fields = size => cat(str('2.1'), zero(4), u64(size), str('2.1.3'), str('0123456789abcdef'), u32(300), zero(300));
  const cut = fields(0).length;
  return cat(fields(bytes.length), bytes.subarray(cut), bytes.subarray(0, cut));
}

/* ---------- what the web version makes of a board ---------- */
const source = fs.readFileSync(path.join(app, 'web/js/files.js'), 'utf8');
const openPur = source.slice(source.indexOf('app.openPur = '), source.indexOf('/* ---------- choosing files'));
const fnv = b => b.reduce((h, v) => Math.imul(h ^ v, 16777619) >>> 0, 2166136261);
const pngSize = b => ({ w: b[16] * 16777216 + b[17] * 65536 + b[18] * 256 + b[19], h: b[20] * 16777216 + b[21] * 65536 + b[22] * 256 + b[23] });
const measure = (text, size) => { const lines = text.split('\n'); return [Math.max(...lines.map(l => [...l].length)) * size * 0.5 + size, lines.length * size * 1.5]; };

async function expected(bytes) {
  let board, skipped, asset = 0;
  const assets = {}, webApp = { create: async (name, doc) => (board = doc), show: async () => {}, save() {} };
  const read = RD.readPur;
  const RDs = Object.create(RD);
  Object.assign(RDs, {
    toast: () => ({ close() {} }), measureNote: measure, MIME: {},
    readPur: async b => { const found = await read(b); skipped = found.skipped; return found; },
    decode: async b => ({ ...pngSize(b), src: {} }), assetKey: ext => `a${asset++}.${ext}`,
  });
  const S = { store: { addAsset: async (key, b) => { assets[key] = [b.length, fnv(b)]; } } };
  new Function('app', 'RD', 'S', openPur)(webApp, RDs, S);
  await webApp.openPur(new Uint8Array(bytes), 'board');
  return { items: board.items, assets, skipped };
}

(async () => {
  fs.writeFileSync(path.join(here, 'made1.pur'), version1());
  fs.writeFileSync(path.join(here, 'made2.pur'), await version2());
  for (const name of ['v1', 'v2']) fs.copyFileSync(path.join(app, 'tests/fixtures', name + '.pur'), path.join(here, name + '.pur'));
  for (const name of ['v1', 'v2', 'made1', 'made2']) {
    const out = await expected(fs.readFileSync(path.join(here, name + '.pur')));
    fs.writeFileSync(path.join(here, name + '.json'), JSON.stringify(out, null, 1) + '\n');
    console.log(name, out.items.length, 'items', JSON.stringify(out.skipped));
  }
})().catch(e => { console.error(e); process.exit(1); });
