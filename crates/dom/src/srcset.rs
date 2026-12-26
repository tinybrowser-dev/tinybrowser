// https://html.spec.whatwg.org/multipage/images.html#parsing-a-srcset-attribute
// https://html.spec.whatwg.org/multipage/images.html#selecting-an-image-source

#[derive(Clone, Debug, PartialEq)]
pub struct ImageCandidate {
    pub url: String,
    // https://html.spec.whatwg.org/multipage/images.html#normalizing-the-source-densities
    pub density: f64,
}

// https://html.spec.whatwg.org/multipage/images.html#parsing-a-srcset-attribute
#[derive(Clone, Copy, PartialEq, Eq)]
enum DescriptorState {
    InDescriptor,
    InParens,
    AfterDescriptor,
}

// https://html.spec.whatwg.org/multipage/images.html#parsing-a-srcset-attribute
#[must_use]
pub fn parse_srcset(input: &str) -> Vec<ImageCandidate> {
    let chars: Vec<char> = input.chars().collect();
    let mut position = 0;
    let mut candidates = Vec::new();

    loop {
        while position < chars.len()
            && (chars[position].is_ascii_whitespace() || chars[position] == ',')
        {
            position += 1;
        }
        if position >= chars.len() {
            return candidates;
        }

        let start = position;
        while position < chars.len() && !chars[position].is_ascii_whitespace() {
            position += 1;
        }
        let mut url: String = chars[start..position].iter().collect();
        let mut descriptors: Vec<String> = Vec::new();

        if url.ends_with(',') {
            while url.ends_with(',') {
                url.pop();
            }
        } else {
            descriptors = tokenize_descriptors(&chars, &mut position);
        }

        if let Some(density) = density_from_descriptors(&descriptors) {
            candidates.push(ImageCandidate { url, density });
        }
    }
}

fn tokenize_descriptors(chars: &[char], position: &mut usize) -> Vec<String> {
    let mut descriptors = Vec::new();
    let mut current = String::new();
    let mut state = DescriptorState::InDescriptor;

    loop {
        if state != DescriptorState::InParens {
            while *position < chars.len() && chars[*position].is_ascii_whitespace() {
                if state == DescriptorState::InDescriptor && !current.is_empty() {
                    descriptors.push(std::mem::take(&mut current));
                    state = DescriptorState::AfterDescriptor;
                }
                *position += 1;
            }
        }

        let Some(&character) = chars.get(*position) else {
            if !current.is_empty() {
                descriptors.push(current);
            }
            return descriptors;
        };

        match state {
            DescriptorState::InParens => {
                current.push(character);
                *position += 1;
                if character == ')' {
                    state = DescriptorState::InDescriptor;
                }
            }
            DescriptorState::InDescriptor | DescriptorState::AfterDescriptor => {
                if character == ',' {
                    *position += 1;
                    if !current.is_empty() {
                        descriptors.push(current);
                    }
                    return descriptors;
                }
                current.push(character);
                *position += 1;
                state = if character == '(' {
                    DescriptorState::InParens
                } else {
                    DescriptorState::InDescriptor
                };
            }
        }
    }
}

// https://html.spec.whatwg.org/multipage/images.html#parsing-a-srcset-attribute
fn density_from_descriptors(descriptors: &[String]) -> Option<f64> {
    let mut error = false;
    let mut width: Option<u64> = None;
    let mut density: Option<f64> = None;
    let mut future_compat_h: Option<u64> = None;

    for descriptor in descriptors {
        if let Some(prefix) = descriptor.strip_suffix('w')
            && let Some(value) = parse_non_negative_integer(prefix)
        {
            error = true;
            if width.is_some() || density.is_some() {
                error = true;
            }
            if value == 0 {
                error = true;
            } else {
                width = Some(value);
            }
            continue;
        }
        if let Some(prefix) = descriptor.strip_suffix('x')
            && let Some(value) = parse_floating_point(prefix)
        {
            if width.is_some() || density.is_some() || future_compat_h.is_some() {
                error = true;
            }
            if value < 0.0 {
                error = true;
            } else {
                density = Some(value);
            }
            continue;
        }
        if let Some(prefix) = descriptor.strip_suffix('h')
            && let Some(value) = parse_non_negative_integer(prefix)
        {
            if future_compat_h.is_some() || density.is_some() {
                error = true;
            }
            if value == 0 {
                error = true;
            } else {
                future_compat_h = Some(value);
            }
            continue;
        }
        error = true;
    }

    if future_compat_h.is_some() && width.is_none() {
        error = true;
    }
    if error {
        return None;
    }
    Some(density.unwrap_or(1.0))
}

fn parse_non_negative_integer(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

// https://html.spec.whatwg.org/multipage/common-microsyntaxes.html#valid-floating-point-number
fn parse_floating_point(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let mut index = 0;
    if bytes.first() == Some(&b'-') {
        index += 1;
    }
    let integer_start = index;
    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
        index += 1;
    }
    if index == integer_start {
        return None;
    }
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let fraction_start = index;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if index == fraction_start {
            return None;
        }
    }
    if bytes
        .get(index)
        .is_some_and(|byte| matches!(byte, b'e' | b'E'))
    {
        index += 1;
        if bytes
            .get(index)
            .is_some_and(|byte| matches!(byte, b'+' | b'-'))
        {
            index += 1;
        }
        let exponent_start = index;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if index == exponent_start {
            return None;
        }
    }
    if index != bytes.len() {
        return None;
    }
    text.parse().ok()
}

// https://html.spec.whatwg.org/multipage/images.html#selecting-an-image-source
#[must_use]
pub fn choose(candidates: &[ImageCandidate], device_pixel_ratio: f64) -> Option<usize> {
    let densities: Vec<f64> = candidates
        .iter()
        .map(|candidate| candidate.density)
        .collect();
    choose_density(&densities, device_pixel_ratio)
}

#[must_use]
pub fn choose_density(densities: &[f64], device_pixel_ratio: f64) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (index, &density) in densities.iter().enumerate() {
        if densities[..index].contains(&density) {
            continue;
        }
        best = Some(match best {
            None => index,
            Some(current) => {
                let current_density = densities[current];
                let candidate_ge = density >= device_pixel_ratio;
                let current_ge = current_density >= device_pixel_ratio;
                if candidate_ge {
                    if !current_ge || density < current_density {
                        index
                    } else {
                        current
                    }
                } else if current_ge {
                    current
                } else if density > current_density {
                    index
                } else {
                    current
                }
            }
        });
    }
    best
}
