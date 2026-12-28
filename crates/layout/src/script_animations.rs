// https://drafts.csswg.org/web-animations-1/

use cssparser::Parser;
use dom::NodeId;
use servo_style::context::QuirksMode;
use servo_style::parser::Parse;
use servo_style::properties::{
    Importance, NonCustomPropertyId, PropertyDeclarationBlock, PropertyId,
    SourcePropertyDeclaration, parse_one_declaration_into,
};
use servo_style::selector_parser::PseudoElement;
use servo_style::servo_arc::Arc as ServoArc;
use servo_style::stylesheets::{CssRuleType, Origin};
use servo_style::values::generics::easing::BeforeFlag;
use servo_style::values::specified::{AnimationRangeStart, TimingFunction};
use style::DocumentUrlExt as _;
use style::driver::author_parser_context;
pub use style::driver::script_animations::{CompositeOperation, EffectProgress};
use style::driver::script_animations::{CompositeOrder, EffectKeyframe, EffectTarget};
use style_traits::{CssStringWriter, ParsingMode, ToCss};

use crate::{BaseDocument, DocMut};

const EASING_PRECISION: f64 = 1e-7;

// https://drafts.csswg.org/web-animations-1/#effect-target-target-pseudo-selector — Stylo keeps a style for these pseudo-elements only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetPseudo {
    Before,
    After,
}

// https://drafts.csswg.org/web-animations-1/#processing-a-keyframes-argument
pub struct KeyframeInput {
    pub offset: f64,
    pub easing: String,
    pub composite: CompositeOperation,
    pub declarations: Vec<(String, String)>,
}

// https://drafts.csswg.org/web-animations-1/#animation-property-name-to-idl-attribute-name
#[must_use]
pub fn css_property_is_animatable(name: &str) -> bool {
    match PropertyId::parse_enabled_for_all_content(name) {
        Ok(PropertyId::Custom(_)) => true,
        Ok(PropertyId::NonCustom(id)) => is_animatable(id),
        Err(()) => false,
    }
}

fn is_animatable(id: NonCustomPropertyId) -> bool {
    match id.as_shorthand() {
        Some(shorthand) => shorthand
            .longhands()
            .any(servo_style::properties::LonghandId::is_animatable),
        None => id.is_animatable(),
    }
}

impl BaseDocument {
    fn parse_easing(&self, easing: &str) -> Option<TimingFunction> {
        let url_data = self.url.url_extra_data();
        let context = author_parser_context(&url_data, CssRuleType::Style, QuirksMode::NoQuirks);
        Parser::new(easing)
            .parse_entirely(|input| TimingFunction::parse(&context, input))
            .ok()
    }

    // https://drafts.csswg.org/web-animations-1/#dom-effecttiming-easing
    pub fn serialize_easing(&self, easing: &str) -> Option<String> {
        self.parse_easing(easing)
            .map(|easing| easing.to_css_string())
    }

    // https://drafts.csswg.org/scroll-animations-1/#dom-keyframeanimationoptions-rangestart — like Chromium, a length that depends on the font is invalid
    pub fn is_animation_range(&self, range: &str) -> bool {
        let url_data = self.url.url_extra_data();
        let mut context =
            author_parser_context(&url_data, CssRuleType::Style, QuirksMode::NoQuirks);
        context.parsing_mode = ParsingMode::DISALLOW_COMPUTATIONALLY_DEPENDENT;
        Parser::new(range)
            .parse_entirely(|input| AnimationRangeStart::parse(&context, input))
            .is_ok()
    }

    // https://drafts.csswg.org/css-easing-2/#easing-functions
    pub fn ease(&self, easing: &str, progress: f64, before: bool) -> Option<f64> {
        let easing = self
            .parse_easing(easing)?
            .to_computed_value_without_context();
        let flag = if before {
            BeforeFlag::Set
        } else {
            BeforeFlag::Unset
        };
        Some(easing.calculate_output(progress, flag, EASING_PRECISION))
    }

