//! The first and usual way to read a board: one pass which accepts it only when
//! saving it again would keep all of it. The types keep unknown fields and
//! refuse names given twice.
use super::Document;
use crate::{Extra, Item, parse::Raw};
use serde::{Deserialize, Deserializer, de};
use serde_json::Value;
use std::{collections::BTreeMap, fmt, marker::PhantomData, sync::Arc};

/// Ids above this are replaced, so that counting on from one cannot overflow.
/// It is also the largest whole number the web version can hold.
pub(super) const MAX_ID: u64 = 1 << 53;
/// The same for the counters `next` and `revision`.
pub(super) const MAX_COUNT: u64 = 2 * MAX_ID;

pub(super) fn parse(bytes: &[u8]) -> Option<Document> {
    sound(serde_json::from_slice(bytes).ok()?)
}

/// The same for a board whose items were sorted first.
pub(super) fn assemble(root: &Value, items: &[Raw]) -> Option<Document> {
    let items = items.iter().map(|raw| match raw {
        Raw::Known(raw, strays) => {
            let mut item = Item::deserialize(raw).ok()?;
            item.extra.extend(strays.clone());
            Some(item)
        }
        Raw::Unknown(raw) => Some(Item::unknown(Extra::new(raw.clone()))),
    });
    let items: Option<Vec<Item>> = items.collect();
    let mut doc = Document::deserialize(root).ok()?;
    doc.items = Arc::new(items?);
    sound(doc)
}

fn sound(doc: Document) -> Option<Document> {
    (doc.next <= MAX_COUNT && doc.revision <= MAX_COUNT && doc.validate().is_ok()).then_some(doc)
}

/// A map in which every name is given once. A plain map keeps only the last.
pub(crate) fn unique<'de, D, T>(d: D) -> Result<BTreeMap<String, T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Unique<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> de::Visitor<'de> for Unique<T> {
        type Value = BTreeMap<String, T>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("an object")
        }
        fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut out = BTreeMap::new();
            while let Some((key, value)) = map.next_entry()? {
                if out.insert(key, value).is_some() {
                    return Err(de::Error::custom("a name is given twice"));
                }
            }
            Ok(out)
        }
    }
    d.deserialize_map(Unique(PhantomData))
}
