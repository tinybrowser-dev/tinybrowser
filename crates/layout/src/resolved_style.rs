use crate::stylo_driver::author_parser_context;
use crate::stylo_taffy::CopyStyleGetters;
use cssparser::{Parser, Token};
use selectors::matching::QuirksMode;
use servo_style::computed_values::box_sizing::T as BoxSizing;
use servo_style::computed_values::position::T as Position;
use servo_style::properties::declaration_block::{Importance, parse_style_attribute};
use servo_style::properties::{
    ComputedValues, NonCustomPropertyId, PropertyDeclaration, PropertyDeclarationBlock,
    PropertyDeclarationId, PropertyId, ShorthandId, SourcePropertyDeclaration,
    parse_one_declaration_into,
};
use servo_style::selector_parser::PseudoElement;
use servo_style::servo_arc::Arc as ServoArc;
use servo_style::stylesheets::supports_rule::parse_condition_or_declaration;
use servo_style::stylesheets::{CssRuleType, Origin, OriginSet, UrlExtraData};
use servo_style::stylist::RegisterCustomPropertyResult;
use servo_style::values::computed::length::CSSPixelLength;
use servo_style::values::computed::{GridTemplateAreas, GridTemplateComponent, LengthPercentage};
use servo_style::values::generics::position::{Inset as GenericInset, PreferredRatio};
use servo_style::values::resolved;
use servo_style::values::specified::box_::{DisplayInside, DisplayOutside};
use style::DocumentUrlExt;
use style_traits::{CssStringWriter, ParsingMode, ToCss};

use dom::NodeId;
use url::Url;

use crate::layout::replaced::is_replaced_element;
use crate::local_name;
use crate::{BaseDocument, DocRef};

fn format_px(px: f32) -> String {
    CSSPixelLength::new(px).to_css_string()
}

fn resolve_inset<P>(val: &GenericInset<P, LengthPercentage>, basis: f32) -> Option<f32> {
    match val {
        GenericInset::LengthPercentage(lp) => Some(lp.resolve(CSSPixelLength::new(basis)).px()),
        _ => None,
    }
}

fn format_matrix_component(v: f64) -> String {
    let rounded = (v * 1e6).round() / 1e6;
    let rounded = if rounded == 0.0 { 0.0 } else { rounded };
    format!("{rounded}")
}

fn format_matrix(m: &euclid::default::Transform3D<f64>, is_3d: bool) -> String {
    let c = format_matrix_component;
    if is_3d {
        format!(
            "matrix3d({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
            c(m.m11),
            c(m.m12),
            c(m.m13),
            c(m.m14),
            c(m.m21),
            c(m.m22),
            c(m.m23),
            c(m.m24),
            c(m.m31),
            c(m.m32),
            c(m.m33),
            c(m.m34),
            c(m.m41),
            c(m.m42),
            c(m.m43),
            c(m.m44)
        )
    } else {
        format!(
            "matrix({}, {}, {}, {}, {}, {})",
            c(m.m11),
            c(m.m12),
            c(m.m21),
            c(m.m22),
            c(m.m41),
            c(m.m42)
        )
    }
}

#[must_use]
pub fn css_property_is_supported(name: &str) -> bool {
    matches!(
        PropertyId::parse_enabled_for_all_content(name),
        Ok(property_id) if !matches!(property_id, PropertyId::Custom(_))
    )
}

#[must_use]
pub fn parse_transform_matrix(value: &str) -> Option<([f64; 16], bool)> {
    use servo_style::properties::longhands::transform;
    let url_data = UrlExtraData(ServoArc::new(Url::parse("about:blank").unwrap()));
    let context = author_parser_context(&url_data, CssRuleType::Style, QuirksMode::NoQuirks);
    let mut parser = Parser::new(value);
    let transform = parser
        .parse_entirely(|t| transform::parse(&context, t))
        .ok()?;
    let (m, is_3d) = transform.to_transform_3d_matrix_f64(None).ok()?;
    Some((
        [
            m.m11, m.m12, m.m13, m.m14, m.m21, m.m22, m.m23, m.m24, m.m31, m.m32, m.m33, m.m34,
            m.m41, m.m42, m.m43, m.m44,
        ],
        !is_3d,
    ))
}

