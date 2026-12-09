//! A typed mirror of a document as written, for tests that write what the types cannot state: a
//! missing or extra key, or a value of another shape. The members a test does not edit stay as
//! they were written.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::value::RawValue;
use solar_certify_schema::{Document, Envelope, SCHEMA_ID};
use std::collections::BTreeMap;

/// A JSON object, its members as written.
pub(crate) type Object = BTreeMap<String, Box<RawValue>>;

/// A JSON array, its items as written.
pub(crate) type Array = Vec<Box<RawValue>>;

/// A document's envelope as written, its body read as a `B`.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Written<B = Object> {
    pub(crate) schema: String,
    pub(crate) version: String,
    pub(crate) kind: String,
    pub(crate) body: B,
}

impl<B: DeserializeOwned> Written<B> {
    /// `document` as the current version writes it.
    pub(crate) fn of(document: impl Into<Document>) -> Self {
        Self::read(&Envelope::new(document).to_json())
    }

    /// The envelope `text` holds.
    pub(crate) fn read(text: &str) -> Self {
        serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
    }
}

impl<B: Serialize> Written<B> {
    /// The envelope's text.
    pub(crate) fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap()
    }
}

/// `value` as JSON.
pub(crate) fn raw(value: &impl Serialize) -> Box<RawValue> {
    serde_json::value::to_raw_value(value).unwrap()
}

/// The JSON `text`.
pub(crate) fn raw_text(text: &str) -> Box<RawValue> {
    RawValue::from_string(text.into()).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// `value` read as a `T`.
pub(crate) fn decode<T: DeserializeOwned>(value: &RawValue) -> T {
    serde_json::from_str(value.get()).unwrap_or_else(|e| panic!("{e}: {value}"))
}

/// `object`'s member `key`.
pub(crate) fn member<'a>(object: &'a mut Object, key: &str) -> &'a mut Box<RawValue> {
    object.get_mut(key).unwrap_or_else(|| panic!("no {key}"))
}

/// Edits the object `value` holds with `f`.
pub(crate) fn edit_object(value: &mut Box<RawValue>, f: impl FnOnce(&mut Object)) {
    edit(value, f);
}

/// Edits the array `value` holds with `f`.
pub(crate) fn edit_array(value: &mut Box<RawValue>, f: impl FnOnce(&mut Array)) {
    edit(value, f);
}

/// Edits `value`, read as a `T`, with `f`.
fn edit<T: Serialize + DeserializeOwned>(value: &mut Box<RawValue>, f: impl FnOnce(&mut T)) {
    let mut t = decode(value);
    f(&mut t);
    *value = raw(&t);
}

/// `body` in the envelope of the version it is written at ([`Document::version`]), written
/// without the writer's check: for a test of what the reader refuses. Asserts that both writers
/// refuse it first, saying `why`, as the reader is to.
pub(crate) fn unwritable<B: Serialize + Clone + Into<Document>>(body: B, why: &str) -> String {
    let document: Document = body.clone().into();
    let envelope = Envelope::new(document.clone());
    for (writer, written) in
        [("pretty", envelope.try_to_json()), ("compact", envelope.try_to_json_compact())]
    {
        let e = written.expect_err(why);
        assert!(
            e.kind == document.kind()
                && e.version == document.version()
                && e.to_string().contains(why),
            "{writer}: {why}: {e}"
        );
    }
    Written {
        schema: SCHEMA_ID.into(),
        version: document.version().to_string(),
        kind: document.kind().to_string(),
        body,
    }
    .to_json()
}
