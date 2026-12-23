//! What a newer version of Refdesk wrote and this one does not know. It is kept
//! with the item or record it was found on and written back with it.
use crate::AssetKind;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser::SerializeMap};
use serde_json::{Map, Value};
use std::{fmt, sync::Arc};

/// The limits below count 16 bytes for each value and the bytes of all text. A
/// field, or an item of an unknown kind, may be this large and this deep.
const MAX_PIECE: usize = 16 << 20;
const MAX_DEPTH: usize = 64;
/// All that is kept on one board: about what a packed board.json may hold.
pub(crate) const MAX_KEPT: usize = 128 << 20;

/// Fields this version does not know, by name. Empty for almost everything, and
/// then as cheap to clone and compare as a null pointer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extra(Option<Arc<Kept>>);

/// `Eq` lets a comparison stop at two pointers to the same fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Kept {
    fields: Map<String, Value>,
    /// Came from a `refdesk/2` board, so it may mean nothing in a version 1 one.
    version_2: bool,
}

impl Extra {
    pub(crate) fn new(fields: Map<String, Value>) -> Self {
        Self((!fields.is_empty()).then(|| {
            Arc::new(Kept {
                fields,
                version_2: false,
            })
        }))
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let kept = self.0.iter();
        kept.flat_map(|k| k.fields.keys().map(String::as_str))
    }
    pub(crate) fn get(&self, name: &str) -> Option<&Value> {
        self.0.as_ref()?.fields.get(name)
    }
    pub(crate) fn extend(&mut self, fields: Map<String, Value>) {
        if !fields.is_empty() {
            let kept = self.0.get_or_insert_default();
            Arc::make_mut(kept).fields.extend(fields);
        }
    }
    pub(crate) fn needs_version_2(&self) -> bool {
        self.0.as_ref().is_some_and(|k| k.version_2)
    }

