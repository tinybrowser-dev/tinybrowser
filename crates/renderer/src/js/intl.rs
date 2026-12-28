use std::cell::RefCell;
use std::cmp::Ordering;
use std::rc::Rc;
use std::sync::OnceLock;

use fixed_decimal::{
    Decimal, FloatPrecision, Sign, SignDisplay, SignedRoundingMode, UnsignedRoundingMode,
};
use icu_calendar::Gregorian;
use icu_collator::{
    Collator, CollatorPreferences,
    options::{AlternateHandling, CaseLevel, CollatorOptions, MaxVariable, Strength},
    preferences::{CollationCaseFirst, CollationNumericOrdering, CollationType},
};
use icu_datetime::{
    FixedCalendarDateTimeFormatter, NoCalendarFormatter,
    fieldsets::{T, YMD, YMDE},
    input::{Date, DateTime, Time},
    options::YearStyle,
};
use icu_decimal::{
    DecimalFormatter,
    options::{DecimalFormatterOptions, GroupingStrategy},
    parts,
};
use icu_experimental::{
    dimension::{
        currency::{
            CurrencyType,
            formatter::{CurrencyFormatter, CurrencyFormatterPreferences},
            options::{CurrencyFormatterOptions, CurrencyUsage},
        },
        percent::{
            formatter::{PercentFormatter, PercentFormatterPreferences},
            options::PercentFormatterOptions,
        },
        provider::currency::fractions::CurrencyFractionsV1,
    },
    relativetime::{
        RelativeTimeFormatter, options::Numeric, options::RelativeTimeFormatterOptions,
    },
};
use icu_list::{
    ListFormatter, ListFormatterPreferences,
    options::{ListFormatterOptions, ListLength},
};
use icu_locale::{LocaleCanonicalizer, LocaleExpander, fallback::LocaleFallbacker};
use icu_locale_core::{Locale, locale};
use icu_plurals::{PluralCategory, PluralRules, PluralRulesPreferences, PluralRulesWithRanges};
use icu_provider::{DataProvider, DataRequest, buf::AsDeserializingBufferProvider};
use icu_provider_adapters::fallback::LocaleFallbackProvider;
use icu_provider_blob::BlobDataProvider;
use icu_segmenter::{
    GraphemeClusterSegmenter, SentenceSegmenter, WordSegmenter,
    options::{SentenceBreakOptions, WordBreakOptions},
};
use rquickjs::{Array, Ctx, Exception, Object, Result, Value, prelude::Func};
use writeable::{Part, PartsWrite, Writeable};

use crate::protocol::TimeZone;
use crate::time_zone;

type IntlProvider = LocaleFallbackProvider<BlobDataProvider>;

const fn number_part(value: &'static str) -> Part {
    Part {
        category: "decimal",
        value,
    }
}

const NAN_PART: Part = number_part("nan");
const INFINITY_PART: Part = number_part("infinity");
const PERCENT_SIGN_PART: Part = number_part("percentSign");
const CURRENCY_PART: Part = number_part("currency");
const NUMBER_PARTS: [Part; 4] = [
    parts::INTEGER,
    parts::GROUP,
    parts::DECIMAL,
    parts::FRACTION,
];

struct NumberFormatInput {
    locale: String,
    value: NumberFormatValue,
    style: String,
    currency: String,
    currency_display: String,
    currency_sign: String,
    minimum_integer_digits: u8,
    minimum_fraction_digits: u8,
    maximum_fraction_digits: u8,
    minimum_significant_digits: u8,
    maximum_significant_digits: u8,
    use_grouping: bool,
    sign_display: String,
}

enum NumberFormatValue {
    Number(f64),
    Exact(String),
}

struct DateTimeFormatInput {
    locale: String,
    year: i32,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    date_style: u8,
    time_style: u8,
}

const ICU_DATA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/js_shims/intl_data.br"));

fn icu_data() -> std::io::Result<&'static [u8]> {
    static DATA: OnceLock<Box<[u8]>> = OnceLock::new();
    if let Some(data) = DATA.get() {
        return Ok(data);
    }
    let mut data = Vec::new();
    brotli_decompressor::BrotliDecompress(&mut &ICU_DATA[..], &mut data)?;
    Ok(DATA.get_or_init(|| data.into_boxed_slice()))
}

struct IntlData {
    canonicalizer: LocaleCanonicalizer,
    expander: LocaleExpander,
    provider: IntlProvider,
}

thread_local! {
    static INTL_DATA: RefCell<Option<Rc<IntlData>>> = const { RefCell::new(None) };
}

fn intl_data(ctx: &Ctx<'_>) -> Result<Rc<IntlData>> {
    INTL_DATA.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(data) = slot.as_ref() {
            return Ok(Rc::clone(data));
        }
        let icu = icu_data().map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
        let blob = BlobDataProvider::try_new_from_static_blob(icu)
            .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
        let canonicalizer = LocaleCanonicalizer::try_new_common_with_buffer_provider(&blob)
            .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
        let expander = LocaleExpander::try_new_common_with_buffer_provider(&blob)
            .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
        let fallbacker = LocaleFallbacker::try_new_with_buffer_provider(&blob)
            .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
        let data = Rc::new(IntlData {
            canonicalizer,
            expander,
            provider: LocaleFallbackProvider::new(blob, fallbacker),
        });
        *slot = Some(Rc::clone(&data));
        Ok(data)
    })
}

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let zone = super::bindings::world(ctx)?
        .borrow()
        .runtime
        .js_runtime
        .time_zone();
    let globals = super::bridge::object(ctx)?;
    install_locale_functions(&globals)?;
    install_number_functions(&globals)?;
    install_collation_functions(&globals)?;
    install_plural_functions(&globals)?;
    install_relative_time_function(&globals)?;
    install_list_function(&globals)?;
    install_segmenter_function(&globals)?;
    install_time_zone_functions(&globals, zone)?;
    super::bridge::evaluate_compressed_shim(ctx, &super::shims::INTL)
}

fn install_locale_functions(globals: &Object<'_>) -> Result<()> {
    globals.set(
        "__tbIntlCanonicalLocale",
        Func::from(|ctx: Ctx<'_>, tag: String| {
            intl_data(&ctx).map(|data| canonicalize_locale(&data.canonicalizer, &tag))
        }),
    )?;
    globals.set(
        "__tbIntlResolveLocale",
        Func::from(|ctx: Ctx<'_>, tag: String| {
            intl_data(&ctx).map(|data| resolve_locale(&data.expander, &tag))
        }),
    )?;
    globals.set(
        "__tbIntlDefaultLocale",
        Func::from(|ctx: Ctx<'_>, tag: String| {
            intl_data(&ctx).map(|data| default_locale(&data.canonicalizer, &tag))
        }),
    )?;
    Ok(())
}

