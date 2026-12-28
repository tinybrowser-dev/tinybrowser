// https://drafts.csswg.org/css-text/#text-transform-property

use icu_casemap::options::{LeadingAdjustment, TitlecaseOptions, TrailingCase};
use icu_casemap::{CaseMapper, CaseMapperBorrowed, TitlecaseMapper, TitlecaseMapperBorrowed};
use icu_locale_core::{LanguageIdentifier, Locale};
use icu_properties::CodePointSetData;
use icu_properties::props::{CanonicalCombiningClass, SoftDotted};
use icu_properties::props::{GeneralCategory, GeneralCategoryGroup};
use icu_properties::{CodePointMapData, CodePointMapDataBorrowed};
use icu_segmenter::{WordSegmenter, WordSegmenterBorrowed, options::WordBreakInvariantOptions};
use parley::WhiteSpaceCollapse;
use std::fmt;
use std::range::Range;
use writeable::Writeable;

use super::collapse::is_collapsible;
use super::{TextChange, is_inline_edge_char};

const CASE_MAPPER: CaseMapperBorrowed<'static> = CaseMapper::new();
const TITLECASE_MAPPER: TitlecaseMapperBorrowed<'static> = TitlecaseMapper::new();
const WORD_SEGMENTER: WordSegmenterBorrowed<'static> =
    WordSegmenter::new_for_non_complex_scripts(WordBreakInvariantOptions::default());
const GENERAL_CATEGORY: CodePointMapDataBorrowed<'static, GeneralCategory> =
    CodePointMapData::<GeneralCategory>::new();

const MAX_CONTEXT_LEN: usize = 32;

#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, Default)]
pub enum TextCase {
    #[default]
    None,
    Uppercase,
    Lowercase,
    Capitalize,
    MathAuto,
}

#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct TextTransform {
    pub case: TextCase,
    pub full_width: bool,
    pub full_size_kana: bool,
}

impl TextTransform {
    pub const NONE: Self = Self {
        case: TextCase::None,
        full_width: false,
        full_size_kana: false,
    };

