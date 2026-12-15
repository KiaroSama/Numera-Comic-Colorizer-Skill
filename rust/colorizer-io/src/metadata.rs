use crate::invalid;
use colorizer_ir::{ChapterMetadata, ColorizerError, ColorizerResult, Project};
use std::collections::HashSet;

pub(crate) const NAME: &str = "ComicInfo.xml";
pub(crate) const MAX_BYTES: u64 = 256 << 10;
pub(crate) const RTL: &str = "YesAndRightToLeft";

pub(crate) fn is_comic_info(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    parts.next().is_some_and(|n| n.eq_ignore_ascii_case(NAME))
        && !parts.any(|p| {
            p.starts_with('.')
                || p.eq_ignore_ascii_case("__MACOSX")
                || p.eq_ignore_ascii_case("META-INF")
        })
}

pub(crate) fn check_size(size: u64) -> ColorizerResult<()> {
    if size > MAX_BYTES {
        return Err(ColorizerError::BudgetExhausted(
            "ComicInfo.xml exceeds 256 KiB. Shorten the metadata and retry.".into(),
        ));
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct ComicInfo {
    pub(crate) chapter: ChapterMetadata,
    page_count: Option<String>,
    black_and_white: Option<String>,
}

impl ComicInfo {
    fn field(&mut self, tag: &str) -> Option<&mut Option<String>> {
        let m = &mut self.chapter;
        Some(match tag {
            "Title" => &mut m.title,
            "Series" => &mut m.series,
            "Number" => &mut m.number,
            "Volume" => &mut m.volume,
            "Summary" => &mut m.summary,
            "Writer" => &mut m.writer,
            "Penciller" => &mut m.penciller,
            "Colorist" => &mut m.colorist,
            "LanguageISO" => &mut m.language_iso,
            "Manga" => &mut m.manga,
            "PageCount" => &mut self.page_count,
            "BlackAndWhite" => &mut self.black_and_white,
            _ => return None,
        })
    }
}

fn malformed() -> ColorizerError {
    invalid("Invalid ComicInfo.xml. Correct the XML 1.0 markup, save as UTF-8 and retry.")
}

fn xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

fn xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

fn entity(name: &str) -> ColorizerResult<char> {
    let number = |digits: &str, base| {
        (!digits.is_empty()
            && digits.bytes().all(|d| match base {
                10 => d.is_ascii_digit(),
                _ => d.is_ascii_hexdigit(),
            }))
        .then(|| {
            u32::from_str_radix(digits, base)
                .ok()
                .and_then(char::from_u32)
        })
        .flatten()
        .filter(|&c| xml_char(c))
        .ok_or_else(malformed)
    };
    match name {
        "amp" => Ok('&'),
        "lt" => Ok('<'),
        "gt" => Ok('>'),
        "quot" => Ok('"'),
        "apos" => Ok('\''),
        _ if name.starts_with("#x") => number(&name[2..], 16),
        _ if name.starts_with('#') => number(&name[1..], 10),
        _ => Err(malformed()),
    }
}

fn text(mut value: &str, out: &mut String) -> ColorizerResult<()> {
    while let Some((prefix, tail)) = value.split_once('&') {
        out.push_str(prefix);
        let (reference, rest) = tail.split_once(';').ok_or_else(malformed)?;
        out.push(entity(reference)?);
        value = rest;
    }
    out.push_str(value);
    Ok(())
}

fn name_start(c: char) -> bool {
    matches!(c, ':' | '_' | 'a'..='z' | 'A'..='Z' | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}'
        | '\u{F8}'..='\u{2FF}' | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}'
        | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}')
}

fn name(input: &str) -> ColorizerResult<(&str, &str)> {
    if !input.starts_with(name_start) {
        return Err(malformed());
    }
    let end = input.find(|c| {
        !name_start(c) && !matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
    });
    Ok(input.split_at(end.unwrap_or(input.len())))
}

fn quoted_value(tail: &str) -> ColorizerResult<(&str, &str)> {
    let tail = tail
        .trim_start_matches(xml_space)
        .strip_prefix('=')
        .ok_or_else(malformed)?
        .trim_start_matches(xml_space);
    let quote = tail
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"'))
        .ok_or_else(malformed)?;
    tail[1..].split_once(quote).ok_or_else(malformed)
}

