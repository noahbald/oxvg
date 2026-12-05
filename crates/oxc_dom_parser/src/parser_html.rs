//! The HTML parser.
//!
//! The parser builds a tree similarly to `oxc-htmlish-parser` (MIT, <https://github.com/oxc-project/oxc-htmlish-parser>). It is not a fully featured parser:
//! - Documents errors are reported, but not self healing. The consumer is reponsible for reporting
//!   and/or self-healing.
//! - Missing elements are not inserted.
//!
//! The parser does inclue the following features:
//! - Character references and line-breaks will be replaced and normalised.

use oxc_allocator::{Allocator, Box, Vec};
use oxc_str::Str;

use crate::{
    Error, ErrorKind, MimeType, Parser, Span,
    ast::{
        Attribute, AttributeValue, CData, Comment, Doctype, Document, Element, EscapedStr,
        ExternalId, Name, Node, QualifiedName, Text, TextSpan,
    },
    error::{ParseResult, SourceError},
    html_entities::{self, Context},
    html_tags::{self, Content, Namespace, Tag},
    parser::{ParserState, text_before_suffix},
    scanner::{HTML, TokenKind, TokenTrait as _, Tokeniser, TokeniserTrait as _},
};

/// An open element and what implicit closing needs to know about it.
struct Open<'a> {
    element: Element<'a>,
    tag: Tag,
    /// It may go without an end tag when its parent's closes it
    /// (closed by its parent, or a `/>` HTML ignored: `<my-el />`).
    omittable: bool,
    /// The nearest entry at or below this one that implicit closing checks:
    /// it passes an omittable one no start tag closes (`<my-el />`).
    look: Option<usize>,
    /// The namespace its children are created in.
    namespace: Namespace,
}

/// Raw text to read after a start tag: `next_raw` is parser-driven.
struct RawText<'a> {
    name: &'a str,
    script: bool,
}

/// Whether closing open elements without end tags reports those that needed one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Report {
    No,
    /// An end tag of an ancestor closes them.
    ByEndTag,
    AtEnd,
}

struct Builder<'a> {
    allocator: &'a Allocator,
    source: &'a str,
    document: Document<'a>,
    stack: std::vec::Vec<Open<'a>>,
    remaining_nodes_allowed: u32,
    scratch: String,
    /// A `<!doctype>` is the document's only before any content.
    doctype_allowed: bool,
    /// Which of `</head>`, `</body>`, `</html>` were read with their start tags omitted.
    omitted_ends: [bool; 3],
}

