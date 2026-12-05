//! HTML character references.

use oxc_allocator::GetAllocator;
use web_atoms::{C1_REPLACEMENTS, NAMED_ENTITIES};

use crate::ast::EscapedStr;

/// The longest name, with its `;`: `CounterClockwiseContourIntegral;`.
const MAX_NAME_LEN: usize = 32;

/// Where the is found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Context {
    /// Text node.
    Text,
    /// Attribute value.
    Attribute,
    /// `script` or `style`.
    Raw,
}

/// Escape orphaned `\r` and entity references.
pub fn decode<'a>(
    raw: &'a str,
    skip: usize,
    context: Context,
    scratch: &mut String,
    allocator: &impl GetAllocator<'a>,
) -> EscapedStr<'a> {
    let body = &raw[skip..];
    let bytes = body.as_bytes();
    let find = |from: usize| -> Option<usize> {
        if context == Context::Raw {
            crate::simd::find::<true, _>(&bytes[from..], [b'\r'])
        } else {
            crate::simd::find::<true, _>(&bytes[from..], [b'&', b'\r'])
        }
        .map(|i| from + i)
    };

    scratch.clear();
    let mut pos = 0;
    let mut changed = false;
    while let Some(mut next_pos) = find(pos) {
        if bytes[next_pos] == b'\r' {
            // 2.1 Insert newline after dangling return
            scratch.push_str(&body[pos..next_pos]);
            if bytes.get(next_pos + 1) == Some(&b'\n') {
                next_pos += 1;
            }
            scratch.push('\n');
        } else if let Some((len, value)) = reference(&body[pos + 1..], context) {
            // 2.2 Insert reference after `&`
            scratch.push_str(&body[pos..next_pos]);
            match value {
                Value::Named(first, second) => {
                    scratch.extend(char::from_u32(first));
                    if second != 0 {
                        scratch.extend(char::from_u32(second));
                    }
                }
                Value::Char(c) => scratch.push(c),
            }
            next_pos += 1 + len;
        } else {
            // 2.3 A `&` that starts no reference is text
            pos = next_pos + 1;
            continue;
        }
        pos = next_pos;
        changed = true;
    }
    if !changed {
        return EscapedStr::new(raw, body);
    }
    scratch.push_str(&body[pos..]);
    EscapedStr::new_in(raw, scratch.as_str(), allocator)
}

enum Value {
    /// A named reference: one code point, or two (`&NotEqualTilde;`).
    Named(u32, u32),
    Char(char),
}

/// Returns the reference length and the character referred to by the reference.
fn reference(rest: &str, context: Context) -> Option<(usize, Value)> {
    let bytes = rest.as_bytes();
    if bytes.first() == Some(&b'#') {
        numeric(bytes)
    } else {
        named(rest, context)
    }
}

/// `#...;` or `#x...;`
fn numeric(bytes: &[u8]) -> Option<(usize, Value)> {
    let (radix, start) = match bytes.get(1) {
        Some(b'x' | b'X') => (16, 2),
        _ => (10, 1),
    };
    let mut i = start;
    let mut code = 0u32;
    while let Some(digit) = bytes.get(i).and_then(|&b| (b as char).to_digit(radix)) {
        code = code
            .saturating_mul(radix)
            .saturating_add(digit)
            .min(0x11_0000);
        i += 1;
    }
    if i == start {
        return None;
    }
    if bytes.get(i) == Some(&b';') {
        i += 1;
    }
    Some((i, Value::Char(numeric_char(code))))
}

/// Returns code as a char.
///
/// Invalid codepoints are replaced with the replacement character `FFFD`.
/// Any C1 controls are replaced with their appropriate replacement.
fn numeric_char(code: u32) -> char {
    match code {
        0 => '\u{FFFD}',
        0x80..=0x9F => C1_REPLACEMENTS[(code - 0x80) as usize]
            .or_else(|| char::from_u32(code))
            .unwrap_or('\u{FFFD}'),
        _ => char::from_u32(code).unwrap_or('\u{FFFD}'),
    }
}