// XMLDecl is ordered and has no entity expansion, unlike ordinary attributes.
fn declaration(mut rest: &str, ascii: bool) -> ColorizerResult<()> {
    let mut version = false;
    let mut encoding = false;
    let mut standalone = false;
    while !rest.is_empty() {
        let input = rest.trim_start_matches(xml_space);
        if input.is_empty() {
            break;
        }
        if input.len() == rest.len() {
            return Err(malformed());
        }
        let (key, tail) = name(input)?;
        let (value, next) = quoted_value(tail)?;
        match key {
            "version" if !version && value == "1.0" => version = true,
            "encoding" if version && !encoding && !standalone => {
                if !(value.eq_ignore_ascii_case("UTF-8")
                    || value.eq_ignore_ascii_case("UTF8")
                    || ascii && value.eq_ignore_ascii_case("US-ASCII"))
                {
                    return Err(invalid(
                        "ComicInfo.xml encoding does not match the input. Save as UTF-8, update the declaration and retry.",
                    ));
                }
                encoding = true;
            }
            "standalone" if version && !standalone && matches!(value, "yes" | "no") => {
                standalone = true
            }
            _ => return Err(malformed()),
        }
        rest = next;
    }
    if !version {
        return Err(malformed());
    }
    Ok(())
}

fn start_tag(mut rest: &str) -> ColorizerResult<(bool, &str)> {
    let mut attrs = HashSet::new();
    loop {
        let input = rest.trim_start_matches(xml_space);
        if let Some(tail) = input.strip_prefix('>') {
            return Ok((false, tail));
        }
        if let Some(tail) = input.strip_prefix("/>") {
            return Ok((true, tail));
        }
        if rest.len() == input.len() {
            return Err(malformed());
        }
        let (attr, tail) = name(input)?;
        if !attrs.insert(attr) {
            return Err(malformed());
        }
        let (value, next) = quoted_value(tail)?;
        if value.contains('<') {
            return Err(malformed());
        }
        text(value, &mut String::new())?;
        rest = next;
    }
}

pub(crate) fn parse(bytes: &[u8]) -> ColorizerResult<ComicInfo> {
    check_size(bytes.len() as u64)?;
    let input = std::str::from_utf8(bytes).map_err(|_| malformed())?;
    let input = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    if !input.chars().all(xml_char) {
        return Err(malformed());
    }
    let normalized;
    let mut input = if input.contains('\r') {
        normalized = input.replace("\r\n", "\n").replace('\r', "\n");
        normalized.as_str()
    } else {
        input
    };
    let (mut stack, mut found_root) = (Vec::new(), false);
    let (mut info, mut value) = (ComicInfo::default(), String::new());
    let mut declaration_allowed = true;
    while !input.is_empty() {
        let field = if stack.len() == 2 {
            info.field(stack[1])
        } else {
            None
        };
        if let Some(comment) = input.strip_prefix("<!--") {
            let (body, rest) = comment.split_once("-->").ok_or_else(malformed)?;
            if body.contains("--") || body.ends_with('-') {
                return Err(malformed());
            }
            input = rest;
        } else if let Some(data) = input.strip_prefix("<![CDATA[") {
            let (body, rest) = data.split_once("]]>").ok_or_else(malformed)?;
            if stack.is_empty() {
                return Err(malformed());
            }
            if field.is_some() {
                value.push_str(body);
            }
            input = rest;
        } else if let Some(pi) = input.strip_prefix("<?") {
            let (body, rest) = pi.split_once("?>").ok_or_else(malformed)?;
            let (target, tail) = name(body)?;
            if target.eq_ignore_ascii_case("xml") {
                if target != "xml" || !declaration_allowed {
                    return Err(malformed());
                }
                declaration(tail, bytes.is_ascii())?;
            } else if !tail.is_empty() && !tail.starts_with(xml_space) {
                return Err(malformed());
            }
            input = rest;
        } else if let Some(close) = input.strip_prefix("</") {
            let (tag, tail) = name(close)?;
            if stack.pop() != Some(tag) {
                return Err(malformed());
            }
            if let Some(field) = field {
                *field = Some(std::mem::take(&mut value));
            }
            input = tail
                .trim_start_matches(xml_space)
                .strip_prefix('>')
                .ok_or_else(malformed)?;
        } else if let Some(open) = input.strip_prefix('<') {
            // DTDs and entity declarations cannot pass the XML-name check.
            let (tag, tail) = name(open)?;
            if field.is_some() || stack.len() == 64 {
                return Err(malformed());
            }
            if stack.is_empty() {
                if found_root || tag != "ComicInfo" {
                    return Err(malformed());
                }
                found_root = true;
            }
            let (empty, rest) = start_tag(tail)?;
            if stack.len() == 1
                && let Some(field) = info.field(tag)
            {
                if field.is_some() {
                    return Err(malformed());
                }
                if empty {
                    *field = Some(String::new());
                }
            }
            if !empty {
                stack.push(tag);
            }
            input = rest;
        } else {
            let (body, rest) = input.split_at(input.find('<').unwrap_or(input.len()));
            if body.contains("]]>") {
                return Err(malformed());
            }
            if stack.is_empty() {
                if !body.chars().all(xml_space) {
                    return Err(malformed());
                }
            } else if field.is_some() {
                text(body, &mut value)?;
            } else {
                text(body, &mut String::new())?;
            }
            input = rest;
        }
        declaration_allowed = false;
    }
    if !found_root || !stack.is_empty() {
        return Err(malformed());
    }
    Ok(info)
}