pub fn parse<'a>(parser: Parser<'a>) -> Result<(Document<'a>, std::vec::Vec<Error>), SourceError> {
    debug_assert_eq!(parser.mime_type, MimeType::TextHTML);
    let Ok(source_len) = u32::try_from(parser.source.len()) else {
        return Err(SourceError::TooLong);
    };

    let mut tokeniser = Tokeniser::<HTML>::new(parser.source);
    let mut builder = Builder {
        allocator: parser.allocator,
        source: parser.source,
        document: Document {
            span: Span::new(0, source_len),
            declaration: None,
            doctype: None,
            children: Vec::new_in(&parser.allocator),
            content_type: parser.mime_type,
            errors: vec![],
        },
        stack: vec![],
        remaining_nodes_allowed: parser.options.max_nodes,
        scratch: String::new(),
        doctype_allowed: true,
        omitted_ends: [false; 3],
    };

    let mut errors = std::vec::Vec::new();
    let mut state = ParserState::Content;

    // Where the construct being read starts, and where its content does
    let mut node_start = 0u32;
    let mut content_start = 0u32;
    let mut bogus = false;
    let mut doctype_name = Span::splat(0);
    let mut close_name = Span::splat(0);
    let mut element = Element::proto(0, &parser.allocator);
    let mut attribute = Attribute::proto();

    loop {
        tokeniser.next();
        let token = tokeniser.current_token();
        let span = token.span;

        // An attribute without a value ends at the next name or the end of the tag.
        if state == ParserState::Attribute
            && matches!(
                token.kind,
                TokenKind::AttrName | TokenKind::TagEnd | TokenKind::TagSelfEnd
            )
        {
            element
                .attributes
                .push(std::mem::replace(&mut attribute, Attribute::proto()));
            state = ParserState::OpenTag;
        }

        match (token.kind, state) {
            (TokenKind::StreamEnd, _) => break,
            // FIXME: Keep faulty text and add error to result.
            (TokenKind::Text, ParserState::Content) => builder.text(span)?,
            (TokenKind::TagOpenStart, ParserState::Content) => {
                node_start = span.start;
                element = Element::proto(span.start, &parser.allocator);
                state = ParserState::OpenTag;
            }
            (TokenKind::TagName, ParserState::OpenTag) => {
                element.name = QualifiedName::new::<true>(span, tokeniser.current_str(), None);
            }
            (TokenKind::AttrName, ParserState::OpenTag) => {
                let name = tokeniser.current_str();
                if name.as_str().bytes().any(|b| matches!(b, b'"' | b'\'')) {
                    builder.error(ErrorKind::InvalidAttributeCharacter, span);
                }
                attribute = Attribute::proto();
                attribute.span = span;
                attribute.name = QualifiedName::new::<true>(span, name, None);
                // Omitted until a value follows: empty, at the end of the name.
                attribute.value = AttributeValue::new(Span::splat(span.end), EscapedStr::empty());
                state = ParserState::Attribute;
            }
            (
                TokenKind::ValueSingleQuote
                | TokenKind::ValueDoubleQuote
                | TokenKind::ValueUnquoted,
                ParserState::Attribute,
            ) => {
                let raw_span = if token.kind == TokenKind::ValueUnquoted {
                    span
                } else {
                    Span::new(span.start + 1, span.end - 1)
                };
                let raw = tokeniser.str(raw_span).as_str();
                attribute.value =
                    AttributeValue::new(span, builder.decode(raw, 0, Context::Attribute));
                attribute.span.end = span.end;
                element
                    .attributes
                    .push(std::mem::replace(&mut attribute, Attribute::proto()));
                state = ParserState::OpenTag;
            }
            // A `/` in a tag that no `>` follows: the tag goes on without it
            (TokenKind::InvalidData, _) => {
                builder.error(ErrorKind::InvalidAttributeCharacter, span);
            }
            (TokenKind::TagEnd | TokenKind::TagSelfEnd, ParserState::OpenTag) => {
                let self_closing = token.kind == TokenKind::TagSelfEnd;
                let finished =
                    std::mem::replace(&mut element, Element::proto(0, &parser.allocator));
                // FIXME: Keep faulty data and add error to result.
                if let Some(raw) = builder.start_tag(finished, self_closing, span.end)? {
                    // Without an end tag this is the rest of the source, and the element is
                    // left open: it is reported where the open elements are closed.
                    let text = tokeniser.next_raw(raw.name, raw.script);
                    if text.span.start != text.span.end {
                        // FIXME: Keep faulty data and add error to result.
                        builder.text(text.span)?;
                    }
                    if tokeniser.at_end() {
                        // Its end tag is never optional (not even for `<textarea/>`)
                        if let Some(open) = builder.stack.last_mut() {
                            open.omittable = false;
                        }
                    }
                }
                state = ParserState::Content;
            }
            (TokenKind::TagCloseStart, ParserState::Content) => {
                node_start = span.start;
                state = ParserState::CloseTag;
            }
            (TokenKind::TagName, ParserState::CloseTag) => close_name = span,
            (TokenKind::TagEnd, ParserState::CloseTag) => {
                // FIXME: Keep faulty data and add error to result.
                builder.end_tag(Span::new(node_start, span.end), close_name)?;
                state = ParserState::Content;
            }
            (TokenKind::CommentStart, ParserState::Content) => {
                node_start = span.start;
                content_start = span.end;
                bogus = false;
                state = ParserState::Comment;
            }
            (TokenKind::BogusCommentStart, ParserState::Content) => {
                node_start = span.start;
                content_start = span.end;
                bogus = true;
                state = ParserState::Comment;
            }
            (TokenKind::CommentTextEndInclusive, ParserState::Comment) => {
                let text = tokeniser.current_str().as_str();
                // `-->` and `--!>`; or the abrupt `<!-->` and `<!--->`, which are all of the text
                let suffix = if bogus {
                    1
                } else if text.ends_with("--!>") {
                    4
                } else if text.ends_with("-->") {
                    3
                } else if text == "->" {
                    2
                } else {
                    1
                };
                let value = suffix_trimmed(&tokeniser, suffix);
                // FIXME: Keep faulty data and add error to result.
                builder.comment(node_start, span.end, value, bogus)?;
                state = ParserState::Content;
            }
            (TokenKind::CDataStart, ParserState::Content) => {
                node_start = span.start;
                content_start = span.end;
                state = ParserState::CData;
            }
            (TokenKind::CDataTextEndInclusive, ParserState::CData) => {
                let value = text_before_suffix(&tokeniser, "]]>");
                // FIXME: Keep faulty data and add error to result.
                builder.c_data(node_start, span.end, value)?;
                state = ParserState::Content;
            }
            (TokenKind::DoctypeStart, ParserState::Content) => {
                node_start = span.start;
                doctype_name = Span::splat(span.end);
                state = ParserState::Doctype;
            }
            (TokenKind::DoctypeName, ParserState::Doctype) => doctype_name = span,
            (TokenKind::DoctypeContentEndInclusive, ParserState::Doctype) => {
                // FIXME: Keep faulty data and add error to result.
                builder.doctype(node_start, doctype_name, span.end, true)?;
                state = ParserState::Content;
            }
            // The tokeniser and the states above are in step; anything else is a bug.
            // FIXME: Panic? Bugs should be non-recoverable
            _ => return Err(Error::new(ErrorKind::UnrecognisedData, span)),
        }
    }

    // The end of the source in the middle of something. Browsers read what is there:
    // a comment, CDATA section or doctype runs to the end, and a tag is dropped.
    let at = Span::new(node_start, node_start + 1);
    let content = Span::new(content_start, source_len);
    match state {
        ParserState::Content => {}
        ParserState::Comment => {
            builder.error(ErrorKind::UnexpectedEndOfFile, at);
            let value = TextSpan::new(content, Str::from(content.slice_str(parser.source)));
            // FIXME: Keep faulty data and add error to result.
            builder.comment(node_start, source_len, value, bogus)?;
        }
        ParserState::CData => {
            builder.error(ErrorKind::UnexpectedEndOfFile, at);
            let value = TextSpan::new(content, Str::from(content.slice_str(parser.source)));
            // FIXME: Keep faulty data and add error to result.
            builder.c_data(node_start, source_len, value)?;
        }
        ParserState::Doctype => {
            builder.error(ErrorKind::UnexpectedEndOfFile, at);
            // FIXME: Keep faulty data and add error to result.
            builder.doctype(node_start, doctype_name, source_len, false)?;
        }
        _ => builder.error(ErrorKind::UnexpectedEndOfFile, at),
    }
    // Elements still open at the end close there.
    // FIXME: Keep faulty data and add error to result.
    builder.close_down_to(0, source_len, Report::AtEnd)?;
    Ok((builder.document, errors))
}

