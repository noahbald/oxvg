//! Style and presentation attribute types.
use lightningcss::rules::CssRuleList;
use std::cell::RefCell;

use crate::element::Element;

#[cfg(feature = "selectors")]
use crate::{error::ComputedStylesError, get_attribute_mut, node};
#[cfg(feature = "selectors")]
use lightningcss::{
    declaration::DeclarationBlock,
    properties::{Property, PropertyId},
    rules::{self},
};
#[cfg(feature = "selectors")]
use oxvg_collections::{
    attribute::{Attr, AttrId, AttributeGroup, AttributeInfo},
    name::Prefix,
};
#[cfg(feature = "selectors")]
use std::collections::HashMap;

#[macro_export]
#[cfg(feature = "selectors")]
/// Returns the computed presentation attribute for a computed style in [`ComputedStyles`]
macro_rules! get_computed_style {
    ($computed_style:expr, $id:ident$(,)?) => {
        match $computed_style.get(&oxvg_collections::attribute::AttrId::$id) {
            Some((oxvg_collections::attribute::Attr::$id(inner), mode)) => {
                $crate::style::ComputedStyle::Some((inner, mode))
            }
            Some((
                oxvg_collections::attribute::Attr::Unparsed { .. }
                | oxvg_collections::attribute::Attr::CSSUnknown { .. },
                _,
            )) => $crate::style::ComputedStyle::Unparsed,
            Some(attr) => {
                // Don't include debug formatting in release builds.
                #[cfg(debug_assertions)]
                unreachable!("{attr:?}");
                #[cfg(not(debug_assertions))]
                unreachable!("computed style did not match");
            }
            None => $crate::style::ComputedStyle::None,
        }
    };
}

#[macro_export]
#[cfg(feature = "selectors")]
/// Returns whether the computed presentation attribute exists for a computed style
macro_rules! has_computed_style {
    ($computed_style:expr, $($id:ident)|+$(,)?) => {
        false $(|| $computed_style.get(&oxvg_collections::attribute::AttrId::$id).is_some())+
    }
}

#[macro_export]
/// Returns the computed presentation attribute for a computed style
macro_rules! get_computed_style_css {
    ($computed_style:expr, $id:ident$(($vp:ident))?$(,)?) => {
        $computed_style
            .get_by_property(&lightningcss::properties::PropertyId::$id$((lightningcss::vendor_prefix::VendorPrefix::$vp))?)
            .map(|(property, mode)| match property {
                lightningcss::properties::Property::$id(inner$(, lightningcss::vendor_prefix::VendorPrefix::$vp)?) => (inner, mode),
                _ => unreachable!(),
            })
    };
}

#[cfg(feature = "selectors")]
/// A computed style retrieved from an element.
pub enum ComputedStyle<T> {
    /// The computed style on the element along with the mode the style is set.
    Some((T, Mode)),
    /// The computed style exists but cannot be represented as an OXVG attribute.
    Unparsed,
    /// The computed style does not exist on the element.
    None,
}

#[macro_export]
/// Returns whether the computed presentation attribute exists for a computed style
macro_rules! has_computed_style_css {
    ($computed_style:expr, $($id:ident$(($vp:ident))?)|+) => {
        false $(|| $computed_style
            .get_by_property(&lightningcss::properties::PropertyId::$id$((lightningcss::vendor_prefix::VendorPrefix::$vp))?).is_some())+
    }
}

#[cfg(feature = "selectors")]
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
/// A mode in which a style can be applied to an element
pub enum Mode {
    #[default]
    /// The application of a style based on an attribute, style attribute, or static stylesheet selector
    Static,
    /// The application of a style based on an at-rule or pseudo-class
    Dynamic,
}

#[cfg(feature = "selectors")]
#[derive(Debug, Clone)]
/// A style from either an attribute, style attribute, or static stylesheet selector
enum Static<'input> {
    /// A style from a style attribute or static stylesheet selector
    Css(Property<'input>),
    /// A style from an attribute
    Attr(Attr<'input>),
}

#[cfg(feature = "selectors")]
#[derive(Debug, Clone)]
/// A style that can be applied to an element, through either an attribute, style attribute, or stylesheet
enum Style<'i> {
    /// The style is declared directly through an attribute, style attribute, or static stylesheet selector
    Static(Static<'i>),
    /// The style is declared within a pseudo-class or at-rule
    Dynamic(Property<'i>),
}

#[cfg(feature = "selectors")]
#[derive(Default, Debug)]
/// A cloned collection of the different styles and how they're applied to a given element
pub struct ComputedStyles<'input> {
    /// Inherited styles (e.g. `p`'s color from `<div style="color: red;"><p /></div>`)
    inherited: HashMap<String, Style<'input>>,
    /// Styles (e.g. `<style>p { color: red }</style>`)
    declarations: HashMap<PropertyId<'input>, (u32, Style<'input>)>,
    /// Presentation attributes (e.g. `<p color="red" />`)
    attr: Vec<Attr<'input>>,
    /// Inline styles (e.g. `<p style="color: red;" />`)
    inline: Option<DeclarationBlock<'input>>,
    /// Important styles (e.g. `<style>p { color: red !important; }</style>`)
    important_declarations: HashMap<PropertyId<'input>, (u32, Style<'input>)>,
}

