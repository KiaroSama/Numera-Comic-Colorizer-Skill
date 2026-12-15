//! The PDF renderer has its own JPEG decoder. Normalize only the split scans
//! it cannot render reliably. Append replacements to a temporary render copy.
use crate::{
    export::zlib,
    images::{MAX_INPUT, MAX_PAGE_BYTES},
    invalid,
};
use colorizer_ir::{ColorizerError, ColorizerResult};
use lopdf::{
    Dictionary, Document, IncrementalDocument, Object, ObjectId, Stream, content::Content,
};
use std::{
    borrow::Cow,
    collections::HashSet,
    io::{self, Write},
};

const CONTENT_LIMIT: usize = 16 << 20;

fn bad(error: impl std::fmt::Display) -> ColorizerError {
    invalid(format!("PDF image: {error}"))
}

fn field<'a>(
    doc: &'a Document,
    dict: &'a Dictionary,
    short: &[u8],
    long: &[u8],
) -> Option<&'a Object> {
    dict.get_deref(short, doc)
        .or_else(|_| dict.get_deref(long, doc))
        .ok()
}

fn resolved<'a>(doc: &'a Document, obj: &'a Object) -> ColorizerResult<&'a Object> {
    doc.dereference(obj).map(|(_, value)| value).map_err(bad)
}

// Decode any wrapper filters without sending the final DCT stream to lopdf.
fn replacement(doc: &Document, stream: &Stream, inline: bool) -> ColorizerResult<Option<Stream>> {
    let get = |short: &[u8], long: &[u8]| field(doc, &stream.dict, short, long);
    let Some(filter) = get(b"F", b"Filter") else {
        return Ok(None);
    };
    let filters = match filter {
        Object::Array(list) => list.as_slice(),
        _ => std::slice::from_ref(filter),
    };
    let Some((last, prefix)) = filters.split_last() else {
        return Ok(None);
    };
    if !matches!(resolved(doc, last)?.as_name(), Ok(b"DCTDecode" | b"DCT")) {
        return Ok(None);
    }
    let params = get(b"DP", b"DecodeParms");
    let last_params = match params {
        Some(Object::Array(list)) => list
            .get(prefix.len())
            .map(|o| resolved(doc, o))
            .transpose()?,
        value => value,
    };
    let transform = last_params
        .and_then(|o| o.as_dict().ok())
        .and_then(|d| d.get_deref(b"ColorTransform", doc).ok())
        .map(Object::as_i64)
        .transpose()
        .map_err(bad)?;
    let jpeg = if prefix.is_empty() {
        Cow::Borrowed(stream.content.as_slice())
    } else {
        let mut wrapper = stream.clone();
        let chain = prefix
            .iter()
            .map(|o| resolved(doc, o).cloned())
            .collect::<ColorizerResult<Vec<_>>>()?;
        wrapper.dict.set("Filter", chain);
        wrapper.dict.remove(b"DecodeParms");
        if let Some(Object::Array(list)) = params {
            let prefix_params = list
                .iter()
                .take(prefix.len())
                .map(|o| resolved(doc, o).cloned())
                .collect::<ColorizerResult<Vec<_>>>()?;
            wrapper.dict.set("DecodeParms", prefix_params);
        }
        Cow::Owned(
            wrapper
                .decompressed_content_with_limit(MAX_PAGE_BYTES as usize)
                .map_err(bad)?,
        )
    };
    let dimension = |short: &[u8], long: &[u8]| {
        get(short, long)
            .and_then(|v| v.as_i64().ok())
            .and_then(|v| u32::try_from(v).ok())
            .ok_or_else(|| bad("missing JPEG dimensions"))
    };
    let size = (dimension(b"W", b"Width")?, dimension(b"H", b"Height")?);
    let Some(samples) = colorizer_vision::still::split_pdf_jpeg(&jpeg, size, transform)? else {
        return Ok(None);
    };
    let color = get(b"CS", b"ColorSpace");
    let rgb = match color {
        Some(Object::Name(n)) => matches!(n.as_slice(), b"RGB" | b"DeviceRGB"),
        Some(Object::Array(items)) => match items.as_slice() {
            [kind, profile] if resolved(doc, kind)?.as_name().ok() == Some(b"ICCBased") => {
                resolved(doc, profile)?
                    .as_stream()
                    .ok()
                    .and_then(|p| p.dict.get_deref(b"N", doc).ok())
                    .and_then(|v| v.as_i64().ok())
                    == Some(3)
            }
            [kind, _] => resolved(doc, kind)?.as_name().ok() == Some(b"CalRGB"),
            _ => false,
        },
        _ => false,
    };
    if !rgb || dimension(b"BPC", b"BitsPerComponent")? != 8 {
        return Err(bad(
            "unsupported separate-scan JPEG color space. Export an 8-bit RGB PDF and retry.",
        ));
    }
    let mut dict = stream.dict.clone();
    for key in [b"F".as_slice(), b"Filter", b"DP", b"DecodeParms"] {
        dict.remove(key);
    }
    let data = zlib(&samples)?;
    if inline {
        // An EI token in arbitrary binary data can look like an inline terminator.
        dict.set(
            "Filter",
            vec![Object::from("ASCIIHexDecode"), Object::from("FlateDecode")],
        );
        Ok(Some(Stream::new(dict, ascii_hex(&data)?)))
    } else {
        dict.set("Filter", "FlateDecode");
        Ok(Some(Stream::new(dict, data)))
    }
}