fn install_number_functions<'js>(globals: &Object<'js>) -> Result<()> {
    globals.set(
        "__tbIntlCurrencyDigits",
        Func::from(|ctx: Ctx<'_>, currency: String| {
            currency_digits(&ctx, &intl_data(&ctx)?.provider, &currency)
        }),
    )?;
    globals.set(
        "__tbIntlNumberParts",
        Func::from(|ctx: Ctx<'js>, args: Array<'js>| {
            number_parts_args(&ctx, &intl_data(&ctx)?.provider, &args)
        }),
    )?;
    globals.set(
        "__tbIntlFormatDateTime",
        Func::from(|ctx: Ctx<'_>, args: Array<'_>| {
            format_date_time_args(&ctx, &intl_data(&ctx)?.provider, &args)
        }),
    )?;
    Ok(())
}

fn install_collation_functions(globals: &Object<'_>) -> Result<()> {
    globals.set(
        "__tbIntlCompare",
        Func::from(|ctx: Ctx<'_>, args: Array<'_>| {
            compare_args(&ctx, &intl_data(&ctx)?.provider, &args)
        }),
    )?;
    Ok(())
}

fn install_plural_functions<'js>(globals: &Object<'js>) -> Result<()> {
    globals.set(
        "__tbIntlPluralSelect",
        Func::from(|ctx: Ctx<'js>, args: Array<'js>| {
            plural_select_args(&ctx, &intl_data(&ctx)?.provider, &args)
        }),
    )?;
    globals.set(
        "__tbIntlPluralSelectRange",
        Func::from(|ctx: Ctx<'js>, args: Array<'js>| {
            plural_select_range_args(&ctx, &intl_data(&ctx)?.provider, &args)
        }),
    )?;
    globals.set(
        "__tbIntlPluralCategories",
        Func::from(|ctx: Ctx<'js>, locale: String, rule_type: String| {
            plural_categories(&ctx, &intl_data(&ctx)?.provider, &locale, &rule_type)
        }),
    )?;
    Ok(())
}

fn install_relative_time_function<'js>(globals: &Object<'js>) -> Result<()> {
    globals.set(
        "__tbIntlFormatRelativeTime",
        Func::from(|ctx: Ctx<'js>, args: Array<'js>| {
            format_relative_time_args(&ctx, &intl_data(&ctx)?.provider, &args)
        }),
    )?;
    Ok(())
}

fn install_list_function<'js>(globals: &Object<'js>) -> Result<()> {
    globals.set(
        "__tbIntlFormatList",
        Func::from(|ctx: Ctx<'js>, args: Array<'js>| {
            format_list_args(&ctx, &intl_data(&ctx)?.provider, &args)
        }),
    )?;
    Ok(())
}

fn install_segmenter_function<'js>(globals: &Object<'js>) -> Result<()> {
    globals.set(
        "__tbIntlSegment",
        Func::from(|ctx: Ctx<'js>, args: Array<'js>| {
            segment_args(&ctx, &intl_data(&ctx)?.provider, &args)
        }),
    )?;
    Ok(())
}

fn install_time_zone_functions(globals: &Object<'_>, zone: time_zone::TimeZoneCell) -> Result<()> {
    globals.set(
        "__tbIntlDefaultTimeZone",
        Func::from(move || time_zone::read_time_zone(&zone).as_str().to_owned()),
    )?;
    globals.set(
        "__tbIntlCanonicalTimeZone",
        Func::from(|identifier: String| {
            TimeZone::parse(&identifier)
                .ok()
                .map(|zone| zone.as_str().to_owned())
        }),
    )?;
    globals.set(
        "__tbIntlZoneOffsetSeconds",
        Func::from(|ctx: Ctx<'_>, identifier: String, epoch_ms: i64| {
            zone_offset_seconds(&ctx, &identifier, epoch_ms)
        }),
    )?;
    Ok(())
}

// https://tc39.es/ecma262/#sec-getnamedtimezoneoffsetnanoseconds
fn zone_offset_seconds(ctx: &Ctx<'_>, identifier: &str, epoch_ms: i64) -> Result<i32> {
    let zone = TimeZone::parse(identifier)
        .map_err(|_| Exception::throw_range(ctx, "invalid time zone"))?;
    Ok(zone.offset_seconds(epoch_ms))
}

// https://tc39.es/ecma402/#sec-lookupmatchinglocalebyprefix
// https://tc39.es/ecma402/#sec-defaultlocale
const SUPPORTED_LOCALES: [(&str, Locale); 7] = [
    ("en-US", locale!("en-Latn-US")),
    ("es-ES", locale!("es-Latn-ES")),
    ("de-DE", locale!("de-Latn-DE")),
    ("ja-JP", locale!("ja-Jpan-JP")),
    ("fr-FR", locale!("fr-Latn-FR")),
    ("zh-CN", locale!("zh-Hans-CN")),
    ("ko-KR", locale!("ko-Kore-KR")),
];

const DEFAULT_LOCALE: &str = "en-US";

fn resolve_supported_locale(expander: &LocaleExpander, tag: &str) -> Option<&'static str> {
    let mut requested = tag.parse::<Locale>().ok()?;
    expander.maximize(&mut requested.id);
    let mut language_match = None;
    for (tag, supported) in SUPPORTED_LOCALES {
        if requested.id.language != supported.id.language
            || requested.id.script != supported.id.script
        {
            continue;
        }
        if requested.id.region == supported.id.region {
            return Some(tag);
        }
        language_match = Some(tag);
    }
    language_match
}

// https://tc39.es/ecma402/#sec-lookupmatchinglocalebyprefix
// https://w3c.github.io/webdriver-bidi/#webdriver-bidi-emulated-language
fn data_locale(ctx: &Ctx<'_>, tag: &str) -> Result<Locale> {
    let data = intl_data(ctx)?;
    resolve_supported_locale(&data.expander, tag)
        .unwrap_or(DEFAULT_LOCALE)
        .parse::<Locale>()
        .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))
}

fn resolve_locale(expander: &LocaleExpander, tag: &str) -> Option<String> {
    resolve_supported_locale(expander, tag).map(str::to_owned)
}

// https://tc39.es/ecma402/#sec-defaultlocale
// https://w3c.github.io/webdriver-bidi/#webdriver-bidi-emulated-language
fn default_locale(canonicalizer: &LocaleCanonicalizer, tag: &str) -> String {
    if !crate::locale::is_structurally_valid_language_tag(tag) {
        return DEFAULT_LOCALE.to_owned();
    }
    let Ok(mut locale) = tag.parse::<Locale>() else {
        return DEFAULT_LOCALE.to_owned();
    };
    canonicalizer.canonicalize(&mut locale);
    locale.id.to_string()
}

fn canonicalize_locale(canonicalizer: &LocaleCanonicalizer, tag: &str) -> Option<String> {
    if !crate::locale::is_structurally_valid_language_tag(tag) {
        return None;
    }
    let mut locale = tag.parse::<Locale>().ok()?;
    canonicalizer.canonicalize(&mut locale);
    Some(locale.to_string())
}

