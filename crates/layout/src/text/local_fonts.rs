use parley::FontContext;
use parley::fontique::{Blob, SourceKind};
use skrifa::MetadataProvider as _;
use skrifa::string::StringId;

fn normalized(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_'))
        .flat_map(char::to_lowercase)
        .collect()
}

// https://drafts.csswg.org/css-fonts-4/#local-font-fallback — the name is the full name or the PostScript name of one face; both start with the family name, so only those families are read
pub(crate) fn find(font_ctx: &mut FontContext, name: &str) -> Option<Blob<u8>> {
    let wanted = normalized(name);
    let families: Vec<String> = font_ctx
        .collection
        .family_names()
        .filter(|family| wanted.starts_with(&normalized(family)))
        .map(str::to_owned)
        .collect();
    for family in families {
        let Some(family) = font_ctx.collection.family_by_name(&family) else {
            continue;
        };
        for font in family.fonts() {
            // https://drafts.csswg.org/css-fonts-4/#local-font-fallback — a face from an @font-face rule is not a local font
            if matches!(font.source().kind(), SourceKind::Memory(_)) {
                continue;
            }
            // https://learn.microsoft.com/en-us/typography/opentype/spec/otff#font-collections — a registered blob stands for all of its faces, so only the first one can be named alone
            if font.index() != 0 {
                continue;
            }
            let Some(blob) = font.load(Some(&mut font_ctx.source_cache)) else {
                continue;
            };
            let Ok(face) = skrifa::FontRef::from_index(blob.as_ref(), 0) else {
                continue;
            };
            let named = [StringId::FULL_NAME, StringId::POSTSCRIPT_NAME]
                .into_iter()
                .flat_map(|id| face.localized_strings(id))
                .any(|string| string.to_string().eq_ignore_ascii_case(name));
            if named {
                return Some(blob);
            }
        }
    }
    None
}