    #[must_use]
    pub fn is_none(&self) -> bool {
        *self == Self::NONE
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseTransform {
    text_transform: TextTransform,
    white_space_collapse: WhiteSpaceCollapse,
    lang: LanguageIdentifier,
}

impl Default for CaseTransform {
    fn default() -> Self {
        Self::NONE
    }
}

impl CaseTransform {
    pub const NONE: Self = Self {
        text_transform: TextTransform::NONE,
        white_space_collapse: WhiteSpaceCollapse::Collapse,
        lang: LanguageIdentifier::UNKNOWN,
    };

    #[inline]
    #[must_use]
    pub fn new(
        text_transform: TextTransform,
        white_space_collapse: WhiteSpaceCollapse,
        lang: &str,
    ) -> Self {
        if text_transform.is_none() {
            return Self::NONE;
        }
        let lang = match text_transform.case {
            TextCase::None | TextCase::MathAuto => LanguageIdentifier::UNKNOWN,
            _ => Locale::try_from_str(lang).map_or(LanguageIdentifier::UNKNOWN, |locale| {
                casing_language(locale.id)
            }),
        };
        Self {
            text_transform,
            white_space_collapse,
            lang,
        }
    }

    fn has_turkic_casing(&self) -> bool {
        matches!(self.lang.language.as_str(), "tr" | "az")
    }
}

/// <https://drafts.csswg.org/css-text-3/#script-tagging>
fn casing_language(lang: LanguageIdentifier) -> LanguageIdentifier {
    let Some(script) = lang.script else {
        return lang;
    };
    let language_script = match lang.language.as_str() {
        "az" | "lt" | "nl" | "tr" => "Latn",
        "el" => "Grek",
        "hy" => "Armn",
        _ => return lang,
    };
    if script.as_str() == language_script {
        lang
    } else {
        LanguageIdentifier::UNKNOWN
    }
}

#[derive(Debug, Default)]
pub struct TextTransformer {
    context_start: usize,
    segmentation_buffer: String,
    output: String,
    cased: String,
    changes: Vec<TextChange>,
}

impl TextTransformer {
    pub fn word_break(&mut self, text_len: usize) {
        self.context_start = text_len;
    }

    #[inline]
    pub fn transform<'a>(
        &'a mut self,
        text: &'a str,
        transform: &CaseTransform,
        preceding_text: &str,
        has_pending_whitespace: bool,
    ) -> (&'a str, &'a [TextChange]) {
        if transform.text_transform.is_none() {
            return (text, &[]);
        }
        self.transform_nonempty(text, transform, preceding_text, has_pending_whitespace)
    }

    fn transform_nonempty<'a>(
        &'a mut self,
        text: &'a str,
        transform: &CaseTransform,
        preceding_text: &str,
        has_pending_whitespace: bool,
    ) -> (&'a str, &'a [TextChange]) {
        let case = transform.text_transform.case;
        if text.is_ascii() && !transform.has_turkic_casing() && !transform.text_transform.full_width
        {
            match case {
                TextCase::Uppercase => {
                    let output = map_ascii(
                        text,
                        &mut self.output,
                        u8::is_ascii_lowercase,
                        str::make_ascii_uppercase,
                    );
                    return (output, &[]);
                }
                TextCase::Lowercase => {
                    let output = map_ascii(
                        text,
                        &mut self.output,
                        u8::is_ascii_uppercase,
                        str::make_ascii_lowercase,
                    );
                    return (output, &[]);
                }
                TextCase::None => return (text, &[]),
                _ => {}
            }
        }

        self.changes.clear();
        let mut output =
            OutputSink::new(text, &mut self.output, &mut self.cased, &mut self.changes);
        output.full_width = transform.text_transform.full_width;
        output.full_size_kana = transform.text_transform.full_size_kana;
        output.white_space_collapse = transform.white_space_collapse;
        match case {
            TextCase::None => output.push_source(text),
            TextCase::Uppercase => output.push_cased(text, &transform.lang, uppercase, false),
            TextCase::Lowercase => output.push_cased(text, &transform.lang, lowercase, false),
            TextCase::MathAuto => math_auto(text, &mut output),
            TextCase::Capitalize => {
                let context = if has_pending_whitespace {
                    ""
                } else {
                    let preceding = &preceding_text[self.context_start..];
                    let start = ceil_char_boundary(
                        preceding,
                        preceding.len().saturating_sub(MAX_CONTEXT_LEN),
                    );
                    &preceding[start..]
                };
                capitalize(
                    context,
                    text,
                    &transform.lang,
                    &mut self.segmentation_buffer,
                    &mut output,
                );
            }
        }
        output.finish()
    }
}

/// <https://w3c.github.io/mathml-core/#italic-mappings>
fn math_auto(text: &str, output: &mut OutputSink<'_>) {
    let mut chars = text.chars();
    let Some(c) = chars.next().filter(|_| chars.next().is_none()) else {
        output.push_source(text);
        return;
    };
    let codepoint = match c {
        'A'..='Z' => c as u32 + 0x1D3F3,
        'h' => 0x210E,
        'a'..='z' => c as u32 + 0x1D3ED,
        '\u{131}' => 0x1D6A4,
        '\u{237}' => 0x1D6A5,
        '\u{391}'..='\u{3A1}' | '\u{3A3}'..='\u{3A9}' => c as u32 + 0x1D351,
        '\u{3B1}'..='\u{3C9}' => c as u32 + 0x1D34B,
        '\u{3F4}' => 0x1D6F3,
        '\u{2207}' => 0x1D6FB,
        '\u{2202}' => 0x1D715,
        '\u{3F5}' => 0x1D716,
        '\u{3D1}' => 0x1D717,
        '\u{3F0}' => 0x1D718,
        '\u{3D5}' => 0x1D719,
        '\u{3F1}' => 0x1D71A,
        '\u{3D6}' => 0x1D71B,
        _ => {
            output.push_source(text);
            return;
        }
    };
    let mapped = char::from_u32(codepoint).unwrap();
    output.push_mapped(text.len(), mapped.encode_utf8(&mut [0; 4]), true);
}