fn suffix_trimmed<'a>(tokeniser: &Tokeniser<'a, HTML>, suffix: usize) -> TextSpan<'a> {
    let span = tokeniser.current_token().span();
    let text = tokeniser.current_str().as_str();
    let end = text.len() - suffix;
    TextSpan::new(
        Span::new(span.start, span.end - suffix as u32),
        Str::from(&text[..end]),
    )
}

impl<'a> Builder<'a> {
    fn error(&mut self, kind: ErrorKind, span: Span) {
        self.document.errors.push(Error::new(kind, span));
    }

    /// Appends a node as the last child of the innermost open element.
    fn attach(&mut self, node: Node<'a>) -> ParseResult<()> {
        let Some(remaining) = self.remaining_nodes_allowed.checked_sub(1) else {
            return Err(Error::new(
                ErrorKind::SourceError(SourceError::TooManyNodes),
                node.span(),
            ));
        };
        self.remaining_nodes_allowed = remaining;
        match self.stack.last_mut() {
            Some(parent) => parent.element.children.push(node),
            None => self.document.children.push(node),
        }
        Ok(())
    }

    /// The `escaped` value of `raw[skip..]`: references decoded, and line breaks normalised.
    fn decode(&mut self, raw: &'a str, skip: usize, context: Context) -> EscapedStr<'a> {
        html_entities::decode(raw, skip, context, &mut self.scratch, &self.allocator)
    }

    fn text(&mut self, span: Span) -> ParseResult<()> {
        let raw = span.slice_str(self.source);
        let (skip, context) = match self.stack.last() {
            // HTML drops a line break right after the start tag of `pre`, `listing` and `textarea`;
            // `raw` keeps it, `escaped` does not.
            Some(open) => {
                let skip = if open.tag.ignores_first_lf && open.element.children.is_empty() {
                    match raw.as_bytes() {
                        [b'\r', b'\n', ..] => 2,
                        [b'\n' | b'\r', ..] => 1,
                        _ => 0,
                    }
                } else {
                    0
                };
                // `script` and `style` hold no references
                let context = if open.tag.content == Content::Raw {
                    Context::Raw
                } else {
                    Context::Text
                };
                (skip, context)
            }
            None => (0, Context::Text),
        };
        if self.stack.is_empty() && !raw.bytes().all(|b| b.is_ascii_whitespace()) {
            self.doctype_allowed = false;
        }
        let value = self.decode(raw, skip, context);
        self.attach(Node::Text(Box::new_in(
            Text::new(span, value),
            &self.allocator,
        )))
    }

    fn comment(
        &mut self,
        start: u32,
        end: u32,
        value: TextSpan<'a>,
        bogus: bool,
    ) -> ParseResult<()> {
        let span = Span::new(start, end);
        let comment = if bogus {
            Comment::new_bogus(span, value)
        } else {
            Comment::new(span, value)
        };
        self.attach(Node::Comment(Box::new_in(comment, &self.allocator)))
    }

    fn c_data(&mut self, start: u32, end: u32, value: TextSpan<'a>) -> ParseResult<()> {
        self.doctype_allowed = false;
        let c_data = CData::new(Span::new(start, end), value);
        self.attach(Node::CData(Box::new_in(c_data, &self.allocator)))
    }

    /// Closes `open` with its end tag, if written, or where its content ends at `at`.
    fn close(&mut self, mut open: Open<'a>, end_tag: Option<Span>, at: u32) -> ParseResult<()> {
        open.element.span_end = end_tag;
        open.element.span.end = end_tag.map_or(at, |tag| tag.end);
        let node = Node::Element(Box::new_in(open.element, &self.allocator));
        self.attach(node)
    }

    /// Closes the open elements from `stack[len]` up at `at`, without end tags.
    /// With `report`, those that needed one are errors; at the `end` of the source an `html` is
    /// not, since its end tag is optional.
    fn close_down_to(&mut self, len: usize, at: u32, report: Report) -> ParseResult<()> {
        while self.stack.len() > len {
            let open = self.stack.pop().expect("len < stack.len()");
            let name = open.element.name;
            let optional_html =
                report == Report::AtEnd && name.value.as_str().eq_ignore_ascii_case("html");
            if report != Report::No && !open.omittable && !optional_html {
                self.error(ErrorKind::UnclosedElement, name.span);
            }
            self.close(open, None, at)?;
        }
        Ok(())
    }

    /// Closes the open elements above the first `len` at `at`, when each is omittable;
    /// `false`, closing none, when one is not.
    fn close_omitted_above(&mut self, len: usize, at: u32) -> ParseResult<bool> {
        if !self.stack[len..].iter().all(|open| open.omittable) {
            return Ok(false);
        }
        self.close_down_to(len, at, Report::No)?;
        Ok(true)
    }

    /// `element`'s start tag is complete, ending at `end`.
    /// Returns the raw text to read next, if its content is.
    fn start_tag(
        &mut self,
        mut element: Element<'a>,
        self_closing: bool,
        end: u32,
    ) -> ParseResult<Option<RawText<'a>>> {
        let start = element.span.start;
        let name = element.name.value.as_str();
        let mut buf = [0; 16];
        let lowercase = html_tags::lowercase(name, &mut buf);
        self.doctype_allowed = false;

        // The outermost open element this start tag closes, through omittable ones
        // (`<li><p>a<li>`, `<tbody><tr><td>a<tbody>`).
        let mut closed = None;
        let mut upto = self.stack.len();
        while let Some(index) = self.stack[..upto].last().and_then(|open| open.look) {
            let open = &self.stack[index];
            if open.tag.closed_by.contains(&lowercase) {
                closed = Some(index);
            }
            if !open.omittable {
                break;
            }
            upto = index;
        }
        if let Some(index) = closed {
            self.close_down_to(index, start, Report::No)?;
        }

        let inherited = self.stack.last().map_or(Namespace::Html, |o| o.namespace);
        let namespace = html_tags::namespace(lowercase, inherited);
        let tag = html_tags::tag(lowercase, namespace);
        // `/>` is ignored on an HTML element that is not void, as in browsers.
        let closes_now = tag.void || (self_closing && namespace != Namespace::Html);
        element.name.uri = Some(Str::from(namespace.uri()));
        element.self_closing = self_closing;
        let raw = match tag.content {
            Content::Normal => None,
            Content::Raw => Some(RawText {
                name,
                script: lowercase == "script",
            }),
            Content::Escapable => Some(RawText {
                name,
                script: false,
            }),
        };

        let omittable = tag.closed_by_parent || self_closing;
        let passed = omittable && tag.closed_by.is_empty();
        let look = if passed {
            self.stack.last().and_then(|below| below.look)
        } else {
            Some(self.stack.len())
        };
        let open = Open {
            tag,
            omittable,
            look,
            namespace: html_tags::children_namespace(name, namespace),
            element,
        };
        if closes_now {
            self.close(open, None, end)?;
            return Ok(None);
        }
        self.stack.push(open);
        Ok(raw)
    }

