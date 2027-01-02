// https://drafts.csswg.org/css-font-loading/#fontface-interface

use std::sync::Arc;

use dom::request::CorsSetting;
use layout::text::FontFaceOverrides;
use parley::fontique::{Blob, Collection, CollectionOptions};
use rquickjs::class::Trace;
use rquickjs::{Array, Class, Ctx, Object, Result, TypedArray, Value};
use style::css::font;
use style::request_modifiers;
use style::stylo::url::UrlModifiers;

use crate::js::bindings::world;
use crate::js::world::{FontFamilyEntry, FontRegistration};

pub(crate) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let bridge = crate::js::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        bridge,
        bridge.ctx(),
        [
            ("__tbRegisterFont", 6, wrap_register_font),
            ("__tbFontDescriptor", 2, wrap_font_descriptor),
            ("__tbFontSources", 2, wrap_font_sources),
            ("__tbFontScriptFamily", 1, wrap_font_script_family),
            ("__tbFontRuleFamily", 1, wrap_font_rule_family),
            ("__tbFontRequestedFamilies", 1, wrap_font_requested_families),
            ("__tbUnregisterFont", 1, wrap_unregister_font),
            ("__tbDecodeFont", 1, wrap_decode_font_source),
            ("__tbFontFamilyAvailable", 1, wrap_family_available),
            ("__tbFontFaceStatus", 1, wrap_font_face_status),
            ("__tbFontFaceLoad", 1, wrap_font_face_load),
            ("__tbFontFaceRuleId", 2, wrap_font_face_rule_id),
            ("__tbFontFaceLayout", 0, wrap_font_face_layout),
            ("__tbFontFacePending", 0, wrap_font_face_pending),
        ],
    );
    Ok(())
}

// https://drafts.csswg.org/css-font-loading/#fontfaceset-pending-on-the-environment
fn font_face_layout(ctx: Ctx<'_>) -> Result<()> {
    let world = world(&ctx)?;
    let world = world.borrow();
    let seconds = world.runtime.animation_seconds();
    let Some(mut parsed) = world.main_document_mut() else {
        return Ok(());
    };
    parsed.base_mut().resolve_if_needed(seconds);
    Ok(())
}

// https://drafts.csswg.org/css-font-loading/#fontfaceset-pending-on-the-environment
fn font_face_pending(ctx: Ctx<'_>) -> Result<bool> {
    let world = world(&ctx)?;
    let world = world.borrow();
    let Some(parsed) = world.main_document() else {
        return Ok(false);
    };
    let base = parsed.base();
    Ok(parsed.ready_state == crate::ReadyState::Loading
        || world.doc().parser_active
        || base.has_changes()
        || base.has_pending_critical_resources())
}

// https://drafts.csswg.org/css-font-loading/#font-face-css-connection
fn font_face_rule_id(ctx: Ctx<'_>, sheet: u64, path: Vec<usize>) -> Result<u64> {
    let world = world(&ctx)?;
    let world = world.borrow_mut();
    let Some(mut parsed) = world.main_document_mut() else {
        return Ok(0);
    };
    Ok(parsed
        .base_mut()
        .cssom_font_face_id(sheet, &path)
        .map_or(0, |id| id.0))
}

// https://drafts.csswg.org/css-font-loading/#dom-fontface-status
fn font_face_status(ctx: Ctx<'_>, id: u64) -> Result<&'static str> {
    let world = world(&ctx)?;
    let world = world.borrow();
    let Some(parsed) = world.main_document() else {
        return Ok("unloaded");
    };
    let status = match parsed
        .document
        .base
        .font_face_status(layout::font_face_events::FontFaceId(id))
    {
        layout::font_face_events::FontFaceRuleStatus::Unloaded => "unloaded",
        layout::font_face_events::FontFaceRuleStatus::Loading => "loading",
        layout::font_face_events::FontFaceRuleStatus::Loaded => "loaded",
        layout::font_face_events::FontFaceRuleStatus::Error => "error",
    };
    Ok(status)
}

// https://drafts.csswg.org/css-font-loading/#dom-fontface-load
fn font_face_load(ctx: Ctx<'_>, id: u64) -> Result<bool> {
    let world = world(&ctx)?;
    let world = world.borrow();
    let Some(mut parsed) = world.main_document_mut() else {
        return Ok(false);
    };
    Ok(parsed
        .base_mut()
        .load_font_face(layout::font_face_events::FontFaceId(id)))
}

// https://drafts.csswg.org/css-font-loading/#font-face-constructor
fn font_descriptor(name: String, value: String) -> Option<String> {
    font::descriptor(&name, &value)
}

// https://drafts.csswg.org/css-font-loading/#dom-fontface-family
fn font_script_family(value: String) -> Vec<String> {
    let family = font::script_family(&value);
    vec![family.name, family.css]
}

// https://drafts.csswg.org/css-font-loading/#font-face-css-connection
fn font_rule_family(value: String) -> Option<Vec<String>> {
    font::rule_family(&value).map(|family| vec![family.name, family.css])
}

// https://drafts.csswg.org/css-fonts-4/#font-fetching-requirements
// https://drafts.csswg.org/css-values-5/#apply-request-modifiers-from-url-value
fn font_request<'js>(ctx: &Ctx<'js>, modifiers: Option<&UrlModifiers>) -> Result<Object<'js>> {
    let request = Object::new(ctx.clone())?;
    if let Some(modifiers) = modifiers {
        if request_modifiers::cors_setting(modifiers) == Some(CorsSetting::UseCredentials) {
            request.set("credentials", "include")?;
        }
        if let Some(integrity) = &modifiers.integrity {
            request.set("integrity", integrity.as_str())?;
        }
        if let Some(policy) = request_modifiers::referrer_policy(modifiers) {
            request.set("referrerPolicy", policy.keyword())?;
        }
    }
    Ok(request)
}

