//! What `page.js` does, for Rust.

use wasm_bindgen::prelude::*;
use web_sys::File;

#[wasm_bindgen(module = "/src/page.js")]
extern "C" {
    #[wasm_bindgen(catch)]
    pub async fn open() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    pub async fn names() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    pub async fn load(name: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    pub async fn board() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    pub async fn put(name: &str, bytes: &[u8]) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    pub async fn settle(
        json: &str,
        name: &str,
        saved: f64,
        gone: Vec<String>,
    ) -> Result<JsValue, JsValue>;
    pub fn precious();

    #[wasm_bindgen(catch)]
    pub async fn alone(waiting: &str) -> Result<JsValue, JsValue>;
    pub fn say(text: &str);
    pub fn ready();
    pub fn lost();
    pub fn warn(on: bool);

    async fn pick(accept: &str, several: bool) -> JsValue;
    pub fn download(name: &str, bytes: &[u8]);
    pub async fn pause();
}

/// The files the person chose, none if they did not.
pub async fn picked(accept: &str, several: bool) -> Vec<File> {
    let files = js_sys::Array::from(&pick(accept, several).await);
    files.iter().filter_map(|f| f.dyn_into().ok()).collect()
}

/// All of a file, if it is not over `limit` bytes.
pub async fn read(file: &File, limit: usize) -> Result<Vec<u8>, String> {
    let name = file.name();
    if file.size() > limit as f64 {
        return Err(format!("{name} is over {} MB", limit >> 20));
    }
    let bytes = file.array_buffer().await;
    let bytes = bytes.map_err(|_| format!("{name} could not be read"))?;
    Ok(js_sys::Uint8Array::new(&bytes).to_vec())
}
