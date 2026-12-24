// What only the browser can do: keep the board, take files in and give them out,
// and say things where the canvas cannot. Called from `page.rs`.

let db;

/** The answer to a request to the database. */
function answer(request) {
  return new Promise((done, failed) => {
    request.onsuccess = () => done(request.result);
    request.onerror = () => failed(request.error);
  });
}

/** Resolves once all of `change` is kept; if it fails, none of it is. */
function kept(stores, change) {
  return new Promise((done, failed) => {
    const all = db.transaction(stores, "readwrite");
    all.oncomplete = () => done();
    all.onabort = () => failed(all.error);
    change(all);
  });
}

export async function open() {
  db?.close();
  const request = indexedDB.open("refdesk", 1);
  request.onupgradeneeded = () => {
    request.result.createObjectStore("board");
    request.result.createObjectStore("files");
  };
  db = await answer(request);
}

/** The names of the files that are kept. */
export function names() {
  return answer(db.transaction("files").objectStore("files").getAllKeys());
}

export function load(name) {
  return answer(db.transaction("files").objectStore("files").get(name));
}

/** `{json, name, saved}`, or undefined the first time. */
export function board() {
  return answer(db.transaction("board").objectStore("board").get("board"));
}

export function put(name, bytes) {
  // A copy, or the browser would keep all of the page's memory.
  const own = bytes.slice();
  return kept(["files"], (all) => all.objectStore("files").put(own, name));
}

/** Keep the board, whose files are there by now, and forget those in `gone`. */
export function settle(json, name, saved, gone) {
  return kept(["board", "files"], (all) => {
    all.objectStore("board").put({ json, name, saved }, "board");
    for (const file of gone) all.objectStore("files").delete(file);
  });
}

/** Ask the browser not to throw the board away when it needs room. */
export function precious() {
  navigator.storage?.persist?.().catch(() => {});
}

/** Resolves once no other tab has the board, saying `waiting` until then. */
export function alone(waiting) {
  return new Promise((ready, failed) => {
    // Never settles, so the board stays this tab's until the tab is gone.
    const hold = () => {
      ready();
      return new Promise(() => {});
    };
    const take = (lock) => {
      if (lock) return hold();
      say(waiting);
      navigator.locks.request("refdesk", hold).catch(failed);
    };
    navigator.locks.request("refdesk", { ifAvailable: true }, take).catch(failed);
  });
}

/** Say something instead of the board. */
export function say(text) {
  window.refdesk.say(text);
}

/** The board is there: show it. */
export function ready() {
  document.querySelector("canvas").addEventListener("webglcontextlost", lost);
  window.refdesk.ready();
}

/** The graphics are gone, and what is on the screen no longer changes. */
export function lost() {
  say("The browser has stopped drawing for Refdesk. Reload the page to go on.");
}

let unkept = false;
addEventListener("beforeunload", (event) => {
  if (unkept) event.preventDefault();
});
/** Whether closing the page now would lose something. */
export function warn(on) {
  unkept = on;
}

/** Let the person choose files. Resolves to none if they do not. */
export function pick(accept, multiple) {
  return new Promise((done) => {
    const input = document.createElement("input");
    Object.assign(input, { type: "file", accept, multiple, hidden: true });
    const end = () => {
      input.remove();
      done([...input.files]);
    };
    input.onchange = end;
    input.oncancel = end;
    // Some browsers ignore an input that is not in the page.
    document.body.append(input);
    input.click();
  });
}

export function download(name, bytes) {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([bytes], { type: "application/x-refdesk" }));
  link.download = name;
  link.click();
  // The browser has begun to read it by then.
  setTimeout(() => URL.revokeObjectURL(link.href), 60_000);
}

/** Let the page draw and answer before the next piece of work. */
export function pause() {
  return new Promise((done) => setTimeout(done));
}
