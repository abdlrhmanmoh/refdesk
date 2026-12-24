// What a person does with the page, in a real browser. `REFDESK_GRAPHICS=webgpu`
// runs the same with WebGPU.
import assert from "node:assert/strict";
import { mkdir, mkdtemp, readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { BAR, Page, launch, serve, until } from "./browser.mjs";

const RED = new URL("red.png", import.meta.url);
/** Written by the desktop program, with fields and an item it does not know. */
const DESKTOP = new URL("desktop.refdesk", import.meta.url);
const BLUE = [20, 80, 200];
const CORAL = [255, 133, 94];
const BOARD = [24, 26, 31];
const near = (a, b, by = 1) => Math.abs(a - b) <= by;

let site, browser, dir;
before(async () => {
  site = await serve();
  browser = await launch(process.env.REFDESK_GRAPHICS ?? "webgl");
  dir = await mkdtemp(join(tmpdir(), "refdesk-web-"));
  await mkdir(new URL("shots/", import.meta.url), { recursive: true });
});
after(async () => {
  await browser?.close();
  site?.close();
});

/** A test with a browser that has never seen Refdesk. */
function person(name, act) {
  test(name, { timeout: 180_000 }, async () => {
    const context = await browser.newContext({ acceptDownloads: true });
    const page = await Page.open(context, site.url);
    try {
      await page.ready();
      await act(page, context);
      assert.deepEqual(page.problems, []);
    } catch (e) {
      await page.shot(`failed-${name.slice(0, 12)}`).catch(() => {});
      if (page.problems.length) e.message += `\nThe page said: ${page.problems.join("\n")}`;
      throw e;
    } finally {
      await context.close();
    }
  });
}

/** Where the entries of the board's menu are. */
const ENTRIES = { New: 54, "Open…": 78, Save: 102, "Add images…": 136, Undo: 170, Redo: 194 };
async function menu(page, name) {
  const { mouse } = page.page;
  await mouse.click(40, 22);
  await page.settled();
  await page.shot("menu");
  await mouse.click(60, ENTRIES[name]);
}
async function tool(page, n) {
  await page.page.mouse.click(550 - 170 + 18 + n * 38, 22);
}
const kinds = (doc) => doc.items.map((i) => i.kind);

person("pictures are added, moved, resized and cropped", async (page) => {
  await page.drop(RED);
  let { doc } = await page.keeps("a picture", (d) => d.items.length === 1);
  const [x, y, w, h] = doc.items[0].bounds;
  assert.deepEqual([w, h], [400, 300]);
  const middle = [x + w / 2, y + h / 2];
  await page.shows("the picture", await page.at(middle), [200, 40, 40]);

  const from = await page.at(middle);
  await page.drag(from, [from[0] + 60, from[1] + 90]);
  const moved = await page.keeps("a move", (d) => d.items[0].bounds[0] !== x);
  const [mx, my] = moved.doc.items[0].bounds;
  const { zoom } = moved.doc.view;
  assert.ok(near(mx - x, 60 / zoom, 12) && near(my - y, 90 / zoom, 12));

  // All of it in sight again.
  await page.key("f");
  await page.keeps("the view", (d) => d.view.center[0] !== moved.doc.view.center[0]);
  const corner = await page.at([mx + w, my + h]);
  await page.drag([corner[0] + 3, corner[1] + 3], [corner[0] - 97, corner[1] - 72]);
  const sized = await page.keeps("a size", (d) => d.items[0].bounds[2] < w);
  const [sx, sy, sw, sh] = sized.doc.items[0].bounds;
  assert.ok(near(sw / sh, 4 / 3, 0.01));

  await page.key("c");
  const right = await page.at([sx + sw, sy + sh / 2]);
  await page.drag(right, [right[0] - 50, right[1]]);
  await page.key("Enter");
  const cropped = await page.keeps("a crop", (d) => d.items[0].crop);
  assert.ok(cropped.doc.items[0].crop[2] < 1);

  await page.page.keyboard.press("Control+z");
  await page.keeps("the crop undone", (d) => !d.items[0].crop);

  // With nothing selected, crop waits for a click on a picture.
  await page.key("Escape");
  await tool(page, 8);
  await page.page.mouse.click(...(await page.at([sx + sw / 2, sy + sh / 2])));
  await page.settled();
  await page.drag(right, [right[0] - 50, right[1]]);
  await page.key("Enter");
  await page.keeps("another crop", (d) => d.items[0].crop);
  await page.key("Delete");
  await page.keeps("the picture deleted", (d) => d.items.length === 0);
});

person("every tool draws, and all of it is undone and done again", async (page) => {
  const draws = [
    ["p", "stroke", 0],
    ["a", "arrow", 1],
    ["r", "rect", 2],
    ["r", "stroke", 3],
  ];
  for (const [key, kind, n] of draws) {
    await page.key(key);
    await page.drag([150 + n * 200, 200], [280 + n * 200, 300]);
    const { doc } = await page.keeps(kind, (d) => d.items.length === n + 1);
    assert.equal(doc.items[n].kind, kind);
  }
  const { doc } = await page.kept();
  await page.shows("the stroke", [215, 250], CORAL);

  // The eraser takes away the whole arrow.
  await page.key("e");
  await page.drag([400, 200], [430, 300]);
  await page.keeps("the arrow gone", (d) => !kinds(d).includes("arrow"));
  await menu(page, "Undo");
  await page.keeps("the arrow back", (d) => kinds(d).includes("arrow"));

  for (let n = 3; n >= 0; n--) {
    await page.key("Control+z");
    await page.keeps(`${n} left`, (d) => d.items.length === n);
  }
  await page.shows("an empty board", [215, 250], BOARD);
  for (let n = 1; n <= 4; n++) {
    await page.key(n % 2 ? "Control+Shift+z" : "Control+y");
    await page.keeps(`${n} again`, (d) => d.items.length === n);
  }
  assert.deepEqual((await page.kept()).doc.items, doc.items);

  // The picker takes the color of what is there, and the pen draws in it.
  await page.drop(RED);
  await page.keeps("a picture", (d) => d.items.length === 5);
  await tool(page, 7);
  await page.page.mouse.click(550, 420);
  await page.drag([150, 600], [280, 600]);
  const picked = await page.keeps("one more", (d) => d.items.length === 6);
  assert.equal(picked.doc.items[5].kind, "stroke");
  assert.equal(picked.doc.items[5].color, "#c82828");
});

person("tools draw in the ink, size and opacity that are chosen", async (page) => {
  const { mouse } = page.page;
  const bottom = 700 - BAR / 2;
  await page.key("p");
  await page.settled();
  await mouse.click(8 + 13 + 2 * 28, bottom);
  // Each button and where its slider goes, which opens above it.
  for (const [button, from, to] of [
    [205, 262, 322],
    [261, 430, 390],
  ]) {
    await mouse.click(button, bottom);
    await page.settled();
    await page.drag([from, bottom - 31], [to, bottom - 31]);
    await mouse.click(button, bottom);
    await page.settled();
  }
  await page.drag([150, 200], [500, 300]);
  const { doc } = await page.keeps("a stroke", (d) => d.items.length === 1);
  const [line] = doc.items;
  assert.equal(line.color, "#8ae0b4");
  const { size, opacity } = line;
  assert.ok(size > 3 && opacity > 0.3 && opacity < 0.9, `${size} ${opacity}`);

  // The eraser takes the middle of it, and two lines are left.
  await page.key("e");
  await page.drag([330, 180], [330, 320]);
  await page.keeps("two parts", (d) => d.items.length === 2);
  await page.shot("inks");
  await page.key("Control+z");
  await page.keeps("one again", (d) => d.items.length === 1);

  // A note without its paper has the ink in its letters.
  await page.key("n");
  await page.settled();
  await mouse.click(306, bottom);
  await mouse.click(600, 400);
  await page.typing();
  await page.page.keyboard.type("No paper");
  await page.key("Control+Enter");
  const noted = await page.keeps("a note", (d) => d.items.length === 2);
  assert.ok(noted.doc.items[1].plain);
  await page.shot("plain");
});

person("notes are typed, in Arabic too", async (page, context) => {
  const { keyboard } = page.page;
  await tool(page, 5);
  await page.page.mouse.click(300, 200);
  await page.typing();
  await keyboard.type("Hello, ");
  await keyboard.type("مرحبا بك");
  await page.key("Control+Enter");
  let { doc } = await page.keeps("a note", (d) => d.items.length === 1);
  assert.equal(doc.items[0].text, "Hello, مرحبا بك");
  await page.shot("note");

  // As from an input method, which shows letters before they are final.
  await page.key("n");
  await page.page.mouse.click(300, 400);
  await page.typing();
  const input = await context.newCDPSession(page.page);
  await input.send("Input.imeSetComposition", { text: "に", selectionStart: 1, selectionEnd: 1 });
  await page.settled();
  await input.send("Input.insertText", { text: "日本" });
  await page.settled();
  // A press outside ends the typing.
  await page.page.mouse.click(900, 600);
  ({ doc } = await page.keeps("another note", (d) => d.items.length === 2));
  assert.equal(doc.items[1].text, "日本");
});

person("the view zooms and pans", async (page) => {
  await page.drop(RED);
  const { doc } = await page.keeps("a picture", (d) => d.items.length === 1);
  const { zoom, center } = doc.view;
  await page.page.mouse.move(550, 350);
  await page.page.mouse.wheel(0, -200);
  const near = await page.keeps("a zoom", (d) => d.view.zoom > zoom * 1.1);
  await page.drag([500, 300], [600, 380], "middle");
  await page.keeps("a pan", (d) => d.view.center[0] < near.doc.view.center[0] - 1);
  await page.page.keyboard.down("Space");
  await page.drag([500, 300], [400, 300]);
  await page.page.keyboard.up("Space");
  await page.key("f");
  await page.keeps("all of it", (d) => d.view.zoom === zoom && d.view.center[0] === center[0]);
  await page.page.mouse.click(990, 22);
  await page.keeps("100%", (d) => d.view.zoom === 1);
});

person("a reload finds the board again", async (page) => {
  await page.drop(RED);
  await page.keeps("a picture", (d) => d.items.length === 1);
  await page.key("p");
  await page.drag([100, 150], [300, 250]);
  const before = await page.keeps("a stroke", (d) => d.items.length === 2);
  await page.shot("before");
  await page.page.reload();
  await page.ready();
  await page.page.waitForTimeout(500);
  assert.deepEqual(await page.kept(), before);
  await page.shows("the picture", await page.at([20, 20]), [200, 40, 40]);

  // It goes on from there.
  await page.key("p");
  await page.drag([100, 550], [300, 650]);
  const { doc } = await page.keeps("another stroke", (d) => d.items.length === 3);
  assert.equal(new Set(doc.items.map((i) => i.id)).size, 3);

  // A file that nothing needs any more goes.
  await page.key("v");
  await page.key("Control+a");
  await page.key("Delete");
  await page.keeps("nothing", (d) => d.items.length === 0);
  await page.page.reload();
  await page.ready();
  await page.key("p");
  await page.drag([100, 550], [300, 650]);
  await page.keeps("no files", (d, kept) => d.items.length === 1 && kept.files.length === 0);
});

person("only one tab has the board at a time", async (page, context) => {
  await page.key("p");
  await page.drag([100, 150], [300, 250]);
  await page.keeps("a stroke", (d) => d.items.length === 1);
  const other = await Page.open(context, site.url);
  await until("the other tab to wait", async () =>
    (await other.message().textContent()).includes("open in another tab"),
  );
  await other.shot("other-tab");
  await page.page.close();
  await other.ready();
  await other.key("p");
  await other.drag([100, 350], [300, 450]);
  await other.keeps("both strokes", (d) => d.items.length === 2);
  assert.deepEqual(other.problems, []);
});

person("a file of the desktop opens, and is saved with all that is in it", async (page) => {
  await page.drop(DESKTOP);
  const { doc, name } = await page.keeps("the board", (d) => d.items.length > 0);
  assert.equal(name, "desktop");
  assert.deepEqual(kinds(doc), ["image", "note", "stroke", "hologram", "rect"]);
  assert.deepEqual(doc.mood, { from: "a newer Refdesk" });
  assert.deepEqual(doc.items[0].sparkle, [1, { deep: 0.1 }]);
  // The last bit of a number too.
  assert.equal(doc.items[2].bounds[3], 40.30000000000001);
  await page.key("f");
  await page.keeps("all of it in sight", (d) => d.view.zoom !== doc.view.zoom);
  await page.shows("its picture", await page.at([-100, 50]), BLUE);
  await page.shot("desktop");

  await page.key("p");
  await page.drag([100, 620], [300, 630]);
  const drawn = await page.keeps("a stroke", (d) => d.items.length === 6);
  const download = page.page.waitForEvent("download");
  await menu(page, "Save");
  const file = await download;
  assert.equal(file.suggestedFilename(), "desktop.refdesk");
  const path = join(dir, "desktop.refdesk");
  await file.saveAs(path);
  assert.equal((await readFile(path)).subarray(30, 38).toString(), "mimetype");
  await page.keeps("the save", (d, kept) => kept.saved === d.revision);

  // Nothing is asked, as the file has it all.
  await menu(page, "New");
  await page.keeps("a new board", (d, kept) => d.items.length === 0 && !kept.files.length);
  const chooser = page.page.waitForEvent("filechooser");
  await page.key("Control+Shift+o");
  await (await chooser).setFiles(path);
  const again = await page.keeps("the board again", (d) => d.items.length > 0);
  assert.deepEqual(again.doc.items, drawn.doc.items);
  assert.deepEqual(again.doc.mood, doc.mood);
  assert.deepEqual(again.files, drawn.files);
});

person("another board does not take the place of one that is in no file", async (page) => {
  await page.key("p");
  await page.drag([100, 150], [300, 250]);
  await page.keeps("a stroke", (d) => d.items.length === 1);
  await page.drop(DESKTOP);
  await page.page.waitForTimeout(800);
  await page.key("Escape");
  await page.page.waitForTimeout(800);
  assert.equal((await page.kept()).doc.items.length, 1);

  const download = page.page.waitForEvent("download");
  await menu(page, "New");
  await page.page.waitForTimeout(300);
  await page.shot("save-first");
  await page.page.mouse.click(412, 387);
  assert.equal((await download).suggestedFilename(), "Board.refdesk");
  await page.keeps("a new board", (d) => d.items.length === 0);
});

person("it says so when the board cannot be kept, and keeps it later", async (page) => {
  await page.page.evaluate(() => {
    const real = IDBObjectStore.prototype.put;
    window.heal = () => (IDBObjectStore.prototype.put = real);
    IDBObjectStore.prototype.put = () => {
      throw new DOMException("full", "QuotaExceededError");
    };
  });
  await page.key("p");
  await page.drag([100, 150], [300, 250]);
  // The strip pushes the board down.
  await until("the warning", async () => {
    const strip = await page.color([5, BAR + 10]);
    return strip.some((v, n) => Math.abs(v - BOARD[n]) > 6);
  });
  await page.settled();
  await page.shot("not-kept");
  assert.equal(await page.kept(), undefined);
  await page.page.evaluate(() => window.heal());
  await page.drag([100, 350], [300, 450]);
  await page.keeps("both strokes", (d) => d.items.length === 2);
  await page.shows("no warning", [5, BAR + 10], BOARD);
});

person("a board that cannot be read is not written over", async (page) => {
  await page.key("p");
  await page.drag([100, 150], [300, 250]);
  await page.keeps("a stroke", (d) => d.items.length === 1);
  const stored = () =>
    page.page.evaluate(
      () =>
        new Promise((done) => {
          indexedDB.open("refdesk").onsuccess = (opened) => {
            const db = opened.target.result;
            const boards = db.transaction("board", "readwrite").objectStore("board");
            boards.get("board").onsuccess = (got) => {
              const board = got.target.result;
              if (board.json !== "?") boards.put({ ...board, json: "?" }, "board");
              db.close();
              done(board.json);
            };
          };
        }),
    );
  await stored();
  await page.page.reload();
  await page.ready();
  await page.key("p");
  await page.drag([100, 350], [300, 450]);
  await page.settled();
  await page.shot("not-read");
  assert.equal(await stored(), "?");
});

person("it says so when it has to stop", async (page) => {
  await page.key("p");
  await page.drag([100, 150], [300, 250]);
  await page.keeps("a stroke", (d) => d.items.length === 1);
  if (process.env.REFDESK_GRAPHICS !== "webgpu") {
    await page.page.evaluate(() => {
      const graphics = document.querySelector("canvas").getContext("webgl2");
      graphics.getExtension("WEBGL_lose_context").loseContext();
    });
    await until("the message", async () =>
      (await page.message().textContent()).includes("has stopped drawing"),
    );
  }
  // As a panic does, which ends in an error of the module.
  await page.page.evaluate(() => setTimeout(() => { throw new Error("on purpose"); }));
  await until("the message", async () =>
    (await page.message().textContent()).includes("has stopped because of an error"),
  );
  assert.ok(await page.message().isVisible());
  page.problems = page.problems.filter((p) => !/on purpose|context/i.test(p));
  await page.page.reload();
  await page.ready();
  assert.equal((await page.kept()).doc.items.length, 1);
});

test("without graphics the page says so", { timeout: 60_000 }, async () => {
  const bare = await launch("none");
  try {
    const page = await Page.open(await bare.newContext(), site.url);
    await until("the message", async () =>
      (await page.message().textContent()).includes("cannot draw here"),
    );
    assert.ok(await page.message().isVisible());
    assert.deepEqual(page.problems, []);
  } finally {
    await bare.close();
  }
});

test("an old browser is told so", { timeout: 60_000 }, async () => {
  const context = await browser.newContext();
  await context.addInitScript(() => Object.defineProperty(navigator, "locks", {}));
  const page = await Page.open(context, site.url);
  await until("the message", async () =>
    (await page.message().textContent()).includes("too old"),
  );
  await page.page.waitForTimeout(1500);
  assert.match(await page.message().textContent(), /too old/);
  await context.close();
});