    /// `tag` is the whole end tag, `name_span` its name.
    ///
    /// One that takes no open element is an error and is dropped. One that takes an ancestor
    /// closes the elements between, which are errors if they needed an end tag.
    fn end_tag(&mut self, tag: Span, name_span: Span) -> ParseResult<()> {
        let name = name_span.slice_str(self.source);
        // FIXME: names can be longer (e.g. custom elements), should we use a scratch?
        let mut buf = [0; 16];
        let lowercase = html_tags::lowercase(name, &mut buf);
        let namespace = self.stack.last().map_or(Namespace::Html, |o| o.namespace);
        if html_tags::tag(lowercase, namespace).void {
            self.error(ErrorKind::DisallowedVoidCloseTag, tag);
            return Ok(());
        }
        let index = self
            .stack
            .iter()
            .rposition(|open| open.element.name.value.as_str().eq_ignore_ascii_case(name));
        let Some(index) = index else {
            if !self.omitted_element_end(tag, lowercase)? {
                self.error(ErrorKind::UnexpectedCloseTag, tag);
            }
            return Ok(());
        };
        self.close_down_to(index + 1, tag.start, Report::ByEndTag)?;
        let open = self.stack.pop().expect("index < len");
        self.close(open, Some(tag), tag.start)
    }

    /// The end tag of an `html`, `head` or `body` (`lowercase`) whose start tag is omitted,
    /// which WHATWG reads without an error. There is no element to close, so nothing is kept,
    /// but the open elements whose end tags may go close here.
    ///
    /// - `</head>` after head content only (`title`, `meta`, ...), nothing else open but a written `html`;
    /// - `</body>` and `</html>` once, past what follows, and not after a written `body` or `html`.
    fn omitted_element_end(&mut self, tag: Span, lowercase: &str) -> ParseResult<bool> {
        let which = match lowercase {
            "head" => 0,
            "body" => 1,
            "html" => 2,
            _ => return Ok(false),
        };
        // A written `<html>` holds `head` and `body`.
        let keep = usize::from(
            which != 2
                && self.stack.first().is_some_and(|open| {
                    open.element
                        .name
                        .value
                        .as_str()
                        .eq_ignore_ascii_case("html")
                }),
        );
        let before: &[Node<'a>] = match self.stack.first() {
            Some(open) if keep == 1 => &open.element.children,
            _ => &self.document.children,
        };
        let ended = &self.omitted_ends;
        let valid = if which == 0 {
            // Nothing of the body yet, and no end of it
            !ended.iter().any(|&e| e)
                && self.stack.len() == keep
                && before.iter().all(|node| match node {
                    Node::Text(text) => text
                        .value
                        .raw
                        .as_str()
                        .bytes()
                        .all(|b| b.is_ascii_whitespace()),
                    Node::Element(element) => {
                        let mut buf = [0; 16];
                        html_tags::is_head_content(html_tags::lowercase(
                            element.name.value.as_str(),
                            &mut buf,
                        ))
                    }
                    Node::Comment(_) => true,
                    _ => false,
                })
        } else {
            // Once, and not after a written one
            let names: &[&str] = if which == 2 {
                &["html"]
            } else {
                &["html", "body"]
            };
            let clean = !(ended[2] || (which == 1 && ended[1]))
                && !before.iter().any(|node| match node {
                    Node::Element(element) => names
                        .iter()
                        .any(|n| element.name.value.as_str().eq_ignore_ascii_case(n)),
                    _ => false,
                });
            // The open elements whose end tags may go close here
            clean && self.close_omitted_above(keep, tag.start)?
        };
        if valid {
            self.omitted_ends[which] = true;
            self.doctype_allowed = false;
        }
        Ok(valid)
    }