// https://drafts.csswg.org/cssom/#dom-window-getcomputedstyle
pub fn resolved_style_property_names() -> &'static [&'static str] {
    static NAMES: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names: Vec<&'static str> = NonCustomPropertyId::iter()
            .filter_map(servo_style::properties::NonCustomPropertyId::as_longhand)
            .map(|longhand| longhand.name())
            .filter(|name| PropertyId::parse_enabled_for_all_content(name).is_ok())
            .collect();
        // https://drafts.csswg.org/cssom/#dom-window-getcomputedstyle
        names.sort_unstable_by(|left, right| {
            left.starts_with('-')
                .cmp(&right.starts_with('-'))
                .then_with(|| left.cmp(right))
        });
        names
    })
}

impl BaseDocument {
    pub fn css_declaration_is_valid(&self, property: &str, value: &str) -> bool {
        let Ok(property_id) = PropertyId::parse_enabled_for_all_content(property) else {
            return false;
        };
        let mut declarations = SourcePropertyDeclaration::default();
        parse_one_declaration_into(
            &mut declarations,
            property_id,
            value,
            Origin::Author,
            &self.url.url_extra_data(),
            None,
            ParsingMode::DEFAULT,
            QuirksMode::NoQuirks,
            CssRuleType::Style,
        )
        .is_ok()
    }

    fn parse_style_attr_block(&self, style_attr: &str) -> PropertyDeclarationBlock {
        parse_style_attribute(
            style_attr,
            &self.url.url_extra_data(),
            None,
            QuirksMode::NoQuirks,
            CssRuleType::Style,
        )
    }

    pub fn style_attr_serialize(&self, style_attr: &str) -> String {
        let block = self.parse_style_attr_block(style_attr);
        let mut css = CssStringWriter::new();
        let _ = block.to_css(&mut css);
        css
    }

    pub fn style_attr_get_property(&self, style_attr: &str, property: &str) -> String {
        let Ok(property_id) = PropertyId::parse_enabled_for_all_content(property) else {
            return String::new();
        };
        let block = self.parse_style_attr_block(style_attr);
        let mut css = CssStringWriter::new();
        let _ = block.property_value_to_css(&property_id, &mut css);
        css
    }

    pub fn style_attr_set_property(
        &self,
        style_attr: &str,
        property: &str,
        value: &str,
        important: bool,
    ) -> Option<String> {
        let property_id = PropertyId::parse_enabled_for_all_content(property).ok()?;
        let mut block = self.parse_style_attr_block(style_attr);

        if value.trim().is_empty() {
            if let Some(first_declaration) = block.first_declaration_to_remove(&property_id) {
                block.remove_property(&property_id, first_declaration);
            }
        } else {
            let mut source = SourcePropertyDeclaration::default();
            parse_one_declaration_into(
                &mut source,
                property_id,
                value,
                Origin::Author,
                &self.url.url_extra_data(),
                None,
                ParsingMode::DEFAULT,
                QuirksMode::NoQuirks,
                CssRuleType::Style,
            )
            .ok()?;
            let importance = if important {
                Importance::Important
            } else {
                Importance::Normal
            };
            block.extend(source.drain(), importance);
        }

        let mut css = CssStringWriter::new();
        let _ = block.to_css(&mut css);
        Some(css)
    }

    pub fn style_attr_remove_property(
        &self,
        style_attr: &str,
        property: &str,
    ) -> Option<(String, String)> {
        let property_id = PropertyId::parse_enabled_for_all_content(property).ok()?;
        let mut block = self.parse_style_attr_block(style_attr);

        let mut removed_value = CssStringWriter::new();
        let _ = block.property_value_to_css(&property_id, &mut removed_value);
        if let Some(first_declaration) = block.first_declaration_to_remove(&property_id) {
            block.remove_property(&property_id, first_declaration);
        }

        let mut css = CssStringWriter::new();
        let _ = block.to_css(&mut css);
        Some((css, removed_value))
    }

    pub fn css_supports_condition(&self, condition: &str) -> bool {
        let mut parser = Parser::new(condition);
        let Ok(condition) = parser.parse_entirely(parse_condition_or_declaration) else {
            return false;
        };

        let mut context = self.stylo_parser_context(CssRuleType::Style);
        condition.eval(&mut context)
    }

