//! Resolve names in the scope where artwork is used. A nested Form can
//! override its caller's color names, and multiple pages can share a stream.
use crate::invalid;
use colorizer_ir::{ColorizerError, ColorizerResult};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{BTreeMap, HashSet};

pub(super) fn page_scope(doc: &Document, id: ObjectId) -> ColorizerResult<Option<&Dictionary>> {
    let page = doc
        .get_dictionary(id)
        .map_err(|e| invalid(format!("PDF page: {e}")))?;
    Ok(super::inherited(doc, page, b"Resources")?.and_then(|v| v.as_dict().ok()))
}

type Uses<'a> = BTreeMap<ObjectId, Vec<&'a Dictionary>>;

pub(super) fn reachable<'a>(
    doc: &'a Document,
    pages: &[ObjectId],
) -> ColorizerResult<(Uses<'a>, HashSet<ObjectId>)> {
    // Output bytes do not bound the number of object and scope pairs.
    const MAX_RESOURCE_STEPS: usize = 1 << 20;
    collect(doc, pages, MAX_RESOURCE_STEPS)
}

fn collect<'a>(
    doc: &'a Document,
    pages: &[ObjectId],
    mut remaining: usize,
) -> ColorizerResult<(Uses<'a>, HashSet<ObjectId>)> {
    // Charge before every insertion, including a whole array or dictionary
    // before adding any of its values to the work list.
    let mut charge = |count: usize| -> ColorizerResult<()> {
        remaining = remaining
            .checked_sub(count)
            .ok_or_else(|| ColorizerError::BudgetExhausted("PDF resource traversal".into()))?;
        Ok(())
    };
    let mut seen = HashSet::new();
    let mut roots = HashSet::new();
    let mut streams = Uses::new();
    let mut glyphs = HashSet::new();
    let mut stack = Vec::new();
    for &id in pages {
        charge(1)?;
        if let Some(scope) = page_scope(doc, id)?
            && roots.insert(std::ptr::from_ref(scope))
        {
            charge(scope.len())?;
            stack.extend(scope.iter().map(|(_, value)| (value, scope)));
        }
    }
    // One visit per object and resource scope. The borrowed dictionaries
    // remain in the immutable document for the duration of this walk.
    while let Some((value, mut scope)) = stack.pop() {
        let fields = match value {
            Object::Reference(id) => {
                charge(1)?;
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
                        charge(1)?;
                        streams.entry(*id).or_default().push(scope);
                    }
                    charge(1)?;
                    stack.push((object, scope));
                }
                continue;
            }
            Object::Array(items) => {
                charge(items.len())?;
                stack.extend(items.iter().map(|v| (v, scope)));
                continue;
            }
            Object::Dictionary(dict) => {
                // Type 3 glyphs may refer to a color name in the font's own
                // resources. Fonts without that entry inherit the caller.
                if matches!(
                    dict.get_deref(b"Subtype", doc).and_then(Object::as_name),
                    Ok(b"Type3")
                ) {
                    if let Ok(local) = dict.get_deref(b"Resources", doc).and_then(Object::as_dict) {
                        scope = local;
                    }
                    if let Ok(procedures) =
                        dict.get_deref(b"CharProcs", doc).and_then(Object::as_dict)
                    {
                        charge(procedures.len())?;
                        for (_, value) in procedures.iter() {
                            if let Ok((Some(id), Object::Stream(_))) = doc.dereference(value) {
                                glyphs.insert(id);
                            }
                        }
                    }
                }
                dict
            }
            Object::Stream(stream) => &stream.dict,
            _ => continue,
        };
        charge(fields.len())?;
        stack.extend(fields.iter().map(|(_, value)| (value, scope)));
    }
    Ok((streams, glyphs))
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

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Stream, dictionary};

    #[test]
    fn resource_walk_checks_the_whole_batch_before_scheduling_it() {
        let mut doc = Document::new();
        let group = Object::Array(vec![Object::Null; 3]);
        let page = doc.add_object(dictionary! {"Resources"=>dictionary! {"Group"=>group}});
        // A root, one dictionary value and the array's three members.
        assert!(collect(&doc, &[page], 5).is_ok());
        for remaining in 0..5 {
            assert!(matches!(
                collect(&doc, &[page], remaining),
                Err(ColorizerError::BudgetExhausted(_))
            ));
        }
    }

    #[test]
    fn shared_type3_images_use_the_font_scope_or_inherit_the_page_scope() {
        let mut doc = Document::new();
        let image = doc.add_object(Stream::new(
            dictionary! {
                "Subtype"=>"Image","ColorSpace"=>"Ink"
            },
            Vec::new(),
        ));
        let names = dictionary! {"Ink"=>"DeviceRGB"};
        let local = doc.add_object(dictionary! {
            "ColorSpace"=>names.clone(),"XObject"=>dictionary! {"Photo"=>image}
        });
        let font = doc.add_object(dictionary! {
            "Type"=>"Font","Subtype"=>"Type3","Resources"=>local
        });
        let a = doc.add_object(dictionary! {"Resources"=>dictionary! {
            "ColorSpace"=>dictionary! {"Ink"=>"DeviceGray"},"Font"=>dictionary! {"A"=>font}
        }});
        let glyph = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
        let inherited = dictionary! {"Subtype"=>"Type3","CharProcs"=>dictionary! {"Glyph"=>glyph}};
        let b = doc.add_object(dictionary! {"Resources"=>dictionary! {
            "ColorSpace"=>names,"XObject"=>dictionary! {"Photo"=>image},
            "Font"=>dictionary! {"B"=>inherited}
        }});
        let (uses, glyphs) = reachable(&doc, &[a, b]).unwrap();
        let ink = Object::from("Ink");
        assert_eq!(uses[&image].len(), 2);
        assert!(supported(&doc, &ink, &uses[&image]));
        assert!(supported(&doc, &ink, &uses[&glyph]));
        assert_eq!(glyphs, HashSet::from([glyph]));
        let c = doc.add_object(dictionary! {"Resources"=>dictionary! {
            "ColorSpace"=>dictionary! {"Ink"=>"DeviceGray"},
            "XObject"=>dictionary! {"Photo"=>image}
        }});
        let (mixed, _) = reachable(&doc, &[a, b, c]).unwrap();
        assert!(!supported(&doc, &ink, &mixed[&image]));
        assert!(matches!(
            collect(&doc, &[a, b, c], 8),
            Err(ColorizerError::BudgetExhausted(_))
        ));
    }
}