// https://drafts.csswg.org/css-fonts-4/#src-desc
fn font_sources(ctx: Ctx<'_>, value: String, base: Option<String>) -> Result<Value<'_>> {
    let base = match base {
        Some(base) => url::Url::parse(&base).ok(),
        None => world(&ctx)?.borrow().resolve_relative(""),
    };
    let Some(sources) = base.and_then(|base| font::sources(&value, &base)) else {
        return Ok(Value::new_null(ctx));
    };
    let list = Array::new(ctx.clone())?;
    for (index, source) in sources.into_iter().enumerate() {
        let entry = Object::new(ctx.clone())?;
        match source {
            font::FaceSource::Local(family) => {
                entry.set("local", true)?;
                entry.set("value", family)?;
            }
            font::FaceSource::Url { url, modifiers } => {
                entry.set("local", false)?;
                entry.set("value", url)?;
                entry.set("request", font_request(&ctx, modifiers.as_deref())?)?;
            }
        }
        list.set(index, entry)?;
    }
    Ok(list.into_value())
}

// https://drafts.csswg.org/css-font-loading/#find-the-matching-font-faces
fn font_requested_families(ctx: Ctx<'_>, font: String) -> Result<Value<'_>> {
    let Some(families) = font::requested_families(&font) else {
        return Ok(Value::new_null(ctx));
    };
    let list = Array::new(ctx.clone())?;
    for (index, family) in families.into_iter().enumerate() {
        let entry = Object::new(ctx.clone())?;
        entry.set("name", family.name)?;
        entry.set("generic", family.generic)?;
        list.set(index, entry)?;
    }
    Ok(list.into_value())
}

const MAX_FONT_BYTES: usize = 64 * 1024 * 1024;

pub(crate) fn decode_font(data: Vec<u8>) -> Vec<u8> {
    match data.get(..4) {
        Some(b"wOFF") => {
            if let Some(size) = data.get(16..20) {
                let size = u32::from_be_bytes([size[0], size[1], size[2], size[3]]);
                if usize::try_from(size).is_ok_and(|size| size > MAX_FONT_BYTES) {
                    return Vec::new();
                }
            }
            wuff::decompress_woff1(&data).unwrap_or(data)
        }
        Some(b"wOF2") => wuff::decompress_woff2(&data).unwrap_or(data),
        _ if data.len() > MAX_FONT_BYTES => Vec::new(),
        _ => data,
    }
}

// https://drafts.csswg.org/css-font-loading/#font-face-load
#[derive(Trace, rquickjs::JsLifetime)]
#[rquickjs::class(rename = "FontData")]
pub(crate) struct FontData {
    #[qjs(skip_trace)]
    blob: Blob<u8>,
}

fn decode_font_source<'js>(
    ctx: Ctx<'js>,
    source: TypedArray<'js, u8>,
) -> Result<Option<Class<'js, FontData>>> {
    let decoded = decode_font(crate::js::bindings::buffer_source_copy(&source));
    if decoded.is_empty() {
        return Ok(None);
    }
    let blob = Blob::new(Arc::new(decoded));
    let mut collection = Collection::new(CollectionOptions {
        shared: false,
        system_fonts: false,
    });
    if collection.register_fonts(blob.clone(), None).is_empty() {
        return Ok(None);
    }
    Class::instance(ctx, FontData { blob }).map(Some)
}

fn family_available(ctx: Ctx<'_>, family: String) -> Result<bool> {
    let world = world(&ctx)?;
    let mut world = world.borrow_mut();
    if let Some(parsed) = world.main_document_mut() {
        let font_ctx = parsed.document.base.font_context();
        if let Ok(mut font_ctx) = font_ctx.lock() {
            return Ok(font_ctx.collection.family_by_name(&family).is_some());
        }
    }
    Ok(world
        .runtime
        .font_ctx
        .collection
        .family_by_name(&family)
        .is_some())
}

type Registered = Vec<FontFamilyEntry>;

fn descriptors(
    added: Vec<(parley::fontique::FamilyId, Vec<parley::fontique::FontInfo>)>,
) -> Registered {
    added
        .into_iter()
        .map(|(family, fonts)| {
            (
                family,
                fonts
                    .into_iter()
                    .map(|font| (font.width(), font.style(), font.weight()))
                    .collect(),
            )
        })
        .collect()
}