    pub fn register_custom_property(
        &mut self,
        name: &str,
        syntax: &str,
        inherits: bool,
        initial_value: Option<&str>,
    ) -> RegisterCustomPropertyResult {
        let url_data = self.url.url_extra_data();
        let result =
            self.stylist
                .register_custom_property(&url_data, name, syntax, inherits, initial_value);
        if matches!(result, RegisterCustomPropertyResult::SuccessfullyRegistered) {
            self.stylist
                .force_stylesheet_origins_dirty(OriginSet::all());
        }
        result
    }
}

impl DocRef<'_> {
    #[expect(
        clippy::too_many_lines,
        reason = "multi-branch CSS layout/paint algorithm"
    )]
    #[must_use]
    pub fn resolved_style_value(self, node_id: NodeId, property_name: &str) -> String {
        let Some(node) = self.get_node(node_id) else {
            return String::new();
        };
        if !node.flags.is_in_document() {
            return String::new();
        }
        let undisplayed_styles;
        let stored_styles = self.styles.primary_styles(node_id);
        let styles: &ComputedValues = match &stored_styles {
            Some(styles) => styles,
            None => match self.resolve_undisplayed_style(node_id) {
                Some(styles) => {
                    undisplayed_styles = styles;
                    &undisplayed_styles
                }
                None => return String::new(),
            },
        };

        let display = styles.clone_display();
        let is_non_atomic_inline = display.outside() == DisplayOutside::Inline
            && display.inside() == DisplayInside::Flow
            && !node.flags.is_inline_root()
            && node.element_data().is_none_or(|data| {
                let tag = &data.name.local;
                !(is_replaced_element(data)
                    || *tag == local_name!("input")
                    || *tag == local_name!("textarea")
                    || *tag == local_name!("button"))
            });
        // https://drafts.csswg.org/cssom/#resolved-value
        let generates_box = node.flags.is_in_document()
            && !display.is_none()
            && display.inside() != DisplayInside::Contents
            && stored_styles.is_some();
        let has_layout_box = generates_box && !is_non_atomic_inline;

        let Ok(property_id) = PropertyId::parse_enabled_for_all_content(property_name) else {
            return String::new();
        };
        let property_name = match property_id.as_shorthand() {
            Err(PropertyDeclarationId::Longhand(longhand)) => {
                longhand.to_physical(styles.writing_mode).name()
            }
            _ => property_name,
        };

        let zoom = styles.effective_zoom.value();
        let format_used_px = |px: f32| format_px(px / zoom);

        match property_name {
            "margin" | "margin-block" | "margin-inline" | "padding" | "padding-block"
            | "padding-inline" | "inset" | "inset-block" | "inset-inline"
                if has_layout_box =>
            {
                if let Ok(shorthand) = property_id.as_shorthand() {
                    let sides: Vec<String> = shorthand
                        .longhands()
                        .map(|longhand| self.resolved_style_value(node_id, longhand.name()))
                        .collect();
                    return serialize_sides(&sides);
                }
            }
            "grid-template-columns" | "grid-template-rows"
                if matches!(
                    display.inside(),
                    DisplayInside::Grid | DisplayInside::GridLanes
                ) =>
            {
                let track_list = match self.layout.detailed_layout_info(node_id) {
                    taffy::DetailedLayoutInfo::Grid(info) => {
                        Some(if property_name == "grid-template-columns" {
                            info.grid_template_columns(zoom)
                        } else {
                            info.grid_template_rows(zoom)
                        })
                    }
                    taffy::DetailedLayoutInfo::GridLanes(info) => {
                        Some(if property_name == "grid-template-columns" {
                            info.grid_template_columns(zoom)
                        } else {
                            info.grid_template_rows(zoom)
                        })
                    }
                    taffy::DetailedLayoutInfo::None => None,
                };
                if let Some(track_list) = track_list {
                    return track_list;
                }
            }
            "grid-template"
                if matches!(
                    display.inside(),
                    DisplayInside::Grid | DisplayInside::GridLanes
                ) =>
            {
                let pos_styles = styles.get_position();
                let rows_are_none =
                    matches!(pos_styles.grid_template_rows, GridTemplateComponent::None);
                let columns_are_none = matches!(
                    pos_styles.grid_template_columns,
                    GridTemplateComponent::None
                );
                if (rows_are_none || columns_are_none)
                    && matches!(pos_styles.grid_template_areas, GridTemplateAreas::None)
                {
                    let used = match self.layout.detailed_layout_info(node_id) {
                        taffy::DetailedLayoutInfo::Grid(info) => Some((
                            info.grid_template_rows(zoom),
                            info.grid_template_columns(zoom),
                        )),
                        taffy::DetailedLayoutInfo::GridLanes(info) => Some((
                            info.grid_template_rows(zoom),
                            info.grid_template_columns(zoom),
                        )),
                        taffy::DetailedLayoutInfo::None => None,
                    };
                    if let Some((used_rows, used_columns)) = used {
                        let rows = if rows_are_none {
                            used_rows
                        } else {
                            pos_styles.grid_template_rows.to_css_string()
                        };
                        let columns = if columns_are_none {
                            used_columns
                        } else {
                            pos_styles.grid_template_columns.to_css_string()
                        };
                        return format!("{rows} / {columns}");
                    }
                }
            }
            "width" | "height" if has_layout_box => {
                let layout = self.physical_unrounded_geometry(node_id).1;
                let border_box = styles.get_position().box_sizing == BoxSizing::BorderBox;
                let size = if property_name == "width" {
                    if border_box {
                        layout.size.width
                    } else {
                        layout.size.width
                            - layout.border.left
                            - layout.border.right
                            - layout.padding.left
                            - layout.padding.right
                    }
                } else if border_box {
                    layout.size.height
                } else {
                    layout.size.height
                        - layout.border.top
                        - layout.border.bottom
                        - layout.padding.top
                        - layout.padding.bottom
                };
                return format_used_px(size.max(0.0));
            }
            "margin-top" | "margin-right" | "margin-bottom" | "margin-left" if has_layout_box => {
                let layout = self.layout.final_layout(node_id);
                let margin = match property_name {
                    "margin-top" => layout.margin.top,
                    "margin-right" => layout.margin.right,
                    "margin-bottom" => layout.margin.bottom,
                    "margin-left" => layout.margin.left,
                    _ => unreachable!(),
                };
                return format_used_px(margin);
            }
            "padding-top" | "padding-right" | "padding-bottom" | "padding-left"
                if has_layout_box =>
            {
                let layout = self.physical_unrounded_geometry(node_id).1;
                let padding = match property_name {
                    "padding-top" => layout.padding.top,
                    "padding-right" => layout.padding.right,
                    "padding-bottom" => layout.padding.bottom,
                    "padding-left" => layout.padding.left,
                    _ => unreachable!(),
                };
                return format_used_px(padding);
            }
            "transform-origin" | "perspective-origin" if has_layout_box => {
                let layout = self.physical_unrounded_geometry(node_id).1;
                let resolve = |value: &LengthPercentage, basis: f32| {
                    format_used_px(value.resolve(CSSPixelLength::new(basis)).px())
                };
                let box_styles = styles.get_box();
                return if property_name == "transform-origin" {
                    let reference_box = crate::stylo_to_kurbo::css_transform_reference_box(
                        &layout,
                        box_styles.transform_box,
                    );
                    let origin = &box_styles.transform_origin;
                    let x = resolve(&origin.horizontal, reference_box.width().px());
                    let y = resolve(&origin.vertical, reference_box.height().px());
                    if origin.depth.px() == 0.0 {
                        format!("{x} {y}")
                    } else {
                        format!("{x} {y} {}", format_used_px(origin.depth.px()))
                    }
                } else {
                    let origin = &box_styles.perspective_origin;
                    let x = resolve(&origin.horizontal, layout.size.width);
                    let y = resolve(&origin.vertical, layout.size.height);
                    format!("{x} {y}")
                };
            }
            "top" | "right" | "bottom" | "left" if has_layout_box => {
                let position = styles.clone_position();
                let parent_layout = self
                    .layout
                    .containing_block(node_id)
                    .filter(|&id| self.nodes.contains_key(id))
                    .map(|id| *self.layout.final_layout(id));

                match position {
                    Position::Relative => {
                        let (cb_width, cb_height) = parent_layout.map_or((0.0, 0.0), |pl| {
                            (
                                pl.size.width
                                    - pl.border.left
                                    - pl.border.right
                                    - pl.padding.left
                                    - pl.padding.right,
                                pl.size.height
                                    - pl.border.top
                                    - pl.border.bottom
                                    - pl.padding.top
                                    - pl.padding.bottom,
                            )
                        });
                        let pos_styles = styles.get_position();
                        let is_vertical = matches!(property_name, "top" | "bottom");
                        let basis = if is_vertical { cb_height } else { cb_width };
                        let (start, end) = if is_vertical {
                            (
                                resolve_inset(&pos_styles.top, basis),
                                resolve_inset(&pos_styles.bottom, basis),
                            )
                        } else {
                            (
                                resolve_inset(&pos_styles.left, basis),
                                resolve_inset(&pos_styles.right, basis),
                            )
                        };
                        let is_start = matches!(property_name, "top" | "left");
                        let used = match (start, end) {
                            (Some(start), Some(end)) => {
                                if is_start {
                                    start
                                } else {
                                    end
                                }
                            }
                            (Some(start), None) => {
                                if is_start {
                                    start
                                } else {
                                    -start
                                }
                            }
                            (None, Some(end)) => {
                                if is_start {
                                    -end
                                } else {
                                    end
                                }
                            }
                            (None, None) => 0.0,
                        };
                        return format_used_px(used);
                    }
                    Position::Absolute | Position::Fixed => {
                        if let Some(pl) = parent_layout {
                            let cb_width = pl.size.width - pl.border.left - pl.border.right;
                            let cb_height = pl.size.height - pl.border.top - pl.border.bottom;

                            let pos_styles = styles.get_position();
                            let (inset, basis) = match property_name {
                                "top" => (&pos_styles.top, cb_height),
                                "bottom" => (&pos_styles.bottom, cb_height),
                                "left" => (&pos_styles.left, cb_width),
                                "right" => (&pos_styles.right, cb_width),
                                _ => unreachable!(),
                            };
                            if let Some(value) = resolve_inset(inset, basis) {
                                return format_used_px(value);
                            }

                            let layout = self.layout.final_layout(node_id);
                            let margin_box_top =
                                layout.location.y - layout.margin.top - pl.border.top;
                            let margin_box_left =
                                layout.location.x - layout.margin.left - pl.border.left;
                            let margin_box_width =
                                layout.margin.left + layout.size.width + layout.margin.right;
                            let margin_box_height =
                                layout.margin.top + layout.size.height + layout.margin.bottom;
                            let used = match property_name {
                                "top" => margin_box_top,
                                "bottom" => cb_height - margin_box_top - margin_box_height,
                                "left" => margin_box_left,
                                "right" => cb_width - margin_box_left - margin_box_width,
                                _ => unreachable!(),
                            };
                            return format_used_px(used);
                        }
                    }
                    // https://drafts.csswg.org/css-position-3/#sticky-pos
                    Position::Sticky => {
                        let (scrollport_width, scrollport_height) =
                            self.scrollport_content_size(node_id);
                        let pos_styles = styles.get_position();
                        let (inset, basis) = match property_name {
                            "top" => (&pos_styles.top, scrollport_height),
                            "bottom" => (&pos_styles.bottom, scrollport_height),
                            "left" => (&pos_styles.left, scrollport_width),
                            "right" => (&pos_styles.right, scrollport_width),
                            _ => unreachable!(),
                        };
                        match inset {
                            GenericInset::Auto => return "auto".to_string(),
                            GenericInset::LengthPercentage(value) => {
                                return format_used_px(
                                    value.resolve(CSSPixelLength::new(basis)).px(),
                                );
                            }
                            _ => {}
                        }
                    }
                    Position::Static => {}
                }
            }
            "min-width" | "min-height" => {
                let pos_styles = styles.get_position();
                let is_auto = if property_name == "min-width" {
                    pos_styles.min_width.is_auto()
                } else {
                    pos_styles.min_height.is_auto()
                };
                let has_aspect_ratio =
                    !matches!(pos_styles.aspect_ratio.ratio, PreferredRatio::None);
                let preserves_auto =
                    generates_box && (has_aspect_ratio || self.is_flex_or_grid_item(node_id));
                if is_auto && !preserves_auto {
                    return format_px(0.0);
                }
            }
            "transform" if has_layout_box => {
                let box_styles = styles.get_box();
                let transform = &box_styles.transform;
                if !transform.0.is_empty() {
                    let reference_box = crate::stylo_to_kurbo::css_transform_reference_box(
                        self.layout.final_layout(node_id),
                        box_styles.transform_box,
                    );
                    if let Ok((matrix, is_3d)) =
                        transform.to_transform_3d_matrix_f64(Some(&reference_box))
                    {
                        return format_matrix(&matrix, is_3d);
                    }
                }
            }
            _ => {}
        }

        let css = match property_id.as_shorthand() {
            Ok(shorthand) => serialize_resolved_shorthand(styles, shorthand),
            Err(declaration_id) => styles.computed_value_to_string(declaration_id),
        };
        canonicalize_computed_alignment(property_name, css)
    }

    /// <https://drafts.csswg.org/cssom/#dom-window-getcomputedstyle>
    pub fn resolved_pseudo_style_value(
        &self,
        node_id: NodeId,
        pseudo: PseudoElement,
        property_name: &str,
    ) -> String {
        let Some(node) = self.get_node(node_id) else {
            return String::new();
        };
        if !node.flags.is_in_document() {
            return String::new();
        }
        if let Some(part) = self.user_agent_part(node_id, pseudo) {
            return self.resolved_style_value(part, property_name);
        }
        if !pseudo.is_eager() && pseudo != PseudoElement::Placeholder {
            return String::new();
        }
        let layout_node = if pseudo == PseudoElement::Before {
            self.styles.before(node_id)
        } else if pseudo == PseudoElement::After {
            self.styles.after(node_id)
        } else {
            None
        };
        if let Some(layout_node) = layout_node {
            return self.resolved_style_value(layout_node, property_name);
        }
        let stored = self
            .styles
            .stylo_data(node_id)
            .and_then(style::StyloData::get);
        let pseudo_style = if pseudo.is_lazy() {
            self.lazy_pseudo_style(node_id, pseudo)
        } else {
            stored
                .and_then(|data| data.styles.pseudos.get(&pseudo).cloned())
                .or_else(|| self.resolve_undisplayed_pseudo_style(node_id, pseudo))
        };
        let Some(pseudo_style) = pseudo_style else {
            return String::new();
        };
        // https://drafts.csswg.org/css-content/#content-property
        if property_name.eq_ignore_ascii_case("content")
            && pseudo.is_before_or_after()
            && matches!(
                pseudo_style.get_counters().content,
                servo_style::values::computed::Content::Normal
            )
        {
            return "none".to_owned();
        }
        let Ok(property_id) = PropertyId::parse_enabled_for_all_content(property_name) else {
            return String::new();
        };
        let css = match property_id.as_shorthand() {
            Ok(shorthand) => serialize_resolved_shorthand(&pseudo_style, shorthand),
            Err(declaration_id) => pseudo_style.computed_value_to_string(declaration_id),
        };
        canonicalize_computed_alignment(property_name, css)
    }

    // https://drafts.csswg.org/css-pseudo-4/#element-backed
    fn user_agent_part(&self, host: NodeId, pseudo: PseudoElement) -> Option<NodeId> {
        let part = match pseudo {
            PseudoElement::FileSelectorButton => dom::UserAgentPart::FileSelectorButton,
            PseudoElement::DetailsContent => dom::UserAgentPart::DetailsContent,
            _ => return None,
        };
        let root = self.get_node(host)?.element_data()?.shadow_root()?;
        self.nodes[root].children_iter(self.nodes).find(|&child| {
            self.nodes[child]
                .element_data()
                .is_some_and(|element| element.user_agent_part() == Some(part))
        })
    }

    // https://drafts.csswg.org/cssom/#dom-window-getcomputedstyle
    pub fn computed_style_property_names(
        &self,
        node_id: NodeId,
        pseudo: Option<PseudoElement>,
    ) -> Vec<String> {
        let Some(node) = self.get_node(node_id) else {
            return Vec::new();
        };
        if !node.flags.is_in_document() {
            return Vec::new();
        }
        if let Some(part) = pseudo.and_then(|pseudo| self.user_agent_part(node_id, pseudo)) {
            return self.computed_style_property_names(part, None);
        }
        let style = match pseudo {
            Some(pseudo) => {
                if !pseudo.is_eager() && pseudo != PseudoElement::Placeholder {
                    return Vec::new();
                }
                if pseudo.is_lazy() {
                    self.lazy_pseudo_style(node_id, pseudo)
                } else {
                    let stored = self
                        .styles
                        .stylo_data(node_id)
                        .and_then(style::StyloData::get);
                    stored
                        .and_then(|data| data.styles.pseudos.get(&pseudo).cloned())
                        .or_else(|| self.resolve_undisplayed_pseudo_style(node_id, pseudo))
                }
            }
            None => match self.styles.primary_styles(node_id) {
                Some(styles) => Some(ServoArc::clone(&styles)),
                None => self.resolve_undisplayed_style(node_id),
            },
        };
        let Some(style) = style else {
            return Vec::new();
        };
        let styles: &ComputedValues = &style;
        let mut names: Vec<String> = resolved_style_property_names()
            .iter()
            .map(|name| (*name).to_string())
            .collect();
        let mut custom = Vec::new();
        let custom_properties = styles.custom_properties();
        let mut index = 0;
        while let Some((name, _)) = custom_properties.property_at(index) {
            custom.push(format!("--{name}"));
            index += 1;
        }
        custom.sort_unstable();
        names.extend(custom);
        names
    }

    fn is_flex_or_grid_item(&self, node_id: NodeId) -> bool {
        let mut parent_id = self.get_node(node_id).and_then(|node| node.parent);
        while let Some(parent) = parent_id.and_then(|id| self.get_node(id)) {
            let Some(parent_styles) = self.styles.primary_styles(parent.id) else {
                return false;
            };
            let display = parent_styles.clone_display();
            if display.is_contents() {
                parent_id = parent.parent;
                continue;
            }
            return matches!(
                display.inside(),
                DisplayInside::Flex | DisplayInside::Grid | DisplayInside::GridLanes
            );
        }
        false
    }

    // https://drafts.csswg.org/css-position-3/#sticky-pos
    fn scrollport_content_size(&self, node_id: NodeId) -> (f32, f32) {
        let root = self.try_root_element().map(|root| root.id);
        let mut ancestor = self.get_node(node_id).and_then(|node| node.parent);
        while let Some(id) = ancestor {
            if Some(id) == root {
                break;
            }
            let Some(node) = self.get_node(id) else { break };
            if crate::scrolling::establishes_scrolling_box(self.nodes, &self.styles, node) {
                let layout = self.layout.final_layout(id);
                return (
                    (layout.size.width
                        - layout.border.left
                        - layout.border.right
                        - layout.padding.left
                        - layout.padding.right)
                        .max(0.0),
                    (layout.size.height
                        - layout.border.top
                        - layout.border.bottom
                        - layout.padding.top
                        - layout.padding.bottom)
                        .max(0.0),
                );
            }
            ancestor = node.parent;
        }
        self.viewport().logical_size()
    }
}

