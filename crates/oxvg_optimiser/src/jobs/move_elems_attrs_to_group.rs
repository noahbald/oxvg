use std::collections::BTreeMap;

use lightningcss::properties::PropertyId;
use oxvg_ast::{
    element::Element,
    get_attribute, get_attribute_mut, has_attribute, is_attribute, is_element,
    visitor::{Context, ContextFlags, PrepareOutcome, Visitor},
};
use oxvg_collections::{
    attribute::{
        Attr, AttrId, AttributeInfo,
        inheritable::{self, Inheritable},
    },
    content_type::ContentType,
};
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[cfg(feature = "wasm")]
use tsify::Tsify;

use crate::error::JobsError;

#[cfg_attr(feature = "wasm", derive(Tsify))]
#[cfg_attr(feature = "napi", napi(transparent))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "jsonschema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", serde(transparent))]
/// Move an element's attributes to it's enclosing group.
///
/// # Correctness
///
/// This job should never visually change the document.
///
/// # Errors
///
/// Never.
///
/// If this job produces an error or panic, please raise an [issue](https://github.com/noahbald/oxvg/issues)
pub struct MoveElemsAttrsToGroup(pub bool);

impl<'input, 'arena> Visitor<'input, 'arena> for MoveElemsAttrsToGroup {
    type Error = JobsError<'input>;

    fn prepare(
        &self,
        document: Element<'input, 'arena>,
        context: &mut Context<'input, 'arena, '_>,
    ) -> Result<PrepareOutcome, Self::Error> {
        context.query_has_stylesheet(document);
        Ok(
            if self.0
                && !context
                    .flags
                    .contains(ContextFlags::query_has_stylesheet_result)
            {
                PrepareOutcome::none
            } else {
                PrepareOutcome::skip
            },
        )
    }

    fn exit_element(
        &self,
        element: Element<'input, 'arena>,
        _context: &mut Context<'input, 'arena, '_>,
    ) -> Result<(), Self::Error> {
        if !is_element!(element, G) {
            return Ok(());
        }

        if element.children_iter().nth(1).is_none() {
            log::debug!("not moving attrs, only 1 or 0 children");
            return Ok(());
        }

        if element.children_iter().any(|e| has_attribute!(e, Id)) {
            log::debug!("not moving attrs, a child may be used on its own");
            return Ok(());
        }

        let every_child_is_path = element
            .children_iter()
            .all(|e| e.qual_name().expected_attributes().contains(&AttrId::D));
        let mut common_attributes = get_common_attributes(element);
        // On the group, its own style would override them
        common_attributes.retain(|name, _| !is_styling(element, &[&**name.local_name()]));

        if
        // preserve for other jobs
        every_child_is_path
            // preserve for pass-through attributes
            || has_attribute!(element, Filter | ClipPath | Mask)
            || is_styling(element, &["filter", "clip-path", "mask"])
            // preserve what an animation replaces or adds to
            || element.children_iter().any(|e| {
                e.children_iter()
                    .any(|e| is_element!(e, AnimateTransform | AnimateMotion))
            })
        {
            common_attributes.remove(&AttrId::Transform);
        }

        for name in common_attributes.keys() {
            for child in element.children_iter() {
                child.remove_attribute(name);
            }
        }
        for value in common_attributes.into_values() {
            let Attr::Transform(Inheritable::Defined(value)) = value else {
                element.set_attribute(value);
                continue;
            };

            if let Some(mut attr) =
                get_attribute_mut!(element, Transform).and_then(inheritable::map_ref_mut)
            {
                attr.0.extend(value.0);
            } else {
                element.set_attribute(Attr::Transform(Inheritable::Defined(value)));
            }
        }
        Ok(())
    }
}

fn get_common_attributes<'input>(
    parent: Element<'input, '_>,
) -> BTreeMap<AttrId<'input>, Attr<'input>> {
    let mut common_attributes: BTreeMap<_, _> = parent
        .first_element_child()
        .expect("element should have >1 child")
        .attributes()
        .into_iter()
        .filter(|a| {
            is_attribute!(a, Transform) || a.name().info().contains(AttributeInfo::Inheritable)
        })
        // On the group, `inherit` would replace what it sets
        .filter(|a| {
            !matches!(
                a.value(),
                ContentType::Inheritable(Inheritable::Inherited)
            )
        })
        .map(|a| (a.name().clone(), a.clone()))
        .collect();
    parent.children_iter().for_each(|e| {
        let attrs = e.attributes();
        common_attributes
            .retain(|name, value| attrs.get_named_item(name).is_some_and(|a| &*a == value));
    });

    common_attributes
}