/// <https://drafts.csswg.org/css-text-3/#text-transform-mapping>
#[must_use]
pub fn full_width(c: char) -> char {
    const HALFWIDTH_KATAKANA: [char; 63] = [
        '\u{3002}', '\u{300C}', '\u{300D}', '\u{3001}', '\u{30FB}', '\u{30F2}', '\u{30A1}',
        '\u{30A3}', '\u{30A5}', '\u{30A7}', '\u{30A9}', '\u{30E3}', '\u{30E5}', '\u{30E7}',
        '\u{30C3}', '\u{30FC}', '\u{30A2}', '\u{30A4}', '\u{30A6}', '\u{30A8}', '\u{30AA}',
        '\u{30AB}', '\u{30AD}', '\u{30AF}', '\u{30B1}', '\u{30B3}', '\u{30B5}', '\u{30B7}',
        '\u{30B9}', '\u{30BB}', '\u{30BD}', '\u{30BF}', '\u{30C1}', '\u{30C4}', '\u{30C6}',
        '\u{30C8}', '\u{30CA}', '\u{30CB}', '\u{30CC}', '\u{30CD}', '\u{30CE}', '\u{30CF}',
        '\u{30D2}', '\u{30D5}', '\u{30D8}', '\u{30DB}', '\u{30DE}', '\u{30DF}', '\u{30E0}',
        '\u{30E1}', '\u{30E2}', '\u{30E4}', '\u{30E6}', '\u{30E8}', '\u{30E9}', '\u{30EA}',
        '\u{30EB}', '\u{30EC}', '\u{30ED}', '\u{30EF}', '\u{30F3}', '\u{3099}', '\u{309A}',
    ];
    let codepoint = match c {
        ' ' => 0x3000,
        '!'..='~' => c as u32 + 0xFEE0,
        '\u{A2}' => 0xFFE0,
        '\u{A3}' => 0xFFE1,
        '\u{A5}' => 0xFFE5,
        '\u{A6}' => 0xFFE4,
        '\u{AC}' => 0xFFE2,
        '\u{AF}' => 0xFFE3,
        '\u{20A9}' => 0xFFE6,
        '\u{2985}' => 0xFF5F,
        '\u{2986}' => 0xFF60,
        '\u{FF61}'..='\u{FF9F}' => return HALFWIDTH_KATAKANA[c as usize - 0xFF61],
        '\u{FFA0}' => 0x3164,
        '\u{FFA1}'..='\u{FFBE}' => c as u32 - 0xCE70,
        '\u{FFC2}'..='\u{FFC7}' => c as u32 - 0xCE73,
        '\u{FFCA}'..='\u{FFCF}' => c as u32 - 0xCE75,
        '\u{FFD2}'..='\u{FFD7}' => c as u32 - 0xCE77,
        '\u{FFDA}'..='\u{FFDC}' => c as u32 - 0xCE79,
        '\u{FFE8}' => 0x2502,
        '\u{FFE9}'..='\u{FFEC}' => c as u32 - 0xDE59,
        '\u{FFED}' => 0x25A0,
        '\u{FFEE}' => 0x25CB,
        _ => return c,
    };
    char::from_u32(codepoint).unwrap()
}

