//! A case insensitive string for comparison and hasing.

use std::hash::{Hash, Hasher};

use oxc_str::Str;

/// A string that compares and hashes case-insensitively within the ASCII range.
#[derive(Clone, Copy, Debug)]
pub struct StrCaseInsensitive<'a>(&'a str);

impl<'a> StrCaseInsensitive<'a> {
    /// Build a [`StrCaseInsensitive`].
    pub const fn new(str: &'a str) -> Self {
        Self(str)
    }

    /// Returns the contained slice.
    pub const fn as_str(&self) -> &'a str {
        self.0
    }
}

impl Eq for StrCaseInsensitive<'_> {}
impl PartialEq for StrCaseInsensitive<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(other.0)
    }
}
impl PartialEq<str> for StrCaseInsensitive<'_> {
    fn eq(&self, other: &str) -> bool {
        self.0.eq_ignore_ascii_case(other)
    }
}
impl PartialEq<&str> for StrCaseInsensitive<'_> {
    fn eq(&self, other: &&str) -> bool {
        self.0.eq_ignore_ascii_case(other)
    }
}

impl Hash for StrCaseInsensitive<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // Strings that are equal lowercase to the same bytes, and so are chunked and hashed the same.
        let mut buf = [0u8; 32];
        for chunk in self.0.as_bytes().chunks(buf.len()) {
            let lowercase = &mut buf[..chunk.len()];
            lowercase.copy_from_slice(chunk);
            lowercase.make_ascii_lowercase();
            state.write(lowercase);
        }
        state.write_u8(0xff);
    }
}

impl<'a> From<&'a str> for StrCaseInsensitive<'a> {
    fn from(str: &'a str) -> Self {
        Self(str)
    }
}
impl<'a> From<Str<'a>> for StrCaseInsensitive<'a> {
    fn from(str: Str<'a>) -> Self {
        Self(str.as_str())
    }
}

#[cfg(test)]
mod test {
    use std::collections::{HashMap, HashSet};

    use super::*;

    #[test]
    fn partial_eq() {
        assert_eq!(
            StrCaseInsensitive::new("DiV"),
            StrCaseInsensitive::new("dIv")
        );
        assert_eq!(StrCaseInsensitive::new("DiV"), "div");
        assert_eq!(StrCaseInsensitive::new("É"), StrCaseInsensitive::new("É"));

        assert_ne!(
            StrCaseInsensitive::new("div"),
            StrCaseInsensitive::new("divs")
        );
        assert_ne!(StrCaseInsensitive::new("é"), StrCaseInsensitive::new("É"));
    }

    #[test]
    fn hash() {
        let mut set = HashSet::new();
        for name in ["div", "DIV", "Div", "span", "SPAN", "x-Foo", "X-FOO"] {
            set.insert(StrCaseInsensitive::new(name));
        }
        assert_eq!(set.len(), 3);

        let mut map = HashMap::new();
        map.insert(StrCaseInsensitive::new("Content-Type"), 1);
        assert_eq!(map.get(&StrCaseInsensitive::new("content-type")), Some(&1));
    }
}