// https://tc39.es/ecma402/#sec-partitionnumberpattern
fn number_parts_args<'js>(
    ctx: &Ctx<'js>,
    provider: &IntlProvider,
    args: &Array<'js>,
) -> Result<Value<'js>> {
    let number: f64 = args.get(1)?;
    let exact: String = args.get(2)?;
    let input = NumberFormatInput {
        locale: args.get(0)?,
        value: if exact.is_empty() {
            NumberFormatValue::Number(number)
        } else {
            NumberFormatValue::Exact(exact)
        },
        style: args.get(3)?,
        currency: args.get(4)?,
        currency_display: args.get(5)?,
        currency_sign: args.get(6)?,
        minimum_integer_digits: args.get(7)?,
        minimum_fraction_digits: args.get(8)?,
        maximum_fraction_digits: args.get(9)?,
        minimum_significant_digits: args.get(10)?,
        maximum_significant_digits: args.get(11)?,
        use_grouping: args.get(12)?,
        sign_display: args.get(13)?,
    };
    let parts = number_parts(ctx, provider, &input)?;
    segments_array(ctx, parts)
}

fn format_date_time_args(
    ctx: &Ctx<'_>,
    provider: &IntlProvider,
    args: &Array<'_>,
) -> Result<String> {
    let input = DateTimeFormatInput {
        locale: args.get(0)?,
        year: args.get(1)?,
        month: args.get(2)?,
        day: args.get(3)?,
        hour: args.get(4)?,
        minute: args.get(5)?,
        second: args.get(6)?,
        date_style: args.get(7)?,
        time_style: args.get(8)?,
    };
    format_date_time(ctx, provider, &input)
}

// https://402.ecma-international.org/#sec-tointlmathematicalvalue
// https://262.ecma-international.org/#sec-stringnumericliteral
fn parse_exact_decimal(ctx: &Ctx<'_>, value: &str) -> Result<Decimal> {
    let value = value.strip_prefix('+').unwrap_or(value);
    let mut normalized = String::with_capacity(value.len() + 1);
    match value.strip_prefix("-.") {
        Some(fraction) => {
            normalized.push_str("-0.");
            normalized.push_str(fraction);
        }
        None => match value.strip_prefix('.') {
            Some(fraction) => {
                normalized.push_str("0.");
                normalized.push_str(fraction);
            }
            None => normalized.push_str(value),
        },
    }
    if normalized.ends_with('.') {
        normalized.pop();
    }
    normalized
        .parse::<Decimal>()
        .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))
}

// https://tc39.es/ecma402/#sec-partitionnumberpattern
fn number_parts(
    ctx: &Ctx<'_>,
    provider: &IntlProvider,
    input: &NumberFormatInput,
) -> Result<Vec<PartSegment>> {
    let locale = data_locale(ctx, &input.locale)?;
    let (mut decimal, nonfinite) = match &input.value {
        NumberFormatValue::Number(value) if !value.is_finite() => {
            let mut placeholder = Decimal::from(0);
            if value.is_sign_negative() && !value.is_nan() {
                placeholder.set_sign(Sign::Negative);
            }
            let segment = if value.is_nan() {
                PartSegment::new(NAN_PART, "NaN")
            } else {
                PartSegment::new(INFINITY_PART, "∞")
            };
            (placeholder, Some(segment))
        }
        NumberFormatValue::Number(value) => (
            Decimal::try_from_f64(*value, FloatPrecision::RoundTrip)
                .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?,
            None,
        ),
        NumberFormatValue::Exact(value) => (parse_exact_decimal(ctx, value)?, None),
    };
    prepare_decimal(input, &mut decimal);
    let grouping = if input.use_grouping {
        GroupingStrategy::Auto
    } else {
        GroupingStrategy::Never
    };
    let formatter = DecimalFormatter::try_new_with_buffer_provider(
        provider,
        locale.clone().into(),
        DecimalFormatterOptions::from(grouping),
    )
    .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
    let magnitude = decimal.clone().with_sign(Sign::None);
    let digits = record_parts(ctx, formatter.format(&magnitude))?;
    let number = nonfinite.map_or_else(|| digits.clone(), |segment| vec![segment]);
    let (before, after) = match input.style.as_str() {
        "currency" => currency_affixes(ctx, provider, locale, &decimal, input)?,
        "percent" => percent_affixes(ctx, provider, locale, &decimal, &digits)?,
        _ => split_affixes(ctx, record_parts(ctx, formatter.format(&decimal))?)?,
    };
    let mut recorder = PartRecorder::new();
    push_affix(&mut recorder, &before);
    recorder.parts.extend(number);
    push_affix(&mut recorder, &after);
    Ok(recorder.parts)
}

fn joined(segments: &[PartSegment]) -> String {
    segments
        .iter()
        .map(|segment| segment.value.as_str())
        .collect()
}

fn missing_digits(ctx: &Ctx<'_>) -> rquickjs::Error {
    Exception::throw_internal(ctx, "the number pattern contains no digits")
}

fn split_affixes(ctx: &Ctx<'_>, segments: Vec<PartSegment>) -> Result<(String, String)> {
    let is_number = |segment: &PartSegment| {
        segment
            .part
            .is_some_and(|part| NUMBER_PARTS.contains(&part))
    };
    let first = segments.iter().position(is_number);
    let last = segments.iter().rposition(is_number);
    let (Some(first), Some(last)) = (first, last) else {
        return Err(missing_digits(ctx));
    };
    Ok((joined(&segments[..first]), joined(&segments[last + 1..])))
}

// https://unicode.org/reports/tr35/tr35-numbers.html#Number_Patterns
fn push_affix(recorder: &mut PartRecorder, affix: &str) {
    let is_symbol = |character: char| {
        !character.is_whitespace() && !matches!(character, '-' | '\u{2212}' | '+' | '%' | '(' | ')')
    };
    let symbol = affix
        .find(is_symbol)
        .zip(affix.rfind(is_symbol))
        .map(|(first, last)| first..=last);
    for (index, character) in affix.char_indices() {
        let part = match character {
            _ if symbol
                .as_ref()
                .is_some_and(|symbol| symbol.contains(&index)) =>
            {
                Some(CURRENCY_PART)
            }
            '-' | '\u{2212}' => Some(parts::MINUS_SIGN),
            '+' => Some(parts::PLUS_SIGN),
            '%' => Some(PERCENT_SIGN_PART),
            _ => None,
        };
        recorder.push(part, character.encode_utf8(&mut [0; 4]));
    }
}

fn prepare_decimal(input: &NumberFormatInput, decimal: &mut Decimal) {
    if input.style == "percent" {
        decimal.multiply_pow10(2);
        decimal.trim_start();
    }
    if input.maximum_significant_digits == 0 {
        let position = -i16::from(input.maximum_fraction_digits);
        decimal.round_with_mode(
            position,
            SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfExpand),
        );
        decimal.trim_end();
        decimal.pad_end(-i16::from(input.minimum_fraction_digits));
    } else {
        let position =
            decimal.nonzero_magnitude_start() - i16::from(input.maximum_significant_digits) + 1;
        decimal.round_with_mode(
            position,
            SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfExpand),
        );
        decimal.trim_end();
        let minimum_position =
            decimal.nonzero_magnitude_start() - i16::from(input.minimum_significant_digits) + 1;
        decimal.pad_end(minimum_position);
    }
    decimal.pad_start(i16::from(input.minimum_integer_digits));
    let display = match input.sign_display.as_str() {
        "never" => SignDisplay::Never,
        "always" => SignDisplay::Always,
        "exceptZero" => SignDisplay::ExceptZero,
        "negative" => SignDisplay::Negative,
        _ => SignDisplay::Auto,
    };
    decimal.apply_sign_display(display);
}