/// Gathers `<style>` declarations from the document
pub fn root<'input, 'arena>(
    root: Element<'input, 'arena>,
) -> impl Iterator<Item = RefCell<CssRuleList<'input>>> + use<'input, 'arena> {
    root.breadth_first()
        .filter_map(|node| node.first_child())
        .filter_map(|node| node.style().cloned())
}

#[cfg(feature = "selectors")]
impl<T> ComputedStyle<T> {
    /// Returns a `ComputedStyle` with the inner value as a reference.
    pub fn as_ref(&self) -> ComputedStyle<&T> {
        match self {
            Self::Some((inner, mode)) => ComputedStyle::Some((inner, *mode)),
            Self::Unparsed => ComputedStyle::Unparsed,
            Self::None => ComputedStyle::None,
        }
    }

    /// Returns an option which is `Some` when the style could be parsed
    pub fn parsed(self) -> Option<Option<(T, Mode)>> {
        match self {
            Self::Some(inner) => Some(Some(inner)),
            Self::Unparsed => None,
            Self::None => Some(None),
        }
    }

    /// Returns an option which is `Some` when the style is present on the element
    pub fn entry(self) -> Option<Option<(T, Mode)>> {
        match self {
            Self::Some(inner) => Some(Some(inner)),
            Self::Unparsed => Some(None),
            Self::None => None,
        }
    }

    /// Returns `Some` only when the computed style is present and could be parsed
    pub fn option(self) -> Option<(T, Mode)> {
        self.parsed().flatten()
    }
}