/// <https://drafts.csswg.org/css-text-3/#small-kana>
#[must_use]
pub fn full_size_kana(c: char) -> char {
    const SMALL_KATAKANA_EXTENSIONS: [char; 16] = [
        '\u{30AF}', '\u{30B7}', '\u{30B9}', '\u{30C8}', '\u{30CC}', '\u{30CF}', '\u{30D2}',
        '\u{30D5}', '\u{30D8}', '\u{30DB}', '\u{30E0}', '\u{30E9}', '\u{30EA}', '\u{30EB}',
        '\u{30EC}', '\u{30ED}',
    ];
    let codepoint = match c {
        '\u{3041}' | '\u{3043}' | '\u{3045}' | '\u{3047}' | '\u{3049}' | '\u{3063}'
        | '\u{3083}' | '\u{3085}' | '\u{3087}' | '\u{308E}' | '\u{30A1}' | '\u{30A3}'
        | '\u{30A5}' | '\u{30A7}' | '\u{30A9}' | '\u{30C3}' | '\u{30E3}' | '\u{30E5}'
        | '\u{30E7}' | '\u{30EE}' => c as u32 + 1,
        '\u{3095}' => 0x304B,
        '\u{3096}' => 0x3051,
        '\u{30F5}' => 0x30AB,
        '\u{30F6}' => 0x30B1,
        '\u{31F0}'..='\u{31FF}' => return SMALL_KATAKANA_EXTENSIONS[c as usize - 0x31F0],
        '\u{FF67}'..='\u{FF6B}' => c as u32 + 10,
        '\u{FF6C}' => 0xFF94,
        '\u{FF6D}' => 0xFF95,
        '\u{FF6E}' => 0xFF96,
        '\u{FF6F}' => 0xFF82,
        '\u{1B132}' => 0x3053,
        '\u{1B150}'..='\u{1B152}' => c as u32 - 0x180C0,
        '\u{1B155}' => 0x30B3,
        '\u{1B164}'..='\u{1B167}' => c as u32 - 0x18074,
        _ => return c,
    };
    char::from_u32(codepoint).unwrap()
}

fn map_ascii<'a>(
    text: &'a str,
    buffer: &'a mut String,
    needs_mapping: impl Fn(&u8) -> bool,
    map: impl FnOnce(&mut str),
) -> &'a str {
    let Some(first) = text.bytes().position(|b| needs_mapping(&b)) else {
        return text;
    };
    buffer.clear();
    buffer.push_str(text);
    map(&mut buffer[first..]);
    buffer
}

struct OutputSink<'a> {
    original: &'a str,
    unchanged_len: Option<usize>,
    buffer: &'a mut String,
    cased: &'a mut String,
    source_len: usize,
    changes: &'a mut Vec<TextChange>,
    full_width: bool,
    full_size_kana: bool,
    white_space_collapse: WhiteSpaceCollapse,
}

type CaseMapping = fn(&str, &LanguageIdentifier, &mut dyn fmt::Write);

impl<'a> OutputSink<'a> {
    fn new(
        original: &'a str,
        buffer: &'a mut String,
        cased: &'a mut String,
        changes: &'a mut Vec<TextChange>,
    ) -> Self {
        Self {
            original,
            unchanged_len: Some(0),
            buffer,
            cased,
            source_len: 0,
            changes,
            full_width: false,
            full_size_kana: false,
            white_space_collapse: WhiteSpaceCollapse::Collapse,
        }
    }

    fn len(&self) -> usize {
        match self.unchanged_len {
            Some(len) => len,
            None => self.buffer.len(),
        }
    }

    fn push_source(&mut self, text: &str) {
        if !self.full_width && !self.full_size_kana {
            self.push_unmapped(text);
            self.source_len += text.len();
        } else {
            for c in text.chars() {
                self.push_mapped(c.len_utf8(), c.encode_utf8(&mut [0; 4]), true);
            }
        }
    }

