use crate::parley_web::{CaseTransform, InlineBuilder};
use crate::stylo_taffy::CopyStyleGetters;
use dom::NodeId;
use markup5ever::local_name;
use parley::FontFamily;
use servo_style::computed_values::list_style_type::T as ListStyleType;
use servo_style::{
    computed_values::list_style_position::T as ListStylePosition, counter_style::CounterStyle,
};

use crate::{
    DocMut,
    node::{ListItemLayout, ListItemLayoutPosition, Marker},
    text::parley::stylo_to_parley,
};

pub(super) const BULLET_FONT_FAMILY: &str = "Bullet, monospace, sans-serif";

pub(super) fn collect_list_item_children(
    doc: &mut DocMut<'_>,
    index: &mut usize,
    reversed: bool,
    node_id: NodeId,
) {
    let mut children: Vec<NodeId> = doc.nodes.children(node_id).collect();
    if reversed {
        children.reverse();
    }
    for child in children {
        if let Some(layout) = node_list_item_child(doc, child, *index) {
            doc.layout.set_list_item_data(child, Some(Box::new(layout)));
            *index += 1;
            collect_list_item_children(doc, index, reversed, child);
        } else {
            doc.layout.set_list_item_data(child, None);
        }
    }
}

fn node_list_item_child(
    doc: &mut DocMut<'_>,
    child_id: NodeId,
    index: usize,
) -> Option<ListItemLayout> {
    let node = &doc.nodes[child_id];

    if !doc
        .styles
        .primary_styles(child_id)
        .is_some_and(|style| style.get_box().display.is_list_item())
    {
        return None;
    }

    if node.element_data().is_some_and(|element_data| {
        matches!(
            element_data.name.local,
            local_name!("ol") | local_name!("ul"),
        )
    }) {
        return None;
    }

    let styles = doc.styles.primary_styles(child_id).unwrap();
    let list_style_type = styles.get_list_style_type();
    let list_style_position = styles.clone_list_style_position();
    let marker = marker_for_style(list_style_type, index)?;

    let position = match list_style_position {
        ListStylePosition::Inside => ListItemLayoutPosition::Inside,
        ListStylePosition::Outside => {
            let mut parley_style = stylo_to_parley::style(child_id, &styles);
            parley_style.white_space_collapse = parley::WhiteSpaceCollapse::Preserve;

            if let Some(font_family) = font_for_bullet_style(list_style_type) {
                parley_style.font_family = font_family;
            }
            drop(styles);

            let doc = &mut *doc.doc;
            let mut font_ctx = doc.font_ctx.lock().unwrap();
            let runs = doc
                .layout_ctx
                .style_run_builder(&mut font_ctx, doc.viewport.scale(), true);
            let mut builder = InlineBuilder::new(
                runs,
                &mut doc.inline_scratch,
                parley_style,
                CaseTransform::NONE,
                String::new(),
            );
            let marker_id = child_id.as_u64();
            match &marker {
                Marker::Char(char) => {
                    let mut buf = [0u8; 4];
                    builder.push_generated_text(marker_id, char.encode_utf8(&mut buf));
                }
                Marker::String(str) => builder.push_generated_text(marker_id, str),
            }

            let mut layout = parley::Layout::new();
            builder.build_into(&mut layout);
            let width = layout.calculate_content_widths().max;
            layout.break_all_lines(Some(width));

            ListItemLayoutPosition::Outside(Box::new(layout))
        }
    };

    Some(ListItemLayout {
        marker,
        position,
        content_box_subpixel_offset: taffy::Point::ZERO,
    })
}

fn marker_for_style(list_style_type: &ListStyleType, index: usize) -> Option<Marker> {
    Some(match &list_style_type.0 {
        CounterStyle::None => return None,
        CounterStyle::Name(name) => match &*name.0 {
            "lower-alpha" => {
                let mut marker = String::new();
                build_alpha_marker(index, &mut marker);
                Marker::String(format!("{marker}. "))
            }
            "upper-alpha" => {
                let mut marker = String::new();
                build_alpha_marker(index, &mut marker);
                Marker::String(format!("{}. ", marker.to_ascii_uppercase()))
            }
            "decimal" => Marker::String(format!("{}. ", index + 1)),
            "cjk-decimal" => Marker::String(cjk_decimal_marker(index + 1)),
            "disc" => Marker::Char('•'),
            "circle" => Marker::Char('◦'),
            "square" => Marker::Char('▪'),
            "disclosure-open" => Marker::Char('▾'),
            "disclosure-closed" => Marker::Char('▸'),
            _ => Marker::Char('□'),
        },
        CounterStyle::String(atom_string) => Marker::String(atom_string.as_ref().to_string()),
        CounterStyle::Symbols { symbols, .. } => {
            let syms = &symbols.0;
            let len = syms.len();
            if len == 0 {
                Marker::Char('•')
            } else {
                let idx = if len > 1 { index % len } else { 0 };
                let sym = &syms[idx];
                let marker_str = match sym {
                    servo_style::counter_style::Symbol::String(s) => s.to_string(),
                    servo_style::counter_style::Symbol::Ident(id) => id.0.to_string(),
                };
                Marker::String(marker_str)
            }
        }
    })
}

fn cjk_decimal_marker(ordinal: usize) -> String {
    const DIGITS: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];

    let exponent = ordinal.checked_ilog10().unwrap_or(0);
    let mut marker = String::with_capacity(3 * (exponent as usize + 2));
    let mut divisor = 10usize.pow(exponent);
    while divisor != 0 {
        marker.push(DIGITS[(ordinal / divisor) % 10]);
        divisor /= 10;
    }
    marker.push('、');
    marker
}

fn font_for_bullet_style(list_style_type: &ListStyleType) -> Option<FontFamily<'static>> {
    if list_style_type.0.is_bullet() {
        return Some(BULLET_FONT_FAMILY.into());
    }

    None
}

const ALPHABET: [char; 26] = [
    'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', 'p', 'q', 'r', 's',
    't', 'u', 'v', 'w', 'x', 'y', 'z',
];

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "CSS layout/paint geometry and multi-branch spec rules"
)]
fn build_alpha_marker(index: usize, str: &mut String) {
    let rem = index % 26;
    let sym = ALPHABET[rem];
    str.insert(0, sym);
    let rest = (index - rem) as i64 / 26 - 1;
    if rest >= 0 {
        build_alpha_marker(rest as usize, str);
    }
}