fn percent_affixes(
    ctx: &Ctx<'_>,
    provider: &IntlProvider,
    locale: Locale,
    decimal: &Decimal,
    digits: &[PartSegment],
) -> Result<(String, String)> {
    let formatter = PercentFormatter::try_new_with_buffer_provider(
        provider,
        PercentFormatterPreferences::from(locale),
        PercentFormatterOptions::default(),
    )
    .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
    let text = formatter.format(decimal).write_to_string().into_owned();
    text.split_once(joined(digits).as_str())
        .map(|(before, after)| (before.to_owned(), after.to_owned()))
        .ok_or_else(|| missing_digits(ctx))
}

fn currency_digits(ctx: &Ctx<'_>, provider: &IntlProvider, currency: &str) -> Result<u8> {
    let currency = currency
        .parse::<CurrencyType>()
        .map_err(|err| Exception::throw_range(ctx, &err.to_string()))?;
    let fractions = DataProvider::<CurrencyFractionsV1>::load(
        &provider.as_deserializing(),
        DataRequest::default(),
    )
    .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?
    .payload;
    Ok(fractions.get().resolve(currency).digits)
}

macro_rules! format_currency_value {
    ($ctx:expr, $formatter:expr, $decimal:expr) => {
        $formatter.map(|formatter| record_parts($ctx, formatter.format_fixed_decimal($decimal)))
    };
}

macro_rules! format_fixed_calendar {
    ($ctx:expr, $provider:expr, $locale:expr, $fieldset:expr, $value:expr) => {
        FixedCalendarDateTimeFormatter::<Gregorian, _>::try_new_with_buffer_provider(
            $provider,
            $locale.into(),
            $fieldset,
        )
        .map(|formatter| formatter.format($value).write_to_string().into_owned())
        .map_err(|err| Exception::throw_internal($ctx, &err.to_string()))
    };
}

fn currency_affixes(
    ctx: &Ctx<'_>,
    provider: &IntlProvider,
    locale: Locale,
    decimal: &Decimal,
    input: &NumberFormatInput,
) -> Result<(String, String)> {
    let currency = input
        .currency
        .parse::<CurrencyType>()
        .map_err(|err| Exception::throw_range(ctx, &err.to_string()))?;
    let mut options = CurrencyFormatterOptions::default();
    options.usage = if input.currency_sign == "accounting" {
        CurrencyUsage::Accounting
    } else {
        CurrencyUsage::Standard
    };
    let preferences = CurrencyFormatterPreferences::from(locale);
    let segments = match input.currency_display.as_str() {
        "code" => format_currency_value!(
            ctx,
            CurrencyFormatter::try_new_code_with_buffer_provider(
                provider,
                preferences,
                currency,
                options
            ),
            decimal
        ),
        "name" => format_currency_value!(
            ctx,
            CurrencyFormatter::try_new_name_with_buffer_provider(provider, preferences, currency),
            decimal
        ),
        "narrowSymbol" => format_currency_value!(
            ctx,
            CurrencyFormatter::try_new_symbol_narrow_with_buffer_provider(
                provider,
                preferences,
                currency,
                options
            ),
            decimal
        ),
        _ => format_currency_value!(
            ctx,
            CurrencyFormatter::try_new_symbol_with_buffer_provider(
                provider,
                preferences,
                currency,
                options
            ),
            decimal
        ),
    }
    .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))??;
    split_affixes(ctx, segments)
}

fn format_date_time(
    ctx: &Ctx<'_>,
    provider: &IntlProvider,
    input: &DateTimeFormatInput,
) -> Result<String> {
    let locale = data_locale(ctx, &input.locale)?;
    let date = Date::try_new_gregorian(input.year, input.month, input.day)
        .map_err(|err| Exception::throw_range(ctx, &err.to_string()))?;
    let time = Time::try_new(input.hour, input.minute, input.second, 0)
        .map_err(|err| Exception::throw_range(ctx, &err.to_string()))?;
    let datetime = DateTime { date, time };

    match (input.date_style, input.time_style) {
        (0, time_style) => format_time(ctx, provider, locale, time, time_style),
        (date_style, 0) => format_date(ctx, provider, locale, date, date_style),
        (date_style, time_style) => {
            format_combined(ctx, provider, locale, &datetime, date_style, time_style)
        }
    }
}

fn format_time(
    ctx: &Ctx<'_>,
    provider: &IntlProvider,
    locale: Locale,
    time: Time,
    style: u8,
) -> Result<String> {
    let fieldset = if style == 1 { T::hm() } else { T::hms() };
    NoCalendarFormatter::try_new_with_buffer_provider(provider, locale.into(), fieldset)
        .map(|formatter| formatter.format(&time).write_to_string().into_owned())
        .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))
}

fn format_date(
    ctx: &Ctx<'_>,
    provider: &IntlProvider,
    locale: Locale,
    date: Date<Gregorian>,
    style: u8,
) -> Result<String> {
    match style {
        1 => format_fixed_calendar!(ctx, provider, locale, YMD::short(), &date),
        2 => format_fixed_calendar!(ctx, provider, locale, YMD::medium(), &date),
        3 => format_fixed_calendar!(ctx, provider, locale, YMD::long(), &date),
        5 => format_fixed_calendar!(
            ctx,
            provider,
            locale,
            YMD::short().with_year_style(YearStyle::Full),
            &date
        ),
        _ => format_fixed_calendar!(ctx, provider, locale, YMDE::long(), &date),
    }
}