fn ascii_hex(data: &[u8]) -> ColorizerResult<Vec<u8>> {
    if data.len() >= CONTENT_LIMIT / 2 {
        return Err(bad("inline image exceeds the page content limit"));
    }
    const HEX: &[u8] = b"0123456789ABCDEF";
    let mut encoded = Vec::with_capacity(data.len() * 2 + 1);
    for &byte in data {
        encoded.extend([HEX[(byte >> 4) as usize], HEX[(byte & 15) as usize]]);
    }
    encoded.push(b'>');
    Ok(encoded)
}

fn inline_images(doc: &Document, stream: &Stream) -> ColorizerResult<Option<Stream>> {
    let content = stream
        .get_plain_content_with_limit(CONTENT_LIMIT)
        .map_err(bad)?;
    if !content.windows(2).any(|w| w == b"BI") || !content.windows(3).any(|w| w == b"DCT") {
        return Ok(None);
    }
    let mut commands = Content::decode_strict(&content).map_err(bad)?;
    let mut changed = false;
    let mut incomplete = false;
    let mut size = content.len();
    for op in &mut commands.operations {
        if op.operator != "BI" {
            continue;
        }
        let [Object::Stream(image)] = op.operands.as_mut_slice() else {
            incomplete = true;
            continue;
        };
        if let Some(fixed) = replacement(doc, image, true)? {
            size = size
                .saturating_sub(image.content.len())
                .saturating_add(fixed.content.len());
            if size > CONTENT_LIMIT {
                return Err(bad("expanded inline image exceeds content limit"));
            }
            *image = fixed;
            changed = true;
        }
    }
    if !changed {
        return Ok(None);
    }
    if incomplete {
        return Err(bad("cannot preserve all inline images"));
    }
    let encoded = commands.encode().map_err(bad)?;
    if encoded.len() > CONTENT_LIMIT {
        return Err(bad("page content exceeds limit"));
    }
    let mut out = Stream::new(stream.dict.clone(), Vec::new());
    out.set_plain_content(encoded);
    Ok(Some(out))
}

struct RenderBuffer(Vec<u8>);
impl Write for RenderBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.0.len().saturating_add(bytes.len()) > MAX_INPUT as usize {
            return Err(io::Error::other(
                "PDF rendering copy exceeds the input limit",
            ));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn render_copy(
    bytes: Vec<u8>,
    doc: Document,
    pages: &[ObjectId],
) -> ColorizerResult<Vec<u8>> {
    let contents: HashSet<_> = pages
        .iter()
        .flat_map(|&id| doc.get_page_contents(id))
        .collect();
    let resources = super::resources::reachable(&doc, pages)?;
    let mut changes = Vec::new();
    let mut size = bytes.len();
    for (&id, object) in &doc.objects {
        if !contents.contains(&id) && !resources.contains(&id) {
            continue;
        }
        let Object::Stream(stream) = object else {
            continue;
        };
        let subtype = stream
            .dict
            .get_deref(b"Subtype", &doc)
            .and_then(Object::as_name)
            .ok();
        let update = if subtype == Some(b"Image") {
            replacement(&doc, stream, false)?
        } else if contents.contains(&id) || subtype == Some(b"Form") {
            inline_images(&doc, stream)?
        } else {
            None
        };
        if let Some(fixed) = update {
            size = size.saturating_add(fixed.content.len());
            if size > MAX_INPUT as usize {
                return Err(ColorizerError::BudgetExhausted("PDF render copy".into()));
            }
            changes.push((id, fixed));
        }
    }
    if changes.is_empty() {
        return Ok(bytes);
    }
    let mut patch = IncrementalDocument::create_from(bytes, doc);
    for (id, stream) in changes {
        patch.new_document.set_object(id, stream);
    }
    let mut buffer = RenderBuffer(Vec::with_capacity(size));
    patch.save_to(&mut buffer).map_err(bad)?;
    Ok(buffer.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    #[test]
    fn an_unparsed_inline_image_only_blocks_a_rewrite() {
        let doc = Document::new();
        let mut bytes = b"% DCT\nBI /W 8 /H 1 /F /CCF ID abc EI\n".to_vec();
        let stream = Stream::new(dictionary! {}, bytes.clone());
        assert!(inline_images(&doc, &stream).unwrap().is_none());
        bytes.extend_from_slice(b"BI /W 16 /H 16 /CS /RGB /BPC 8 /F /DCT ID ");
        bytes.extend_from_slice(include_bytes!(
            "../../../../tests/fixtures/rasters/split-green.jpg"
        ));
        bytes.extend_from_slice(b" EI\n");
        let stream = Stream::new(dictionary! {}, bytes);
        let result = inline_images(&doc, &stream);
        assert!(matches!(result, Err(error) if error.to_string().contains("cannot preserve")));
    }
}
