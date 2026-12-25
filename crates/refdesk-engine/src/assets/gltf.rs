//! A `.gltf` model and the files beside it become one GLB, which a board can
//! hold as a single asset. Follows `pack` in the web version's `files.js`.
use super::MEDIA_LIMIT;
use anyhow::{Context, Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use refdesk_core::json_fits;
use serde_json::{Value, json};

/// Reads a file the model refers to, by its relative address.
pub(super) type Side<'a> = dyn Fn(&str) -> Result<Vec<u8>> + 'a;

/// `%20` and the like, as file names are written in an address.
pub(crate) fn percent_decode(uri: &str) -> String {
    let mut bytes = Vec::with_capacity(uri.len());
    let mut rest = uri.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = (*first == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match hex {
            Some(byte) => {
                bytes.push(byte);
                rest = &tail[2..];
            }
            None => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn read(uri: &str, side: &Side) -> Result<Vec<u8>> {
    let Some(data) = uri.strip_prefix("data:") else {
        return side(&percent_decode(uri));
    };
    let (header, data) = data
        .split_once(',')
        .context("damaged data inside the model")?;
    if header.ends_with("base64") {
        STANDARD
            .decode(data)
            .map_err(|_| anyhow!("damaged data inside the model"))
    } else {
        Ok(percent_decode(data).into_bytes())
    }
}

fn padding(len: usize) -> usize {
    (4 - len % 4) % 4
}

/// Addresses of the other files a `.gltf` document needs.
pub(crate) fn side_files(gltf: &[u8]) -> Vec<String> {
    if !json_fits(gltf) {
        return Vec::new();
    }
    let Ok(doc) = serde_json::from_slice::<Value>(gltf) else {
        return Vec::new();
    };
    ["buffers", "images"]
        .into_iter()
        .filter_map(|key| doc[key].as_array())
        .flatten()
        .filter_map(|v| v["uri"].as_str())
        .filter(|uri| !uri.starts_with("data:"))
        .map(percent_decode)
        .collect()
}

pub(super) fn pack(gltf: &[u8], side: &Side) -> Result<Vec<u8>> {
    ensure!(json_fits(gltf), "This glTF model is too large");
    let mut doc: Value = serde_json::from_slice(gltf).context("This glTF model is damaged")?;
    ensure!(doc.is_object(), "This glTF model is damaged");
    let mut bin = Vec::new();
    let put = |bin: &mut Vec<u8>, bytes: &[u8]| -> Result<usize> {
        let at = bin.len();
        ensure!(
            (at + bytes.len()) as u64 <= MEDIA_LIMIT,
            "This file is over 256 MB"
        );
        bin.extend_from_slice(bytes);
        bin.resize(bin.len() + padding(bytes.len()), 0);
        Ok(at)
    };
    let mut starts = Vec::new();
    for buffer in doc["buffers"].as_array().into_iter().flatten() {
        let uri = buffer["uri"]
            .as_str()
            .context("This glTF model is damaged")?;
        starts.push(put(&mut bin, &read(uri, side)?)?);
    }
    let mut views = match doc["bufferViews"].take() {
        Value::Array(views) => views,
        _ => Vec::new(),
    };
    for view in &mut views {
        let start = view["buffer"]
            .as_u64()
            .and_then(|n| starts.get(usize::try_from(n).ok()?))
            .context("This glTF model is damaged")?;
        let offset = view["byteOffset"].as_u64().unwrap_or(0);
        let offset = offset
            .checked_add(*start as u64)
            .context("This glTF model is damaged")?;
        view["buffer"] = json!(0);
        view["byteOffset"] = json!(offset);
    }
    for image in doc
        .get_mut("images")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let Some(image) = image.as_object_mut() else {
            continue;
        };
        let Some(Value::String(uri)) = image.remove("uri") else {
            continue;
        };
        let bytes = read(&uri, side)?;
        let mime = match bytes.first() {
            Some(0xff) => "image/jpeg",
            Some(b'R') => "image/webp",
            _ => "image/png",
        };
        let at = put(&mut bin, &bytes)?;
        views.push(json!({"buffer": 0, "byteOffset": at, "byteLength": bytes.len()}));
        image.insert("mimeType".into(), mime.into());
        image.insert("bufferView".into(), (views.len() - 1).into());
    }
    doc["bufferViews"] = views.into();
    doc["buffers"] = json!([{"byteLength": bin.len()}]);
    let mut text = serde_json::to_vec(&doc)?;
    text.resize(text.len() + padding(text.len()), b' ');
    let total = 28 + text.len() + bin.len();
    ensure!(total as u64 <= MEDIA_LIMIT, "This file is over 256 MB");
    let mut out = Vec::with_capacity(total);
    let word = |out: &mut Vec<u8>, v: usize| out.extend_from_slice(&(v as u32).to_le_bytes());
    out.extend_from_slice(b"glTF");
    word(&mut out, 2);
    word(&mut out, total);
    word(&mut out, text.len());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&text);
    word(&mut out, bin.len());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    Ok(out)
}
