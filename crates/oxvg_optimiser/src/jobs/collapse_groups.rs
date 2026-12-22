use std::{collections::HashSet, convert::Infallible, mem};

use lightningcss::{
    properties::{Property, PropertyId},
    selector::{Combinator, Component, Selector},
    vendor_prefix::VendorPrefix,
    visit_types,
    visitor::{Visit, VisitTypes},
};
use oxvg_ast::{
    element::Element,
    get_attribute, has_attribute, is_element,
    visitor::{Context, ContextFlags, PrepareOutcome, Visitor},
};
use oxvg_collections::{
    atom::Atom,
    attribute::{Attr, AttrId, AttributeInfo, core_attrs::Style, inheritable::Inheritable},
    content_type::ContentType,
    element::ElementCategory,
    is_prefix,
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
/// Filters `<g>` elements that have no effect.
///
/// For removing empty groups, see [`super::RemoveEmptyContainers`].
///
/// # Differences to SVGO
///
/// When the only child has its own value of an attribute that isn't inherited,
/// SVGO keeps the group if the values differ and drops the group's value if
/// they are the same, so an attribute whose effect stacks, such as `opacity`,
/// then applies once instead of twice. We keep the group for an attribute that
/// stacks, whatever the child's value, and drop the group's value of one that
/// doesn't, such as `flood-color`.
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
pub struct CollapseGroups(pub bool);

impl<'input, 'arena> Visitor<'input, 'arena> for CollapseGroups {
    type Error = JobsError<'input>;

    fn prepare(
        &self,
        document: Element<'input, 'arena>,
        context: &mut Context<'input, 'arena, '_>,
    ) -> Result<PrepareOutcome, Self::Error> {
        if self.0 {
            context.query_has_stylesheet(document);
            let mut state = State::default();
            for css in &context.query_has_stylesheet_result {
                let Ok(()) = css.borrow_mut().visit(&mut state);
            }
            if state.depends_on_groups {
                log::debug!("collapse_groups: skipping: a selector depends on groups");
            } else {
                state.start_with_context(document, context)?;
            }
        }
        Ok(PrepareOutcome::skip) // work done with `State`
    }
}

/// What the selectors of the stylesheets need of the groups.
#[derive(Default)]
struct State {
    /// Whether one selects groups by their type, or elements by their position or attributes.
    depends_on_groups: bool,
    /// The classes and ids they select by.
    names: HashSet<String>,
}

impl<'input> lightningcss::visitor::Visitor<'input> for State {
    type Error = Infallible;

    fn visit_types(&self) -> VisitTypes {
        visit_types!(SELECTORS)
    }

    fn visit_selector(&mut self, selector: &mut Selector<'input>) -> Result<(), Self::Error> {
        for component in selector.iter_raw_match_order() {
            match component {
                Component::Class(name) | Component::ID(name) => {
                    self.names.insert(name.to_string());
                }
                Component::LocalName(name) => {
                    self.depends_on_groups |= &*name.lower_name.0 == "g";
                }
                Component::ExplicitUniversalType
                | Component::Nth(_)
                // These may do either, or select by what a group moves to its child
                | Component::Is(_)
                | Component::Where(_)
                | Component::Any(..)
                | Component::Negation(_)
                | Component::Has(_)
                | Component::AttributeInNoNamespaceExists { .. }
                | Component::AttributeInNoNamespace { .. }
                | Component::AttributeOther(_)
                | Component::Combinator(
                    Combinator::Child | Combinator::NextSibling | Combinator::LaterSibling,
                ) => self.depends_on_groups = true,
                _ => {}
            }
        }
        Ok(())
    }
}

impl State {
    /// Whether a rule may select the element by its id or a class.
    fn is_selected(&self, element: Element) -> bool {
        get_attribute!(element, Id).is_some_and(|id| self.names.contains(&**id))
            || get_attribute!(element, Class)
                .is_some_and(|class| class.iter().any(|name| self.names.contains(&**name)))
    }
}

impl<'input, 'arena> Visitor<'input, 'arena> for State {
    type Error = JobsError<'input>;

    fn exit_element(
        &self,
        element: Element<'input, 'arena>,
        context: &mut Context<'input, 'arena, '_>,
    ) -> Result<(), Self::Error> {
        let Some(parent) = Element::parent_element(&element) else {
            return Ok(());
        };

        if element.is_root() || is_element!(parent, Switch) {
            return Ok(());
        }
        if !is_element!(element, G) || !element.has_child_elements() {
            return Ok(());
        }

        if self.is_selected(element) {
            log::debug!("collapse_groups: not moving attrs: a rule selects the group");
            return Ok(());
        }
        move_attributes_to_child(element, context);
        flatten_when_all_attributes_moved(element);
        Ok(())
    }
}

impl Default for CollapseGroups {
    fn default() -> Self {
        Self(true)
    }
}

fn move_attributes_to_child<'input, 'arena>(
    element: Element<'input, 'arena>,
    context: &Context<'input, 'arena, '_>,
) {
    log::debug!("collapse_groups: move_attributes_to_child");

    let mut children = element.children_iter();
    let Some(first_child) = children.next() else {
        log::debug!("collapse_groups: not moving attrs: no children");
        return;
    };
    if children.next().is_some() {
        log::debug!("collapse_groups: not moving attrs: many children");
        return;
    }

    let attrs = element.attributes();
    if attrs.is_empty() {
        log::debug!("collapse_groups: not moving attrs: no attrs to move");
        return;
    }

    if has_attribute!(first_child, Id) {
        log::debug!("collapse_groups: not moving attrs: identifiable");
        return;
    } else if is_position_visually_unstable(element, first_child) {
        log::debug!("collapse_groups: not moving attrs: visually unstable");
        return;
    } else if is_node_with_filter(element) {
        log::debug!("collapse_groups: not moving attrs: filter");
        return;
    } else if will_styles_overwrite(element, first_child, context) {
        log::debug!("collapse_groups: not moving attrs: style would override child's own");
        return;
    } else if will_styles_replace_stacked(element, first_child, context) {
        log::debug!("collapse_groups: not moving attrs: child's style would replace them");
        return;
    }

    if element
        .attributes()
        .into_iter()
        .any(|attr| has_animated_attr(first_child, attr.name().local_name()))
    {
        log::debug!("collapse_groups: not moving attrs: has animated_attr");
        return;
    }

    let mut removals = Vec::default();
    let first_child_attrs = first_child.attributes();
    for mut attr in attrs.into_iter_mut() {
        let name = attr.name().clone();
        let child_attr = first_child_attrs.get_named_item_mut(&name);

        removals.push(name);
        let Some(mut child_attr) = child_attr else {
            log::debug!("collapse_groups: moved {attr:?}: same as parent");
            first_child_attrs.set_named_item(attr.clone());
            continue;
        };

        if let Attr::Transform(Inheritable::Defined(value)) = &mut *attr {
            let Attr::Transform(Inheritable::Defined(child_value)) = &mut *child_attr else {
                continue;
            };
            log::debug!("collapse_groups: moved transform: is transform");
            value.0.extend(mem::take(&mut child_value.0));
            mem::swap(&mut value.0, &mut child_value.0);
        } else if let ContentType::Inheritable(inheritable) = child_attr.value() {
            if Inheritable::Inherited == inheritable {
                log::debug!("collapse_groups: moved {attr:?}: is explicit inherit");
                *child_attr = attr.clone();
            } else if is_stacked(attr.name()) {
                log::debug!("collapse_groups: keeping {attr:?}: stacks with the child's own");
                removals.pop();
                break;
            }
        } else if *attr != *child_attr {
            log::debug!("collapse_groups: removing {attr:?}: inheritable attr is not inherited");
            removals.pop();
            break;
        }
    }

    // What refers to the group needs all that it sets
    if removals.len() < element.attributes().len() && removals.contains(&AttrId::Id) {
        first_child.remove_attribute(&AttrId::Id);
        removals.retain(|name| *name != AttrId::Id);
    }
    for attr in removals {
        element.remove_attribute(&attr);
    }
}

fn flatten_when_all_attributes_moved(element: Element) {
    if !element.attributes().is_empty() {
        log::debug!("skipping flatten: has attributes");
        return;
    }

    {
        if element.breadth_first().any(|child| {
            child
                .qual_name()
                .categories()
                .contains(ElementCategory::Animation)
        }) {
            log::debug!("skipping flatten: has animating child");
            return;
        }
    }

    element.flatten();
}

fn has_animated_attr<'input>(element: Element<'input, '_>, local_name: &Atom<'input>) -> bool {
    for child in std::iter::once(element).chain(element.breadth_first()) {
        if child
            .qual_name()
            .categories()
            .intersects(ElementCategory::Animation)
            && get_attribute!(child, AttributeName).is_some_and(|attr| &*attr == local_name)
        {
            return true;
        }
    }
    false
}

