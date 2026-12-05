//! Data-only element catalog in the document shape Grapheme already accepts.
//!
//! [`ElementCatalog::parse`] checks the same fields as
//! `GraphemeEngine::builder().element_catalog`: `$catalog`, elements, props
//! (`Text`, `String`, `Int`, `Float`, `Bool`), and event payload params
//! (`String`, `Int`, `Float`, `Bool`). The compiler uses that data to type-check
//! a view. This crate does not draw from the document; adapters do.

use std::sync::OnceLock;

use serde_json::{Map, Value as JsonValue};

/// Document name of the v0 widget catalog.
pub const CATALOG_NAME: &str = "rndr-view/v0";

/// JSON text of [`CATALOG_NAME`], suitable for `element_catalog`.
pub fn catalog_json() -> &'static str {
    include_str!("../catalog/v0.json")
}

/// Prop types a catalog document may declare.
///
/// `Text` accepts any scalar. The others name a single scalar type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropType {
    /// Any scalar, shown as text.
    Text,
    /// `String`.
    String,
    /// `Int`.
    Int,
    /// `Float`. An `Int` literal is a different type in the compiler.
    Float,
    /// `Bool`.
    Bool,
}

impl PropType {
    /// Catalog spelling of this type.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::String => "String",
            Self::Int => "Int",
            Self::Float => "Float",
            Self::Bool => "Bool",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "Text" => Some(Self::Text),
            "String" => Some(Self::String),
            "Int" => Some(Self::Int),
            "Float" => Some(Self::Float),
            "Bool" => Some(Self::Bool),
            _ => None,
        }
    }
}

/// One parameter an event payload supplies when the event fires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogParam {
    /// Parameter name, without `$`.
    pub name: String,
    /// `String`, `Int`, `Float`, or `Bool`.
    pub ty: String,
}

/// An event a catalog element can bind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEvent {
    /// Event name, such as `click` or `change`.
    pub name: String,
    /// Params the host fills in. Empty for `Button` `click`.
    pub payload: Vec<CatalogParam>,
}

/// A named prop and the type of its expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogProp {
    /// Prop name.
    pub name: String,
    /// Declared type.
    pub ty: PropType,
}

/// One element in a catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogElement {
    /// Element name used in view source (`Button`, `Card`, …).
    pub name: String,
    /// View role (`button`, `text`, `group`, …).
    pub role: String,
    /// Accepts positional content, stored as the `content` prop.
    pub content: bool,
    /// May contain child elements.
    pub children: bool,
    /// Named props.
    pub props: Vec<CatalogProp>,
    /// Events the element may bind.
    pub events: Vec<CatalogEvent>,
}

impl CatalogElement {
    /// Prop declared under `name`.
    pub fn prop(&self, name: &str) -> Option<&CatalogProp> {
        self.props.iter().find(|prop| prop.name == name)
    }

    /// Event declared under `name`.
    pub fn event(&self, name: &str) -> Option<&CatalogEvent> {
        self.events.iter().find(|event| event.name == name)
    }

    /// The element declares at least one event.
    pub fn interactive(&self) -> bool {
        !self.events.is_empty()
    }
}

/// Why a catalog document was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogError {
    message: String,
}

impl CatalogError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid element catalog: {}", self.message)
    }
}

impl std::error::Error for CatalogError {}

/// Elements a view tree is checked against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementCatalog {
    name: String,
    elements: Vec<CatalogElement>,
}

