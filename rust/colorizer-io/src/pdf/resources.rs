//! Resolve names in the scope where artwork is used. A nested Form can
//! override its caller's color names, and multiple pages can share a stream.
use crate::invalid;
use colorizer_ir::ColorizerResult;
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{BTreeMap, HashSet};

pub(super) fn page_scope(doc: &Document, id: ObjectId) -> ColorizerResult<Option<&Dictionary>> {
    let page = doc
        .get_dictionary(id)
        .map_err(|e| invalid(format!("PDF page: {e}")))?;
    Ok(super::inherited(doc, page, b"Resources")?.and_then(|v| v.as_dict().ok()))
}

type Uses<'a> = BTreeMap<ObjectId, Vec<&'a Dictionary>>;

pub(super) fn reachable<'a>(doc: &'a Document, pages: &[ObjectId]) -> ColorizerResult<Uses<'a>> {
    let mut seen = HashSet::new();
    let mut roots = HashSet::new();
    let mut streams = Uses::new();
    let mut stack = Vec::new();
    for &id in pages {
        if let Some(scope) = page_scope(doc, id)?
            && roots.insert(std::ptr::from_ref(scope))
        {
            stack.extend(scope.iter().map(|(_, value)| (value, scope)));
        }
    }
    // One visit per object and resource scope. The borrowed dictionaries
    // remain in the immutable document for the duration of this walk.
    while let Some((value, mut scope)) = stack.pop() {
        let fields = match value {
            Object::Reference(id) => {
                if !seen.insert((*id, std::ptr::from_ref(scope))) {
                    continue;
                }
                if let Some(object) = doc.objects.get(id) {
                    if let Object::Stream(stream) = object {
                        if let Ok(local) = stream
                            .dict
                            .get_deref(b"Resources", doc)
                            .and_then(Object::as_dict)
                        {
                            scope = local;
                        }
                        streams.entry(*id).or_default().push(scope);
                    }
                    stack.push((object, scope));
                }
                continue;
            }
            Object::Array(items) => {
                stack.extend(items.iter().map(|v| (v, scope)));
                continue;
            }
            Object::Dictionary(dict) => dict,
            Object::Stream(stream) => &stream.dict,
            _ => continue,
        };
        stack.extend(fields.iter().map(|(_, value)| (value, scope)));
    }
    Ok(streams)
}

fn rgb(doc: &Document, color: &Object) -> bool {
    match color {
        Object::Name(n) => matches!(n.as_slice(), b"RGB" | b"DeviceRGB"),
        Object::Array(items) => match items.as_slice() {
            [kind, profile] => match doc
                .dereference(kind)
                .ok()
                .and_then(|(_, v)| v.as_name().ok())
            {
                Some(b"ICCBased") => {
                    doc.dereference(profile)
                        .ok()
                        .and_then(|(_, p)| p.as_stream().ok())
                        .and_then(|p| p.dict.get_deref(b"N", doc).ok())
                        .and_then(|v| v.as_i64().ok())
                        == Some(3)
                }
                Some(b"CalRGB") => true,
                _ => false,
            },
            _ => false,
        },
        _ => false,
    }
}

pub(super) fn supported(doc: &Document, color: &Object, scopes: &[&Dictionary]) -> bool {
    if rgb(doc, color) {
        return true;
    }
    let Object::Name(name) = color else {
        return false;
    };
    // Preserve the name for the renderer. Every use of a shared image
    // must accept the same three-channel sample layout.
    !scopes.is_empty()
        && scopes.iter().all(|scope| {
            scope
                .get_deref(b"ColorSpace", doc)
                .and_then(Object::as_dict)
                .and_then(|colors| colors.get_deref(name, doc))
                .is_ok_and(|value| rgb(doc, value))
        })
}