    fn push_cased(
        &mut self,
        text: &str,
        lang: &LanguageIdentifier,
        case: CaseMapping,
        first_only: bool,
    ) {
        let source_start = self.source_len;
        let mut cased = std::mem::take(&mut *self.cased);
        cased.clear();
        case(text, lang, &mut cased);
        if cased == text {
            self.push_source(text);
        } else {
            let mut out = cased.as_str();
            let mut start = 0;
            let mut deleted_marks = Vec::new();
            'chunks: while start < text.len() {
                let end = start + chunk_len(&text[start..]);
                let chunk = &text[start..end];
                let len = chunk.chars().count();
                let mapped = if first_only && start > 0 {
                    len
                } else if chunk.len() == 1 {
                    1
                } else {
                    let mut count = CharCount(0);
                    case(chunk, lang, &mut count);
                    count.0
                };
                let mut marks = mapped.saturating_sub(1).min(len - 1);
                let own = mapped - marks;
                deleted_marks.clear();
                let exact_marks = marks > 0
                    && mapped < len
                    && char_prefix_len(out, own)
                        .zip(char_prefix_len(out, mapped))
                        .is_some_and(|(first, end)| {
                            match_retained_marks(chunk, &out[first..end], &mut deleted_marks)
                        });
                for (byte, c) in chunk.char_indices() {
                    let count = if byte == 0 {
                        own
                    } else if exact_marks {
                        usize::from(
                            deleted_marks
                                .pop_if(|&mut deleted| deleted == byte)
                                .is_none(),
                        )
                    } else {
                        let count = marks.min(1);
                        marks -= count;
                        count
                    };
                    let Some(len) = char_prefix_len(out, count) else {
                        let rest = source_start + text.len() - self.source_len;
                        self.push_mapped(rest, out, false);
                        out = "";
                        break 'chunks;
                    };
                    let (head, tail) = out.split_at(len);
                    self.push_mapped(c.len_utf8(), head, true);
                    out = tail;
                }
                start = end;
            }
            if !out.is_empty() {
                self.push_mapped(0, out, false);
            }
        }
        *self.cased = cased;
    }

    fn push_mapped(&mut self, source_len: usize, text: &str, one_char: bool) {
        let start = self.len();
        let mut chars = text.chars();
        let single = one_char && chars.next().is_some() && chars.next().is_none();
        for c in text.chars() {
            self.push_char(c);
        }
        let source = self.source_len..self.source_len + source_len;
        self.source_len = source.end;
        let text = start..self.len();
        if !(single && source.len() == text.len()) {
            self.changes.push(TextChange {
                source: Range::from(source),
                text: Range::from(text),
            });
        }
    }

    fn push_char(&mut self, mut c: char) {
        if self.full_width && !is_collapsible(self.white_space_collapse, c) {
            c = full_width(c);
        }
        if self.full_size_kana {
            c = full_size_kana(c);
        }
        self.push_unmapped(c.encode_utf8(&mut [0; 4]));
    }

    #[inline]
    fn push_unmapped(&mut self, s: &str) {
        if let Some(len) = self.unchanged_len {
            if self.original[len..].starts_with(s) {
                self.unchanged_len = Some(len + s.len());
                return;
            }
            self.buffer.clear();
            self.buffer.push_str(&self.original[..len]);
            self.unchanged_len = None;
        }
        self.buffer.push_str(s);
    }

    fn finish(self) -> (&'a str, &'a [TextChange]) {
        let text = match self.unchanged_len {
            Some(len) => &self.original[..len],
            None => self.buffer,
        };
        (text, self.changes)
    }
}

struct CharCount(usize);

impl fmt::Write for CharCount {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.0 += s.chars().count();
        Ok(())
    }
}

fn chunk_len(text: &str) -> usize {
    let mut chars = text.char_indices();
    chars.next();
    chars
        .find(|&(_, c)| {
            c.is_ascii() || !GeneralCategoryGroup::Mark.contains(GENERAL_CATEGORY.get(c))
        })
        .map_or(text.len(), |(index, _)| index)
}

fn match_retained_marks(chunk: &str, mapped_marks: &str, deleted_marks: &mut Vec<usize>) -> bool {
    let mut input = chunk.char_indices();
    input.next();
    let mut retained = mapped_marks.chars().rev().peekable();
    for (offset, mark) in input.rev() {
        if retained.next_if_eq(&mark).is_none() {
            deleted_marks.push(offset);
        }
    }
    retained.next().is_none()
}

