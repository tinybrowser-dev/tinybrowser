// https://www.w3.org/TR/xml-stylesheet/#dt-parsing
// https://dom.spec.whatwg.org/#update-data-from-attributes

use xml5ever::names::{is_char, is_name_char, is_name_start_char, is_space};

type Cursor<'a> = std::iter::Peekable<std::str::Chars<'a>>;

// https://www.w3.org/TR/xml-stylesheet/#dt-parsing
#[must_use]
pub fn parse(data: &str) -> Option<Vec<(String, String)>> {
    let mut chars = data.chars().peekable();
    let mut attributes = Vec::new();
    if chars.peek().is_none() {
        return Some(attributes);
    }
    loop {
        let name = parse_name(&mut chars)?;
        skip_space(&mut chars);
        if chars.next() != Some('=') {
            return None;
        }
        skip_space(&mut chars);
        let value = parse_value(&mut chars)?;
        if attributes.iter().any(|(existing, _)| existing == &name) {
            return None;
        }
        attributes.push((name, value));
        if chars.peek().is_none() {
            return Some(attributes);
        }
        if !take_space(&mut chars) {
            return None;
        }
        if chars.peek().is_none() {
            return Some(attributes);
        }
    }
}

// https://dom.spec.whatwg.org/#update-data-from-attributes
#[must_use]
pub fn serialize(attributes: &[(String, String)]) -> String {
    let mut data = String::new();
    for (index, (name, value)) in attributes.iter().enumerate() {
        if index > 0 {
            data.push(' ');
        }
        data.push_str(name);
        data.push('=');
        data.push('"');
        for character in value.chars() {
            match character {
                '&' => data.push_str("&amp;"),
                '<' => data.push_str("&lt;"),
                '>' => data.push_str("&gt;"),
                '"' => data.push_str("&quot;"),
                _ => data.push(character),
            }
        }
        data.push('"');
    }
    data
}

fn parse_name(chars: &mut Cursor<'_>) -> Option<String> {
    let first = chars.next()?;
    if !is_name_start_char(first) {
        return None;
    }
    let mut name = String::new();
    name.push(first);
    while let Some(character) = chars.next_if(|character| is_name_char(*character)) {
        name.push(character);
    }
    Some(name)
}

fn parse_value(chars: &mut Cursor<'_>) -> Option<String> {
    let quote = chars.next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let mut value = String::new();
    loop {
        match chars.next()? {
            character if character == quote => return Some(value),
            '<' => return None,
            '&' => value.push(parse_reference(chars)?),
            character if is_char(character) => value.push(character),
            _ => return None,
        }
    }
}

fn parse_reference(chars: &mut Cursor<'_>) -> Option<char> {
    let first = chars.next()?;
    if first == '#' {
        return parse_character_reference(chars);
    }
    if !first.is_ascii_alphanumeric() {
        return None;
    }
    let mut name = String::new();
    name.push(first);
    loop {
        match chars.next()? {
            ';' => break,
            character if character.is_ascii_alphanumeric() && name.len() < 4 => {
                name.push(character);
            }
            _ => return None,
        }
    }
    match name.as_str() {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => None,
    }
}

// https://www.w3.org/TR/xml/#NT-CharRef
fn parse_character_reference(chars: &mut Cursor<'_>) -> Option<char> {
    let hex = chars.peek() == Some(&'x');
    if hex {
        chars.next();
    }
    let radix = if hex { 16 } else { 10 };
    let mut value: u32 = 0;
    let mut digit_seen = false;
    loop {
        match chars.next()? {
            ';' => break,
            character => {
                value = value * radix + character.to_digit(radix)?;
                digit_seen = true;
            }
        }
        if value > 0x10_FFFF {
            return None;
        }
    }
    if !digit_seen {
        return None;
    }
    char::from_u32(value).filter(|&character| is_char(character))
}

fn skip_space(chars: &mut Cursor<'_>) {
    while chars.peek().is_some_and(|character| is_space(*character)) {
        chars.next();
    }
}

fn take_space(chars: &mut Cursor<'_>) -> bool {
    if !chars.peek().is_some_and(|character| is_space(*character)) {
        return false;
    }
    skip_space(chars);
    true
}