fn is_position_visually_unstable<'input, 'arena>(
    node: Element<'input, 'arena>,
    child: Element<'input, 'arena>,
) -> bool {
    let is_node_clipping = has_attribute!(node, ClipPath | Mask);
    let is_child_transformed = has_attribute!(child, Transform);
    // On the child, a clip or mask would be transformed too
    let is_node_style_clipping = is_child_transformed
        && get_attribute!(node, Style).is_some_and(|style| {
            style.iter().any(|(property, _)| {
                matches!(property.property_id().name(), "clip-path" | "mask" | "mask-image")
            })
        });
    let is_child_transformed_group = is_element!(child, G) && is_child_transformed;
    is_node_clipping || is_node_style_clipping || is_child_transformed_group
}

/// Whether the node's `style` attribute will overwrite presentation attributes of its child, or
/// its own attributes once they're on the child.
fn will_styles_overwrite<'input, 'arena>(
    node: Element<'input, 'arena>,
    child: Element<'input, 'arena>,
    context: &Context<'input, 'arena, '_>,
) -> bool {
    let Some(style) = get_attribute!(node, Style) else {
        return false;
    };
    if context
        .flags
        .contains(ContextFlags::query_has_stylesheet_result)
    {
        return true;
    }
    // The node keeps its `style` when the child has one
    let overwritten = if has_attribute!(child, Style) {
        node
    } else {
        child
    };
    is_setting_attribute(&style, overwritten, |_| true)
}