impl ElementCatalog {
    /// The shipped v0 catalog, parsed once.
    pub fn v0() -> &'static Self {
        static CATALOG: OnceLock<ElementCatalog> = OnceLock::new();
        CATALOG.get_or_init(|| {
            let catalog =
                ElementCatalog::parse(catalog_json()).expect("rndr_view v0 catalog is valid");
            assert_eq!(catalog.name(), CATALOG_NAME);
            catalog
        })
    }

    /// Parse a catalog document.
    ///
    /// `$catalog` is the name unknown-element errors use. Prop types are
    /// `Text`, `String`, `Int`, `Float`, and `Bool`. Payload param types are
    /// `String`, `Int`, `Float`, and `Bool`.
    pub fn parse(json: &str) -> Result<Self, CatalogError> {
        let value: JsonValue = serde_json::from_str(json)
            .map_err(|err| CatalogError::new(format!("catalog document is not JSON: {err}")))?;
        Self::from_value(&value)
    }

    /// Name recorded in the document (`$catalog`).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Element declared under `name`.
    pub fn element(&self, name: &str) -> Option<&CatalogElement> {
        self.elements.iter().find(|element| element.name == name)
    }

    /// Elements in document order.
    pub fn elements(&self) -> &[CatalogElement] {
        &self.elements
    }

    fn from_value(value: &JsonValue) -> Result<Self, CatalogError> {
        let obj = expect_object(value, "element catalog")?;
        let name_value = obj
            .get("$catalog")
            .ok_or_else(|| CatalogError::new("element catalog is missing string \"$catalog\""))?;
        let name = expect_name(name_value, "element catalog \"$catalog\"")?;
        for key in obj.keys() {
            if key != "$catalog" && key != "elements" {
                return Err(invalid_named(&name, format!("has unknown field '{key}'")));
            }
        }
        let elements_value = obj
            .get("elements")
            .ok_or_else(|| invalid_named(&name, "is missing \"elements\""))?;
        let elements = elements_value
            .as_array()
            .ok_or_else(|| invalid_named(&name, "\"elements\" must be an array"))?;
        let mut parsed = Vec::with_capacity(elements.len());
        for (index, element) in elements.iter().enumerate() {
            parsed.push(parse_element(&name, index, element)?);
        }
        let mut seen = Vec::new();
        for element in &parsed {
            if seen
                .iter()
                .any(|existing: &String| existing == &element.name)
            {
                return Err(invalid_named(
                    &name,
                    format!("declares element '{}' more than once", element.name),
                ));
            }
            seen.push(element.name.clone());
        }
        Ok(Self {
            name,
            elements: parsed,
        })
    }
}

fn parse_element(
    catalog: &str,
    index: usize,
    value: &JsonValue,
) -> Result<CatalogElement, CatalogError> {
    let obj = expect_object(
        value,
        &format!("element catalog '{catalog}' element {index}"),
    )?;
    for key in obj.keys() {
        if !matches!(
            key.as_str(),
            "name" | "role" | "content" | "children" | "props" | "events"
        ) {
            return Err(invalid_named(
                catalog,
                format!("element {index} has unknown field '{key}'"),
            ));
        }
    }
    let name = expect_name(
        obj.get("name").ok_or_else(|| {
            invalid_named(
                catalog,
                format!("element {index} is missing string \"name\""),
            )
        })?,
        &format!("element catalog '{catalog}' element {index} \"name\""),
    )?;
    if name == "if" || name == "for" {
        return Err(invalid_named(
            catalog,
            format!("element '{name}' is reserved for view control flow"),
        ));
    }
    let where_ = format!("element '{name}'");
    let role = expect_name(
        obj.get("role").ok_or_else(|| {
            invalid_named(catalog, format!("{where_} is missing string \"role\""))
        })?,
        &format!("element catalog '{catalog}' {where_} \"role\""),
    )?;
    let content = expect_bool(obj.get("content"), catalog, &where_, "content")?;
    let children = expect_bool(obj.get("children"), catalog, &where_, "children")?;
    let props = parse_props(catalog, &where_, obj.get("props"))?;
    let events = parse_events(catalog, &where_, obj.get("events"))?;
    Ok(CatalogElement {
        name,
        role,
        content,
        children,
        props,
        events,
    })
}