fn register_font(
    ctx: Ctx<'_>,
    family: String,
    data: Class<'_, FontData>,
    weight: String,
    style: String,
    width: String,
    unicode_range: String,
) -> Result<u32> {
    let blob = data.borrow().blob.clone();
    let world = world(&ctx)?;
    let mut world = world.borrow_mut();
    let FontFaceOverrides {
        family_name,
        descriptors: face,
    } = font::registration(&font::FaceRegistration {
        family: &family,
        weight: &weight,
        style: &style,
        width: &width,
        unicode_range: &unicode_range,
    });
    let unicode_range = face
        .unicode_range
        .map(parley::fontique::UnicodeRangeSet::new);
    let override_font = parley::fontique::FontInfoOverride {
        family_name: family_name.as_deref(),
        weight: face.weight.map(|(min, _)| min),
        style: face.style.map(|(min, _)| min),
        width: face.width.map(|(min, _)| min),
        unicode_range: unicode_range.as_ref(),
        ..Default::default()
    };
    let mut document_fonts = Registered::new();
    let document = {
        let Some(mut parsed) = world.main_document_mut() else {
            return Ok(0);
        };
        let document = parsed.id;
        let font_ctx = parsed.document.base.font_context();
        if let Ok(mut font_ctx) = font_ctx.lock() {
            document_fonts.extend(descriptors(
                font_ctx
                    .collection
                    .register_fonts(blob.clone(), Some(override_font)),
            ));
        }
        // https://drafts.csswg.org/css-font-loading/#font-source
        parsed.base_mut().invalidate_fonts();
        Some(document)
    };
    let runtime_fonts = descriptors(
        world
            .runtime
            .font_ctx
            .collection
            .register_fonts(blob, Some(override_font)),
    );
    let mut doc = world.doc_mut();
    let token = doc.next_font_registration;
    doc.next_font_registration = doc.next_font_registration.wrapping_add(1);
    doc.font_registrations.insert(
        token,
        FontRegistration {
            document,
            document_fonts,
            runtime_fonts,
        },
    );
    Ok(token)
}

fn unregister_font(ctx: Ctx<'_>, token: u32) -> Result<()> {
    let world = world(&ctx)?;
    let mut world = world.borrow_mut();
    let Some(registration) = world.doc_mut().font_registrations.remove(&token) else {
        return Ok(());
    };
    if let Some(document) = registration.document
        && let Some(mut parsed) = world.document_mut_by_id(document)
    {
        let font_ctx = parsed.document.base.font_context();
        if let Ok(mut font_ctx) = font_ctx.lock() {
            unregister(&mut font_ctx.collection, &registration.document_fonts);
        }
        // https://drafts.csswg.org/css-font-loading/#font-source
        parsed.base_mut().invalidate_fonts();
    }
    unregister(
        &mut world.runtime.font_ctx.collection,
        &registration.runtime_fonts,
    );
    Ok(())
}

fn unregister(collection: &mut parley::fontique::Collection, fonts: &[FontFamilyEntry]) {
    for (family, entries) in fonts {
        for (width, style, weight) in entries {
            collection.unregister_font(*family, *width, *style, *weight);
        }
    }
}

crate::js::host_fn::host_fn!(wrap_register_font = register_font(ctx, family: String, data: Class<'_, FontData>, weight: String, style: String, width: String, unicode_range: String) -> try u32);
crate::js::host_fn::host_fn!(wrap_font_descriptor = font_descriptor(name: String, value: String) -> Option<String>);
crate::js::host_fn::host_fn!(wrap_font_sources = font_sources(ctx, value: String, base: Option<String>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_font_script_family = font_script_family(value: String) -> Vec<String>);
crate::js::host_fn::host_fn!(wrap_font_rule_family = font_rule_family(value: String) -> Option<Vec<String>>);
crate::js::host_fn::host_fn!(wrap_font_requested_families = font_requested_families(ctx, font: String) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_unregister_font = unregister_font(ctx, token: u32) -> try ());
crate::js::host_fn::host_fn!(wrap_decode_font_source = decode_font_source(ctx, source: TypedArray<'js, u8>) -> try Option<Class<'js, FontData>>);
crate::js::host_fn::host_fn!(wrap_family_available = family_available(ctx, family: String) -> try bool);
crate::js::host_fn::host_fn!(wrap_font_face_status = font_face_status(ctx, id: u64) -> try &'static str);
crate::js::host_fn::host_fn!(wrap_font_face_load = font_face_load(ctx, id: u64) -> try bool);
crate::js::host_fn::host_fn!(wrap_font_face_rule_id = font_face_rule_id(ctx, sheet: u64, path: Vec<usize>) -> try u64);
crate::js::host_fn::host_fn!(wrap_font_face_layout = font_face_layout(ctx) -> try ());
crate::js::host_fn::host_fn!(wrap_font_face_pending = font_face_pending(ctx) -> try bool);