/// Whether a style may set something for the child that applies on top of the node's own, such as
/// `opacity`. On the child, the node's would be replaced instead.
fn will_styles_replace_stacked<'input, 'arena>(
    node: Element<'input, 'arena>,
    child: Element<'input, 'arena>,
    context: &Context<'input, 'arena, '_>,
) -> bool {
    let child_style = get_attribute!(child, Style);
    // Of two equal styles only the child's would be left, which makes a difference for all that
    // stacks but `display`
    if let (Some(style), Some(child_style)) = (get_attribute!(node, Style), &child_style)
        && *style == **child_style
        && style.iter().any(|(property, _)| {
            AttrId::try_from(&property.property_id())
                .is_ok_and(|id| is_stacked(&id) && id != AttrId::Display)
        })
    {
        return true;
    }

    let stacked: Vec<_> = node
        .attributes()
        .into_iter()
        .filter(|attr| is_stacked(attr.name()))
        .flat_map(|attr| expand_property(PropertyId::from(attr.name())))
        .collect();
    if stacked.is_empty() {
        return false;
    }
    if child_style.is_some_and(|style| is_setting_attribute(&style, node, is_stacked)) {
        return true;
    }
    // Any rule counts, whichever elements it matches, as do keyframes
    let mut find = FindProperty {
        properties: &stacked,
        found: false,
    };
    for css in &context.query_has_stylesheet_result {
        let Ok(()) = css.borrow_mut().visit(&mut find);
    }
    find.found
}

/// Finds whether a stylesheet sets one of the properties.
struct FindProperty<'a, 'input> {
    properties: &'a [PropertyId<'input>],
    found: bool,
}

impl<'input> lightningcss::visitor::Visitor<'input> for FindProperty<'_, 'input> {
    type Error = Infallible;

    fn visit_types(&self) -> VisitTypes {
        visit_types!(PROPERTIES)
    }

    fn visit_property(&mut self, property: &mut Property<'input>) -> Result<(), Self::Error> {
        let id = property.property_id();
        self.found |=
            id == PropertyId::All || self.properties.iter().any(|p| p.name() == id.name());
        Ok(())
    }
}