fn format_combined(
    ctx: &Ctx<'_>,
    provider: &IntlProvider,
    locale: Locale,
    datetime: &DateTime<Gregorian>,
    date_style: u8,
    time_style: u8,
) -> Result<String> {
    match (date_style, time_style) {
        (5, 1) => format_fixed_calendar!(
            ctx,
            provider,
            locale,
            YMD::short().with_year_style(YearStyle::Full).with_time_hm(),
            datetime
        ),
        (5, _) => format_fixed_calendar!(
            ctx,
            provider,
            locale,
            YMD::short()
                .with_year_style(YearStyle::Full)
                .with_time_hms(),
            datetime
        ),
        (4..=u8::MAX, 1) => {
            format_fixed_calendar!(ctx, provider, locale, YMDE::long().with_time_hm(), datetime)
        }
        (4..=u8::MAX, _) => format_fixed_calendar!(
            ctx,
            provider,
            locale,
            YMDE::long().with_time_hms(),
            datetime
        ),
        (3, 1) => {
            format_fixed_calendar!(ctx, provider, locale, YMD::long().with_time_hm(), datetime)
        }
        (3, _) => {
            format_fixed_calendar!(ctx, provider, locale, YMD::long().with_time_hms(), datetime)
        }
        (2, 1) => format_fixed_calendar!(
            ctx,
            provider,
            locale,
            YMD::medium().with_time_hm(),
            datetime
        ),
        (2, _) => format_fixed_calendar!(
            ctx,
            provider,
            locale,
            YMD::medium().with_time_hms(),
            datetime
        ),
        (1, 1) => {
            format_fixed_calendar!(ctx, provider, locale, YMD::short().with_time_hm(), datetime)
        }
        _ => format_fixed_calendar!(
            ctx,
            provider,
            locale,
            YMD::short().with_time_hms(),
            datetime
        ),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CollatorUsage {
    Sort,
    Search,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CollatorSensitivity {
    Base,
    Accent,
    Case,
    Variant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CollatorCaseFirst {
    Upper,
    Lower,
    False,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PluralRuleKind {
    Cardinal,
    Ordinal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RelativeTimeStyle {
    Long,
    Short,
    Narrow,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RelativeTimeUnit {
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListKind {
    Conjunction,
    Disjunction,
    Unit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListStyle {
    Long,
    Short,
    Narrow,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SegmenterGranularity {
    Grapheme,
    Word,
    Sentence,
}

struct DigitOptions {
    minimum_integer_digits: u8,
    minimum_fraction_digits: u8,
    maximum_fraction_digits: u8,
    minimum_significant_digits: u8,
    maximum_significant_digits: u8,
    rounding_mode: SignedRoundingMode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CollatorKey {
    locale: String,
    usage: CollatorUsage,
    sensitivity: CollatorSensitivity,
    ignore_punctuation: bool,
    numeric: bool,
    case_first: CollatorCaseFirst,
}

macro_rules! parse_enum_map {
    ($value:expr, $($key:literal => $result:expr),* $(,)?) => {
        match $value {
            $($key => Some($result),)*
            _ => None,
        }
    };
}

macro_rules! parse_string_enum {
    ($ty:ident, $($key:literal => $variant:ident),* $(,)?) => {
        impl $ty {
            fn parse(value: &str) -> Option<Self> {
                parse_enum_map!(value, $($key => Self::$variant),*)
            }
        }
    };
}

macro_rules! parse_range_enum {
    ($name:ident, $ty:ident, $message:literal, $($key:literal => $variant:ident),* $(,)?) => {
        fn $name(ctx: &Ctx<'_>, value: &str) -> Result<$ty> {
            match value {
                $($key => Ok($ty::$variant),)*
                other => Err(Exception::throw_range(
                    ctx,
                    &format!("{}: {other}", $message),
                )),
            }
        }
    };
}

parse_string_enum!(CollatorUsage, "sort" => Sort, "search" => Search);

fn parse_usage(ctx: &Ctx<'_>, value: &str) -> Result<CollatorUsage> {
    CollatorUsage::parse(value)
        .ok_or_else(|| Exception::throw_internal(ctx, "unknown collator usage"))
}

parse_string_enum!(CollatorSensitivity, "base" => Base, "accent" => Accent, "case" => Case, "variant" => Variant);

fn parse_sensitivity(ctx: &Ctx<'_>, value: &str) -> Result<CollatorSensitivity> {
    CollatorSensitivity::parse(value)
        .ok_or_else(|| Exception::throw_internal(ctx, "unknown collator sensitivity"))
}

parse_string_enum!(CollatorCaseFirst, "upper" => Upper, "lower" => Lower, "false" => False);

fn parse_case_first(ctx: &Ctx<'_>, value: &str) -> Result<CollatorCaseFirst> {
    CollatorCaseFirst::parse(value)
        .ok_or_else(|| Exception::throw_internal(ctx, "unknown collator caseFirst"))
}

parse_range_enum!(
    parse_plural_rule_kind,
    PluralRuleKind,
    "invalid type",
    "cardinal" => Cardinal,
    "ordinal" => Ordinal,
);

parse_range_enum!(
    parse_relative_time_style,
    RelativeTimeStyle,
    "invalid style",
    "long" => Long,
    "short" => Short,
    "narrow" => Narrow,
);

parse_range_enum!(
    parse_relative_time_unit,
    RelativeTimeUnit,
    "invalid unit",
    "second" => Second,
    "minute" => Minute,
    "hour" => Hour,
    "day" => Day,
    "week" => Week,
    "month" => Month,
    "quarter" => Quarter,
    "year" => Year,
);

parse_range_enum!(
    parse_list_kind,
    ListKind,
    "invalid type",
    "conjunction" => Conjunction,
    "disjunction" => Disjunction,
    "unit" => Unit,
);

parse_range_enum!(
    parse_list_style,
    ListStyle,
    "invalid style",
    "long" => Long,
    "short" => Short,
    "narrow" => Narrow,
);

parse_range_enum!(
    parse_granularity,
    SegmenterGranularity,
    "invalid granularity",
    "grapheme" => Grapheme,
    "word" => Word,
    "sentence" => Sentence,
);

fn parse_rounding_mode(value: &str) -> Option<SignedRoundingMode> {
    parse_enum_map!(
        value,
        "ceil" => SignedRoundingMode::Ceil,
        "floor" => SignedRoundingMode::Floor,
        "expand" => SignedRoundingMode::Unsigned(UnsignedRoundingMode::Expand),
        "trunc" => SignedRoundingMode::Unsigned(UnsignedRoundingMode::Trunc),
        "halfCeil" => SignedRoundingMode::HalfCeil,
        "halfFloor" => SignedRoundingMode::HalfFloor,
        "halfExpand" => SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfExpand),
        "halfTrunc" => SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfTrunc),
        "halfEven" => SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfEven),
    )
}

fn rounding_mode(ctx: &Ctx<'_>, value: &str) -> Result<SignedRoundingMode> {
    parse_rounding_mode(value).ok_or_else(|| Exception::throw_internal(ctx, "unknown roundingMode"))
}

// https://tc39.es/ecma402/#sec-setnumberformatdigitoptions
fn prepare_digits(digits: &DigitOptions, decimal: &mut Decimal) {
    let mode = digits.rounding_mode;
    if digits.maximum_significant_digits == 0 {
        decimal.round_with_mode(-i16::from(digits.maximum_fraction_digits), mode);
        decimal.trim_end();
        decimal.pad_end(-i16::from(digits.minimum_fraction_digits));
    } else {
        let position =
            decimal.nonzero_magnitude_start() - i16::from(digits.maximum_significant_digits) + 1;
        decimal.round_with_mode(position, mode);
        decimal.trim_end();
        let minimum_position =
            decimal.nonzero_magnitude_start() - i16::from(digits.minimum_significant_digits) + 1;
        decimal.pad_end(minimum_position);
    }
    decimal.pad_start(i16::from(digits.minimum_integer_digits));
}

// https://tc39.es/ecma402/#sec-collator-comparestrings
fn compare_args(ctx: &Ctx<'_>, provider: &IntlProvider, args: &Array<'_>) -> Result<i32> {
    let key = CollatorKey {
        locale: args.get(0)?,
        usage: parse_usage(ctx, &args.get::<String>(1)?)?,
        sensitivity: parse_sensitivity(ctx, &args.get::<String>(2)?)?,
        ignore_punctuation: args.get(3)?,
        numeric: args.get(4)?,
        case_first: parse_case_first(ctx, &args.get::<String>(5)?)?,
    };
    let left: rquickjs::String<'_> = args.get(6)?;
    let right: rquickjs::String<'_> = args.get(7)?;
    let left = left.to_utf16()?;
    let right = right.to_utf16()?;
    let collator = cached_collator(ctx, provider, key)?;
    Ok(match collator.as_borrowed().compare_utf16(&left, &right) {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    })
}

thread_local! {
    static COLLATORS: RefCell<Vec<(CollatorKey, Rc<Collator>)>> = const { RefCell::new(Vec::new()) };
}

const COLLATOR_CACHE_ENTRIES: usize = 8;

fn cached_collator(
    ctx: &Ctx<'_>,
    provider: &IntlProvider,
    key: CollatorKey,
) -> Result<Rc<Collator>> {
    COLLATORS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(index) = cache.iter().position(|(cached, _)| {
            cached.locale == key.locale
                && cached.usage == key.usage
                && cached.sensitivity == key.sensitivity
                && cached.ignore_punctuation == key.ignore_punctuation
                && cached.numeric == key.numeric
                && cached.case_first == key.case_first
        }) {
            let entry = cache.remove(index);
            let collator = Rc::clone(&entry.1);
            cache.insert(0, entry);
            return Ok(collator);
        }
        let collator = Rc::new(build_collator(ctx, provider, &key)?);
        cache.insert(0, (key, Rc::clone(&collator)));
        cache.truncate(COLLATOR_CACHE_ENTRIES);
        Ok(collator)
    })
}

fn build_collator(ctx: &Ctx<'_>, provider: &IntlProvider, key: &CollatorKey) -> Result<Collator> {
    let locale = data_locale(ctx, &key.locale)?;
    let mut preferences = CollatorPreferences::from(&locale);
    preferences.collation_type = match key.usage {
        CollatorUsage::Sort => None,
        CollatorUsage::Search => Some(CollationType::Search),
    };
    preferences.case_first = Some(match key.case_first {
        CollatorCaseFirst::Upper => CollationCaseFirst::Upper,
        CollatorCaseFirst::Lower => CollationCaseFirst::Lower,
        CollatorCaseFirst::False => CollationCaseFirst::False,
    });
    preferences.numeric_ordering = Some(if key.numeric {
        CollationNumericOrdering::True
    } else {
        CollationNumericOrdering::False
    });
    let mut options = CollatorOptions::default();
    options.strength = Some(match key.sensitivity {
        CollatorSensitivity::Base | CollatorSensitivity::Case => Strength::Primary,
        CollatorSensitivity::Accent => Strength::Secondary,
        CollatorSensitivity::Variant => Strength::Tertiary,
    });
    options.case_level = Some(match key.sensitivity {
        CollatorSensitivity::Case => CaseLevel::On,
        CollatorSensitivity::Base | CollatorSensitivity::Accent | CollatorSensitivity::Variant => {
            CaseLevel::Off
        }
    });
    if key.ignore_punctuation {
        options.alternate_handling = Some(AlternateHandling::Shifted);
        options.max_variable = Some(MaxVariable::Punctuation);
    }
    Collator::try_new_with_buffer_provider(provider, preferences, options)
        .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))
}

fn plural_rules(
    ctx: &Ctx<'_>,
    provider: &IntlProvider,
    locale: &Locale,
    kind: PluralRuleKind,
) -> Result<PluralRules> {
    let preferences = PluralRulesPreferences::from(locale);
    let rules = match kind {
        PluralRuleKind::Cardinal => {
            PluralRules::try_new_cardinal_with_buffer_provider(provider, preferences)
        }
        PluralRuleKind::Ordinal => {
            PluralRules::try_new_ordinal_with_buffer_provider(provider, preferences)
        }
    };
    rules.map_err(|err| Exception::throw_internal(ctx, &err.to_string()))
}

fn plural_decimal(
    ctx: &Ctx<'_>,
    digits: &DigitOptions,
    number: f64,
    exact: &str,
) -> Result<Option<Decimal>> {
    if !exact.is_empty() {
        let mut decimal = parse_exact_decimal(ctx, exact)?;
        prepare_digits(digits, &mut decimal);
        return Ok(Some(decimal));
    }
    if !number.is_finite() {
        return Ok(None);
    }
    let mut decimal = Decimal::try_from_f64(number, FloatPrecision::RoundTrip)
        .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
    prepare_digits(digits, &mut decimal);
    Ok(Some(decimal))
}

fn digit_options(ctx: &Ctx<'_>, args: &Array<'_>) -> Result<DigitOptions> {
    Ok(DigitOptions {
        minimum_integer_digits: args.get(2)?,
        minimum_fraction_digits: args.get(3)?,
        maximum_fraction_digits: args.get(4)?,
        minimum_significant_digits: args.get(5)?,
        maximum_significant_digits: args.get(6)?,
        rounding_mode: rounding_mode(ctx, &args.get::<String>(7)?)?,
    })
}

// https://tc39.es/ecma402/#sec-resolveplural
fn plural_select_args(ctx: &Ctx<'_>, provider: &IntlProvider, args: &Array<'_>) -> Result<String> {
    let locale = args.get::<String>(0)?;
    let kind = parse_plural_rule_kind(ctx, &args.get::<String>(1)?)?;
    let digits = digit_options(ctx, args)?;
    let number: f64 = args.get(8)?;
    let exact: String = args.get(9)?;
    let Some(decimal) = plural_decimal(ctx, &digits, number, &exact)? else {
        return Ok("other".to_owned());
    };
    let locale = data_locale(ctx, &locale)?;
    let rules = plural_rules(ctx, provider, &locale, kind)?;
    Ok(plural_category_name(rules.category_for(&decimal)).to_owned())
}

// https://tc39.es/ecma402/#sec-resolvepluralrange
fn plural_select_range_args(
    ctx: &Ctx<'_>,
    provider: &IntlProvider,
    args: &Array<'_>,
) -> Result<String> {
    let locale = args.get::<String>(0)?;
    let kind = parse_plural_rule_kind(ctx, &args.get::<String>(1)?)?;
    let digits = digit_options(ctx, args)?;
    let start_number: f64 = args.get(8)?;
    let start_exact: String = args.get(9)?;
    let end_number: f64 = args.get(10)?;
    let end_exact: String = args.get(11)?;
    if (start_exact.is_empty() && start_number.is_nan())
        || (end_exact.is_empty() && end_number.is_nan())
    {
        return Err(Exception::throw_range(
            ctx,
            "plural range endpoints must be numbers",
        ));
    }
    let locale = data_locale(ctx, &locale)?;
    let rules = plural_rules(ctx, provider, &locale, kind)?;
    let preferences = PluralRulesPreferences::from(&locale);
    let start = plural_endpoint(ctx, &digits, &rules, start_number, &start_exact)?;
    let end = plural_endpoint(ctx, &digits, &rules, end_number, &end_exact)?;
    if start.formatted == end.formatted {
        return Ok(plural_category_name(start.category).to_owned());
    }
    let ranges = PluralRulesWithRanges::try_new_with_rules_with_buffer_provider(
        provider,
        preferences,
        rules,
    )
    .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
    Ok(plural_category_name(ranges.resolve_range(start.category, end.category)).to_owned())
}

struct PluralEndpoint {
    formatted: String,
    category: PluralCategory,
}

fn plural_endpoint(
    ctx: &Ctx<'_>,
    digits: &DigitOptions,
    rules: &PluralRules,
    number: f64,
    exact: &str,
) -> Result<PluralEndpoint> {
    match plural_decimal(ctx, digits, number, exact)? {
        Some(decimal) => Ok(PluralEndpoint {
            formatted: decimal.write_to_string().into_owned(),
            category: rules.category_for(&decimal),
        }),
        None => Ok(PluralEndpoint {
            formatted: if number.is_sign_negative() {
                "-infinity".to_owned()
            } else {
                "infinity".to_owned()
            },
            category: PluralCategory::Other,
        }),
    }
}

fn plural_categories<'js>(
    ctx: &Ctx<'js>,
    provider: &IntlProvider,
    locale: &str,
    rule_type: &str,
) -> Result<Value<'js>> {
    let kind = parse_plural_rule_kind(ctx, rule_type)?;
    let locale = data_locale(ctx, locale)?;
    let rules = plural_rules(ctx, provider, &locale, kind)?;
    let array = Array::new(ctx.clone())?;
    for category in [
        PluralCategory::Zero,
        PluralCategory::One,
        PluralCategory::Two,
        PluralCategory::Few,
        PluralCategory::Many,
        PluralCategory::Other,
    ] {
        if rules.categories().any(|candidate| candidate == category) {
            let index = array.len();
            array.set(index, plural_category_name(category))?;
        }
    }
    Ok(array.into_value())
}

fn plural_category_name(category: PluralCategory) -> &'static str {
    match category {
        PluralCategory::Zero => "zero",
        PluralCategory::One => "one",
        PluralCategory::Two => "two",
        PluralCategory::Few => "few",
        PluralCategory::Many => "many",
        PluralCategory::Other => "other",
    }
}

#[derive(Clone)]
struct PartSegment {
    part: Option<Part>,
    value: String,
}

impl PartSegment {
    fn new(part: Part, value: &str) -> Self {
        Self {
            part: Some(part),
            value: value.to_owned(),
        }
    }
}

struct PartRecorder {
    parts: Vec<PartSegment>,
    current: Option<Part>,
}

impl PartRecorder {
    fn new() -> Self {
        Self {
            parts: Vec::new(),
            current: None,
        }
    }

    fn push(&mut self, part: Option<Part>, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.parts.last_mut()
            && last.part == part
        {
            last.value.push_str(text);
            return;
        }
        self.parts.push(PartSegment {
            part,
            value: text.to_owned(),
        });
    }
}

impl std::fmt::Write for PartRecorder {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.push(self.current, text);
        Ok(())
    }
}