// https://drafts.csswg.org/cssom/#dom-window-getcomputedstyle
pub enum ComputedPseudoElement {
    Cascaded(PseudoElement),
    Unsupported,
    Invalid,
}

/// <https://drafts.csswg.org/selectors-4/#typedef-pseudo-element-selector>
#[must_use]
pub fn parse_computed_pseudo_element(text: &str) -> ComputedPseudoElement {
    let mut input = Parser::new(text);
    let mut colons = 0;
    loop {
        match input.next_including_whitespace() {
            Ok(Token::Colon) => {
                colons += 1;
                if colons > 2 {
                    return ComputedPseudoElement::Invalid;
                }
            }
            Ok(Token::Ident(name)) => {
                let name = name.to_string();
                if input.next_including_whitespace().is_ok() {
                    return ComputedPseudoElement::Invalid;
                }
                return simple_pseudo_element(colons, &name);
            }
            Ok(Token::Function(name)) => {
                let name = name.to_string();
                if colons != 2 {
                    return ComputedPseudoElement::Invalid;
                }
                let mut ident = None;
                let parsed: Result<(), cssparser::ParseError<cssparser::BasicParseErrorKind>> =
                    input.parse_nested_block(|arguments| {
                        let Ok(Token::Ident(value)) = arguments.next() else {
                            return Ok(());
                        };
                        let value = value.to_string();
                        if arguments.expect_exhausted().is_ok() {
                            ident = Some(value);
                        }
                        Ok(())
                    });
                let Some(ident) = ident else {
                    return ComputedPseudoElement::Invalid;
                };
                if parsed.is_err() || input.next_including_whitespace().is_ok() {
                    return ComputedPseudoElement::Invalid;
                }
                return functional_pseudo_element(&name, &ident);
            }
            _ => return ComputedPseudoElement::Invalid,
        }
    }
}

