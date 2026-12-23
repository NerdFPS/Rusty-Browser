// Ported from Falco (MIT, github.com/poxk/Falco), file: src/dom/mod.rs
//! DOM — Document Object Model.
//!
//! A minimal but real DOM: Element nodes (with tag + attributes), Text nodes,
//! Comment nodes, and a Document root. Siblings are stored as a Vec; children
//! live inside Element. This avoids the classic `Rc<RefCell<Vec<Node>>>` cycle
//! headache and lets the layout engine traverse by reference efficiently.

pub use crate::attrs::Attrs;

/// A DOM node. We use a single enum rather than a trait object — matches how
/// browsers actually store DOM internally (discriminated unions are fast).
#[derive(Debug, Clone)]
pub enum Node {
    Document(DocumentData),
    Element(ElementData),
    Text(TextData),
    Comment(String),
    Doctype(DoctypeData),
}

#[derive(Debug, Clone)]
pub struct DocumentData {
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, Default)]
pub struct ElementData {
    pub tag: String,
    pub attrs: Attrs,
    pub children: Vec<Node>,
    /// Shadow tree of the element, shown in place of its children.
    pub shadow: Option<Vec<Node>>,
    /// Identity in the live document; 0 if there is none.
    pub uid: u32,
    /// Combination of [`HOVER`], [`FOCUS`], [`FOCUS_WITHIN`] and
    /// [`DEFINED`].
    pub state: u8,
}

/// The pointer is over the element ([`ElementData::state`]).
pub const HOVER: u8 = 1;
/// The element has the keyboard focus.
pub const FOCUS: u8 = 2;
/// The element or a descendant has the keyboard focus.
pub const FOCUS_WITHIN: u8 = 4;
/// A script has given a class to the custom element.
pub const DEFINED: u8 = 8;

#[derive(Debug, Clone)]
pub struct TextData {
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct DoctypeData {
    pub name: String,
}

impl Node {
    pub fn element(tag: impl Into<String>) -> Self {
        Node::Element(ElementData {
            tag: tag.into().to_lowercase(),
            ..ElementData::default()
        })
    }

    pub fn text(s: impl Into<String>) -> Self {
        Node::Text(TextData { text: s.into() })
    }

    pub fn as_element(&self) -> Option<&ElementData> {
        if let Node::Element(e) = self {
            Some(e)
        } else {
            None
        }
    }

    pub fn as_element_mut(&mut self) -> Option<&mut ElementData> {
        if let Node::Element(e) = self {
            Some(e)
        } else {
            None
        }
    }

    pub fn as_text(&self) -> Option<&TextData> {
        if let Node::Text(t) = self {
            Some(t)
        } else {
            None
        }
    }

    /// True if this node is "inline" by default (per HTML spec heuristics).
    /// Used by layout to decide block vs inline flow at the root level.
    pub fn is_inline(&self) -> bool {
        match self {
            Node::Text(_) => true,
            Node::Element(e) => matches!(
                e.tag.as_str(),
                "a" | "abbr"
                    | "b"
                    | "bdi"
                    | "bdo"
                    | "br"
                    | "cite"
                    | "code"
                    | "dfn"
                    | "em"
                    | "i"
                    | "kbd"
                    | "label"
                    | "mark"
                    | "q"
                    | "rp"
                    | "rt"
                    | "ruby"
                    | "s"
                    | "samp"
                    | "small"
                    | "span"
                    | "strong"
                    | "sub"
                    | "sup"
                    | "time"
                    | "u"
                    | "var"
                    | "wbr"
                    | "img"
                    | "input"
            ),
            _ => false,
        }
    }

    /// Tag is a "void" element — has no closing tag and no children.
    pub fn is_void_tag(tag: &str) -> bool {
        matches!(
            tag,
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
        )
    }
}

impl ElementData {
    pub fn new(tag: impl Into<String>) -> Self {
        Self {
            tag: tag.into(),
            ..Self::default()
        }
    }

    pub fn get_attr(&self, name: &str) -> Option<&str> {
        self.attrs.get(name).map(|s| s.as_str())
    }

    pub fn has_class(&self, class: &str) -> bool {
        if let Some(c) = self.attrs.get("class") {
            c.split_whitespace().any(|c| c == class)
        } else {
            false
        }
    }

    pub fn id(&self) -> Option<&str> {
        self.attrs.get("id").map(|s| s.as_str())
    }

    pub fn classes(&self) -> Vec<&str> {
        self.attrs
            .get("class")
            .map(|c| c.split_whitespace().collect())
            .unwrap_or_default()
    }
}