impl PartsWrite for PartRecorder {
    type SubPartsWrite = Self;

    fn with_part(
        &mut self,
        part: Part,
        mut write: impl FnMut(&mut Self::SubPartsWrite) -> std::fmt::Result,
    ) -> std::fmt::Result {
        let saved = self.current;
        self.current = Some(part);
        let result = write(self);
        self.current = saved;
        result
    }
}

macro_rules! relative_time_formatter {
    ($style:expr, $unit:expr, $provider:expr, $preferences:expr, $options:expr;
     $($style_variant:ident $unit_variant:ident => $constructor:ident),* $(,)?) => {
        match ($style, $unit) {
            $(
                (RelativeTimeStyle::$style_variant, RelativeTimeUnit::$unit_variant) => {
                    RelativeTimeFormatter::$constructor($provider, $preferences, $options)
                }
            )*
        }
    };
}

fn relative_time_formatter(
    provider: &IntlProvider,
    style: RelativeTimeStyle,
    unit: RelativeTimeUnit,
    preferences: icu_experimental::relativetime::RelativeTimeFormatterPreferences,
    options: RelativeTimeFormatterOptions,
) -> std::result::Result<RelativeTimeFormatter, icu_provider::DataError> {
    relative_time_formatter!(
        style, unit, provider, preferences, options;
        Long Second => try_new_long_second_with_buffer_provider,
        Long Minute => try_new_long_minute_with_buffer_provider,
        Long Hour => try_new_long_hour_with_buffer_provider,
        Long Day => try_new_long_day_with_buffer_provider,
        Long Week => try_new_long_week_with_buffer_provider,
        Long Month => try_new_long_month_with_buffer_provider,
        Long Quarter => try_new_long_quarter_with_buffer_provider,
        Long Year => try_new_long_year_with_buffer_provider,
        Short Second => try_new_short_second_with_buffer_provider,
        Short Minute => try_new_short_minute_with_buffer_provider,
        Short Hour => try_new_short_hour_with_buffer_provider,
        Short Day => try_new_short_day_with_buffer_provider,
        Short Week => try_new_short_week_with_buffer_provider,
        Short Month => try_new_short_month_with_buffer_provider,
        Short Quarter => try_new_short_quarter_with_buffer_provider,
        Short Year => try_new_short_year_with_buffer_provider,
        Narrow Second => try_new_narrow_second_with_buffer_provider,
        Narrow Minute => try_new_narrow_minute_with_buffer_provider,
        Narrow Hour => try_new_narrow_hour_with_buffer_provider,
        Narrow Day => try_new_narrow_day_with_buffer_provider,
        Narrow Week => try_new_narrow_week_with_buffer_provider,
        Narrow Month => try_new_narrow_month_with_buffer_provider,
        Narrow Quarter => try_new_narrow_quarter_with_buffer_provider,
        Narrow Year => try_new_narrow_year_with_buffer_provider,
    )
}

