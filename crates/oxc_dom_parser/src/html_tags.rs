//! HTML tag data.
//!
//! Adapted from `oxc-htmlish-parser` (MIT, <https://github.com/oxc-project/oxc-htmlish-parser>),
//! `crates/oxc_htmlish_parser/src/parser/tags.rs`.

/// What the content of an element is read as.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Content {
    /// Markup and text.
    #[default]
    Normal,
    /// Raw text up to the end tag (`script`, `style`).
    Raw,
    /// Raw text up to the end tag, where character references would apply (`textarea`, `title`).
    Escapable,
}

/// The namespace an element is created in.
// TODO: Create something that can be shared by this an oxvg_collections, e.g. via `repr(u8)`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Namespace {
    Html,
    Svg,
    MathMl,
}

impl Namespace {
    pub const fn uri(self) -> &'static str {
        match self {
            Self::Html => "http://www.w3.org/1999/xhtml",
            Self::Svg => "http://www.w3.org/2000/svg",
            Self::MathMl => "http://www.w3.org/1998/Math/MathML",
        }
    }
}

/// The void element's names.
macro_rules! void_names {
    () => {
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    };
}

/// What the table says about one element.
// TODO: bitflag?
#[derive(Clone, Copy, Default)]
pub struct Tag {
    pub void: bool,
    pub content: Content,
    /// HTML drops a line break right after the start tag.
    pub ignores_first_lf: bool,
    /// An ancestor's end tag may close it implicitly.
    pub closed_by_parent: bool,
    /// Start tags that close it when opened right inside it.
    // TODO: should this be case insensitive?
    pub closed_by: &'static [&'static str],
}

/// Get tag information for a tag name.
pub fn html(lowercase: &str) -> Tag {
    // Elements that auto-close a `p` tag.
    const P_CLOSERS: &[&str] = &[
        "address",
        "article",
        "aside",
        "blockquote",
        "div",
        "dl",
        "fieldset",
        "footer",
        "form",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "header",
        "hgroup",
        "hr",
        "main",
        "nav",
        "ol",
        "p",
        "pre",
        "section",
        "table",
        "ul",
    ];
    // Ruby elements.
    const RUBY: &[&str] = &["rb", "rt", "rtc", "rp"];

    let closes = |closed_by_parent, closed_by| Tag {
        closed_by_parent,
        closed_by,
        ..Tag::default()
    };
    match lowercase {
        void_names!() => Tag {
            void: true,
            ..Tag::default()
        },
        "script" | "style" => Tag {
            content: Content::Raw,
            ..Tag::default()
        },
        "textarea" => Tag {
            content: Content::Escapable,
            ignores_first_lf: true,
            ..Tag::default()
        },
        "title" => Tag {
            content: Content::Escapable,
            ..Tag::default()
        },
        "pre" | "listing" => Tag {
            ignores_first_lf: true,
            ..Tag::default()
        },
        // TODO: inline P_CLOSERS? It's only used once.
        "p" => closes(true, P_CLOSERS),
        "thead" => closes(false, &["tbody", "tfoot"]),
        "tbody" => closes(true, &["tbody", "tfoot"]),
        "tfoot" => closes(true, &["tbody"]),
        // Without the `tbody` WHATWG would insert, a row's group ends with it
        "tr" => closes(true, &["tr", "tbody", "tfoot"]),
        "td" | "th" => closes(true, &["td", "th"]),
        "li" => closes(true, &["li"]),
        "dt" => closes(false, &["dt", "dd"]),
        "dd" => closes(true, &["dt", "dd"]),
        // TODO: inline RUBY? It's only used once.
        "rb" | "rt" | "rp" => closes(true, RUBY),
        "rtc" => closes(true, &["rb", "rtc", "rp"]),
        "optgroup" => closes(true, &["optgroup", "hr"]),
        "option" => closes(true, &["option", "optgroup", "hr"]),
        // Not at what it cannot hold: pages put elements there before an explicit `</head>`
        "head" => closes(true, &["body"]),
        // Closed by what may follow them in a table
        "caption" | "colgroup" => closes(true, &["colgroup", "thead", "tbody", "tfoot", "tr"]),
        "body" => closes(true, &[]),
        _ => Tag::default(),
    }
}

/// Get tag information for a tag name base on namespace.
pub fn tag(lowercase: &str, namespace: Namespace) -> Tag {
    if namespace == Namespace::Html {
        html(lowercase)
    } else if matches!(lowercase, "title") {
        Tag {
            content: Content::Normal,
            ..Tag::default()
        }
    } else {
        Tag {
            content: html(lowercase).content,
            ..Tag::default()
        }
    }
}

/// Returns whether the tag fits the content-model of `head`.
pub fn is_head_content(lowercase: &str) -> bool {
    matches!(
        lowercase,
        "base"
            | "basefont"
            | "bgsound"
            | "link"
            | "meta"
            | "noframes"
            | "noscript"
            | "script"
            | "style"
            | "template"
            | "title"
    )
}

/// Returns the namespace of the element based on the current namespace.
pub fn namespace(lowercase: &str, inherited: Namespace) -> Namespace {
    match lowercase {
        "svg" => Namespace::Svg,
        "math" => Namespace::MathMl,
        _ => inherited,
    }
}

/// Returns the namespace of the child element based on the current namespace.
pub fn children_namespace(name: &str, namespace: Namespace) -> Namespace {
    if namespace == Namespace::Svg && name.eq_ignore_ascii_case("foreignObject") {
        Namespace::Html
    } else {
        namespace
    }
}

/// Lowercases `name` into `buf`.
/// Names longer than every table entry come back as `""`, which matches nothing.
// TODO: simd 16-bit wide precheck if there is any ascii uppercase
pub fn lowercase<'b>(name: &str, buf: &'b mut [u8; 16]) -> &'b str {
    let Some(buf) = buf.get_mut(..name.len()) else {
        return "";
    };
    buf.copy_from_slice(name.as_bytes());
    buf.make_ascii_lowercase();
    // ASCII lowercasing keeps the bytes valid UTF-8
    std::str::from_utf8(buf).unwrap_or("")
}
