//! Error management.

use std::fmt::Display;

use crate::Span;

pub type ParseResult<T> = Result<T, Error>;

#[derive(Clone, Debug)]
/// An error encounted while parsing.
pub struct Error {
    /// The kind of error.
    pub kind: ErrorKind,
    /// A span across the source where the error occured.
    pub span: Span,
}

impl Error {
    pub(crate) fn new(kind: ErrorKind, span: Span) -> Self {
        Self { kind, span }
    }

    /// An error pointing at a single byte offset.
    pub(crate) fn point(kind: ErrorKind, at: u32) -> Self {
        Self {
            kind,
            span: Span::new(at, at + 1),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// The kind of error encounted while parsing.
pub enum ErrorKind {
    /// An error preventing the document from being parsed.
    SourceError(SourceError),
    /// A character range not allowed by XML.
    NonXMLCharacter,
    /// A chunk of data unrecognised by the parser.
    UnrecognisedData,
    /// The file ended while in a non-endable state.
    UnexpectedEndOfFile,
    /// A close tag was found in an unrecognised place.
    UnexpectedCloseTag,
    /// A doctype was found in an unrecognised place.
    UnexpectedDoctype,
    /// A non-whitespace character was found in an unrecognised place.
    UnexpectedNonWhitespace,
    /// An XML attribute value was given without enclosing quotations.
    DisallowedUnquotedAttributeValue,
    /// An XML attribute was given without a value.
    DisallowedMissingAttributeValue,
    /// A root element was found after an existing root element.
    DisallowedMultipleRootElements,
    /// An XML element has multiple attributes with the same name.
    DisallowedDuplicateAttributes,
    /// An XML attribute was given with an invalid character.
    InvalidAttributeCharacter,
    /// An invalid reference was given.
    InvalidReference,
    /// An invalid doctype item was given.
    InvalidDoctypeData,
    /// An unknown reference was used.
    UnknownReference,
    /// A close tag was given that doesn't match the opening tag.
    MismatchedCloseTag,
    /// The document has no root element.
    MissingRootElement,
    /// A doctype ws detected.
    DTDDetected,
    /// Too many entity references were defined.
    DTDMaxEntityReferencesExceeded,
    /// Too many entity recursions were within an entity definition.
    DTDMaxEntityDepthExceeded,
    /// An invalid qualified name was given.
    InvalidQualifiedName,
    /// An unknown namespace prefix was given.
    UnboundNamespacePrefix,
    /// A reserved namespace was used incorrectly.
    ReservedNamespace,
    /// A namespace declaration was empty.
    EmptyNamespaceDeclaration,
    /// A void element was given as a closing tag.
    DisallowedVoidCloseTag,
    /// An element was given without a closing tag.
    UnclosedElement,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceError {
    // The source exceeds the maximum supported size (4GiB).
    TooLong,
    // The source exceeds the maximum allowed number of nodes.
    TooManyNodes,
}

impl Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at {}..{}", self.kind, self.span.start, self.span.end)
    }
}

impl Display for ErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SourceError(err) => err.fmt(f),
            Self::NonXMLCharacter => f.write_str("Non XML character detected"),
            Self::UnrecognisedData => f.write_str("Invalid chunk of data"),
            Self::UnexpectedEndOfFile => f.write_str("Unexpected end-of-file"),
            Self::UnexpectedCloseTag => f.write_str("Unexpected close of tag"),
            Self::UnexpectedDoctype => f.write_str("Unexpected DOCTYPE"),
            Self::UnexpectedNonWhitespace => f.write_str("Unexpected non-whitespace character"),
            Self::DisallowedUnquotedAttributeValue => {
                f.write_str("Unquoted attribute values not allowed")
            }
            Self::DisallowedMissingAttributeValue => {
                f.write_str("Omitted attribute values not allowed")
            }
            Self::DisallowedMultipleRootElements => {
                f.write_str("Multiple root elements not allowed")
            }
            Self::DisallowedDuplicateAttributes => {
                f.write_str("Multiple attributes of the same name not allowed on elements")
            }
            Self::InvalidAttributeCharacter => f.write_str("Invalid character found in attribute"),
            Self::InvalidReference => f.write_str("Invalid entity reference"),
            Self::InvalidDoctypeData => f.write_str("Invalid doctype data"),
            Self::UnknownReference => f.write_str("Unknown entity reference"),
            Self::MismatchedCloseTag => f.write_str("Close tag doesn't match opening tag name"),
            Self::MissingRootElement => f.write_str("Document has no root element"),
            Self::DTDDetected => f.write_str("Doctype declaration aborted as a security risk"),
            Self::DTDMaxEntityReferencesExceeded => f.write_str("Doctype declaration declares more than the allowed number of entity references specified"),
            Self::DTDMaxEntityDepthExceeded => f.write_str("Doctype declaration declares recursive entity more than the allowed depth specified"),
            Self::InvalidQualifiedName => f.write_str("Invalid qualified name"),
            Self::UnboundNamespacePrefix => f.write_str("Namespace prefix is not declared"),
            Self::ReservedNamespace => f.write_str("Reserved namespace or prefix used incorrectly"),
            Self::EmptyNamespaceDeclaration => f.write_str("Prefixed namespace declaration cannot be empty"),
            Self::DisallowedVoidCloseTag => f.write_str("Void elements cannot have a close tag"),
            Self::UnclosedElement => f.write_str("Element was not closed"),
        }
    }
}

impl Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLong => f.write_str("source exceeds the maximum supported size (4 GiB)"),
            Self::TooManyNodes => {
                f.write_str("source contains the maximum number of nodes allowed")
            }
        }
    }
}

impl std::error::Error for Error {}