    /// Every text in here that could name a file of the board. Which of the
    /// fields really do is not known, so a file with that name has to stay. Only
    /// a version 2 board has anything but pictures.
    pub fn files(&self) -> impl Iterator<Item = (AssetKind, &str)> {
        fn find<'a>(value: &'a Value, out: &mut Vec<(AssetKind, &'a str)>) {
            match value {
                Value::String(s) => out.extend(AssetKind::of_key(s).map(|kind| (kind, &**s))),
                Value::Array(list) => list.iter().for_each(|v| find(v, out)),
                Value::Object(map) => map.values().for_each(|v| find(v, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for value in self.0.iter().flat_map(|k| k.fields.values()) {
            find(value, &mut out);
        }
        out.retain(|(kind, _)| *kind == AssetKind::Image || self.needs_version_2());
        out.into_iter()
    }

    /// Follow files that got another name on their way to another board.
    pub fn rename_files<'a>(&mut self, renamed: impl Fn(&str) -> Option<&'a str>) {
        fn rename<'a>(value: &mut Value, renamed: &impl Fn(&str) -> Option<&'a str>) {
            match value {
                Value::String(s) => {
                    if let Some(new) = renamed(s) {
                        *s = new.to_owned();
                    }
                }
                Value::Array(list) => list.iter_mut().for_each(|v| rename(v, renamed)),
                Value::Object(map) => map.values_mut().for_each(|v| rename(v, renamed)),
                _ => {}
            }
        }
        if self.files().any(|(_, key)| renamed(key).is_some())
            && let Some(kept) = &mut self.0
        {
            let fields = &mut Arc::make_mut(kept).fields;
            fields.values_mut().for_each(|v| rename(v, &renamed));
        }
    }

    /// Note the version of the board this came from and drop what is over the
    /// limits. Returns how many fields went. `left` is what may still be kept.
    pub(crate) fn admit(&mut self, version_2: bool, left: &mut usize) -> usize {
        let Some(kept) = &mut self.0 else {
            return 0;
        };
        let kept = Arc::make_mut(kept);
        kept.version_2 = version_2;
        let count = kept.fields.len();
        kept.fields.retain(|name, value| fits(name, value, left));
        let dropped = count - kept.fields.len();
        if kept.fields.is_empty() {
            self.0 = None;
        }
        dropped
    }
    /// The same for an item of an unknown kind, which is kept whole or not at all.
    pub(crate) fn admit_whole(&mut self, version_2: bool, left: &mut usize) -> bool {
        let Some(kept) = &mut self.0 else {
            return true;
        };
        let mut piece = MAX_PIECE.min(*left);
        let before = piece;
        let fits = (kept.fields.iter()).all(|(name, value)| fits(name, value, &mut piece));
        if fits {
            *left -= before - piece;
            Arc::make_mut(kept).version_2 = version_2;
        }
        fits
    }
}

/// Takes a field's size off `left`, unless it is too large or too deep.
fn fits(name: &str, value: &Value, left: &mut usize) -> bool {
    fn weigh(value: &Value, depth: usize, left: &mut usize) -> Option<()> {
        let own = match value {
            Value::String(s) => s.len(),
            Value::Object(map) => map.keys().map(String::len).sum(),
            _ => 0,
        };
        *left = left.checked_sub(own + 16)?;
        let below = depth.checked_sub(1);
        match value {
            Value::Array(list) => list.iter().try_for_each(|v| weigh(v, below?, left)),
            Value::Object(map) => map.values().try_for_each(|v| weigh(v, below?, left)),
            _ => Some(()),
        }
    }
    let start = MAX_PIECE.min(*left);
    let mut rest = start;
    let fits = weigh(value, MAX_DEPTH, &mut rest).is_some() && rest >= name.len();
    if fits {
        *left -= start - rest + name.len();
    }
    fits
}

/// Written among the fields of whatever it belongs to, with `serde(flatten)`.
impl Serialize for Extra {
    fn serialize<S: Serializer>(&self, out: S) -> Result<S::Ok, S::Error> {
        let Some(kept) = &self.0 else {
            return out.serialize_none();
        };
        let mut map = out.serialize_map(Some(kept.fields.len()))?;
        for (name, value) in &kept.fields {
            map.serialize_entry(name, value)?;
        }
        map.end()
    }
}

/// With `serde(flatten)`, what the fields around it left over. A name given
/// twice is refused, as one of the two would be lost.
impl<'de> Deserialize<'de> for Extra {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        struct Fields;
        impl<'de> de::Visitor<'de> for Fields {
            type Value = Extra;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("fields")
            }
            fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Extra, A::Error> {
                let mut fields = Map::new();
                while let Some((name, value)) = map.next_entry::<String, Value>()? {
                    if fields.insert(name, value).is_some() {
                        return Err(de::Error::custom("a name is given twice"));
                    }
                }
                Ok(Extra::new(fields))
            }
        }
        input.deserialize_map(Fields)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn extra(value: Value) -> Extra {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn what_is_too_large_or_too_deep_goes_and_the_rest_stays() {
        let nested = |depth| (0..depth).fold(json!(1), |v, _| json!([v]));
        let mut some = extra(
            json!({"a": nested(64), "b": nested(65), "c": "x".repeat(MAX_PIECE),
                                    "d": "x".repeat(1000)}),
        );
        let mut left = MAX_KEPT;
        assert_eq!(some.admit(true, &mut left), 2);
        assert_eq!(some.names().collect::<Vec<_>>(), ["a", "d"]);
        assert_eq!(left, MAX_KEPT - (65 * 16 + 1) - (1000 + 16 + 1));
        assert!(some.needs_version_2());

        // The board's own limit.
        let mut left = 1020;
        assert_eq!(some.admit(false, &mut left), 1);
        assert_eq!((some.names().next(), left), (Some("d"), 3));
        assert_eq!(some.admit(false, &mut left), 1);
        assert!(some.is_empty());

        let whole = || extra(json!({"a": "x".repeat(500), "b": "x".repeat(500)}));
        let mut left = 1000;
        assert!(!whole().admit_whole(false, &mut left));
        assert_eq!(left, 1000);
        let mut left = 1034;
        assert!(whole().admit_whole(false, &mut left));
        assert_eq!(left, 0);
    }

    #[test]
    fn files_are_found_and_renamed_at_any_depth() {
        let mut some = extra(
            json!({"mask": "1-2.png", "layers": [{"file": "3-4.mp4"}, "../a.png"],
                                    "name": "not a file"}),
        );
        let files = |e: &Extra| {
            let mut files: Vec<String> = e.files().map(|f| f.1.to_owned()).collect();
            files.sort();
            files
        };
        assert_eq!(files(&some), ["1-2.png"], "a version 1 board has no videos");
        some.admit(true, &mut MAX_KEPT.clone());
        assert_eq!(files(&some), ["1-2.png", "3-4.mp4"]);
        some.rename_files(|key| (key == "3-4.mp4").then_some("9-9.mp4"));
        assert_eq!(files(&some), ["1-2.png", "9-9.mp4"]);
    }
}
