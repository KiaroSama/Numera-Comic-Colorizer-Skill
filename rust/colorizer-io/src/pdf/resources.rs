//! Only inspect resources reachable from the page tree. Incremental PDFs
//! often retain unused streams from previous edits.
use crate::invalid;
use colorizer_ir::ColorizerResult;
use lopdf::{Document, Object, ObjectId};
use std::collections::HashSet;

pub(super) fn reachable(doc: &Document, pages: &[ObjectId]) -> ColorizerResult<HashSet<ObjectId>> {
    let mut seen = HashSet::new();
    let mut stack = Vec::new();
    for &id in pages {
        let page = doc
            .get_dictionary(id)
            .map_err(|e| invalid(format!("PDF page: {e}")))?;
        if let Some(resources) = super::inherited(doc, page, b"Resources")? {
            stack.push(resources);
        }
    }
    // Follow shared resources just once, including nested Forms and masks.
    // Do not decompress the streams while selecting them.
    while let Some(object) = stack.pop() {
        let fields = match object {
            Object::Reference(id) => {
                if seen.insert(*id)
                    && let Some(value) = doc.objects.get(id)
                {
                    stack.push(value);
                }
                continue;
            }
            Object::Array(items) => {
                stack.extend(items);
                continue;
            }
            Object::Dictionary(dict) => dict,
            Object::Stream(stream) => &stream.dict,
            _ => continue,
        };
        stack.extend(fields.iter().map(|(_, value)| value));
    }
    Ok(seen)
}