    /// `<!doctype ...>`, ending at `end`, after its `>` if `terminated`.
    /// The first one before any content is the document's; WHATWG ignores any other,
    /// so it is an error and kept as a bogus comment.
    fn doctype(
        &mut self,
        start: u32,
        name_span: Span,
        end: u32,
        terminated: bool,
    ) -> ParseResult<()> {
        let content_end = end - u32::from(terminated);
        if !(self.doctype_allowed && self.stack.is_empty() && self.document.doctype.is_none()) {
            self.error(ErrorKind::UnexpectedDoctype, Span::new(start, start + 1));
            let value_span = Span::new((start + 2).min(content_end), content_end);
            let value = TextSpan::new(value_span, Str::from(value_span.slice_str(self.source)));
            return self.comment(start, end, value, true);
        }
        let name = Name::new(name_span, Str::from(name_span.slice_str(self.source)));
        let external_id = external_id(self.source, name_span.end as usize, content_end as usize);
        let mut doctype = Doctype::proto(&self.allocator);
        doctype.span = Span::new(start, end);
        doctype.name = name;
        doctype.external_id = external_id;
        self.document.doctype = Some(doctype);
        Ok(())
    }
}

/// `PUBLIC "id" "system"?` or `SYSTEM "system"` in `source[from..to]`, as WHATWG reads a doctype;
/// `None` for anything else (the doctype's span still holds it as written).
fn external_id<'a>(source: &'a str, from: usize, to: usize) -> Option<ExternalId<'a>> {
    let bytes = source.as_bytes();
    let skip_ws = |mut at: usize| {
        while at < to && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        at
    };
    let literal = |at: usize| -> Option<(TextSpan<'a>, usize)> {
        let quote = *bytes.get(at).filter(|b| matches!(**b, b'"' | b'\''))?;
        let close = at + 1 + bytes[at + 1..to].iter().position(|&b| b == quote)?;
        let span = Span::new_usize(at + 1, close);
        Some((
            TextSpan::new(span, Str::from(span.slice_str(source))),
            close + 1,
        ))
    };
    let start = skip_ws(from);
    let word = source.get(start..start + 6)?;
    let public = word.eq_ignore_ascii_case("PUBLIC");
    if !public && !word.eq_ignore_ascii_case("SYSTEM") {
        return None;
    }
    let at = skip_ws(start + 6);
    let (first, after) = literal(at)?;
    if !public {
        return Some(ExternalId::new_system(Span::new_usize(start, after), first));
    }
    let next = skip_ws(after);
    match literal(next) {
        Some((system, end)) => Some(ExternalId::new_public(
            Span::new_usize(start, end),
            first,
            system,
        )),
        // `<!DOCTYPE html PUBLIC "-//W3C//DTD HTML 4.01//EN">`
        None => Some(ExternalId::new_public(
            Span::new_usize(start, after),
            first,
            TextSpan::empty(Span::splat(after as u32)),
        )),
    }
}

#[cfg(test)]
mod test {
    use oxc_allocator::Allocator;

    use crate::{ErrorKind, MimeType, Parser, Span, ast::Node};

    fn parse<'a>(allocator: &'a Allocator, source: &'a str) -> crate::ast::Document<'a> {
        Parser::parse_from_string(allocator, source, MimeType::TextHTML).unwrap()
    }

    /// The recovered errors of `source`, as `(kind, text the error points at)`.
    fn errors(source: &str) -> std::vec::Vec<(ErrorKind, String)> {
        let allocator = Allocator::new();
        parse(&allocator, source)
            .errors
            .iter()
            .map(|e| {
                (
                    e.kind.clone(),
                    source[e.span.start as usize..e.span.end as usize].to_string(),
                )
            })
            .collect()
    }

    #[test]
    fn implicit_end_tags() {
        let allocator = Allocator::new();
        let document = parse(&allocator, "<ul><li>a<li>b</ul>");
        let ul = document
            .children
            .into_iter()
            .next()
            .unwrap()
            .to_element()
            .unwrap();
        assert_eq!(ul.span, Span::new(0, 19));
        assert_eq!(ul.span_end, Some(Span::new(14, 19)));
        assert_eq!(ul.children.len(), 2);
        for (li, span) in ul.unbox().children.into_iter().zip([(4, 9), (9, 14)]) {
            let li = li.to_element().unwrap();
            assert_eq!(li.span, Span::new(span.0, span.1));
            assert_eq!(li.span_end, None);
            assert_eq!(li.children.len(), 1);
        }
    }

    #[test]
    fn attributes() {
        let allocator = Allocator::new();
        let document = parse(&allocator, "<input disabled a='1' b=2 c=\"\" e d= f=>");
        let input = document
            .children
            .into_iter()
            .next()
            .unwrap()
            .to_element()
            .unwrap();
        let attributes: Vec<_> = input
            .attributes
            .iter()
            .map(|a| {
                (
                    a.name.value.as_str(),
                    a.has_value().then(|| a.value.value.as_str()),
                )
            })
            .collect();
        assert_eq!(
            attributes,
            [
                ("disabled", None),
                ("a", Some("1")),
                ("b", Some("2")),
                ("c", Some("")),
                ("e", None),
                // whitespace may follow `=`, so this is `d="f="`
                ("d", Some("f="))
            ]
        );
    }

