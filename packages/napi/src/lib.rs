//! NAPI bindings for OXVG
use napi::{
  Env, Error, JsValue, Status,
  bindgen_prelude::{Either, FromNapiValue, Object, Unknown},
};
use oxvg_actions::{Action, ActionNapi, DerivedState, DerivedStateNapi};
use oxvg_ast::{
  arena::Allocator,
  parse::roxmltree::{parse, parse_tree_with_allocator},
  serialize::{Node as _, Options},
  visitor::Info,
};
use oxvg_optimiser::{Extends, Jobs};
#[macro_use]
extern crate napi_derive;

#[napi(string_enum)]
#[derive(Debug, Default, Clone, Copy)]
/// Set whether to trim whitespace around text.
pub enum Space {
  /// Never modify whitespace characters from the original
  Never,
  /// Determine post-processing based on `xml:space` attributes
  #[default]
  Auto,
  /// Handle whitespace equivalent to default `xml:space` behaviour
  Default,
  /// Handle whitespace equivalent to preserve `xml:space` behaviour
  Preserve,
}

impl From<Space> for oxvg_ast::xmlwriter::Space {
  fn from(value: Space) -> Self {
    match value {
      Space::Never => Self::Never,
      Space::Auto => Self::Auto,
      Space::Default => Self::Default,
      Space::Preserve => Self::Preserve,
    }
  }
}

#[napi(string_enum)]
#[derive(Debug, Default, Clone, Copy)]
/// Indentation preset for XML nodes and attributes.
///
/// Use a number (`0..=255`) for space indentation, `"Tabs"` for tab indentation,
/// or `"None"` to disable indentation.
pub enum Indent {
  /// Do not add indentation or newlines
  #[default]
  None,
  /// Indent using tab characters
  Tabs,
}

fn resolve_indent(indent: Either<u8, Indent>) -> oxvg_ast::xmlwriter::Indent {
  match indent {
    Either::A(spaces) => oxvg_ast::xmlwriter::Indent::Spaces(spaces),
    Either::B(Indent::None) => oxvg_ast::xmlwriter::Indent::None,
    Either::B(Indent::Tabs) => oxvg_ast::xmlwriter::Indent::Tabs,
  }
}

#[napi(object)]
#[derive(Debug, Default)]
/// Options that control how the output SVG document is serialized.
pub struct SerializeOptions {
  /// Use single quote marks instead of double quote.
  pub use_single_quote: Option<bool>,
  /// Set XML nodes indentation (number of spaces, `"Tabs"`, or `"None"`).
  pub indent: Option<Either<u8, Indent>>,
  /// Set whether to trim whitespace around text.
  pub trim_whitespace: Option<Space>,
  /// Set XML attributes indentation (number of spaces, `"Tabs"`, or `"None"`).
  pub attributes_indent: Option<Either<u8, Indent>>,
  /// Write self-closing tags when element is empty.
  pub enable_self_closing: Option<bool>,
  /// Whether to minify while printing attributes and style content.
  pub minify: Option<bool>,
}

impl From<SerializeOptions> for Options {
  fn from(value: SerializeOptions) -> Self {
    let defaults = Self::default();
    Self {
      use_single_quote: value.use_single_quote.unwrap_or(defaults.use_single_quote),
      indent: value.indent.map_or(defaults.indent, resolve_indent),
      trim_whitespace: value
        .trim_whitespace
        .map_or(defaults.trim_whitespace, Into::into),
      attributes_indent: value
        .attributes_indent
        .map_or(defaults.attributes_indent, resolve_indent),
      enable_self_closing: value
        .enable_self_closing
        .unwrap_or(defaults.enable_self_closing),
      minify: value.minify.unwrap_or(defaults.minify),
    }
  }
}

fn validate_jobs_object(env: &Env, config: Option<Object>) -> napi::Result<Option<Jobs>> {
  if let Some(config) = config.as_ref()
    && let Some(invalid_key) = Object::keys(config)?
      .iter()
      .map(String::as_str)
      .find(|k| !Jobs::is_valid_key_camel(k))
  {
    return Err(Error::new(
      Status::GenericFailure,
      format!("Detected invalid optimise key: {invalid_key}"),
    ));
  }

  config
    .map(|j| unsafe { Jobs::from_napi_value(env.raw(), j.raw()) })
    .transpose()
}