fn parse_props(
    catalog: &str,
    element: &str,
    value: Option<&JsonValue>,
) -> Result<Vec<CatalogProp>, CatalogError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let items = value
        .as_array()
        .ok_or_else(|| invalid_named(catalog, format!("{element} \"props\" must be an array")))?;
    let mut props = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let obj = expect_object(
            item,
            &format!("element catalog '{catalog}' {element} prop {index}"),
        )?;
        for key in obj.keys() {
            if key != "name" && key != "type" {
                return Err(invalid_named(
                    catalog,
                    format!("{element} prop {index} has unknown field '{key}'"),
                ));
            }
        }
        let name = expect_name(
            obj.get("name").ok_or_else(|| {
                invalid_named(
                    catalog,
                    format!("{element} prop {index} is missing string \"name\""),
                )
            })?,
            &format!("element catalog '{catalog}' {element} prop {index} \"name\""),
        )?;
        if props.iter().any(|prop: &CatalogProp| prop.name == name) {
            return Err(invalid_named(
                catalog,
                format!("{element} declares prop '{name}' more than once"),
            ));
        }
        let ty_raw = expect_string(
            obj.get("type").ok_or_else(|| {
                invalid_named(
                    catalog,
                    format!("{element} prop '{name}' is missing string \"type\""),
                )
            })?,
            &format!("element catalog '{catalog}' {element} prop '{name}' \"type\""),
        )?;
        let Some(ty) = PropType::parse(&ty_raw) else {
            return Err(invalid_named(
                catalog,
                format!(
                    "{element} prop '{name}' has unknown type '{ty_raw}'; expected Text, String, Int, Float or Bool"
                ),
            ));
        };
        props.push(CatalogProp { name, ty });
    }
    Ok(props)
}

fn parse_events(
    catalog: &str,
    element: &str,
    value: Option<&JsonValue>,
) -> Result<Vec<CatalogEvent>, CatalogError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let items = value
        .as_array()
        .ok_or_else(|| invalid_named(catalog, format!("{element} \"events\" must be an array")))?;
    let mut events = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let obj = expect_object(
            item,
            &format!("element catalog '{catalog}' {element} event {index}"),
        )?;
        for key in obj.keys() {
            if key != "name" && key != "payload" {
                return Err(invalid_named(
                    catalog,
                    format!("{element} event {index} has unknown field '{key}'"),
                ));
            }
        }
        let name = expect_name(
            obj.get("name").ok_or_else(|| {
                invalid_named(
                    catalog,
                    format!("{element} event {index} is missing string \"name\""),
                )
            })?,
            &format!("element catalog '{catalog}' {element} event {index} \"name\""),
        )?;
        if events.iter().any(|event: &CatalogEvent| event.name == name) {
            return Err(invalid_named(
                catalog,
                format!("{element} declares event '{name}' more than once"),
            ));
        }
        let payload = parse_payload(catalog, element, &name, obj.get("payload"))?;
        events.push(CatalogEvent { name, payload });
    }
    Ok(events)
}

fn parse_payload(
    catalog: &str,
    element: &str,
    event: &str,
    value: Option<&JsonValue>,
) -> Result<Vec<CatalogParam>, CatalogError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let items = value.as_array().ok_or_else(|| {
        invalid_named(
            catalog,
            format!("{element} event '{event}' \"payload\" must be an array"),
        )
    })?;
    let mut params = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let obj = expect_object(
            item,
            &format!("element catalog '{catalog}' {element} event '{event}' payload {index}"),
        )?;
        for key in obj.keys() {
            if key != "name" && key != "type" {
                return Err(invalid_named(
                    catalog,
                    format!("{element} event '{event}' payload {index} has unknown field '{key}'"),
                ));
            }
        }
        let name = expect_name(
            obj.get("name").ok_or_else(|| {
                invalid_named(
                    catalog,
                    format!("{element} event '{event}' payload {index} is missing string \"name\""),
                )
            })?,
            &format!(
                "element catalog '{catalog}' {element} event '{event}' payload {index} \"name\""
            ),
        )?;
        if params.iter().any(|param: &CatalogParam| param.name == name) {
            return Err(invalid_named(
                catalog,
                format!("{element} event '{event}' declares payload param '{name}' more than once"),
            ));
        }
        let ty_raw = expect_string(
            obj.get("type").ok_or_else(|| {
                invalid_named(
                    catalog,
                    format!(
                        "{element} event '{event}' payload param '{name}' is missing string \"type\""
                    ),
                )
            })?,
            &format!(
                "element catalog '{catalog}' {element} event '{event}' payload param '{name}' \"type\""
            ),
        )?;
        if !matches!(ty_raw.as_str(), "String" | "Int" | "Float" | "Bool") {
            return Err(invalid_named(
                catalog,
                format!(
                    "{element} event '{event}' payload param '{name}' has unknown type '{ty_raw}'; expected String, Int, Float or Bool"
                ),
            ));
        }
        params.push(CatalogParam { name, ty: ty_raw });
    }
    Ok(params)
}