    #[test]
    fn void_and_self_closing() {
        let allocator = Allocator::new();
        let document = parse(&allocator, "<br/><div/>x");
        let mut children = document.children.into_iter();
        let br = children.next().unwrap().to_element().unwrap();
        assert!(br.self_closing);
        assert_eq!(br.span, Span::new(0, 5));
        // `/>` is ignored on a non-void HTML element: `x` is its child
        let div = children.next().unwrap().to_element().unwrap();
        assert!(div.self_closing);
        assert_eq!(div.children.len(), 1);
        assert!(children.next().is_none());
    }

    #[test]
    fn foreign_namespaces() {
        let allocator = Allocator::new();
        let document = parse(
            &allocator,
            "<svg><circle/><foreignObject><p></foreignObject></svg>",
        );
        let svg = document
            .children
            .into_iter()
            .next()
            .unwrap()
            .to_element()
            .unwrap();
        assert_eq!(svg.name.uri.as_deref(), Some("http://www.w3.org/2000/svg"));
        let mut children = svg.unbox().children.into_iter();
        // `/>` closes foreign elements
        let circle = children.next().unwrap().to_element().unwrap();
        assert_eq!(circle.children.len(), 0);
        let object = children.next().unwrap().to_element().unwrap();
        let p = object
            .unbox()
            .children
            .into_iter()
            .next()
            .unwrap()
            .to_element()
            .unwrap();
        assert_eq!(p.name.uri.as_deref(), Some("http://www.w3.org/1999/xhtml"));
    }

    #[test]
    fn raw_text() {
        let allocator = Allocator::new();
        let document = parse(
            &allocator,
            "<script>if (a<b) { x = \"</p>\" }</script><title>a<b</title>",
        );
        let mut children = document.children.into_iter();
        for content in ["if (a<b) { x = \"</p>\" }", "a<b"] {
            let element = children.next().unwrap().to_element().unwrap();
            let text = element
                .unbox()
                .children
                .into_iter()
                .next()
                .unwrap()
                .to_text()
                .unwrap();
            assert_eq!(text.value.as_str(), content);
        }
    }

    #[test]
    fn script_escape() {
        let allocator = Allocator::new();
        let document = parse(&allocator, "<script><!-- <script></script> --></script>x");
        let mut children = document.children.into_iter();
        let script = children.next().unwrap().to_element().unwrap();
        assert_eq!(script.span, Span::new(0, 43));
        assert_eq!(
            children.next().unwrap().to_text().unwrap().span,
            Span::new(43, 44)
        );
    }

    #[test]
    fn text_and_attributes_are_decoded() {
        let allocator = Allocator::new();
        let document = parse(
            &allocator,
            "<a title='x &amp; &copy=1 &copy' href=\"?a=1&copy=2\">AT&T &lt;b&gt; &#65;&#x1F600;</a>",
        );
        let a = document
            .children
            .into_iter()
            .next()
            .unwrap()
            .to_element()
            .unwrap();
        assert_eq!(a.attributes[0].value.value.as_str(), "x & &copy=1 \u{a9}");
        assert_eq!(
            a.attributes[0].value.value.raw.as_str(),
            "x &amp; &copy=1 &copy"
        );
        assert_eq!(a.attributes[1].value.value.as_str(), "?a=1&copy=2");
        let text = a
            .unbox()
            .children
            .into_iter()
            .next()
            .unwrap()
            .to_text()
            .unwrap();
        assert_eq!(text.value.as_str(), "AT&T <b> A\u{1F600}");
    }

    #[test]
    fn references_by_content_kind() {
        let allocator = Allocator::new();
        let document = parse(
            &allocator,
            "<script>a &amp; b</script><style>&lt;</style><textarea>&amp;</textarea><title>&lt;</title>",
        );
        let decoded: std::vec::Vec<_> = document
            .children
            .into_iter()
            .map(|n| {
                let e = n.to_element().unwrap();
                e.unbox()
                    .children
                    .into_iter()
                    .next()
                    .unwrap()
                    .to_text()
                    .unwrap()
                    .value
                    .as_str()
                    .to_string()
            })
            .collect();
        // `script` and `style` hold no references; `textarea` and `title` do
        assert_eq!(decoded, ["a &amp; b", "&lt;", "&", "<"]);
    }

    #[test]
    fn pre_drops_first_line_break_and_normalises_newlines() {
        let allocator = Allocator::new();
        let document = parse(&allocator, "<pre>\r\na\r\nb</pre>");
        let pre = document
            .children
            .into_iter()
            .next()
            .unwrap()
            .to_element()
            .unwrap();
        let text = pre
            .unbox()
            .children
            .into_iter()
            .next()
            .unwrap()
            .to_text()
            .unwrap();
        assert_eq!(text.value.raw.as_str(), "\r\na\r\nb");
        assert_eq!(text.value.as_str(), "a\nb");
    }