#[napi]
#[allow(clippy::needless_pass_by_value)]
/// Optimise an SVG document using the provided config and serialization options
///
/// # Errors
/// - If the document fails to parse
/// - If any of the optimisations fail
/// - If the optimised document fails to serialize
///
/// # Examples
///
/// Optimise svg with the default configuration
///
/// ```js
/// import { optimise } from "@oxvg/napi";
///
/// const result = optimise(`<svg />`);
/// ```
///
/// Or, provide your own config
///
/// ```js
/// import { optimise } from "@oxvg/napi";
///
/// // Only optimise path data
/// const result = optimise(`<svg />`, { convertPathData: {} });
/// ```
///
/// Or, extend a preset
///
/// ```js
/// import { optimise, extend, Extends } from "@oxvg/napi";
///
/// const result = optimise(
///     `<svg />`,
///     extend("Default", { convertPathData: { removeUseless: false } }),
/// );
/// ```
///
/// Or, pretty-print the output
///
/// ```js
/// import { optimise } from "@oxvg/napi";
///
/// const result = optimise(`<svg><rect/></svg>`, null, { indent: 4 });
/// ```
pub fn optimise(
  env: &Env,
  svg: String,
  #[napi(ts_arg_type = "Jobs | undefined | null")] config: Option<Object>,
  options: Option<SerializeOptions>,
) -> napi::Result<String> {
  let config = validate_jobs_object(env, config)?.unwrap_or_default();
  let options = options.map_or_default(Into::into);
  parse(&svg, |dom, allocator| {
    config
      .run(dom, &Info::new(allocator))
      .map_err(generic_error)?;
    dom.serialize_with_options(options).map_err(generic_error)
  })
  .map_err(|e| Error::new(Status::InvalidArg, e.to_string()))?
}

#[napi]
#[allow(clippy::needless_pass_by_value)]
#[allow(clippy::missing_errors_doc)]
/// @see {optimise}
pub fn optimize(
  env: &Env,
  svg: String,
  #[napi(ts_arg_type = "Jobs | undefined | null")] config: Option<Object>,
  options: Option<SerializeOptions>,
) -> napi::Result<String> {
  optimise(env, svg, config, options)
}

#[napi]
#[allow(clippy::needless_pass_by_value)]
/// Returns the given config with omitted options replaced with the config provided by `extends`.
/// I.e. acts like `{ ...extends, ...config }`
pub fn extend(extend: Extends, config: Option<Jobs>) -> Jobs {
  match config {
    Some(ref jobs) => extend.extend(jobs),
    None => extend.jobs(),
  }
}

#[napi]
/// Converts a JSON value of SVGO's `Config["plugins"]` into [`Jobs`].
///
/// Note that this will deduplicate any plugins listed.
///
/// # Errors
///
/// If a config file cannot be deserialized into jobs. This may fail even if
/// the config is valid for SVGO, such as if
///
/// - The config contains custom plugins
/// - The plugin parameters are incompatible with OXVG
/// - The underlying deserialization process fails
///
/// If you believe an errors should be fixed, please raise an issue
/// [here](https://github.com/noahbald/oxvg/issues)
pub fn convert_svgo_config(
  #[napi(
    ts_arg_type = "Array<'preset-default' | {[K in keyof Jobs]: K | { name: K, params?: Jobs[K] }}[keyof Jobs]> | undefined | null"
  )]
  config: Option<Vec<Unknown>>,
) -> Result<Jobs, Error<Status>> {
  Jobs::napi_from_svgo_plugin_config(config)
}

#[allow(clippy::needless_pass_by_value)]
fn generic_error<T: ToString>(err: T) -> Error<Status> {
  Error::new(Status::GenericFailure, err.to_string())
}

#[napi]
/// An actor holds a reference to a document to act upon.
///
/// The actor will embed it's state into the document upon parsing and serializing.
#[allow(clippy::struct_field_names)]
pub struct Actor {
  actor: oxvg_actions::Actor<'static, 'static>,
  source_ptr: *mut str,
  xml_ptr: *mut roxmltree::Document<'static>,
  arena_ptr: *mut oxvg_ast::arena::Arena<'static, 'static>,
  values_ptr: *mut oxvg_ast::arena::Values,
}