/// Whether the `style` of the element sets one of the properties, also through a shorthand.
fn is_styling(element: Element, names: &[&str]) -> bool {
    get_attribute!(element, Style).is_some_and(|style| {
        style.iter().any(|(property, _)| {
            let id = property.property_id();
            let longhands = id.longhands().unwrap_or_default();
            names.contains(&id.name())
                || longhands.iter().any(|id| names.contains(&id.name()))
                || match id {
                    PropertyId::All => true,
                    // Not listed as their longhands
                    PropertyId::Font => names.iter().any(|name| name.starts_with("font-")),
                    PropertyId::Marker => names.iter().any(|name| name.starts_with("marker-")),
                    _ => false,
                }
        })
    })
}

impl Default for MoveElemsAttrsToGroup {
    fn default() -> Self {
        Self(true)
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn move_elems_attrs_to_group() -> anyhow::Result<()> {
    use crate::test_config;

    insta::assert_snapshot!(test_config(
        r#"{ "moveElemsAttrsToGroup": true }"#,
        Some(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- move common attributes -->
    <g attr1="val1">
        <g fill="red" color="#000" stroke="blue">
            text
        </g>
        <g>
          <rect fill="red" color="#000" />
          <ellipse fill="red" color="#000" />
        </g>
        <circle fill="red" color="#000" attr3="val3"/>
    </g>
</svg>"##
        ),
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "moveElemsAttrsToGroup": true }"#,
        Some(
            r#"<svg>
    <!-- overwrite with child attributes -->
    <g fill="red">
        <rect fill="blue" />
        <circle fill="blue" />
    </g>
</svg>"#
        ),
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "moveElemsAttrsToGroup": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- move only common attributes -->
    <g attr1="val1">
        <g attr2="val2">
            text
        </g>
        <circle attr2="val2" attr3="val3"/>
        <path d="..."/>
    </g>
</svg>"#
        ),
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "moveElemsAttrsToGroup": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- preserve transform for masked/clipped groups -->
    <mask id="mask">
        <path/>
    </mask>
    <g transform="rotate(45)">
        <g transform="scale(2)" fill="red">
            <path d="..."/>
        </g>
        <circle fill="red" transform="scale(2)"/>
    </g>
    <g clip-path="url(#clipPath)">
        <g transform="translate(10 10)"/>
        <g transform="translate(10 10)"/>
    </g>
    <g mask="url(#mask)">
        <g transform="translate(10 10)"/>
        <g transform="translate(10 10)"/>
    </g>
</svg>"#
        ),
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "moveElemsAttrsToGroup": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- preserve transform when all children are paths -->
    <g>
        <path transform="scale(2)" d="M0,0 L10,20"/>
        <path transform="scale(2)" d="M0,10 L20,30"/>
    </g>
</svg>"#
        ),
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "moveElemsAttrsToGroup": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- don't run when style is present -->
    <style id="current-color-scheme">
        .ColorScheme-Highlight{color:#3daee9}
    </style>
    <g>
        <path transform="matrix(-1 0 0 1 72 51)" class="ColorScheme-Highlight" fill="currentColor" d="M5-28h26v2H5z"/>
        <path transform="matrix(-1 0 0 1 72 51)" class="ColorScheme-Highlight" fill="currentColor" d="M5-29h26v1H5z"/>
    </g>
</svg>"#
        ),
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "moveElemsAttrsToGroup": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">
    <!-- don't move if there is a filter attr on a group -->
    <defs>
        <filter id="a" x="17" y="13" width="12" height="10" filterUnits="userSpaceOnUse">
            <feGaussianBlur stdDeviation=".01"/>
        </filter>
    </defs>
    <g filter="url(#a)">
        <rect x="19" y="12" width="14" height="6" rx="3" transform="rotate(31 19 12.79)"/>
        <rect x="19" y="12" width="14" height="6" rx="3" transform="rotate(31 19 12.79)"/>
    </g>
</svg>"#
        ),
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "moveElemsAttrsToGroup": true }"#,
        Some(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- don't move what the style of the group would override -->
    <g style="fill:red;font:12px serif">
        <text fill="blue" font-size="20" stroke="red">a</text>
        <text fill="blue" font-size="20" stroke="red">b</text>
    </g>
    <!-- don't move a transform to a group with a clip in its style -->
    <g style="clip-path:url(#a)">
        <g transform="translate(10 10)"/>
        <g transform="translate(10 10)"/>
    </g>
    <!-- don't move attributes of an element that may be used elsewhere -->
    <g>
        <path id="b" fill="red" d="M0 0h9v9z"/>
        <path fill="red" d="M9 9h9v9z"/>
    </g>
    <use href="#b" x="20"/>
    <!-- don't move `inherit`, nor a transform that is animated -->
    <g fill="red">
        <path fill="inherit" d="M0 0h9v9z"/>
        <path fill="inherit" d="M9 9h9v9z"/>
    </g>
    <g>
        <g transform="scale(2)"><animateTransform attributeName="transform" to="1" dur="1s"/></g>
        <g transform="scale(2)"/>
    </g>
</svg>"##
        ),
    )?);

    Ok(())
}