    #[test]
    fn comments_doctype_and_cdata() {
        let allocator = Allocator::new();
        let source = "<!DOCTYPE html PUBLIC \"-//W3C//DTD\" \"x.dtd\"><!-- a --><!--><!x y><?p q?><![CDATA[<b>]]>";
        let document = parse(&allocator, source);
        assert!(document.errors.is_empty());
        let doctype = document.doctype.as_ref().unwrap();
        assert_eq!(doctype.name.value.as_str(), "html");
        let id = doctype.external_id.as_ref().unwrap();
        assert_eq!(id.public.as_ref().unwrap().value.as_str(), "-//W3C//DTD");
        assert_eq!(id.system.value.as_str(), "x.dtd");

        let mut children = document.children.into_iter();
        for (value, bogus) in [(" a ", false), ("", false), ("x y", true), ("?p q?", true)] {
            let comment = children.next().unwrap().to_comment().unwrap();
            assert_eq!(
                (comment.value.value.as_str(), comment.is_bogus_html),
                (value, bogus)
            );
        }
        assert_eq!(
            children
                .next()
                .unwrap()
                .to_c_data()
                .unwrap()
                .value
                .value
                .as_str(),
            "<b>"
        );
    }

    #[test]
    fn later_doctype_is_a_bogus_comment_and_an_error() {
        let allocator = Allocator::new();
        let document = parse(&allocator, "<p><!doctype html>");
        assert!(document.doctype.is_none());
        assert_eq!(document.errors.len(), 1);
        assert_eq!(document.errors[0].kind, ErrorKind::UnexpectedDoctype);
        let p = document
            .children
            .into_iter()
            .next()
            .unwrap()
            .to_element()
            .unwrap();
        let comment = p
            .unbox()
            .children
            .into_iter()
            .next()
            .unwrap()
            .to_comment()
            .unwrap();
        assert!(comment.is_bogus_html);
    }

    #[test]
    fn omitted_html_head_body_end_tags_are_not_errors_and_not_nodes() {
        let allocator = Allocator::new();
        let source = "<title>t</title></head><p>x</body></html>";
        let document = parse(&allocator, source);
        assert!(document.errors.is_empty());
        // title, p: the end tags have no element to close
        assert_eq!(document.children.len(), 2);
        let p = document
            .children
            .into_iter()
            .nth(1)
            .unwrap()
            .to_element()
            .unwrap();
        // `</body>` closed the `p` that went without its end tag
        assert_eq!(p.span, Span::new(23, 27));
        // once only
        assert_eq!(
            errors("<p>x</body></body>"),
            [(ErrorKind::UnexpectedCloseTag, "</body>".to_string())]
        );
    }

    #[test]
    fn stray_end_tags_are_dropped() {
        let allocator = Allocator::new();
        let source = "a</div><b>x</b></i>";
        let document = parse(&allocator, source);
        assert_eq!(document.children.len(), 2);
        assert_eq!(
            errors(source),
            [
                (ErrorKind::UnexpectedCloseTag, "</div>".to_string()),
                (ErrorKind::UnexpectedCloseTag, "</i>".to_string())
            ]
        );
        assert_eq!(
            errors("<br></br>"),
            [(ErrorKind::DisallowedVoidCloseTag, "</br>".to_string())]
        );
    }

    #[test]
    fn end_tag_closes_what_is_open_inside_it() {
        let allocator = Allocator::new();
        let source = "<div><span><b>x</div>y";
        let document = parse(&allocator, source);
        // `span` and `b` end where `</div>` starts, and each is reported
        assert_eq!(
            errors(source),
            [
                (ErrorKind::UnclosedElement, "b".to_string()),
                (ErrorKind::UnclosedElement, "span".to_string())
            ]
        );
        let mut children = document.children.into_iter();
        let div = children.next().unwrap().to_element().unwrap();
        assert_eq!(div.span, Span::new(0, 21));
        assert_eq!(div.span_end, Some(Span::new(15, 21)));
        let span = div
            .unbox()
            .children
            .into_iter()
            .next()
            .unwrap()
            .to_element()
            .unwrap();
        assert_eq!((span.span, span.span_end), (Span::new(5, 15), None));
        assert_eq!(
            children.next().unwrap().to_text().unwrap().value.as_str(),
            "y"
        );
    }

    #[test]
    fn omittable_elements_are_not_reported() {
        assert!(errors("<ul><li>a<li>b</ul><p>x").is_empty());
        assert!(errors("<table><tr><td>a<td>b</table>").is_empty());
        assert!(errors("<html><body>x").is_empty());
        assert_eq!(
            errors("<div><p>x"),
            [(ErrorKind::UnclosedElement, "div".to_string())]
        );
    }

    #[test]
    fn cut_off_input_is_recovered() {
        let allocator = Allocator::new();
        // a comment, CDATA section and doctype run to the end
        let document = parse(&allocator, "<!-- a");
        let comment = document
            .children
            .into_iter()
            .next()
            .unwrap()
            .to_comment()
            .unwrap();
        assert_eq!(
            (comment.span, comment.value.value.as_str()),
            (Span::new(0, 6), " a")
        );
        let document = parse(&allocator, "<![CDATA[ a");
        assert_eq!(
            document
                .children
                .into_iter()
                .next()
                .unwrap()
                .to_c_data()
                .unwrap()
                .value
                .value
                .as_str(),
            " a"
        );
        assert_eq!(
            parse(&allocator, "<!doctype html").doctype.unwrap().span,
            Span::new(0, 14)
        );
        // a bogus comment too
        assert!(
            parse(&allocator, "<!x y")
                .children
                .into_iter()
                .next()
                .unwrap()
                .to_comment()
                .unwrap()
                .is_bogus_html
        );
        // raw text runs to the end, and the element is reported
        let source = "<script>a<b";
        let document = parse(&allocator, source);
        let script = document
            .children
            .into_iter()
            .next()
            .unwrap()
            .to_element()
            .unwrap();
        assert_eq!(script.span, Span::new(0, 11));
        assert_eq!(
            script
                .unbox()
                .children
                .into_iter()
                .next()
                .unwrap()
                .to_text()
                .unwrap()
                .value
                .as_str(),
            "a<b"
        );
        assert_eq!(
            errors(source),
            [(ErrorKind::UnclosedElement, "script".to_string())]
        );
    }