#[napi]
impl Actor {
  #[napi(constructor)]
  /// Creates a new actor with a reference to the document. The state of the actor will be
  /// derived from the document's `oxvg:state` element.
  ///
  /// # Errors
  ///
  /// If parsing fails
  pub fn new(document: String) -> napi::Result<Self> {
    let source = Box::leak(document.into_boxed_str());
    let source_ptr = std::ptr::from_mut(source);
    let xml = Box::leak(Box::new(
      roxmltree::Document::parse(source)
        .map_err(|err| oxvg_actions::Error::ParseError(err.to_string()))
        .map_err(|err| Error::new(Status::GenericFailure, err.to_string()))?,
    ));
    let xml_ptr = std::ptr::from_mut(xml);

    let values = Box::leak(Box::new(Allocator::new_values()));
    let arena = Box::leak(Box::new(Allocator::new_arena_with_capacity(
      xml.descendants().len(),
    )));
    let values_ptr = std::ptr::from_mut(values);
    let arena_ptr = std::ptr::from_mut(arena);

    let (root, arena) = parse_tree_with_allocator(xml, arena, values, |root, arena| (root, arena))
      .map_err(|err| oxvg_actions::Error::ParseError(err.to_string()))
      .map_err(|err| Error::new(Status::GenericFailure, err.to_string()))?;

    Ok(Self {
      actor: oxvg_actions::Actor::new(root, arena)
        .map_err(|err| Error::new(Status::GenericFailure, err.to_string()))?,
      source_ptr,
      xml_ptr,
      arena_ptr,
      values_ptr,
    })
  }

  /// Returns a rich state object based on the `oxvg:state` embedded in the document
  ///
  /// # Errors
  ///
  /// If the state is invalid
  #[napi]
  pub fn derive_state(&self) -> napi::Result<DerivedStateNapi> {
    self
      .actor
      .derive_state()
      .as_ref()
      .map(DerivedState::to_napi)
      .map_err(generic_error)
  }

  /// Returns the contents of the clipboard based on the `oxvg:clipboard` embedded in the document.
  ///
  /// # Errors
  ///
  /// When the clipboard fails to serialize
  pub fn clipboard(&self) -> napi::Result<Option<String>> {
    self.actor.derive_clipboard().map_err(generic_error)
  }

  /// Executes the given action and it's arguments upon the document.
  ///
  /// # Errors
  ///
  /// If the action fails
  #[napi]
  pub fn dispatch(&mut self, action: ActionNapi) -> napi::Result<()> {
    self
      .actor
      .dispatch(Action::from_napi(action))
      .map_err(generic_error)
  }

  /// Returns version and application info
  ///
  /// # Errors
  ///
  /// Never
  #[napi]
  pub fn about(&mut self) -> napi::Result<()> {
    self.actor.about().map_err(generic_error)
  }