/// Whether the attribute applies on top of the same one of a child, instead of being inherited.
fn is_stacked(id: &AttrId) -> bool {
    id.info()
        .contains(AttributeInfo::PresentationNonInheritableGroupAttrs)
}

/// Whether the style sets the property, or part of one, of an attribute of the element.
fn is_setting_attribute(
    style: &Style,
    element: Element,
    is_relevant: impl Fn(&AttrId) -> bool,
) -> bool {
    let properties: Vec<_> = style
        .iter()
        .flat_map(|(property, _)| expand_property(property.property_id()))
        .collect();
    let property_names: HashSet<_> = properties.iter().map(PropertyId::name).collect();
    element
        .attributes()
        .into_iter()
        .filter(|attr| is_prefix!(attr, SVG) && is_relevant(attr.name()))
        .flat_map(|attr| expand_property(PropertyId::from(attr.name())))
        .any(|id| property_names.contains(id.name()))
}

/// Expands a property to include its longhands.
fn expand_property(id: PropertyId<'_>) -> Vec<PropertyId<'_>> {
    match id {
        PropertyId::Font => {
            let longhands = id.longhands().expect("`font` always has longhands");
            let mut expansion = vec![
                id,
                PropertyId::Custom(
                    lightningcss::properties::custom::CustomPropertyName::Unknown(
                        "font-variant".into(),
                    ),
                ),
                PropertyId::Custom(
                    lightningcss::properties::custom::CustomPropertyName::Unknown(
                        "font-size-adjust".into(),
                    ),
                ),
                PropertyId::Custom(
                    lightningcss::properties::custom::CustomPropertyName::Unknown(
                        "font-kerning".into(),
                    ),
                ),
            ];
            expansion.extend(longhands);
            expansion
        }
        PropertyId::Marker => {
            debug_assert!(id.longhands().is_none());
            vec![
                id,
                PropertyId::MarkerStart,
                PropertyId::MarkerMid,
                PropertyId::MarkerEnd,
            ]
        }
        _ => {
            if let Some(mut longhands) = id.longhands() {
                longhands.push(id);
                longhands
            } else {
                vec![id]
            }
        }
    }
}

fn is_node_with_filter(node: Element) -> bool {
    has_attribute!(node, Filter)
        || get_attribute!(node, Style)
            .is_some_and(|style| style.get(&PropertyId::Filter(VendorPrefix::None)).is_some())
}

#[test]
#[allow(clippy::too_many_lines)]
fn collapse_groups() -> anyhow::Result<()> {
    use crate::test_config;

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should remove both useless `g`s -->
    <g>
        <g>
            <path d="..."/>
        </g>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should pass all inheritable attributes to children -->
    <g>
        <g attr1="val1">
            <path d="..."/>
        </g>
    </g>
    <g attr1="val1">
        <g attr2="val2">
            <path d="..."/>
        </g>
    </g>
    <g attr1="val1">
        <g>
            <path d="..."/>
        </g>
        <path d="..."/>
    </g>
    <g attr1="val1">
        <g attr2="val2">
            <path d="..."/>
        </g>
        <path d="..."/>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should remove inheritable overridden attributes -->
    <g attr1="val1">
        <g fill="red">
            <path fill="green" d="..."/>
        </g>
        <path d="..."/>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should remove group with equal attribute values to child -->
    <g attr1="val1">
        <g attr2="val2">
            <path attr2="val2" d="..."/>
        </g>
        <g attr2="val2">
            <path attr2="val3" d="..."/>
        </g>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should join transform attributes into `transform="rotate(45) scale(2)"` -->
    <g attr1="val1">
        <g transform="rotate(45)">
            <path transform="scale(2)" d="..."/>
        </g>
        <path d="..."/>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should preserve groups with `clip-path` -->
    <clipPath id="a">
       <path d="..."/>
    </clipPath>
    <clipPath id="b">
       <path d="..."/>
    </clipPath>
    <g transform="matrix(0 -1.25 -1.25 0 100 100)" clip-path="url(#a)">
        <g transform="scale(.2)">
            <path d="..."/>
            <path d="..."/>
        </g>
    </g>
    <g transform="matrix(0 -1.25 -1.25 0 100 100)" clip-path="url(#a)">
        <g transform="scale(.2)">
            <g>
                <g clip-path="url(#b)">
                    <path d="..."/>
                    <path d="..."/>
                </g>
            </g>
        </g>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should preserve groups with `clip-path` and `mask` -->
    <clipPath id="a">
       <path d="..."/>
    </clipPath>
    <path d="..."/>
    <g clip-path="url(#a)">
        <path d="..." transform="scale(.2)"/>
    </g>
    <g mask="url(#a)">
        <path d="..." transform="scale(.2)"/>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should preserve groups with `id` or animation children -->
    <g stroke="#000">
        <g id="star">
            <path id="bar" d="..."/>
        </g>
    </g>
    <g>
        <animate id="frame0" attributeName="visibility" values="visible" dur="33ms" begin="0s;frame27.end"/>
        <path d="..." fill="#272727"/>
        <path d="..." fill="#404040"/>
        <path d="..." fill="#2d2d2d"/>
    </g>
    <g transform="rotate(-90 25 0)">
        <circle stroke-dasharray="110" r="20" stroke="#10cfbd" fill="none" stroke-width="3" stroke-linecap="round">
            <animate attributeName="stroke-dashoffset" values="360;140" dur="2.2s" keyTimes="0;1" calcMode="spline" fill="freeze" keySplines="0.41,0.314,0.8,0.54" repeatCount="indefinite" begin="0"/>
            <animateTransform attributeName="transform" type="rotate" values="0;274;360" keyTimes="0;0.74;1" calcMode="linear" dur="2.2s" repeatCount="indefinite" begin="0"/>
        </circle>
    </g>
</svg>"##
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should preserve groups with classes -->
    <style>
        .n{display:none}
        .i{display:inline}
    </style>
    <g id="a">
        <g class="i"/>
    </g>
    <g id="b" class="n">
        <g class="i"/>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should preserve children of `<switch>` -->
    <switch>
        <g id="a">
            <g class="i"/>
        </g>
        <g id="b" class="n">
            <g class="i"/>
        </g>
        <g>
            <g/>
        </g>
    </switch>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should replace inheritable value -->
	<g color="red">
		<g color="inherit" fill="none" stroke="none">
			<circle cx="130" cy="80" r="60" fill="currentColor"/>
			<circle cx="350" cy="80" r="60" stroke="currentColor" stroke-width="4"/>
		</g>
	</g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should remove useless group -->
    <g filter="url(#...)">
        <g>
            <path d="..."/>
        </g>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 88 88">
  <!-- Should preserve group if some attrs cannot be moved -->
  <filter id="a">
    <feGaussianBlur stdDeviation="1"/>
  </filter>
  <g transform="matrix(0.6875,0,0,0.6875,20.34375,66.34375)" style="filter:url(#a)">
    <path d="M 33.346591,-83.471591 L -10.744318,-36.471591 L -10.49989,-32.5" style="fill-opacity:1"/>
  </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
    <!-- Should preserve group if parent has `filter` -->
    <clipPath id="a">
        <circle cx="25" cy="15" r="10"/>
    </clipPath>
    <filter id="b">
        <feColorMatrix type="saturate"/>
    </filter>
    <g filter="url(#b)">
        <g clip-path="url(#a)">
            <circle cx="30" cy="10" r="10" fill="yellow" id="c1"/>
        </g>
    </g>
    <g style="filter:url(#b)">
        <g clip-path="url(#a)">
            <circle cx="20" cy="10" r="10" fill="blue" id="c2"/>
        </g>
    </g>
    <circle cx="25" cy="15" r="10" stroke="black" stroke-width=".1" fill="none"/>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should preserve group when child has its own value of a property whose effect stacks -->
    <g opacity=".5">
        <path opacity=".5" d="..."/>
    </g>
    <g display="none">
        <path display="inline" d="..."/>
    </g>
    <g fill="red" opacity=".5">
        <path opacity=".5" d="..."/>
    </g>
    <!-- Should still move a property that isn't inherited to a child without it -->
    <g opacity=".5">
        <path d="..."/>
    </g>
    <!-- Should drop a property that doesn't stack when the child has its own -->
    <g flood-color="red">
        <path flood-color="blue" d="..."/>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should preserve group when its style sets a property the child sets as an attribute -->
    <g style="fill:red">
        <path fill="blue" d="..."/>
    </g>
    <g style="stroke:red !important">
        <path stroke="blue" d="..."/>
    </g>
    <g style="font:12px serif">
        <text font-size="10">x</text>
    </g>
    <g style="text-decoration-line:underline">
        <text text-decoration="none">x</text>
    </g>
    <g style="marker:url(#a)">
        <path marker-start="url(#b)" d="..."/>
    </g>
    <g style="font:12px serif">
        <text font-variant="small-caps">x</text>
    </g>
    <g style="-webkit-transform:rotate(45deg)">
        <path transform="translate(5)" d="..."/>
    </g>
    <!-- Should still move style the child doesn't set -->
    <g style="fill:red">
        <path stroke="blue" d="..."/>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should preserve group with style when a stylesheet may set the child's properties -->
    <style>path{fill:blue}</style>
    <g style="fill:red">
        <path d="..."/>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should preserve group when the child's style would replace what applies on top of its own -->
    <g opacity=".5">
        <path style="opacity:.5" d="..."/>
    </g>
    <g transform="translate(5)">
        <path style="transform:rotate(45deg)" d="..."/>
    </g>
    <g display="none">
        <path style="display:inline" d="..."/>
    </g>
    <g style="opacity:.5">
        <path style="opacity:.5" d="..."/>
    </g>
    <!-- Should preserve group when its style, which stays, overrides its attributes -->
    <g fill="red" style="fill:blue">
        <path style="stroke:red" d="..."/>
    </g>
    <!-- Should preserve group when the child's transform would move the clip or mask in its style -->
    <g style="clip-path:url(#a)">
        <path transform="translate(5)" d="..."/>
    </g>
    <g style="mask:url(#a)">
        <path transform="translate(5)" d="..."/>
    </g>
    <!-- Should still collapse where nothing is replaced -->
    <g style="display:inline">
        <path style="display:inline" d="..."/>
    </g>
    <g opacity=".5" fill="red">
        <path style="stroke:red" d="..."/>
    </g>
    <g style="clip-path:url(#a)">
        <path d="..."/>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should preserve group when a stylesheet sets what applies on top of the child's own -->
    <style>
        .a{opacity:.5}
        .b{animation:spin 1s infinite}
        .c{text-decoration-line:overline}
        @keyframes spin{to{transform:rotate(360deg)}}
    </style>
    <g opacity=".5">
        <path class="a" d="..."/>
    </g>
    <g transform="translate(5)">
        <path class="b" d="..."/>
    </g>
    <g text-decoration="underline">
        <text class="c">x</text>
    </g>
    <!-- Should still move what no rule sets -->
    <g display="none">
        <path class="a" d="..."/>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <style>.a{fill:red}#b{fill:red}</style>
    <!-- Should preserve group that a rule selects -->
    <g class="a">
        <path fill="blue" d="..."/>
    </g>
    <g id="b">
        <path fill="blue" d="..."/>
    </g>
    <!-- Should still collapse the others -->
    <g class="c">
        <path fill="blue" d="..."/>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should preserve all groups when a selector depends on them -->
    <style>g{fill:red}</style>
    <g>
        <path d="..."/>
    </g>
</svg>"#
        )
    )?);
    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should preserve all groups when a selector may depend on their attributes -->
    <style>path:not([fill]){fill:red}</style>
    <g fill="blue">
        <path d="..."/>
    </g>
</svg>"#
        )
    )?);

    insta::assert_snapshot!(test_config(
        r#"{ "collapseGroups": true }"#,
        Some(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
    <!-- Should keep the id with a group that stays -->
    <defs>
        <g id="a" fill="red" style="stroke:red">
            <path style="stroke-width:5" d="..."/>
        </g>
    </defs>
    <use href="#a"/>
    <!-- Should move nothing to a child with an id, also when both have a class -->
    <g class="a" fill="red">
        <path id="b" class="b" d="..."/>
    </g>
    <use href="#b"/>
    <!-- Should move nothing when an attribute is animated on the child -->
    <g opacity=".5" fill="red">
        <path d="...">
            <animate attributeName="fill" to="blue" dur="1s"/>
        </path>
    </g>
</svg>"##
        )
    )?);

    Ok(())
}