/// Returns a named entity with it's matching HTML replacement.
fn named(rest: &str, context: Context) -> Option<(usize, Value)> {
    let bytes = rest.as_bytes();
    let mut best = None;
    // TODO: Use 32-width simd to find end of alphanumeric
    for len in 1..=bytes.len().min(MAX_NAME_LEN) {
        let last = bytes[len - 1];
        if !(last.is_ascii_alphanumeric() || last == b';') {
            break;
        }
        // Every byte so far is ASCII, so `len` is on a char boundary
        match NAMED_ENTITIES.get(&rest[..len]) {
            None => break,
            Some(&(0, 0)) => {}
            Some(&(first, second)) => best = Some((len, last, first, second)),
        }
        // TODO: should only break when empty or matched?
        if last == b';' {
            break;
        }
    }
    let (len, last, first, second) = best?;
    // In an attribute `&copy=1` and `&copyx` are text, which keeps URLs like `?a=1&copy=2`
    if context == Context::Attribute
        && last != b';'
        && bytes
            .get(len)
            .is_some_and(|&b| b == b'=' || b.is_ascii_alphanumeric())
    {
        return None;
    }
    Some((len, Value::Named(first, second)))
}

#[cfg(test)]
mod test {
    use oxc_allocator::Allocator;

    use super::*;

    fn decoded(raw: &str, context: Context) -> String {
        let allocator = Allocator::new();
        let mut scratch = String::new();
        decode(raw, 0, context, &mut scratch, &&allocator)
            .as_str()
            .to_string()
    }

    #[test]
    fn named_references() {
        let text = |raw| decoded(raw, Context::Text);
        assert_eq!(text("a &amp; b &lt;&gt; &quot;&apos;"), "a & b <> \"'");
        assert_eq!(text("&AMP;&Aacute;&NotEqualTilde;&bsol;"), "&Á≂̸\\");
        // legacy names work without `;`, and the longest wins
        assert_eq!(text("&amp &copy 1 &notin; &notit;"), "& © 1 ∉ ¬it;");
        // not references
        assert_eq!(
            text("AT&T &bogus; & &; &#; &#x; &ampersand"),
            "AT&T &bogus; & &; &#; &#x; &ersand"
        );
    }

    #[test]
    fn legacy_names_in_attributes() {
        let attribute = |raw| decoded(raw, Context::Attribute);
        assert_eq!(
            attribute("?a=1&copy=2&amp=3&not=4"),
            "?a=1&copy=2&amp=3&not=4"
        );
        assert_eq!(attribute("&copyx &copy; &copy"), "&copyx © ©");
        assert_eq!(attribute("&notit; &notin;"), "&notit; ∉");
    }

    #[test]
    fn numeric_references() {
        let text = |raw| decoded(raw, Context::Text);
        assert_eq!(text("&#65;&#x41;&#X41;&#65"), "AAAA");
        assert_eq!(text("&#128512;&#x1F600;"), "😀😀");
        // Windows-1252 for the C1 controls
        assert_eq!(text("&#128;&#x93;&#x81;"), "€\u{201C}\u{81}");
        // invalid: NUL, surrogates, out of range
        assert_eq!(
            text("&#0;&#xD800;&#x110000;&#99999999999999;"),
            "\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}"
        );
        // a numeric `\r` is a character reference, not a line break
        assert_eq!(text("&#13;"), "\r");
    }

    #[test]
    fn raw_text_has_no_references() {
        assert_eq!(
            decoded("a &amp; b\r\n&#65;", Context::Raw),
            "a &amp; b\n&#65;"
        );
    }

    #[test]
    fn line_breaks() {
        assert_eq!(decoded("a\r\nb\rc\nd", Context::Text), "a\nb\nc\nd");
    }

    #[test]
    fn borrows_when_unchanged() {
        let allocator = Allocator::new();
        let mut scratch = String::new();
        let source = "AT&T &bogus; plain";
        let value = decode(source, 0, Context::Text, &mut scratch, &&allocator);
        assert!(std::ptr::eq(value.as_str(), source));
    }

    #[test]
    fn every_name_decodes() {
        let mut count = 0;
        for (key, &(first, second)) in NAMED_ENTITIES.entries() {
            if (first, second) == (0, 0) {
                continue; // a prefix of a name
            }
            count += 1;
            let mut expected = String::new();
            expected.extend(char::from_u32(first));
            expected.extend(char::from_u32(second).filter(|_| second != 0));
            assert_eq!(
                decoded(&format!("&{key}"), Context::Text),
                expected,
                "{key}"
            );
        }
        // 2125 names with a `;`, and 106 legacy ones without
        assert_eq!(count, 2231);
    }
}