    #[test]
    fn tags_cut_off_are_dropped() {
        for source in [
            "a<div",
            "a<div b",
            "a<div b=",
            "a<div b='c>",
            "a</div",
            "a</",
        ] {
            let allocator = Allocator::new();
            let document = parse(&allocator, source);
            assert_eq!(document.children.len(), 1, "{source}");
            assert_eq!(document.errors.len(), 1, "{source}");
            assert_eq!(
                document.errors[0].kind,
                ErrorKind::UnexpectedEndOfFile,
                "{source}"
            );
        }
    }

    #[test]
    fn bad_characters_in_tags_are_recovered() {
        let allocator = Allocator::new();
        // a `/` that no `>` follows is skipped; quotes are part of an attribute name
        let source = "<a b / c d\"e=1 f'>x</a>";
        let document = parse(&allocator, source);
        let a = document
            .children
            .into_iter()
            .next()
            .unwrap()
            .to_element()
            .unwrap();
        let names: std::vec::Vec<_> = a.attributes.iter().map(|a| a.name.value.as_str()).collect();
        assert_eq!(names, ["b", "c", "d\"e", "f'"]);
        assert_eq!(a.children.len(), 1);
        assert_eq!(
            errors(source),
            [
                (ErrorKind::InvalidAttributeCharacter, "/".to_string()),
                (ErrorKind::InvalidAttributeCharacter, "d\"e".to_string()),
                (ErrorKind::InvalidAttributeCharacter, "f'".to_string()),
            ]
        );
    }

    #[test]
    fn character_level_oddities_are_not_errors() {
        let allocator = Allocator::new();
        let document = parse(&allocator, "a < b > c & d &bogus; <DIV CLASS=a<b>x</div>");
        assert!(document.errors.is_empty());
        assert_eq!(document.children.len(), 2);
    }

    #[test]
    fn conditional_comments_are_plain_comments() {
        let allocator = Allocator::new();
        let source = "<!--[if IE]><p>x<![endif]--><![if !IE]><b>y</b><![endif]>";
        let document = parse(&allocator, source);
        assert!(document.errors.is_empty());
        let mut children = document.children.into_iter();
        // downlevel-hidden: one comment, its content not parsed
        let comment = children.next().unwrap().to_comment().unwrap();
        assert_eq!(
            (comment.value.value.as_str(), comment.is_bogus_html),
            ("[if IE]><p>x<![endif]", false)
        );
        // downlevel-revealed: bogus comments around ordinary content, as browsers read it
        let comment = children.next().unwrap().to_comment().unwrap();
        assert_eq!(
            (comment.value.value.as_str(), comment.is_bogus_html),
            ("[if !IE]", true)
        );
        assert_eq!(
            children
                .next()
                .unwrap()
                .to_element()
                .unwrap()
                .name
                .value
                .as_str(),
            "b"
        );
        let comment = children.next().unwrap().to_comment().unwrap();
        assert_eq!(
            (comment.value.value.as_str(), comment.is_bogus_html),
            ("[endif]", true)
        );
    }

    #[test]
    fn names_group_case_insensitively() {
        use std::collections::HashMap;

        use crate::StrCaseInsensitive;

        let allocator = Allocator::new();
        let document = parse(&allocator, "<DIV><div><Span></SPAN></div></Div>");
        let mut counts: HashMap<StrCaseInsensitive, usize> = HashMap::new();
        let mut stack: std::vec::Vec<_> = document.children.iter().collect();
        while let Some(Node::Element(element)) = stack.pop() {
            *counts.entry(element.name.case_insensitive()).or_default() += 1;
            stack.extend(element.children.iter());
        }
        assert_eq!(counts[&StrCaseInsensitive::new("div")], 2);
        assert_eq!(counts[&StrCaseInsensitive::new("span")], 1);
    }

    #[test]
    fn max_nodes() {
        let allocator = Allocator::new();
        let error = Parser::parse_from_string_with_options(
            &allocator,
            "<a></a><b></b>",
            MimeType::TextHTML,
            crate::options::ParseOptions::default().max_nodes(1),
        )
        .unwrap_err();
        assert_eq!(
            error.kind,
            ErrorKind::SourceError(crate::error::SourceError::TooManyNodes)
        );
    }

    #[test]
    fn xml_mime_type_stays_strict() {
        let allocator = Allocator::new();
        // Everything above is HTML only: strict XML rejects it
        for source in ["<br>", "<p>a<p>b", "<a b=c/>", "<a b/>"] {
            assert!(
                Parser::parse_from_string(&allocator, source, MimeType::ApplicationXML).is_err(),
                "{source}"
            );
        }
        // while `application/xhtml+xml` is XML too
        assert!(
            Parser::parse_from_string(&allocator, "<br/>", MimeType::ApplicationXHTMLPlusXML)
                .is_ok()
        );
    }
}
