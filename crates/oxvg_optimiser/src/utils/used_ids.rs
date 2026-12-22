use std::collections::HashSet;

use oxvg_ast::{element::Element, get_attribute, is_element};
use oxvg_collections::attribute::Attr;

/// The ids of the elements that `use` elements show.
pub(crate) struct UsedIds(HashSet<String>);

impl UsedIds {
    pub(crate) fn new(document: Element) -> Self {
        let mut ids = HashSet::new();
        for element in document.breadth_first().filter(|e| is_element!(e, Use)) {
            for attr in element.attributes() {
                if let Attr::Href(href) | Attr::XLinkHref(href) = attr.unaliased()
                    && let Some(id) = href.trim().strip_prefix('#')
                {
                    ids.insert(id.to_string());
                }
            }
        }
        Self(ids)
    }

    /// Whether a `use` shows an ancestor of the element, which then may inherit from it.
    pub(crate) fn may_inherit(&self, element: Element) -> bool {
        !self.0.is_empty()
            && std::iter::successors(element.parent_element(), Element::parent_element)
                .any(|parent| get_attribute!(parent, Id).is_some_and(|id| self.0.contains(&**id)))
    }
}