fn simple_pseudo_element(colons: usize, name: &str) -> ComputedPseudoElement {
    let name = name.to_ascii_lowercase();
    match (colons, name.as_str()) {
        (_, "before") => ComputedPseudoElement::Cascaded(PseudoElement::Before),
        (_, "after") => ComputedPseudoElement::Cascaded(PseudoElement::After),
        (2, "selection") => ComputedPseudoElement::Cascaded(PseudoElement::Selection),
        (_, "first-line") => ComputedPseudoElement::Cascaded(PseudoElement::FirstLine),
        (_, "first-letter") => ComputedPseudoElement::Cascaded(PseudoElement::FirstLetter),
        (2, "file-selector-button") => {
            ComputedPseudoElement::Cascaded(PseudoElement::FileSelectorButton)
        }
        (2, "details-content") => ComputedPseudoElement::Cascaded(PseudoElement::DetailsContent),
        (2, "placeholder") => ComputedPseudoElement::Cascaded(PseudoElement::Placeholder),
        (
            2,
            "backdrop" | "marker" | "color-swatch" | "grammar-error" | "spelling-error"
            | "view-transition" | "target-text" | "cue",
        ) => ComputedPseudoElement::Unsupported,
        _ => ComputedPseudoElement::Invalid,
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
fn functional_pseudo_element(name: &str, argument: &str) -> ComputedPseudoElement {
    let argument = argument.to_ascii_lowercase();
    match name.to_ascii_lowercase().as_str() {
        "part" | "slotted" => ComputedPseudoElement::Invalid,
        // https://drafts.csswg.org/css-forms-1/#picker-pseudo
        "picker" if argument != "select" => ComputedPseudoElement::Invalid,
        "highlight"
        | "picker"
        | "view-transition-group"
        | "view-transition-image-pair"
        | "view-transition-old"
        | "view-transition-new" => ComputedPseudoElement::Unsupported,
        _ => ComputedPseudoElement::Invalid,
    }
}

fn serialize_sides(sides: &[String]) -> String {
    let len = match sides {
        [start, end] if start == end => 1,
        [top, right, bottom, left] if right == left => {
            if top != bottom {
                3
            } else if top != right {
                2
            } else {
                1
            }
        }
        _ => sides.len(),
    };
    sides[..len].join(" ")
}

fn serialize_resolved_shorthand(styles: &ComputedValues, shorthand: ShorthandId) -> String {
    if shorthand == ShorthandId::All {
        return String::new();
    }

    let declarations: Vec<PropertyDeclaration> = shorthand
        .longhands()
        .map(|longhand| {
            let mut context = resolved::Context {
                style: styles,
                for_property: PropertyId::NonCustom(longhand.into()),
                current_longhand: Some(longhand),
            };
            styles.computed_or_resolved_declaration(longhand, Some(&mut context))
        })
        .collect();
    let declaration_refs: Vec<&PropertyDeclaration> = declarations.iter().collect();

    let mut css = CssStringWriter::new();
    let _ = shorthand.longhands_to_css(&declaration_refs, &mut css);
    css
}

fn canonicalize_computed_alignment(property_name: &str, value: String) -> String {
    const ALIGNMENT_PROPERTIES: [&str; 9] = [
        "align-content",
        "align-items",
        "align-self",
        "justify-content",
        "justify-items",
        "justify-self",
        "place-content",
        "place-items",
        "place-self",
    ];
    if !ALIGNMENT_PROPERTIES.contains(&property_name) || !value.contains("flex-") {
        return value;
    }
    value
        .replace("flex-start", "flow-start")
        .replace("flex-end", "flow-end")
}