  /// Copy the selected element(s) to clipboard, separated by newline. Adds deep
  /// copy of selected elements to <oxvg:clipboard>.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn copy(&mut self) -> napi::Result<()> {
    self.actor.copy().map_err(generic_error)
  }

  /// Sets the attribute to selected elements.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  #[allow(clippy::needless_pass_by_value)]
  pub fn attr(&mut self, name: String, value: String) -> napi::Result<()> {
    self.actor.attr(&name, &value).map_err(generic_error)
  }

  /// Toggles the class-name on selected elements.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  #[allow(clippy::needless_pass_by_value)]
  pub fn class(&mut self, name: String) -> napi::Result<()> {
    self.actor.class(&name).map_err(generic_error)
  }

  /// Uses the content in `<oxvg:clipboard>`. If empty, does nothing. Selects the root of the
  /// pasted tree.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn paste(&mut self) -> napi::Result<()> {
    self.actor.paste().map_err(generic_error)
  }

  /// Intersects selected path definitions.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn path_intersect(&mut self) -> napi::Result<()> {
    self.actor.path_intersect().map_err(generic_error)
  }

  /// Unites selected path definitions.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn path_union(&mut self) -> napi::Result<()> {
    self.actor.path_union().map_err(generic_error)
  }

  /// Subtracts selected path definitions.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn path_subtract(&mut self) -> napi::Result<()> {
    self.actor.path_subtract().map_err(generic_error)
  }

  /// XORs selected path definitions.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn path_xor(&mut self) -> napi::Result<()> {
    self.actor.path_xor().map_err(generic_error)
  }

  /// Appends the style to the selected elements style list.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  /// When the given property and/or value is invalid.
  #[napi]
  #[allow(clippy::needless_pass_by_value)]
  pub fn style(&mut self, property: String, value: String) -> napi::Result<()> {
    self.actor.style(&property, &value).map_err(generic_error)
  }

  #[allow(clippy::many_single_char_names)]
  /// Appends the `matrix` function to the element's `transform` attribute.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn matrix(&mut self, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) -> napi::Result<()> {
    self
      .actor
      .matrix(a as f32, b as f32, c as f32, d as f32, e as f32, f as f32)
      .map_err(generic_error)
  }

  /// Appends the `translate` function to the element's `transform` attribute.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn translate(&mut self, x: f64, y: Option<f64>) -> napi::Result<()> {
    self
      .actor
      .translate(x as f32, y.map(|y| y as f32))
      .map_err(generic_error)
  }

  /// Appends the `scale` function to the element's `transform` attribute.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn scale(&mut self, x: f64, y: Option<f64>) -> napi::Result<()> {
    self
      .actor
      .scale(x as f32, y.map(|y| y as f32))
      .map_err(generic_error)
  }

  /// Appends the `rotate` function to the element's `transform` attribute.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn rotate(&mut self, angle: f64, origin: Option<(f64, f64)>) -> napi::Result<()> {
    self
      .actor
      .rotate(angle as f32, origin.map(|(x, y)| (x as f32, y as f32)))
      .map_err(generic_error)
  }

  /// Appends the `skewX` function to the element's `transform` attribute.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn skew_x(&mut self, angle: f64) -> napi::Result<()> {
    self.actor.skew_x(angle as f32).map_err(generic_error)
  }

  /// Appends the `skewY` function to the element's `transform` attribute.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn skew_y(&mut self, angle: f64) -> napi::Result<()> {
    self.actor.skew_y(angle as f32).map_err(generic_error)
  }

  /// Creates a new SVG element and inserts it into the current selection.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn insert(&mut self, qual_name: String) -> napi::Result<()> {
    self.actor.insert(&qual_name.into()).map_err(generic_error)
  }

  /// Creates a new element and inserts it into the current selection.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn insert_n_s(&mut self, qual_name: String) -> napi::Result<()> {
    self.actor.insert(&qual_name.into()).map_err(generic_error)
  }

  /// Creates a deep copy of each selected element and puts it after the selected element.
  /// Selection moved to copies.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn duplicate(&mut self) -> napi::Result<()> {
    self.actor.duplicate().map_err(generic_error)
  }

  /// Wraps each selected element in the given element. Adjacent selections will be grouped within the
  /// same element. Selection moved to the created elements.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn wrap(&mut self, qual_name: String) -> napi::Result<()> {
    self.actor.wrap(&qual_name.into()).map_err(generic_error)
  }

  /// Wraps each element in `<symbol>` under the root `<svg>` and creates an adjacent `<use>` element, referencing `<symbol>` by a random id. Selects the new use elements.
  ///
  /// # Errors
  ///
  /// When root element is missing or if random id cannot be generated.
  #[napi]
  pub fn clone(&mut self) -> napi::Result<()> {
    self.actor.clone().map_err(generic_error)
  }

  /// Wraps each selected element in an
  /// [anchor link element](https://developer.mozilla.org/en-US/docs/Web/SVG/Reference/Element/a).
  /// Adjacent selections will be grouped within the same link. Selection moved to links.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn anchor_link(&mut self, href: String) -> napi::Result<()> {
    self.actor.anchor_link(&href.into()).map_err(generic_error)
  }

  /// Wraps each selected element in a
  /// [group element](https://developer.mozilla.org/en-US/docs/Web/SVG/Reference/Element/g).
  /// Adjacent selections will be grouped within the same element. Selection moved to groups.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn group(&mut self) -> napi::Result<()> {
    self.actor.group().map_err(generic_error)
  }

  /// Removes each selected element from the document. Deselects.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn delete(&mut self) -> napi::Result<()> {
    self.actor.delete().map_err(generic_error)
  }

  /// Removes the selected elements, replacing itself with it's children. Selection moved to children.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn flatten(&mut self) -> napi::Result<()> {
    self.actor.flatten().map_err(generic_error)
  }

  /// Moves the selected elements to be in front of all it's siblings.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn front(&mut self) -> napi::Result<()> {
    self.actor.front().map_err(generic_error)
  }

  /// Moves the selected elements to be in front of their next sibling.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn push(&mut self) -> napi::Result<()> {
    self.actor.push().map_err(generic_error)
  }

  /// Moves the selected elements to be behind their previous sibling.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn pull(&mut self) -> napi::Result<()> {
    self.actor.pull().map_err(generic_error)
  }

  /// Moves the selected elements to be behind all of it's siblings.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn back(&mut self) -> napi::Result<()> {
    self.actor.back().map_err(generic_error)
  }

  /// Moves the selected element into the start of it's next sibling. Does nothing if it's the last child.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn step_in(&mut self) -> napi::Result<()> {
    self.actor.step_in().map_err(generic_error)
  }

  /// Moves the selected element up to be behind it's parent.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn step_out(&mut self) -> napi::Result<()> {
    self.actor.step_out().map_err(generic_error)
  }

  /// Removes OXVG state from the document
  ///
  /// # Errors
  ///
  /// If the state fails to update
  #[napi]
  pub fn forget(&mut self) -> napi::Result<()> {
    self.actor.forget().map_err(generic_error)
  }

  /// Updates the state of the actor to point to the elements matching the given selector.
  /// Elements can also be selected by a space/comma separated list of allocation-id
  /// integers.
  ///
  /// # Errors
  ///
  /// If the query is invalid
  #[napi]
  #[allow(clippy::needless_pass_by_value)]
  pub fn select(&mut self, query: String) -> napi::Result<()> {
    self.actor.select(&query).map_err(generic_error)
  }

  /// Updates the state of the actor to point to the elements matching the given selector,
  /// including any previous selections.
  /// Elements can also be selected by a space/comma separated list of allocation-id
  /// integers.
  ///
  /// # Errors
  ///
  /// If the query is invalid
  #[napi]
  #[allow(clippy::needless_pass_by_value)]
  pub fn select_more(&mut self, query: String) -> napi::Result<()> {
    self.actor.select_more(&query).map_err(generic_error)
  }

  /// Selects the first-child of the current selection. Does nothing if the selection has no children.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn first_child(&mut self) -> napi::Result<()> {
    self.actor.first_child().map_err(generic_error)
  }

  /// Selects the previous-sibling of the current selection. Does nothing if the selection is the first-child.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn previous_sibling(&mut self) -> napi::Result<()> {
    self.actor.previous_sibling().map_err(generic_error)
  }

  /// Selects the next-sibling of the current selection. Does nothing if the selection is the first-child.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn next_sibling(&mut self) -> napi::Result<()> {
    self.actor.next_sibling().map_err(generic_error)
  }

  /// Selects the last-child of the current selection. Does nothing if the selection has no children.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn last_child(&mut self) -> napi::Result<()> {
    self.actor.last_child().map_err(generic_error)
  }

  /// Selects the parent of the current selection. Does nothing if the selection is the root.
  ///
  /// # Errors
  ///
  /// When root element is missing.
  #[napi]
  pub fn parent(&mut self) -> napi::Result<()> {
    self.actor.parent().map_err(generic_error)
  }

  /// Updates the state of the actor to deselected any selected nodes.
  ///
  /// # Errors
  ///
  /// If the state fails to update
  #[napi]
  pub fn deselect(&mut self) -> napi::Result<()> {
    self.actor.deselect().map_err(generic_error)
  }

  /// Returns the actor's updated document as a string
  ///
  /// # Errors
  ///
  /// If serialization fails
  #[napi]
  pub fn document(&self, options: Option<SerializeOptions>) -> napi::Result<String> {
    self
      .actor
      .root
      .serialize_with_options(options.map_or_default(Into::into))
      .map_err(generic_error)
  }
}

impl Drop for Actor {
  fn drop(&mut self) {
    unsafe {
      drop(Box::from_raw(self.source_ptr));
      drop(Box::from_raw(self.xml_ptr));
      drop(Box::from_raw(self.arena_ptr));
      drop(Box::from_raw(self.values_ptr));
    }
  }
}
