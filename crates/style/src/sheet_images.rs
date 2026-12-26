use std::collections::HashMap;

use servo_style::properties::PropertyDeclaration;
use servo_style::shared_lock::SharedRwLockReadGuard;
use servo_style::stylesheets::CssRule;
use servo_style::values::generics::basic_shape::ClipPath;
use servo_style::values::generics::counters::{Content, ContentItem};
use servo_style::values::generics::motion::OffsetPath;
use servo_style::values::generics::svg::SVGPaintKind;
use servo_style::values::specified::image::Image as SpecifiedImage;
use servo_style::values::specified::ui::Cursor;
use servo_style::values::specified::url::SpecifiedUrl;

type Referrers = HashMap<String, url::Url>;

pub fn record_image_referrers(
    rules: &[CssRule],
    guard: &SharedRwLockReadGuard,
    sheet_url: &url::Url,
    referrers: &mut Referrers,
) {
    for rule in rules {
        match rule {
            CssRule::Style(style) => {
                let style = style.read_with(guard);
                visit_block(&style.block, guard, sheet_url, referrers);
                if let Some(nested) = &style.rules {
                    record_image_referrers(
                        nested.read_with(guard).0.as_slice(),
                        guard,
                        sheet_url,
                        referrers,
                    );
                }
            }
            CssRule::Media(rule) => {
                record_image_referrers(
                    rule.rules.read_with(guard).0.as_slice(),
                    guard,
                    sheet_url,
                    referrers,
                );
            }
            CssRule::Supports(rule) => {
                record_image_referrers(
                    rule.rules.read_with(guard).0.as_slice(),
                    guard,
                    sheet_url,
                    referrers,
                );
            }
            CssRule::Container(rule) => {
                record_image_referrers(
                    rule.rules.read_with(guard).0.as_slice(),
                    guard,
                    sheet_url,
                    referrers,
                );
            }
            CssRule::LayerBlock(rule) => {
                record_image_referrers(
                    rule.rules.read_with(guard).0.as_slice(),
                    guard,
                    sheet_url,
                    referrers,
                );
            }
            CssRule::Scope(rule) => {
                record_image_referrers(
                    rule.rules.read_with(guard).0.as_slice(),
                    guard,
                    sheet_url,
                    referrers,
                );
            }
            CssRule::StartingStyle(rule) => {
                record_image_referrers(
                    rule.rules.read_with(guard).0.as_slice(),
                    guard,
                    sheet_url,
                    referrers,
                );
            }
            CssRule::Page(page) => {
                let page = page.read_with(guard);
                visit_block(&page.block, guard, sheet_url, referrers);
                record_image_referrers(
                    page.rules.read_with(guard).0.as_slice(),
                    guard,
                    sheet_url,
                    referrers,
                );
            }
            // https://drafts.csswg.org/css-animations/#keyframes
            CssRule::Keyframes(keyframes) => {
                for frame in &keyframes.read_with(guard).keyframes {
                    visit_block(&frame.read_with(guard).block, guard, sheet_url, referrers);
                }
            }
            _ => {}
        }
    }
}

fn visit_block(
    block: &servo_style::shared_lock::Locked<servo_style::properties::PropertyDeclarationBlock>,
    guard: &SharedRwLockReadGuard,
    sheet_url: &url::Url,
    referrers: &mut Referrers,
) {
    for declaration in block.read_with(guard).declarations() {
        visit_declaration(declaration, sheet_url, referrers);
    }
}

fn visit_declaration(
    declaration: &PropertyDeclaration,
    sheet_url: &url::Url,
    referrers: &mut Referrers,
) {
    match declaration {
        PropertyDeclaration::BackgroundImage(images) => {
            record_images(&images.0, sheet_url, referrers);
        }
        PropertyDeclaration::MaskImage(images) => record_images(&images.0, sheet_url, referrers),
        PropertyDeclaration::ListStyleImage(image)
        | PropertyDeclaration::BorderImageSource(image) => {
            record_images(std::slice::from_ref(image), sheet_url, referrers);
        }
        PropertyDeclaration::Content(Content::Items(items)) => {
            // https://drafts.csswg.org/css-content/#content-property
            for item in &items.items[..items.alt_start] {
                if let ContentItem::Image(image) = item {
                    record_images(std::slice::from_ref(image), sheet_url, referrers);
                }
            }
        }
        PropertyDeclaration::Fill(paint) | PropertyDeclaration::Stroke(paint) => {
            if let SVGPaintKind::PaintServer(url) = &paint.kind {
                record_url(url, sheet_url, referrers);
            }
        }
        PropertyDeclaration::ClipPath(ClipPath::Url(url)) => {
            record_url(url, sheet_url, referrers);
        }
        PropertyDeclaration::Cursor(cursor) => {
            record_cursor(cursor, sheet_url, referrers);
        }
        PropertyDeclaration::OffsetPath(OffsetPath::OffsetPath { path, .. }) => {
            if let servo_style::values::generics::motion::OffsetPathFunction::Url(url) = &**path {
                record_url(url, sheet_url, referrers);
            }
        }
        _ => {}
    }
}

fn record_images(images: &[SpecifiedImage], sheet_url: &url::Url, referrers: &mut Referrers) {
    for image in images {
        if let SpecifiedImage::Url(url) = image {
            record_url(url, sheet_url, referrers);
        }
    }
}

fn record_cursor(cursor: &Cursor, sheet_url: &url::Url, referrers: &mut Referrers) {
    let images: &[_] = &cursor.images;
    for image in images {
        record_images(std::slice::from_ref(&image.image), sheet_url, referrers);
    }
}

fn record_url(url: &SpecifiedUrl, sheet_url: &url::Url, referrers: &mut Referrers) {
    let Some(url) = url.url() else {
        return;
    };
    referrers.insert(url.as_str().to_owned(), sheet_url.clone());
}