fn char_prefix_len(text: &str, count: usize) -> Option<usize> {
    match text.char_indices().nth(count) {
        Some((index, _)) => Some(index),
        None => (text.chars().count() == count).then_some(text.len()),
    }
}

fn capitalize(
    context: &str,
    text: &str,
    lang: &LanguageIdentifier,
    buffer: &mut String,
    output: &mut OutputSink<'_>,
) {
    // https://drafts.csswg.org/css-text-3/#text-transform-property — inline box boundaries don't separate words
    buffer.clear();
    buffer.extend(context.chars().filter(|&c| !is_inline_edge_char(c)));
    let context_len = buffer.len();
    let combined = if context_len == 0 {
        text
    } else {
        buffer.push_str(text);
        buffer
    };

    let mut segment_start = 0;
    for segment_end in WORD_SEGMENTER.segment_str(combined).skip(1) {
        if segment_end > context_len {
            let part_start = segment_start.max(context_len);
            let part = &combined[part_start..segment_end];

            let first_letter_already_seen = combined[segment_start..part_start]
                .chars()
                .any(is_typographic_letter_unit);

            match part.find(is_typographic_letter_unit) {
                Some(letter_start) if !first_letter_already_seen => {
                    output.push_source(&part[..letter_start]);
                    output.push_cased(&part[letter_start..], lang, titlecase_segment, true);
                }
                _ => output.push_source(part),
            }
        }
        segment_start = segment_end;
    }
}

fn uppercase(text: &str, lang: &LanguageIdentifier, output: &mut dyn fmt::Write) {
    let _ = CASE_MAPPER.uppercase(text, lang).write_to(output);
}

fn lowercase(text: &str, lang: &LanguageIdentifier, output: &mut dyn fmt::Write) {
    let _ = CASE_MAPPER.lowercase(text, lang).write_to(output);
}

fn titlecase_segment(text: &str, lang: &LanguageIdentifier, output: &mut dyn fmt::Write) {
    let mut options = TitlecaseOptions::default();
    options.leading_adjustment = Some(LeadingAdjustment::None);
    options.trailing_case = Some(TrailingCase::Unchanged);
    if let Some(dot) = lithuanian_titlecase_dot(text, lang) {
        let _ = TITLECASE_MAPPER
            .titlecase_segment(&text[..dot], lang, options)
            .write_to(output);
        let _ = output.write_str(&text[dot + '\u{307}'.len_utf8()..]);
    } else {
        let _ = TITLECASE_MAPPER
            .titlecase_segment(text, lang, options)
            .write_to(output);
    }
}

fn lithuanian_titlecase_dot(text: &str, lang: &LanguageIdentifier) -> Option<usize> {
    if lang.language.as_str() != "lt" {
        return None;
    }
    let mut chars = text.char_indices();
    let (_, base) = chars.next()?;
    if !CodePointSetData::new::<SoftDotted>().contains(base) {
        return None;
    }
    let classes = CodePointMapData::<CanonicalCombiningClass>::new();
    let (offset, mark) = chars.find(|&(_, c)| {
        matches!(
            classes.get(c),
            CanonicalCombiningClass::NotReordered | CanonicalCombiningClass::Above
        )
    })?;
    (mark == '\u{307}').then_some(offset)
}

/// <https://drafts.csswg.org/css-text/#typographic-letter-unit>
fn is_typographic_letter_unit(c: char) -> bool {
    let category = GENERAL_CATEGORY.get(c);
    GeneralCategoryGroup::Letter.contains(category)
        || GeneralCategoryGroup::Number.contains(category)
}

fn ceil_char_boundary(s: &str, mut index: usize) -> usize {
    while !s.is_char_boundary(index) {
        index += 1;
    }
    index
}
