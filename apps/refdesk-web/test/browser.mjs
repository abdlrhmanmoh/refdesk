// A browser with the built page in it, and what a person does with a board.
import { chromium } from "playwright";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { basename, extname } from "node:path";
import { fileURLToPath } from "node:url";

const DIST = new URL("../dist/", import.meta.url);
const TYPES = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
  ".svg": "image/svg+xml",
};
/** Drawn by the processor, so that it is the same with and without a graphics card. */
const GRAPHICS = {
  webgl: [
    "--use-gl=angle",
    "--use-angle=swiftshader",
    "--enable-unsafe-swiftshader",
    "--disable-features=WebGPU",
  ],
  // Without these two about Vulkan, Chromium takes the device away once it has to
  // show what was drawn, and every test passes with an empty page.
  webgpu: [
    "--enable-unsafe-webgpu",
    "--enable-features=Vulkan",
    "--use-vulkan=swiftshader",
    "--disable-vulkan-surface",
    "--use-webgpu-adapter=swiftshader",
    "--use-angle=swiftshader",
    "--enable-unsafe-swiftshader",
  ],
  none: ["--disable-gpu", "--disable-software-rasterizer", "--disable-features=WebGPU"],
};
const SIZE = { width: 1100, height: 700 };
/** How high the bars are, above and below. */
export const BAR = 44;

export async function serve() {
  const server = createServer(async (request, answer) => {
    const path = new URL(request.url, "http://localhost").pathname;
    const file = new URL(`.${path === "/" ? "/index.html" : path}`, DIST);
    try {
      const bytes = await readFile(file);
      answer.writeHead(200, { "content-type": TYPES[extname(path || ".html")] ?? "text/html" });
      answer.end(bytes);
    } catch {
      answer.writeHead(404).end();
    }
  });
  await new Promise((done) => server.listen(0, done));
  return { url: `http://localhost:${server.address().port}/`, close: () => server.close() };
}

export function launch(graphics) {
  return chromium.launch({ args: GRAPHICS[graphics] });
}

/** Wait until `test` gives something, and return it. */
export async function until(what, test, limit = 20_000) {
  const end = Date.now() + limit;
  for (;;) {
    const found = await test();
    if (found) return found;
    if (Date.now() > end) throw new Error(`waited too long for ${what}`);
    await new Promise((done) => setTimeout(done, 50));
  }
}

export class Page {
  /** What went wrong in the page: nothing should. */
  problems = [];

  static async open(context, url) {
    const self = new Page();
    self.page = await context.newPage();
    await self.page.setViewportSize(SIZE);
    self.page.on("pageerror", (e) => self.problems.push(String(e)));
    self.page.on("console", (m) => {
      if (m.type() === "error") self.problems.push(m.text());
    });
    await self.page.goto(url);
    return self;
  }

  message() {
    return this.page.locator("#message");
  }
  /** Wait until the board is there. */
  async ready() {
    await this.message().waitFor({ state: "hidden", timeout: 60_000 });
  }

  /** What the browser keeps: the board, and the names of the files. */
  async kept() {
    const kept = await this.page.evaluate(async () => {
      const answer = (r) =>
        new Promise((done, failed) => {
          r.onsuccess = () => done(r.result);
          r.onerror = () => failed(r.error);
        });
      const db = await answer(indexedDB.open("refdesk"));
      const all = db.transaction(["board", "files"]);
      const [board, files] = await Promise.all([
        answer(all.objectStore("board").get("board")),
        answer(all.objectStore("files").getAllKeys()),
      ]);
      db.close();
      return { board, files };
    });
    if (!kept.board) return undefined;
    const { json, ...rest } = kept.board;
    return { ...rest, files: kept.files, doc: JSON.parse(json) };
  }
  /** Wait until the board that is kept is as `test` wants it. */
  keeps(what, test) {
    return until(what, async () => {
      const kept = await this.kept();
      return kept && test(kept.doc, kept) && kept;
    });
  }

  /** Where a board point is on the page, as the board is seen now. */
  async at([x, y]) {
    const { center, zoom } = (await this.kept()).doc.view;
    const middle = [SIZE.width / 2, SIZE.height / 2];
    return [(x - center[0]) * zoom + middle[0], (y - center[1]) * zoom + middle[1]];
  }

  async drop(...files) {
    const given = await Promise.all(
      files.map(async (file) => {
        const bytes = await readFile(file);
        return [basename(file instanceof URL ? fileURLToPath(file) : file), bytes.toString("base64")];
      }),
    );
    await this.page.evaluate((given) => {
      const data = new DataTransfer();
      for (const [name, bytes] of given) {
        data.items.add(new File([Uint8Array.from(atob(bytes), (c) => c.charCodeAt(0))], name));
      }
      const canvas = document.querySelector("canvas");
      for (const type of ["dragenter", "dragover", "drop"]) {
        const at = { clientX: 500, clientY: 300 };
        const how = { dataTransfer: data, bubbles: true, cancelable: true };
        canvas.dispatchEvent(new DragEvent(type, { ...how, ...at }));
      }
    }, given);
  }

  async drag(from, to, button = "left") {
    const { mouse } = this.page;
    await mouse.move(...from);
    await mouse.down({ button });
    await mouse.move((from[0] + to[0]) / 2, (from[1] + to[1]) / 2, { steps: 4 });
    await mouse.move(...to, { steps: 4 });
    // As a hand does, so that the page has drawn it before the release.
    await this.page.waitForTimeout(60);
    await mouse.up({ button });
  }
  /** Give the page the time a person would: a few frames. */
  settled() {
    return this.page.waitForTimeout(300);
  }
  /** Wait until keys go to a note. */
  typing() {
    const focused = () => document.activeElement?.tagName === "INPUT";
    return this.page.waitForFunction(focused);
  }
  key(keys) {
    return this.page.keyboard.press(keys);
  }

  /** The color of the page at a point, as [r, g, b]. */
  async color([x, y]) {
    const shot = await this.page.screenshot({ clip: { x, y, width: 1, height: 1 } });
    return this.page.evaluate(async (bytes) => {
      const blob = await (await fetch(`data:image/png;base64,${bytes}`)).blob();
      const canvas = new OffscreenCanvas(1, 1).getContext("2d");
      canvas.drawImage(await createImageBitmap(blob), 0, 0);
      return [...canvas.getImageData(0, 0, 1, 1).data].slice(0, 3);
    }, shot.toString("base64"));
  }
  /** Wait until the page has this color at a point. */
  shows(what, at, wanted) {
    return until(what, async () => {
      const color = await this.color(at);
      return color.every((v, n) => Math.abs(v - wanted[n]) <= 12);
    });
  }
  shot(name) {
    const path = fileURLToPath(new URL(`shots/${name}.png`, import.meta.url));
    return this.page.screenshot({ path });
  }
}
