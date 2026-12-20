use super::pdf_get;
use crate::{archive::MAX_PAGES, invalid};
use colorizer_ir::ColorizerResult;
use flate2::{Decompress, FlushDecompress, Status};
use lopdf::{Document, Object, ObjectId};
use std::collections::HashSet;

/// Reading to EOF alone can yield all the pixels of a stream whose trailing
/// checksum was cut off. Require an actual zlib end and no extra input.
pub(super) fn samples(data: &[u8], expected: &[u8]) -> ColorizerResult<()> {
    let mut decoder = Decompress::new(true);
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let offset = decoder.total_in() as usize;
        let start = decoder.total_out() as usize;
        let status = decoder
            .decompress(&data[offset..], &mut buffer, FlushDecompress::None)
            .map_err(|e| invalid(format!("invalid PDF image compression: {e}")))?;
        let end = decoder.total_out() as usize;
        let consumed = decoder.total_in() as usize;
        if expected.get(start..end) != Some(&buffer[..end - start]) {
            return Err(invalid("PDF decompressed pixels differ"));
        }
        if status == Status::StreamEnd {
            if consumed == data.len() && end == expected.len() {
                return Ok(());
            }
            return Err(invalid("PDF image stream length differs"));
        }
        if start == end && offset == consumed {
            return Err(invalid("incomplete PDF image stream or checksum"));
        }
    }
}

/// Count actual leaves, verify every backlink and use that same validated order
/// for the pixel comparisons. A page iterator alone can skip a malformed child.
pub(super) fn pages(doc: &Document) -> ColorizerResult<Vec<ObjectId>> {
    let root = pdf_get(
        pdf_get(doc.catalog())?
            .get(b"Pages")
            .and_then(Object::as_reference),
    )?;
    let mut tree = PageTree {
        doc,
        seen: HashSet::new(),
        leaves: Vec::new(),
    };
    tree.visit(root, None, 0)?;
    Ok(tree.leaves)
}

struct PageTree<'a> {
    doc: &'a Document,
    seen: HashSet<ObjectId>,
    leaves: Vec<ObjectId>,
}

impl PageTree<'_> {
    fn visit(
        &mut self,
        id: ObjectId,
        parent: Option<ObjectId>,
        depth: usize,
    ) -> ColorizerResult<()> {
        if depth >= 64 || !self.seen.insert(id) {
            return Err(invalid(
                "PDF page tree has a repeated or excessively deep child",
            ));
        }
        let doc = self.doc;
        let d = pdf_get(doc.get_dictionary(id))?;
        if let Some(expected) = parent {
            if pdf_get(d.get(b"Parent").and_then(Object::as_reference))? != expected {
                return Err(invalid("PDF page parent mismatch"));
            }
        } else if d.has(b"Parent") {
            return Err(invalid("PDF page tree root has a parent"));
        }
        match pdf_get(d.get_deref(b"Type", self.doc).and_then(Object::as_name))? {
            b"Page" if parent.is_some() => {
                if self.leaves.len() >= MAX_PAGES {
                    return Err(invalid("too many PDF pages"));
                }
                self.leaves.push(id);
            }
            b"Pages" => {
                let count = pdf_get(d.get_deref(b"Count", self.doc).and_then(Object::as_i64))?;
                let kids = pdf_get(d.get_deref(b"Kids", self.doc).and_then(Object::as_array))?;
                if !(1..=MAX_PAGES as i64).contains(&count)
                    || kids.is_empty()
                    || kids.len() > count as usize
                {
                    return Err(invalid("PDF page tree count is inconsistent"));
                }
                let initial = self.leaves.len();
                for kid in kids {
                    self.visit(pdf_get(kid.as_reference())?, Some(id), depth + 1)?;
                }
                if self.leaves.len() - initial != count as usize {
                    return Err(invalid("PDF page tree count differs from its pages"));
                }
            }
            _ => return Err(invalid("invalid PDF page tree node")),
        }
        Ok(())
    }
}