    fn parse_keyframe_declaration(
        &self,
        property: &str,
        value: &str,
    ) -> Option<(PropertyId, PropertyDeclarationBlock)> {
        let property = PropertyId::parse_enabled_for_all_content(property).ok()?;
        let mut source = SourcePropertyDeclaration::default();
        parse_one_declaration_into(
            &mut source,
            property.clone(),
            value,
            Origin::Author,
            &self.url.url_extra_data(),
            None,
            ParsingMode::DEFAULT,
            QuirksMode::NoQuirks,
            CssRuleType::Keyframe,
        )
        .ok()?;
        let mut block = PropertyDeclarationBlock::new();
        block.extend(source.drain(), Importance::Normal);
        Some((property, block))
    }

    // https://drafts.csswg.org/web-animations-1/#dom-keyframeeffect-getkeyframes
    pub fn serialize_keyframe_value(&self, property: &str, value: &str) -> Option<String> {
        let (property, block) = self.parse_keyframe_declaration(property, value)?;
        let mut css = CssStringWriter::new();
        block.property_value_to_css(&property, &mut css).ok()?;
        Some(css)
    }

    // https://drafts.csswg.org/web-animations-1/#calculating-computed-keyframes — a longhand overrides a shorthand, a shorthand with fewer longhands overrides one with more, and the later IDL name wins between equals.
    fn keyframe_block(&self, declarations: &[(String, String)]) -> PropertyDeclarationBlock {
        let mut parsed: Vec<(PropertyId, PropertyDeclarationBlock)> = declarations
            .iter()
            .filter_map(|(property, value)| self.parse_keyframe_declaration(property, value))
            .collect();
        parsed.sort_by_key(|(property, _)| {
            std::cmp::Reverse(
                property
                    .as_shorthand()
                    .map_or(0, |shorthand| shorthand.longhands().count()),
            )
        });
        let mut block = PropertyDeclarationBlock::new();
        for (_, declarations) in parsed {
            for declaration in declarations.declarations() {
                block.push(declaration.clone(), Importance::Normal);
            }
        }
        block
    }

    // https://drafts.csswg.org/web-animations-1/#effect-stack
    pub fn set_script_animation(
        &mut self,
        order: CompositeOrder,
        node: NodeId,
        pseudo: Option<TargetPseudo>,
        keyframes: &[KeyframeInput],
    ) {
        let keyframes = keyframes
            .iter()
            .filter_map(|keyframe| {
                let block = self.keyframe_block(&keyframe.declarations);
                Some(EffectKeyframe {
                    offset: keyframe.offset,
                    easing: self
                        .parse_easing(&keyframe.easing)?
                        .to_computed_value_without_context(),
                    composite: keyframe.composite,
                    declarations: ServoArc::new(self.guard.wrap(block)),
                })
            })
            .collect();
        let pseudo = pseudo.map(|pseudo| match pseudo {
            TargetPseudo::Before => PseudoElement::Before,
            TargetPseudo::After => PseudoElement::After,
        });
        self.script_animations
            .set_effect(order, EffectTarget { node, pseudo }, keyframes);
        self.request_redraw();
    }

    pub fn set_script_animation_progress(
        &mut self,
        order: CompositeOrder,
        progress: Option<EffectProgress>,
    ) {
        if self.script_animations.set_progress(order, progress) {
            self.request_redraw();
        }
    }

    pub fn remove_script_animation(&mut self, order: CompositeOrder) {
        if self.script_animations.remove_effect(order) {
            self.request_redraw();
        }
    }

    pub fn script_animation_targets(&self) -> impl Iterator<Item = NodeId> {
        self.script_animations.targets()
    }

    // https://drafts.csswg.org/web-animations-1/#replacing-animations
    pub fn script_animation_properties(&self, order: CompositeOrder) -> Vec<String> {
        self.script_animations
            .target_properties(order, &self.guard.read())
            .iter()
            .map(|property| property.as_borrowed().name().into_owned())
            .collect()
    }
}

impl DocMut<'_> {
    // https://drafts.csswg.org/web-animations-1/#dom-animation-commitstyles
    pub fn commit_script_animation(&mut self, order: CompositeOrder) -> Vec<(String, String)> {
        self.committed_script_values(order)
            .iter()
            .filter_map(|value| {
                let declaration = value.uncompute();
                let property = declaration.id().name().into_owned();
                let mut css = CssStringWriter::new();
                declaration.to_css(&mut css).ok()?;
                Some((property, css))
            })
            .collect()
    }
}