fn expect_bool(
    value: Option<&JsonValue>,
    catalog: &str,
    element: &str,
    field: &str,
) -> Result<bool, CatalogError> {
    match value {
        None => Ok(false),
        Some(JsonValue::Bool(flag)) => Ok(*flag),
        Some(_) => Err(invalid_named(
            catalog,
            format!("{element} \"{field}\" must be a boolean"),
        )),
    }
}

fn expect_object<'a>(
    value: &'a JsonValue,
    what: &str,
) -> Result<&'a Map<String, JsonValue>, CatalogError> {
    value
        .as_object()
        .ok_or_else(|| CatalogError::new(format!("{what} must be a JSON object")))
}

fn expect_string(value: &JsonValue, what: &str) -> Result<String, CatalogError> {
    value
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| CatalogError::new(format!("{what} must be a string")))
}

fn expect_name(value: &JsonValue, what: &str) -> Result<String, CatalogError> {
    let name = expect_string(value, what)?;
    if name.is_empty() || name != name.trim() {
        return Err(CatalogError::new(format!(
            "{what} must be a non-empty name with no surrounding whitespace"
        )));
    }
    Ok(name)
}

fn invalid_named(catalog: &str, message: impl Into<String>) -> CatalogError {
    CatalogError::new(format!(
        "invalid element catalog '{catalog}': {}",
        message.into()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v0_catalog_names_every_shipped_element() {
        let catalog = ElementCatalog::v0();
        assert_eq!(catalog.name(), CATALOG_NAME);
        let names: Vec<_> = catalog
            .elements()
            .iter()
            .map(|element| element.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "Card",
                "Surface",
                "Callout",
                "Badge",
                "Switch",
                "Checkbox",
                "Slider",
                "ProgressBar",
                "ProgressRing",
                "Spinner",
                "Avatar",
                "Button",
                "Text",
                "Glow",
            ]
        );
        let card = catalog.element("Card").unwrap();
        assert!(card.children);
        assert_eq!(card.prop("elevation").unwrap().ty, PropType::Float);
        let switch = catalog.element("Switch").unwrap();
        assert!(switch.interactive());
        assert_eq!(switch.event("change").unwrap().payload[0].ty, "Bool");
        let button = catalog.element("Button").unwrap();
        assert!(button.event("click").unwrap().payload.is_empty());
        let text = catalog.element("Text").unwrap();
        assert!(text.content);
        assert!(!text.children);
    }

    #[test]
    fn rejects_unknown_prop_types_and_duplicate_elements() {
        let err = ElementCatalog::parse(
            r#"{"$catalog":"sample","elements":[{"name":"Box","role":"group","props":[{"name":"tint","type":"Colour"}]}]}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("catalog 'sample'") && err.contains("unknown type 'Colour'"),
            "{err}"
        );

        let err = ElementCatalog::parse(
            r#"{"$catalog":"sample","elements":[{"name":"Box","role":"group","events":[{"name":"spin","payload":[{"name":"value","type":"Text"}]}]}]}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("payload param 'value'") && err.contains("unknown type 'Text'"),
            "{err}"
        );

        let err = ElementCatalog::parse(
            r#"{"$catalog":"sample","elements":[{"name":"Box","role":"group"},{"name":"Box","role":"group"}]}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("declares element 'Box' more than once"),
            "{err}"
        );
    }
}