pub(crate) fn import(bytes: &[u8]) -> ColorizerResult<Option<ChapterMetadata>> {
    // An empty placeholder was treated as an ignored sidecar before metadata support.
    check_size(bytes.len() as u64)?;
    if bytes
        .strip_prefix(b"\xEF\xBB\xBF")
        .unwrap_or(bytes)
        .iter()
        .all(|&b| xml_space(char::from(b)))
    {
        Ok(None)
    } else {
        Ok(Some(parse(bytes)?.chapter))
    }
}

fn export_chapter(project: &Project) -> Option<ChapterMetadata> {
    let rtl = project.reading_direction.as_deref() == Some("right-to-left");
    let mut chapter = match &project.source_spec.chapter_metadata {
        Some(chapter) => chapter.clone(),
        None if rtl => ChapterMetadata::default(),
        None => return None,
    };
    if rtl {
        chapter.manga = Some(RTL.into());
    } else if chapter
        .manga
        .as_deref()
        .is_some_and(|value| value.trim() == RTL)
    {
        chapter.manga = Some("Yes".into());
    }
    Some(chapter)
}

fn element(xml: &mut String, tag: &str, value: &str) -> ColorizerResult<()> {
    xml.push_str("  <");
    xml.push_str(tag);
    xml.push('>');
    for c in value.chars() {
        match c {
            '&' => xml.push_str("&amp;"),
            '<' => xml.push_str("&lt;"),
            '>' => xml.push_str("&gt;"),
            '"' => xml.push_str("&quot;"),
            '\'' => xml.push_str("&apos;"),
            '\r' => xml.push_str("&#13;"),
            c if xml_char(c) => xml.push(c),
            _ => return Err(malformed()),
        }
        check_size(xml.len() as u64)?;
    }
    xml.push_str("</");
    xml.push_str(tag);
    xml.push_str(">\n");
    Ok(())
}

pub(crate) fn export(project: &Project) -> ColorizerResult<Option<String>> {
    let Some(chapter) = export_chapter(project) else {
        return Ok(None);
    };
    let count = project.pages.len().to_string();
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ComicInfo>\n");
    for (tag, value) in [
        ("Title", chapter.title.as_deref()),
        ("Series", chapter.series.as_deref()),
        ("Number", chapter.number.as_deref()),
        ("Volume", chapter.volume.as_deref()),
        ("Summary", chapter.summary.as_deref()),
        ("Writer", chapter.writer.as_deref()),
        ("Penciller", chapter.penciller.as_deref()),
        ("Colorist", chapter.colorist.as_deref()),
        ("PageCount", Some(count.as_str())),
        ("LanguageISO", chapter.language_iso.as_deref()),
        ("BlackAndWhite", Some("No")),
        ("Manga", chapter.manga.as_deref()),
    ] {
        if let Some(value) = value {
            element(&mut xml, tag, value)?;
        }
    }
    xml.push_str("</ComicInfo>\n");
    check_size(xml.len() as u64)?;
    Ok(Some(xml))
}

pub(crate) fn expected(project: &Project) -> bool {
    project.source_spec.chapter_metadata.is_some()
        || project.reading_direction.as_deref() == Some("right-to-left")
}

pub(crate) fn verify(project: &Project, bytes: &[u8]) -> ColorizerResult<()> {
    let info = parse(bytes)?;
    if Some(info.chapter) != export_chapter(project)
        || info.black_and_white.as_deref() != Some("No")
        || info.page_count.as_deref() != Some(project.pages.len().to_string().as_str())
    {
        return Err(invalid(
            "ComicInfo.xml differs from approved chapter metadata",
        ));
    }
    Ok(())
}