#[cfg(feature = "selectors")]
impl<'input> ComputedStyles<'input> {
    /// Include all sources of styles
    ///
    /// # Errors
    ///
    /// When styles contain bad selectors
    pub fn with_all(
        self,
        element: Element<'input, '_>,
        styles: &[RefCell<CssRuleList<'input>>],
    ) -> Result<ComputedStyles<'input>, ComputedStylesError<'input>> {
        self.with_inline_style(element)
            .with_attribute(element)
            .with_style(element, styles)?
            .with_inherited(element, styles)
    }

    /// Include the computed styles of a parent element
    ///
    /// # Errors
    ///
    /// When styles contain bad selectors
    pub fn with_inherited(
        mut self,
        element: Element<'input, '_>,
        styles: &[RefCell<CssRuleList<'input>>],
    ) -> Result<ComputedStyles<'input>, ComputedStylesError<'input>> {
        let Some(parent) = Element::parent_element(&element) else {
            return Ok(self);
        };
        if parent.node_type() == node::Type::Document {
            return Ok(self);
        }
        let parent_styles = ComputedStyles::default().with_all(parent, styles)?;
        self.inherited.extend(parent_styles.inherited);
        // From the weakest to the strongest: later ones replace earlier ones
        self.inherited
            .extend(parent_styles.attr.into_iter().map(|attr| {
                (
                    attr.name().to_string(),
                    Style::Static(Static::Attr(attr.clone())),
                )
            }));
        self.inherited.extend(
            parent_styles
                .declarations
                .into_iter()
                .map(|(id, value)| (id.name().to_string(), value.1)),
        );
        let (inline, important_inline) = parent_styles
            .inline
            .map(|style| (style.declarations, style.important_declarations))
            .unzip();
        self.inherited
            .extend(inline.into_iter().flatten().map(|property| {
                (
                    property.property_id().name().to_string(),
                    Style::Static(Static::Css(property)),
                )
            }));
        self.inherited.extend(
            parent_styles
                .important_declarations
                .into_iter()
                .map(|(id, value)| (id.name().to_string(), value.1)),
        );
        self.inherited
            .extend(important_inline.into_iter().flatten().map(|property| {
                (
                    property.property_id().name().to_string(),
                    Style::Static(Static::Css(property)),
                )
            }));
        Ok(self)
    }

    /// Include styles from the `style` attribute
    ///
    /// # Errors
    ///
    /// When styles contain bad selectors
    pub fn with_style(
        mut self,
        element: Element<'input, '_>,
        styles: &[RefCell<CssRuleList<'input>>],
    ) -> Result<ComputedStyles<'input>, ComputedStylesError<'input>> {
        for css in styles {
            for s in &css.borrow().0 {
                self.with_nested_style(element, s, &mut Vec::new(), 0, Mode::Static)?;
            }
        }
        Ok(self)
    }

    /// Include a style within a style scope
    fn with_nested_style(
        &mut self,
        element: Element<'input, '_>,
        style: &rules::CssRule<'input>,
        selector: &mut Vec<String>,
        specificity: u32,
        #[allow(unused_variables)] mode: Mode,
    ) -> Result<(), ComputedStylesError<'input>> {
        use crate::selectors::{SelectElement, Selector};
        use lightningcss::{printer::PrinterOptions, traits::ToCss};
        match style {
            rules::CssRule::Style(r) => {
                for s in &r.selectors.0 {
                    let this_selector =
                        s.to_css_string(PrinterOptions::default()).map_err(|e| {
                            ComputedStylesError::BadSelector {
                                reason: e.to_string(),
                                selector: r.selectors.clone(),
                            }
                        })?;
                    selector.push(this_selector);
                    let select = Selector::new(&selector.join("")).map_err(|e| {
                        ComputedStylesError::BadSelector {
                            reason: format!("{e:#?}"),
                            selector: r.selectors.clone(),
                        }
                    })?;
                    let matches = select.matches_naive(&SelectElement::new(element));
                    selector.pop();
                    if matches {
                        self.add_declarations(&r.declarations, specificity + s.specificity(), mode);
                    }
                }
                Ok(())
            }
            rules::CssRule::Container(rules::container::ContainerRule { rules, .. })
            | rules::CssRule::Media(rules::media::MediaRule { rules, .. }) => {
                for r in &rules.0 {
                    self.with_nested_style(element, r, selector, specificity, Mode::Dynamic)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Include styles from a presentable attribute
    fn with_attribute(self, element: Element<'input, '_>) -> ComputedStyles<'input> {
        let attr = element
            .attributes()
            .into_iter()
            .filter(|attr| {
                attr.name()
                    .attribute_group()
                    .contains(AttributeGroup::Presentation)
            })
            .map(|attr| attr.clone())
            .collect();
        ComputedStyles { attr, ..self }
    }

    fn with_inline_style(self, element: Element<'input, '_>) -> ComputedStyles<'input> {
        let Some(style) = get_attribute_mut!(element, Style) else {
            return self;
        };
        ComputedStyles {
            inline: Some(style.0.clone()),
            ..self
        }
    }

    /// Gets only the style that may be applied from parent elements, ignoring any other
    /// sources of styles.
    pub fn get_inherited(&self, id: &str) -> Option<(Attr<'input>, Mode)> {
        if !AttributeGroup::Presentation
            .parse_attr_id(&Prefix::SVG, id.into())
            .info()
            .contains(AttributeInfo::Inheritable)
        {
            return None;
        }
        self.inherited
            .get(id)
            .cloned()
            .and_then(|style| match style {
                Style::Static(Static::Css(css)) => {
                    css.try_into().map(|attr| (attr, Mode::Static)).ok()
                }
                Style::Dynamic(css) => css.try_into().map(|attr| (attr, Mode::Dynamic)).ok(),
                Style::Static(Static::Attr(attr)) => {
                    if attr.name().info().contains(AttributeInfo::Inheritable) {
                        Some((attr, Mode::Static))
                    } else {
                        None
                    }
                }
            })
    }

    /// Gets the resolved style from a presentation attribute id. A property with a value its
    /// attribute can't have, such as a 3d transform, is [`Attr::Unparsed`].
    pub fn get(&self, id: &AttrId) -> Option<(Attr<'input>, Mode)> {
        debug_assert!(id.attribute_group().contains(AttributeGroup::Presentation));
        let property_id = id.into();
        self.get_from_css_high_priori(&property_id)
            .or_else(|| self.get_from_css_low_priori(&property_id))
            .and_then(|(css, mode)| Some((property_to_attr(css)?, mode)))
            .or_else(|| self.get_from_attr(id))
            .or_else(|| {
                // 7. Inherited
                self.get_inherited(id.local_name())
            })
    }

    /// Gets a computed style as a property if there's a matching [`PropertyId`]
    pub fn get_by_property(&self, id: &PropertyId) -> Option<(Property<'input>, Mode)> {
        self.get_from_css_high_priori(id)
            .or_else(|| self.get_from_css_low_priori(id))
            .or_else(|| {
                if let Ok(attr_id) = AttrId::try_from(id) {
                    let (attr, mode) = self
                        .get_from_attr(&attr_id)
                        .or_else(|| self.get_inherited(attr_id.local_name()))?;
                    return Some((attr.try_into().ok()?, mode));
                }
                match self.inherited.get(id.name()).cloned()? {
                    Style::Static(Static::Css(css)) => Some((css, Mode::Static)),
                    Style::Dynamic(css) => Some((css, Mode::Dynamic)),
                    Style::Static(Static::Attr(attr)) => {
                        Some((attr.try_into().ok()?, Mode::Static))
                    }
                }
            })
    }
    fn get_from_css_high_priori(&self, id: &PropertyId) -> Option<(Property<'input>, Mode)> {
        // 1. Inline important
        self.inline
            .as_ref()
            .and_then(|inline| {
                inline
                    .important_declarations
                    .iter()
                    .find(|css| css.property_id() == *id)
                    .cloned()
                    .map(|css| (css, Mode::Static))
            })
            .or_else(|| {
                // 2. Important declarations
                self.important_declarations
                    .get(id)
                    .cloned()
                    .map(|(_, style)| match style {
                        Style::Static(Static::Css(css)) => (css, Mode::Static),
                        Style::Dynamic(css) => (css, Mode::Dynamic),
                        Style::Static(Static::Attr(_)) => unreachable!(),
                    })
            })
            .or_else(|| {
                // 3. Inline
                self.inline.as_ref().and_then(|inline| {
                    inline
                        .declarations
                        .iter()
                        .find(|css| css.property_id() == *id)
                        .cloned()
                        .map(|css| (css, Mode::Static))
                })
            })
    }

    fn get_from_attr(&self, id: &AttrId) -> Option<(Attr<'input>, Mode)> {
        // 4. Attr
        self.attr
            .iter()
            .find(|attr| attr.name() == id)
            .cloned()
            .map(|attr| (attr, Mode::Static))
    }

    fn get_from_css_low_priori(&self, id: &PropertyId) -> Option<(Property<'input>, Mode)> {
        // 5. Declarations
        self.declarations
            .get(id)
            .cloned()
            .and_then(|(_, style)| match style {
                Style::Static(Static::Css(css)) => Some((css, Mode::Static)),
                Style::Dynamic(css) => Some((css, Mode::Dynamic)),
                Style::Static(Static::Attr(_)) => unreachable!(),
            })
    }

    fn add_declarations(
        &mut self,
        declarations: &lightningcss::declaration::DeclarationBlock<'input>,
        specificity: u32,
        mode: Mode,
    ) {
        Self::set_declarations(
            &mut self.important_declarations,
            &declarations.important_declarations,
            specificity,
            mode,
        );
        Self::set_declarations(
            &mut self.declarations,
            &declarations.declarations,
            specificity,
            mode,
        );
    }

    fn set_declarations(
        record: &mut HashMap<PropertyId<'input>, (u32, Style<'input>)>,
        declarations: &[lightningcss::properties::Property<'input>],
        specificity: u32,
        mode: Mode,
    ) {
        for d in declarations {
            let id = d.property_id();
            if record
                .get(&id)
                .is_some_and(|(other, _)| *other > specificity)
            {
                continue;
            }
            record.insert(id, (specificity, mode.style(Static::Css(d.clone()))));
        }
    }
}

/// Converts to an attribute, which is unparsed when the attribute can't have the value.
#[cfg(feature = "selectors")]
fn property_to_attr(property: Property<'_>) -> Option<Attr<'_>> {
    use lightningcss::printer::PrinterOptions;
    let attr_id = AttrId::try_from(&property.property_id());
    let value = property.value_to_css_string(PrinterOptions::default());
    property.try_into().ok().or_else(|| {
        Some(Attr::Unparsed {
            attr_id: attr_id.ok()?,
            value: value.unwrap_or_default().into(),
        })
    })
}

#[cfg(feature = "selectors")]
impl Mode {
    /// # Panics
    /// If attempting to assign attribute to dynamic style
    fn style(self, style: Static<'_>) -> Style<'_> {
        match self {
            Self::Static => Style::Static(style),
            Self::Dynamic => match style {
                Static::Attr(_) => panic!("cannot style attr as dynamic"),
                Static::Css(property) => Style::Dynamic(property),
            },
        }
    }

    /// Returns whether the source of a style is from an attribute or not
    pub fn is_static(&self) -> bool {
        matches!(self, Self::Static)
    }

    /// Returns whether the source of a style is from a stylesheet or not
    pub fn is_dynamic(&self) -> bool {
        !self.is_static()
    }
}
