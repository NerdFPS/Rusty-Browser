// Ported from Falco (MIT, github.com/poxk/Falco), file: src/style/mod.rs
//! Style — cascade, inheritance, computed values.
//!
//! For each element we compute a `ComputedStyle` containing the resolved
//! values of every property the layout engine and painter care about.
//! Inheritance flows from parent to child for inheritable properties

mod apply;
mod tree;

pub use tree::{build_style_tree, element_style, StyleTree};

use crate::css::{Color, Linear};
use core_dom::dom::ElementData;
use std::collections::HashMap;
use std::sync::Arc;

/// All computed properties the engine cares about. We keep this small and
/// focused — adding new properties just means adding fields here and
/// handling them in the cascade + layout/paint code.
#[derive(Debug, Clone)]
pub struct ComputedStyle {
    /// How many lists the element is in, itself included.
    pub list_depth: u8,
    pub display: Display,
    pub position: Position,
    pub color: Color,
    pub background_color: Color,
    pub background_image: Option<BackgroundImage>,
    /// Images under `background_image`, from top to bottom.
    pub lower_backgrounds: Vec<Mask>,
    pub font_size: f32, // px
    pub font_weight: u16,
    pub font_style: FontStyle,
    /// Lower case, separated by commas.
    pub font_family: Arc<str>,
    pub line_height: f32, // multiplier (1.5 = 1.5em)
    /// A line height that does not follow the font size.
    pub line_height_px: Option<f32>,
    pub text_align: TextAlign,
    /// Moves the start of the first line.
    pub text_indent: Linear,
    /// Only the shape of this image is painted, in the background colour.
    pub mask: Option<Box<Mask>>,
    /// The background shows in the letters only.
    pub clip_to_text: bool,
    pub text_fill: Option<Color>,
    pub white_space: WhiteSpace,
    /// Words too long for the line may be cut anywhere.
    pub break_words: bool,
    pub margin: EdgeSizes,
    /// `margin-left: auto` / `margin-right: auto` (the size in `margin` is 0).
    pub margin_left_auto: bool,
    pub margin_right_auto: bool,
    pub margin_top_auto: bool,
    pub margin_bottom_auto: bool,
    pub padding: EdgeSizes,
    /// Parts of `margin` and `padding` that are percentages of the width of
    /// the container.
    pub margin_percent: EdgeSizes,
    pub padding_percent: EdgeSizes,
    pub border: BorderEdges,
    pub border_radius: BorderRadius,
    pub width: Option<Length>,
    pub height: Option<Length>,
    pub min_width: Option<Length>,
    pub max_width: Option<Length>,
    pub min_height: Option<Length>,
    pub max_height: Option<Length>,
    /// Width divided by height.
    pub aspect_ratio: Option<f32>,
    pub top: Option<Length>,
    pub right: Option<Length>,
    pub bottom: Option<Length>,
    pub left: Option<Length>,
    pub z_index: Option<i32>,
    pub overflow: Overflow,
    pub opacity: f32,
    pub box_shadow: Vec<BoxShadow>,
    pub flex_direction: FlexDirection,
    pub justify_content: JustifyContent,
    pub align_items: AlignItems,
    pub flex_wrap: FlexWrap,
    pub row_gap: f32,
    pub column_gap: f32,
    pub align_self: Option<AlignItems>,
    pub order: i32,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Option<Length>,
    pub custom_properties: Arc<HashMap<String, String>>,
    pub box_sizing: BoxSizing,
    /// Properties without a field of their own (grid, svg...), as text.
    pub property_store: HashMap<String, String>,
    /// Offset from `transform` and `translate`; percentages of the box itself.
    pub translate: Option<(Linear, Linear)>,
    /// Text of a `::before` or `::after`; `None` if it is not generated.
    pub content: Option<String>,
    pub background_size: BackgroundSize,
    pub background_position: (Linear, Linear),
    /// Horizontally and vertically.
    pub background_repeat: (bool, bool),
    /// The pointer goes through (`pointer-events: none`).
    pub click_through: bool,
    /// Object-fit for images.
    pub object_fit: ObjectFit,
    /// Float property (left, right, none).
    pub float: Float,
    /// Clear property (left, right, both, none).
    pub clear: Clear,
    /// Outline (shorthand).
    pub outline_width: f32,
    pub outline_color: Color,
    pub outline_style: BorderStyle,
    /// Vertical-align.
    pub vertical_align: VerticalAlign,
    /// Cursor type.
    pub cursor: CursorType,
    /// Text decoration (stored here too for convenience).
    pub text_decoration: TextDecoration,
    pub text_transform: TextTransform,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    /// List style.
    pub list_style_type: ListStyleType,
    /// `display` is something other than the default of its element: a list
    /// item loses its marker.
    pub plain_item: bool,
    /// Table layout.
    pub table_layout: TableLayout,
    pub border_collapse: BorderCollapse,
    /// Visibility.
    pub visibility: Visibility,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum BackgroundSize {
    #[default]
    Auto,
    Cover,
    Contain,
    Size(Option<Linear>, Option<Linear>),
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ObjectFit {
    #[default]
    Fill,
    Contain,
    Cover,
    None,
    ScaleDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Float {
    #[default]
    None,
    Left,
    Right,
    InlineStart,
    InlineEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Clear {
    #[default]
    None,
    Left,
    Right,
    Both,
    InlineStart,
    InlineEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum VerticalAlign {
    #[default]
    Baseline,
    Top,
    Middle,
    Bottom,
    Sub,
    Super,
    TextTop,
    TextBottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum CursorType {
    #[default]
    Auto,
    Default,
    Pointer,
    Text,
    Wait,
    Crosshair,
    NotAllowed,
    Help,
    Move,
    Grab,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum TextDecoration {
    #[default]
    None,
    Underline,
    LineThrough,
    Overline,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum TextTransform {
    #[default]
    None,
    Uppercase,
    Lowercase,
    Capitalize,
    FullWidth,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ListStyleType {
    #[default]
    Disc,
    Circle,
    Square,
    None,
    Decimal,
    DecimalLeadingZero,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum TableLayout {
    #[default]
    Auto,
    Fixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum BorderCollapse {
    #[default]
    Separate,
    Collapse,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Visibility {
    #[default]
    Visible,
    Hidden,
    Collapse,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BoxSizing {
    ContentBox,
    BorderBox,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
    /// Stays where the flow puts it.
    Sticky,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WhiteSpace {
    Normal,
    Pre,
    PreWrap,
    Nowrap,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BorderRadius {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_left: f32,
    pub bottom_right: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Overflow {
    Visible,
    Hidden,
    Auto,
    Scroll,
}

#[derive(Debug, Clone)]
pub struct BoxShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
    pub inset: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BackgroundImage {
    LinearGradient {
        angle: f32,
        stops: Vec<(f32, Color)>,
        /// From the centre outwards instead.
        radial: bool,
    },
    Url(String),
}

/// `mask`, or one of several backgrounds: they have the same parts.
#[derive(Debug, Clone, PartialEq)]
pub struct Mask {
    pub image: Option<BackgroundImage>,
    pub size: BackgroundSize,
    pub position: (Linear, Linear),
    pub repeat: (bool, bool),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FlexDirection {
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JustifyContent {
    FlexStart,
    FlexEnd,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AlignItems {
    Stretch,
    FlexStart,
    Center,
    FlexEnd,
    Baseline,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FlexWrap {
    Nowrap,
    Wrap,
    WrapReverse,
}

impl Default for ComputedStyle {
    fn default() -> Self {
        Self {
            list_depth: 0,
            display: Display::Inline,
            position: Position::Static,
            color: Color::BLACK,
            background_color: Color::TRANSPARENT,
            background_image: None,
            lower_backgrounds: Vec::new(),
            font_size: 16.0,
            font_weight: 400,
            font_style: FontStyle::Normal,
            font_family: "sans-serif".into(),
            line_height: 1.2,
            line_height_px: None,
            text_align: TextAlign::Left,
            text_indent: Linear::px(0.0),
            mask: None,
            clip_to_text: false,
            text_fill: None,
            white_space: WhiteSpace::Normal,
            break_words: false,
            margin: EdgeSizes::default(),
            margin_left_auto: false,
            margin_right_auto: false,
            margin_top_auto: false,
            margin_bottom_auto: false,
            padding: EdgeSizes::default(),
            margin_percent: EdgeSizes::default(),
            padding_percent: EdgeSizes::default(),
            border: BorderEdges::default(),
            border_radius: BorderRadius::default(),
            width: None,
            height: None,
            min_width: None,
            max_width: None,
            min_height: None,
            max_height: None,
            aspect_ratio: None,
            top: None,
            right: None,
            bottom: None,
            left: None,
            z_index: None,
            overflow: Overflow::Visible,
            opacity: 1.0,
            box_shadow: Vec::new(),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::Stretch,
            flex_wrap: FlexWrap::Nowrap,
            row_gap: 0.0,
            column_gap: 0.0,
            align_self: None,
            order: 0,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: None,
            custom_properties: Arc::default(),
            box_sizing: BoxSizing::ContentBox,
            property_store: HashMap::new(),
            translate: None,
            content: None,
            background_size: BackgroundSize::Auto,
            background_position: (Linear::px(0.0), Linear::px(0.0)),
            background_repeat: (true, true),
            click_through: false,
            object_fit: ObjectFit::Fill,
            float: Float::None,
            clear: Clear::None,
            outline_width: 0.0,
            outline_color: BorderEdge::CURRENT,
            outline_style: BorderStyle::None,
            vertical_align: VerticalAlign::Baseline,
            cursor: CursorType::Auto,
            text_decoration: TextDecoration::None,
            text_transform: TextTransform::None,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            list_style_type: ListStyleType::Disc,
            plain_item: false,
            table_layout: TableLayout::Auto,
            border_collapse: BorderCollapse::Separate,
            visibility: Visibility::Visible,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Display {
    Block,
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    Table,
    TableRow,
    TableCell,
    TableHeaderGroup,
    TableFooterGroup,
    TableRowGroup,
    TableColumnGroup,
    TableColumn,
    TableCaption,
    /// The box is replaced by its children.
    Contents,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FontStyle {
    Normal,
    Italic,
    Oblique,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TextAlign {
    Left,
    Right,
    Center,
    Justify,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EdgeSizes {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct BorderEdges {
    pub left: BorderEdge,
    pub right: BorderEdge,
    pub top: BorderEdge,
    pub bottom: BorderEdge,
}

#[derive(Debug, Clone, Copy)]
pub struct BorderEdge {
    /// Only counts if there is a style.
    pub width: f32,
    pub color: Color,
    pub style: BorderStyle,
}

impl BorderEdge {
    /// Stands for the colour of the text until the cascade is done.
    const CURRENT: Color = Color::rgba(1, 2, 3, 0);
}

impl Default for BorderEdge {
    fn default() -> Self {
        Self {
            width: 3.0,
            color: Self::CURRENT,
            style: BorderStyle::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum BorderStyle {
    #[default]
    None,
    Solid,
    Dotted,
    Dashed,
}

#[derive(Debug, Clone, Copy)]
pub enum Length {
    Auto,
    Px(f32),
    Percent(f32),
    Calc(Linear),
    /// `fit-content`, `min-content`, `max-content`.
    FitContent,
}

impl ComputedStyle {
    /// Browser-default UA styles for known tags. We return an Option<ComputedStyle>
    /// that callers can layer user styles on top of.
    pub fn ua_for(tag: &str) -> ComputedStyle {
        let mut s = ComputedStyle::default();
        match tag {
            // Head elements — never render.
            "head" | "title" | "meta" | "link" | "base" | "script" | "style" | "noscript"
            | "param" | "source" | "track" | "area" | "map" => {
                s.display = Display::None;
            }
            // Block-level.
            "html" | "body" | "div" | "section" | "article" | "header" | "footer" | "main"
            | "nav" | "aside" | "p" | "ul" | "ol" | "li" | "blockquote" | "pre" | "form"
            | "fieldset" | "hr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "figure"
            | "figcaption" | "details" | "summary" | "dialog" | "dl" | "dt" | "dd" | "address"
            | "center" | "hgroup" | "search" | "menu" => {
                s.display = Display::Block;
            }
            // Inline.
            "a" | "span" | "b" | "strong" | "i" | "em" | "code" | "tt" | "u" | "small" | "sub"
            | "sup" | "label" | "abbr" | "cite" | "q" | "mark" | "time" | "kbd" | "samp"
            | "var" | "input" | "br" | "button" | "select" | "textarea" => {
                s.display = Display::Inline;
            }
            "table" => s.display = Display::Table,
            "thead" => s.display = Display::TableHeaderGroup,
            "tbody" => s.display = Display::TableRowGroup,
            "tfoot" => s.display = Display::TableFooterGroup,
            "tr" => s.display = Display::TableRow,
            "td" | "th" => s.display = Display::TableCell,
            "caption" => s.display = Display::TableCaption,
            "col" => s.display = Display::TableColumn,
            "colgroup" => s.display = Display::TableColumnGroup,
            "slot" => s.display = Display::Contents,
            "template" | "datalist" => s.display = Display::None,
            // Inline-block — images respect width/height but flow inline.
            "img" => {
                s.display = Display::InlineBlock;
            }
            _ => {
                s.display = Display::Inline;
            }
        }
        // Heading sizes — relative to default 16px.
        match tag {
            "h1" => {
                s.font_size = 32.0;
                s.font_weight = 700;
                s.margin.top = 21.4;
                s.margin.bottom = 21.4;
            }
            "h2" => {
                s.font_size = 24.0;
                s.font_weight = 700;
                s.margin.top = 19.1;
                s.margin.bottom = 19.1;
            }
            "h3" => {
                s.font_size = 18.7;
                s.font_weight = 700;
                s.margin.top = 18.7;
                s.margin.bottom = 18.7;
            }
            "h4" => {
                s.font_size = 16.0;
                s.font_weight = 700;
                s.margin.top = 21.3;
                s.margin.bottom = 21.3;
            }
            "h5" => {
                s.font_size = 13.3;
                s.font_weight = 700;
                s.margin.top = 22.2;
                s.margin.bottom = 22.2;
            }
            "h6" => {
                s.font_size = 10.7;
                s.font_weight = 700;
                s.margin.top = 24.6;
                s.margin.bottom = 24.6;
            }
            "body" => {
                s.margin = EdgeSizes {
                    left: 8.0,
                    right: 8.0,
                    top: 8.0,
                    bottom: 8.0,
                };
            }
            "dl" => {
                s.margin.top = 16.0;
                s.margin.bottom = 16.0;
            }
            "dd" => s.margin.left = 40.0,
            "th" => s.font_weight = 700,
            "p" => {
                s.margin.top = 16.0;
                s.margin.bottom = 16.0;
            }
            "ul" | "ol" => {
                s.margin.top = 16.0;
                s.margin.bottom = 16.0;
                s.padding.left = 40.0;
            }
            "blockquote" => {
                s.margin.top = 16.0;
                s.margin.bottom = 16.0;
                s.padding.left = 20.0;
                s.color = Color::rgb(100, 100, 100);
            }
            "hr" => {
                s.margin.top = 8.0;
                s.margin.bottom = 8.0;
                s.border.bottom = BorderEdge {
                    width: 1.0,
                    color: Color::rgb(200, 200, 200),
                    style: BorderStyle::Solid,
                };
            }
            "pre" => {
                s.font_family = "monospace".into();
                s.font_size = 13.0;
                s.margin.top = 16.0;
                s.margin.bottom = 16.0;
            }
            "code" => {
                s.font_family = "monospace".into();
            }
            "b" | "strong" => {
                s.font_weight = 700;
            }
            "i" | "em" => {
                s.font_style = FontStyle::Italic;
            }
            "small" => {
                s.font_size = 12.0;
            }
            "audio" => {
                s.display = Display::Block;
                s.width = Some(Length::Px(300.0));
                s.height = Some(Length::Px(40.0));
            }
            "video" => {
                s.display = Display::Block;
                s.width = Some(Length::Px(480.0));
                s.height = Some(Length::Px(270.0));
            }
            // SVG child elements — display: Block with 0 size so they appear
            // in the layout tree (needed by serialize_svg_children) but don't
            // affect the SVG element's dimensions.
            "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "path" | "text"
            | "g" | "defs" | "linearGradient" | "radialGradient" | "stop" | "use" | "symbol" => {
                s.display = Display::Block;
                s.width = Some(Length::Px(0.0));
                s.height = Some(Length::Px(0.0));
                s.margin = crate::style::EdgeSizes::default();
                s.padding = crate::style::EdgeSizes::default();
            }
            _ => {}
        }
        s
    }

    /// Height of a line of text, in pixels.
    pub fn line_px(&self) -> f32 {
        self.line_height_px
            .unwrap_or(self.line_height * self.font_size)
            .max(0.0)
    }
}

/// Default sizes and margins that follow the font size, and nested lists.
fn relative_defaults(e: &ElementData, parent_size: f32, style: &mut ComputedStyle) {
    // Font size relative to the parent, vertical margin relative to the font.
    let (size, margin) = match e.tag.as_str() {
        "h1" => (2.0, 0.67),
        "h2" => (1.5, 0.83),
        "h3" => (1.17, 1.0),
        "h4" => (1.0, 1.33),
        "h5" => (0.83, 1.67),
        "h6" => (0.67, 2.33),
        "ul" | "ol" => {
            style.list_depth = style.list_depth.saturating_add(1);
            (1.0, if style.list_depth > 1 { 0.0 } else { 1.0 })
        }
        "p" | "dl" | "blockquote" => (1.0, 1.0),
        _ => return,
    };
    style.font_size = parent_size * size;
    style.margin.top = margin * style.font_size;
    style.margin.bottom = style.margin.top;
}

/// Defaults that depend on more than the tag: links, form controls, tables,
/// list numbering and the legacy presentational attributes.
fn element_defaults(e: &ElementData, style: &mut ComputedStyle) {
    let attr = |name: &str| e.attrs.get(name).map(|v| v.trim());
    let tag = e.tag.as_str();
    let edges = |v: f32, h: f32| EdgeSizes {
        left: h,
        right: h,
        top: v,
        bottom: v,
    };
    let frame = |style: &mut ComputedStyle, background: Color| {
        let edge = BorderEdge {
            width: 1.0,
            color: Color::rgb(170, 170, 170),
            style: BorderStyle::Solid,
        };
        style.border = BorderEdges {
            left: edge,
            right: edge,
            top: edge,
            bottom: edge,
        };
        style.background_color = background;
        style.color = Color::BLACK;
        style.font_size = 13.3;
        style.font_weight = 400;
        style.line_height = 1.2;
        style.line_height_px = None;
        style.letter_spacing = 0.0;
        style.text_transform = TextTransform::None;
        style.white_space = WhiteSpace::Normal;
        style.text_align = TextAlign::Left;
        style.box_sizing = BoxSizing::BorderBox;
        style.display = Display::InlineBlock;
    };
    match tag {
        "a" if e.attrs.contains_key("href") => {
            style.cursor = CursorType::Pointer;
            style.color = Color::rgb(0, 0, 238);
            style.text_decoration = TextDecoration::Underline;
        }
        "u" | "ins" => style.text_decoration = TextDecoration::Underline,
        "s" | "strike" | "del" => style.text_decoration = TextDecoration::LineThrough,
        "sub" | "sup" => {
            style.font_size *= 0.83;
            style.vertical_align = if tag == "sub" {
                VerticalAlign::Sub
            } else {
                VerticalAlign::Super
            };
        }
        "center" => style.text_align = TextAlign::Center,
        "th" => {
            style.text_align = TextAlign::Center;
            style.vertical_align = VerticalAlign::Middle;
            style.padding = edges(1.0, 1.0);
        }
        "td" => {
            style.vertical_align = VerticalAlign::Middle;
            style.padding = edges(1.0, 1.0);
        }
        "ul" => {
            style.list_style_type = match style.list_depth {
                0 | 1 => ListStyleType::Disc,
                2 => ListStyleType::Circle,
                _ => ListStyleType::Square,
            }
        }
        "ol" => style.list_style_type = ListStyleType::Decimal,
        "pre" => style.white_space = WhiteSpace::Pre,
        "input" => match attr("type").unwrap_or("text").to_ascii_lowercase().as_str() {
            "hidden" => style.display = Display::None,
            "checkbox" | "radio" => {
                frame(style, Color::rgb(255, 255, 255));
                style.width = Some(Length::Px(14.0));
                style.height = Some(Length::Px(14.0));
                style.margin = edges(3.0, 4.0);
            }
            "submit" | "button" | "reset" => {
                frame(style, Color::rgb(240, 240, 240));
                style.padding = edges(3.0, 10.0);
                style.text_align = TextAlign::Center;
            }
            _ => {
                frame(style, Color::rgb(255, 255, 255));
                style.padding = edges(3.0, 6.0);
                style.width = Some(Length::Px(170.0));
                style.height = Some(Length::Px(24.0));
            }
        },
        "button" => {
            frame(style, Color::rgb(240, 240, 240));
            style.padding = edges(3.0, 10.0);
            style.text_align = TextAlign::Center;
        }
        "iframe" | "canvas" | "object" | "embed" => {
            style.display = Display::InlineBlock;
            style.width = Some(Length::Px(300.0));
            style.height = Some(Length::Px(150.0));
        }
        "summary" => style.cursor = CursorType::Pointer,
        "mark" => {
            style.background_color = Color::rgb(255, 255, 0);
            style.color = Color::BLACK;
        }
        "kbd" | "samp" | "tt" => style.font_family = "monospace".into(),
        "cite" | "var" | "dfn" | "address" => style.font_style = FontStyle::Italic,
        "dialog" => {
            if !e.attrs.contains_key("open") {
                style.display = Display::None;
            }
            style.position = Position::Absolute;
            style.left = Some(Length::Px(0.0));
            style.right = Some(Length::Px(0.0));
            style.width = Some(Length::FitContent);
            style.margin_left_auto = true;
            style.margin_right_auto = true;
            style.background_color = Color::WHITE;
            style.padding = edges(16.0, 16.0);
            let edge = BorderEdge {
                width: 2.0,
                color: Color::BLACK,
                style: BorderStyle::Solid,
            };
            style.border = BorderEdges {
                left: edge,
                right: edge,
                top: edge,
                bottom: edge,
            };
        }
        "select" => {
            frame(style, Color::rgb(255, 255, 255));
            style.padding = edges(3.0, 6.0);
        }
        "textarea" => {
            frame(style, Color::rgb(255, 255, 255));
            style.padding = edges(3.0, 6.0);
            style.white_space = WhiteSpace::PreWrap;
            style.width = Some(Length::Px(300.0));
            style.height = Some(Length::Px(80.0));
        }
        _ => {}
    }

    // Presentational attributes: weaker than any CSS rule.
    if e.attrs.contains_key("hidden") {
        style.display = Display::None;
    }
    if let Some(c) = attr("color")
        .filter(|_| tag == "font")
        .and_then(crate::css::parse_color)
    {
        style.color = c;
    }
    let sized = matches!(
        tag,
        "img"
            | "table"
            | "td"
            | "th"
            | "video"
            | "hr"
            | "iframe"
            | "canvas"
            | "object"
            | "embed"
            | "svg"
    );
    if sized {
        if let Some(w) = attr("width").and_then(html_length) {
            style.width = Some(w);
        }
        if let (Some(h), false) = (attr("height").and_then(html_length), tag == "hr") {
            style.height = Some(h);
        }
    }
    if matches!(tag, "body" | "table" | "tr" | "td" | "th") {
        if let Some(c) = attr("bgcolor").and_then(crate::css::parse_color) {
            style.background_color = c;
        }
    }
    let align = attr("align").unwrap_or("").to_ascii_lowercase();
    match (tag, align.as_str()) {
        ("img" | "table", "left") => style.float = Float::Left,
        ("img" | "table", "right") => style.float = Float::Right,
        ("table", "center") => {
            style.margin_left_auto = true;
            style.margin_right_auto = true;
        }
        ("img", _) => {}
        (_, "left") => style.text_align = TextAlign::Left,
        (_, "right") => style.text_align = TextAlign::Right,
        (_, "center" | "middle") => style.text_align = TextAlign::Center,
        _ => {}
    }
    if matches!(tag, "td" | "th" | "tr") {
        match attr("valign").unwrap_or("").to_ascii_lowercase().as_str() {
            "top" => style.vertical_align = VerticalAlign::Top,
            "bottom" => style.vertical_align = VerticalAlign::Bottom,
            _ => {}
        }
        if e.attrs.contains_key("nowrap") {
            style.white_space = WhiteSpace::Nowrap;
        }
    }
}

/// `width="85%"`, `width="640"`, `width="640px"`.
fn html_length(value: &str) -> Option<Length> {
    let number = |s: &str| {
        s.trim()
            .parse::<f32>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0.0)
    };
    match value.strip_suffix('%') {
        Some(p) => number(p).map(Length::Percent),
        None => number(value.trim_end_matches("px")).map(Length::Px),
    }
}
