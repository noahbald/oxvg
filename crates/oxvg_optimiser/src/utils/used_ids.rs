use std::collections::HashMap;

use oxvg_ast::{element::Element, get_attribute, is_attribute, is_element};
use oxvg_collections::attribute::{Attr, AttributeInfo};

/// The ids of the elements that `use` elements show, and whether one of these may inherit
/// something from the `use` that it doesn't where it's defined.
pub(crate) struct UsedIds(HashMap<String, bool>);

impl UsedIds {
    /// With a stylesheet, which may select a `use` or its ancestors, any of them may.
    pub(crate) fn new(document: Element, has_stylesheet: bool) -> Self {
        let mut ids = HashMap::new();
        for element in document.breadth_first().filter(|e| is_element!(e, Use)) {
            for attr in element.attributes() {
                if let Attr::Href(href) | Attr::XLinkHref(href) = attr.unaliased()
                    && let Some(id) = href.trim().strip_prefix('#')
                {
                    *ids.entry(id.to_string()).or_default() |=
                        has_stylesheet || passes_on_style(element);
                }
            }
        }
        Self(ids)
    }

    /// Whether the element may inherit something else from a `use` that shows an ancestor of it.
    pub(crate) fn may_inherit(&self, element: Element) -> bool {
        !self.0.is_empty()
            && ancestors(element).any(|ancestor| {
                get_attribute!(ancestor, Id)
                    .and_then(|id| self.0.get(&**id).copied())
                    .is_some_and(|by_use| {
                        by_use || ancestor.parent_element().is_some_and(passes_on_style)
                    })
            })
    }
}

fn ancestors<'input, 'arena>(
    element: Element<'input, 'arena>,
) -> impl Iterator<Item = Element<'input, 'arena>> {
    std::iter::successors(element.parent_element(), Element::parent_element)
}

/// Whether the element or an ancestor sets something that is inherited, but for the root, which
/// passes it on to every element.
fn passes_on_style(element: Element) -> bool {
    std::iter::once(element)
        .chain(ancestors(element))
        .filter(|element| !element.is_root())
        .any(|element| {
            element.attributes().into_iter().any(|attr| {
                is_attribute!(attr, Style)
                    || attr.name().info().contains(AttributeInfo::Inheritable)
            })
        })
}