fn record_parts(ctx: &Ctx<'_>, rendered: impl Writeable) -> Result<Vec<PartSegment>> {
    let mut recorder = PartRecorder::new();
    rendered
        .write_to_parts(&mut recorder)
        .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
    Ok(recorder.parts)
}

fn parts_array<'js>(ctx: &Ctx<'js>, rendered: impl Writeable) -> Result<Value<'js>> {
    segments_array(ctx, record_parts(ctx, rendered)?)
}

fn segments_array<'js>(ctx: &Ctx<'js>, segments: Vec<PartSegment>) -> Result<Value<'js>> {
    let array = Array::new(ctx.clone())?;
    for segment in segments {
        let entry = Array::new(ctx.clone())?;
        entry.set(0, segment.part.map_or("literal", |part| part.value))?;
        entry.set(1, segment.value)?;
        let index = array.len();
        array.set(index, entry)?;
    }
    Ok(array.into_value())
}

// https://tc39.es/ecma402/#sec-partitionrelativetimepattern
fn format_relative_time_args<'js>(
    ctx: &Ctx<'js>,
    provider: &IntlProvider,
    args: &Array<'js>,
) -> Result<Value<'js>> {
    let locale = args.get::<String>(0)?;
    let style = parse_relative_time_style(ctx, &args.get::<String>(1)?)?;
    let numeric = match args.get::<String>(2)?.as_str() {
        "auto" => Numeric::Auto,
        "always" => Numeric::Always,
        other => {
            return Err(Exception::throw_range(
                ctx,
                &format!("invalid numeric: {other}"),
            ));
        }
    };
    let unit = parse_relative_time_unit(ctx, &args.get::<String>(3)?)?;
    let value: f64 = args.get(4)?;
    if !value.is_finite() {
        return Err(Exception::throw_range(
            ctx,
            "relative time value must be finite",
        ));
    }
    let mut decimal = Decimal::try_from_f64(value, FloatPrecision::RoundTrip)
        .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
    decimal.round_with_mode(
        -3,
        SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfExpand),
    );
    decimal.trim_end();
    let locale = data_locale(ctx, &locale)?;
    let preferences =
        icu_experimental::relativetime::RelativeTimeFormatterPreferences::from(&locale);
    let mut options = RelativeTimeFormatterOptions::default().with_numeric(numeric);
    options.grouping_strategy = Some(GroupingStrategy::Auto);
    let formatter = relative_time_formatter(provider, style, unit, preferences, options)
        .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
    let rendered = formatter.format(decimal);
    parts_array(ctx, rendered)
}

