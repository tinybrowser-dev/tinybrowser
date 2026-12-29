use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use kurbo::Rect;
use layout::util::ToColorColor as _;
use layout::{DocRef, SerializeNodeExt as _};
use servo_style::color::AbsoluteColor;
pub(crate) use servo_style::computed_values::filter::single_value::T as StyloFilter;
use servo_style::url::ComputedUrl;

use crate::scene::{EdgeMode, Filter, FilterEffect, SvgFilterRef};

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const MAX_SVG_FILTER_EXPANSION: f64 = 1024.0;

pub(crate) fn convert_filters(
    dom: DocRef<'_>,
    filters: &[StyloFilter],
    bounds: Rect,
    scale: f64,
    is_backdrop: bool,
) -> Option<Filter> {
    // https://drafts.fxtf.org/filter-effects-1/#filter-function-list
    if filters.is_empty() {
        return None;
    }

    let mut effects = Vec::with_capacity(filters.len());
    for filter in filters {
        if let StyloFilter::Url(url) = filter {
            // https://drafts.fxtf.org/filter-effects-1/#FilterProperty — an invalid or non-filter url() invalidates the entire filter chain.
            effects.push(resolve_svg_filter(dom, url, bounds, scale)?);
        } else if !filter_is_noop(filter) {
            effects.push(convert_single_filter(filter, is_backdrop)?);
        }
    }

    if effects.is_empty() {
        return None;
    }

    Some(Filter::linear_list(effects, bounds))
}

#[expect(
    clippy::float_cmp,
    reason = "CSS filter identity defaults are exact 0.0 / 1.0 constants"
)]
fn filter_is_noop(filter: &StyloFilter) -> bool {
    match filter {
        StyloFilter::Blur(radius) => radius.px() == 0.0,
        StyloFilter::Brightness(amount)
        | StyloFilter::Contrast(amount)
        | StyloFilter::Saturate(amount) => amount.0 == 1.0,
        StyloFilter::Opacity(amount) => amount.0 == 1.0,
        StyloFilter::Grayscale(amount)
        | StyloFilter::Invert(amount)
        | StyloFilter::Sepia(amount) => amount.0 == 0.0,
        StyloFilter::HueRotate(angle) => angle.radians() == 0.0,
        StyloFilter::DropShadow(_) | StyloFilter::Url(_) => false,
    }
}

pub(crate) fn convert_single_filter(
    filter: &StyloFilter,
    is_backdrop: bool,
) -> Option<FilterEffect> {
    Some(match filter {
        // https://drafts.fxtf.org/filter-effects-2/#BackdropFilterProperty — backdrop-filter blur duplicates edge pixels so the bounded backdrop does not bleed transparency inward.
        StyloFilter::Blur(radius) => FilterEffect::blur_with_edge_mode(
            radius.px(),
            if is_backdrop {
                EdgeMode::Duplicate
            } else {
                EdgeMode::None
            },
        ),
        StyloFilter::Brightness(amount) => FilterEffect::brightness(amount.0),
        StyloFilter::Contrast(amount) => FilterEffect::contrast(amount.0),
        StyloFilter::Grayscale(amount) => FilterEffect::grayscale(amount.0),
        StyloFilter::HueRotate(angle) => FilterEffect::hue_rotate(angle.radians()),
        StyloFilter::Invert(amount) => FilterEffect::invert(amount.0),
        StyloFilter::Opacity(amount) => FilterEffect::opacity(amount.0),
        StyloFilter::Saturate(amount) => FilterEffect::saturate(amount.0),
        StyloFilter::Sepia(amount) => FilterEffect::sepia(amount.0),
        StyloFilter::DropShadow(shadow) => FilterEffect::drop_shadow(
            shadow.horizontal.px(),
            shadow.vertical.px(),
            shadow.blur.px(),
            shadow
                .color
                .resolve_to_absolute(&AbsoluteColor::BLACK)
                .as_color_color(),
        ),
        StyloFilter::Url(_) => return None,
    })
}

fn same_document_fragment<'a>(dom: DocRef<'_>, url: &'a ComputedUrl) -> Option<&'a str> {
    let ComputedUrl::Valid(target, _) = url else {
        return None;
    };
    let fragment = target.fragment()?;
    if fragment.is_empty() {
        return None;
    }
    let doc_url = dom.url();
    if target.scheme() == doc_url.scheme()
        && target.authority() == doc_url.authority()
        && target.path() == doc_url.path()
        && target.query() == doc_url.query()
    {
        Some(fragment)
    } else {
        None
    }
}

fn escape_xml_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn find_first_filter(group: &usvg::Group) -> Option<Arc<usvg::filter::Filter>> {
    if let Some(filter) = group.filters().first() {
        return Some(Arc::clone(filter));
    }
    for child in group.children() {
        if let usvg::Node::Group(sub) = child
            && let Some(filter) = find_first_filter(sub)
        {
            return Some(filter);
        }
    }
    None
}

// https://drafts.fxtf.org/filter-effects-1/#FilterElement
fn resolve_svg_filter(
    dom: DocRef<'_>,
    url: &ComputedUrl,
    bounds: Rect,
    scale: f64,
) -> Option<FilterEffect> {
    let fragment = same_document_fragment(dom, url)?;
    let node_id = dom.get_element_by_id(fragment)?;
    let node = &dom.tree()[node_id];
    let el = node.element_data()?;
    if &*el.name.ns != SVG_NS || &*el.name.local != "filter" {
        return None;
    }

    let safe_scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let x = bounds.x0 / safe_scale;
    let y = bounds.y0 / safe_scale;
    let w = (bounds.width() / safe_scale).max(1.0);
    let h = (bounds.height() / safe_scale).max(1.0);
    let svg_w = (x.max(0.0) + w).max(1.0);
    let svg_h = (y.max(0.0) + h).max(1.0);

    let filter_xml = node.svg_source(dom.tree(), dom.styles());
    let escaped_id = escape_xml_attr(fragment);
    let doc_xml = format!(
        "<svg xmlns=\"{SVG_NS}\" width=\"{svg_w}\" height=\"{svg_h}\"><defs>{filter_xml}</defs><rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" fill=\"black\" filter=\"url(#{escaped_id})\"/></svg>"
    );

    let tree = usvg::Tree::from_str(
        &doc_xml,
        &usvg::Options::default(),
        &usvg::Resolvers::default(),
    )
    .ok()?;
    let filter = find_first_filter(tree.root())?;

    let rect = filter.rect();
    let rx0 = f64::from(rect.left()) * safe_scale;
    let ry0 = f64::from(rect.top()) * safe_scale;
    let rx1 = f64::from(rect.right()) * safe_scale;
    let ry1 = f64::from(rect.bottom()) * safe_scale;
    let expansion = Rect::new(
        (rx0 - bounds.x0).clamp(-MAX_SVG_FILTER_EXPANSION, 0.0),
        (ry0 - bounds.y0).clamp(-MAX_SVG_FILTER_EXPANSION, 0.0),
        (rx1 - bounds.x1).clamp(0.0, MAX_SVG_FILTER_EXPANSION),
        (ry1 - bounds.y1).clamp(0.0, MAX_SVG_FILTER_EXPANSION),
    );

    let mut hasher = DefaultHasher::new();
    doc_xml.hash(&mut hasher);
    safe_scale.to_bits().hash(&mut hasher);

    Some(FilterEffect::Svg(SvgFilterRef {
        hash: hasher.finish(),
        filter,
        expansion,
        scale: safe_scale,
    }))
}
