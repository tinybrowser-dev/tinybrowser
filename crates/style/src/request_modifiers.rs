// https://drafts.csswg.org/css-values-5/#request-url-modifiers

use dom::request::{CorsSetting, ReferrerPolicy, Request};
use servo_style::url::{CrossOriginModifier, ReferrerPolicyModifier, UrlModifiers};

// https://drafts.csswg.org/css-values-5/#typedef-request-url-modifier-cross-origin-modifier
#[must_use]
pub fn cors_setting(modifiers: &UrlModifiers) -> Option<CorsSetting> {
    modifiers.cross_origin.map(|modifier| match modifier {
        CrossOriginModifier::Anonymous => CorsSetting::Anonymous,
        CrossOriginModifier::UseCredentials => CorsSetting::UseCredentials,
    })
}

// https://drafts.csswg.org/css-values-5/#typedef-request-url-modifier-referrer-policy-modifier
#[must_use]
pub fn referrer_policy(modifiers: &UrlModifiers) -> Option<ReferrerPolicy> {
    modifiers.referrer_policy.map(|modifier| match modifier {
        ReferrerPolicyModifier::NoReferrer => ReferrerPolicy::NoReferrer,
        ReferrerPolicyModifier::NoReferrerWhenDowngrade => ReferrerPolicy::NoReferrerWhenDowngrade,
        ReferrerPolicyModifier::SameOrigin => ReferrerPolicy::SameOrigin,
        ReferrerPolicyModifier::Origin => ReferrerPolicy::Origin,
        ReferrerPolicyModifier::StrictOrigin => ReferrerPolicy::StrictOrigin,
        ReferrerPolicyModifier::OriginWhenCrossOrigin => ReferrerPolicy::OriginWhenCrossOrigin,
        ReferrerPolicyModifier::StrictOriginWhenCrossOrigin => {
            ReferrerPolicy::StrictOriginWhenCrossOrigin
        }
        ReferrerPolicyModifier::UnsafeUrl => ReferrerPolicy::UnsafeUrl,
    })
}

// https://drafts.csswg.org/css-values-5/#apply-request-modifiers-from-url-value
#[must_use]
pub fn apply(mut request: Request, modifiers: Option<&UrlModifiers>) -> Request {
    let Some(modifiers) = modifiers else {
        return request;
    };
    request.crossorigin = cors_setting(modifiers);
    request.integrity.clone_from(&modifiers.integrity);
    request.referrer_policy = referrer_policy(modifiers);
    request
}