// https://tc39.es/ecma402/#sec-createpartsfromlist
fn format_list_args<'js>(
    ctx: &Ctx<'js>,
    provider: &IntlProvider,
    args: &Array<'js>,
) -> Result<Value<'js>> {
    let locale = args.get::<String>(0)?;
    let kind = parse_list_kind(ctx, &args.get::<String>(1)?)?;
    let style = parse_list_style(ctx, &args.get::<String>(2)?)?;
    let items: Array<'_> = args.get(3)?;
    let mut strings = Vec::with_capacity(items.len());
    for index in 0..items.len() {
        strings.push(items.get::<String>(index)?);
    }
    let locale = data_locale(ctx, &locale)?;
    let preferences = ListFormatterPreferences::from(&locale);
    let length = match style {
        ListStyle::Long => ListLength::Wide,
        ListStyle::Short => ListLength::Short,
        ListStyle::Narrow => ListLength::Narrow,
    };
    let options = ListFormatterOptions::default().with_length(length);
    let formatter = match kind {
        ListKind::Conjunction => {
            ListFormatter::try_new_and_with_buffer_provider(provider, preferences, options)
        }
        ListKind::Disjunction => {
            ListFormatter::try_new_or_with_buffer_provider(provider, preferences, options)
        }
        ListKind::Unit => {
            ListFormatter::try_new_unit_with_buffer_provider(provider, preferences, options)
        }
    }
    .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
    let rendered = formatter.format(strings.iter());
    parts_array(ctx, rendered)
}

// https://unicode.org/reports/tr29/#Sentence_Boundaries
pub(super) fn sentence_segmenter(ctx: &Ctx<'_>) -> Result<SentenceSegmenter> {
    let data = intl_data(ctx)?;
    SentenceSegmenter::try_new_with_buffer_provider(&data.provider, SentenceBreakOptions::default())
        .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))
}

// https://tc39.es/ecma402/#sec-intl.segmenter.prototype.segment
fn segment_args<'js>(
    ctx: &Ctx<'js>,
    provider: &IntlProvider,
    args: &Array<'js>,
) -> Result<Value<'js>> {
    let granularity = parse_granularity(ctx, &args.get::<String>(0)?)?;
    let input: rquickjs::String<'js> = args.get(1)?;
    let utf16 = input.to_utf16()?;
    let locale = args.get::<String>(2)?;
    let locale = data_locale(ctx, &locale)?;
    let array = Array::new(ctx.clone())?;
    match granularity {
        SegmenterGranularity::Grapheme => {
            let segmenter = GraphemeClusterSegmenter::try_new_with_buffer_provider(provider)
                .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
            let boundaries: Vec<usize> = segmenter.as_borrowed().segment_utf16(&utf16).collect();
            push_ranges(ctx, &array, &boundary_ranges(&boundaries))?;
        }
        SegmenterGranularity::Word => {
            let mut options = WordBreakOptions::default();
            options.content_locale = Some(&locale.id);
            let segmenter = WordSegmenter::try_new_for_non_complex_scripts_with_buffer_provider(
                provider, options,
            )
            .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
            let boundaries: Vec<(usize, bool)> = segmenter
                .as_borrowed()
                .segment_utf16(&utf16)
                .iter_with_word_type()
                .map(|(index, word_type)| (index, word_type.is_word_like()))
                .collect();
            push_word_ranges(ctx, &array, &word_ranges(&boundaries))?;
        }
        SegmenterGranularity::Sentence => {
            let mut options = SentenceBreakOptions::default();
            options.content_locale = Some(&locale.id);
            let segmenter = SentenceSegmenter::try_new_with_buffer_provider(provider, options)
                .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
            let boundaries: Vec<usize> = segmenter.as_borrowed().segment_utf16(&utf16).collect();
            push_ranges(ctx, &array, &boundary_ranges(&boundaries))?;
        }
    }
    Ok(array.into_value())
}

fn boundary_ranges(boundaries: &[usize]) -> Vec<(usize, usize)> {
    boundaries
        .windows(2)
        .map(|window| (window[0], window[1]))
        .collect()
}

fn word_ranges(boundaries: &[(usize, bool)]) -> Vec<(usize, usize, bool)> {
    boundaries
        .windows(2)
        .map(|window| (window[0].0, window[1].0, window[1].1))
        .collect()
}

fn push_ranges<'js>(ctx: &Ctx<'js>, array: &Array<'js>, ranges: &[(usize, usize)]) -> Result<()> {
    for &(start, end) in ranges {
        let entry = Array::new(ctx.clone())?;
        entry.set(0, start)?;
        entry.set(1, end)?;
        let index = array.len();
        array.set(index, entry)?;
    }
    Ok(())
}

fn push_word_ranges<'js>(
    ctx: &Ctx<'js>,
    array: &Array<'js>,
    ranges: &[(usize, usize, bool)],
) -> Result<()> {
    for &(start, end, word_like) in ranges {
        let entry = Array::new(ctx.clone())?;
        entry.set(0, start)?;
        entry.set(1, end)?;
        entry.set(2, word_like)?;
        let index = array.len();
        array.set(index, entry)?;
    }
    Ok(())
}
