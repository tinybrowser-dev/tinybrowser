// https://github.com/google/re2/wiki/Syntax
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/indexed_rule.cc;l=466

use crate::url_filter::{NGRAM_SIZE, ngram_key};

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/constants.h;l=304 — kRegexMaxMemKb is 2, and utils.cc sets it as RE2's max_mem; measured here as the size of the compiled program
const MAX_PROGRAM_BYTES: usize = 2 << 10;
const REPEAT_LIMIT: u32 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RegexError {
    Syntax,
    TooLarge,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-UnsupportedRegexReason
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegexSupport {
    Supported,
    SyntaxError,
    MemoryLimitExceeded,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-isRegexSupported
#[must_use]
pub fn regex_support(pattern: &str, case_sensitive: bool, require_capturing: bool) -> RegexSupport {
    match Regex::compile_with_capturing(pattern, case_sensitive, require_capturing) {
        Ok(_) => RegexSupport::Supported,
        Err(RegexError::Syntax) => RegexSupport::SyntaxError,
        Err(RegexError::TooLarge) => RegexSupport::MemoryLimitExceeded,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Class([u64; 4]);

impl Class {
    const fn empty() -> Self {
        Self([0; 4])
    }

    fn add(&mut self, byte: u8) {
        self.0[usize::from(byte) / 64] |= 1 << (usize::from(byte) % 64);
    }

    fn add_range(&mut self, start: u8, end: u8) {
        for byte in start..=end {
            self.add(byte);
        }
    }

    fn add_class(&mut self, other: Self) {
        for (word, extra) in self.0.iter_mut().zip(other.0) {
            *word |= extra;
        }
    }

    fn negate(&mut self) {
        for word in &mut self.0 {
            *word = !*word;
        }
    }

    fn contains(&self, byte: u8) -> bool {
        self.0[usize::from(byte) / 64] & (1 << (usize::from(byte) % 64)) != 0
    }

    fn fold_ascii_case(&mut self) {
        let mut extra = Self::empty();
        for byte in 0..=u8::MAX {
            if self.contains(byte) {
                if byte.is_ascii_uppercase() {
                    extra.add(byte.to_ascii_lowercase());
                } else if byte.is_ascii_lowercase() {
                    extra.add(byte.to_ascii_uppercase());
                }
            }
        }
        self.add_class(extra);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Assertion {
    Start,
    End,
    WordBoundary,
    NotWordBoundary,
}

#[derive(Clone, Debug)]
enum Expr {
    Empty,
    Class(Class),
    Group {
        index: usize,
        node: Box<Expr>,
    },
    Concat(Vec<Expr>),
    Alt(Vec<Expr>),
    Repeat {
        node: Box<Expr>,
        min: u32,
        max: Option<u32>,
        greedy: bool,
    },
    Assert(Assertion),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Inst {
    Class(usize),
    Split(usize, usize),
    Jump(usize),
    Assert(Assertion),
    Save(usize),
    Match,
}

fn without_captures(expr: Expr) -> Expr {
    match expr {
        Expr::Group { node, .. } => without_captures(*node),
        Expr::Concat(nodes) => Expr::Concat(nodes.into_iter().map(without_captures).collect()),
        Expr::Alt(nodes) => Expr::Alt(nodes.into_iter().map(without_captures).collect()),
        Expr::Repeat {
            node,
            min,
            max,
            greedy,
        } => Expr::Repeat {
            node: Box::new(without_captures(*node)),
            min,
            max,
            greedy,
        },
        other => other,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hole {
    Jump(usize),
    SplitFirst(usize),
    SplitSecond(usize),
}

struct Frag {
    start: usize,
    out: Vec<Hole>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Regex {
    program: Vec<Inst>,
    classes: Vec<Class>,
    start: usize,
    slots: usize,
    case_sensitive: bool,
    required_ngrams: Vec<u64>,
}

impl Regex {
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/utils.cc;l=317
    #[cfg(test)]
    pub(crate) fn compile(pattern: &str, case_sensitive: bool) -> Result<Self, RegexError> {
        Self::compile_with_capturing(pattern, case_sensitive, true)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/utils.cc;l=317 — `never_capture` is the inverse of `require_capturing`; dropping the groups when captures are not needed is what keeps a group-heavy pattern inside the memory limit
    pub(crate) fn compile_with_capturing(
        pattern: &str,
        case_sensitive: bool,
        require_capturing: bool,
    ) -> Result<Self, RegexError> {
        let mut parser = Parser::new(pattern.as_bytes());
        let mut expr = parser.parse()?;
        if !require_capturing {
            expr = without_captures(expr);
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/regex_rules_matcher.cc;l=140 — required n-grams are taken from the literal runs of the pattern before case folding, and are always lowercased because the index is built over the lowercased URL
        let required_ngrams = analyze(&expr);
        if !case_sensitive {
            fold_case(&mut expr);
        }
        let mut compiler = Compiler::new();
        let (start, program) = compiler.compile_program(&expr)?;
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/utils.cc;l=334 — RE2 measures the budget in program instructions; the shared character classes live outside the program
        let bytes = program.len() * std::mem::size_of::<Inst>();
        if bytes > MAX_PROGRAM_BYTES {
            return Err(RegexError::TooLarge);
        }
        Ok(Self {
            program,
            classes: compiler.classes,
            start,
            slots: (parser.groups + 1) * 2,
            case_sensitive,
            required_ngrams,
        })
    }

    pub(crate) fn required_ngrams(&self) -> &[u64] {
        &self.required_ngrams
    }

    pub(crate) fn is_case_sensitive(&self) -> bool {
        self.case_sensitive
    }

    pub(crate) fn capture_group_count(&self) -> usize {
        self.slots / 2 - 1
    }

    pub(crate) fn is_match(&self, text: &[u8]) -> bool {
        let mut pending = vec![self.start];
        let mut visited = vec![false; self.program.len()];
        let mut clist: Vec<usize> = Vec::new();
        let mut next: Vec<usize> = Vec::new();
        for position in 0..=text.len() {
            visited.fill(false);
            clist.clear();
            for pc in pending.drain(..) {
                self.add_thread(&mut clist, pc, position, text, &mut visited);
            }
            self.add_thread(&mut clist, self.start, position, text, &mut visited);
            for pc in clist.iter().copied() {
                match self.program[pc] {
                    Inst::Match => return true,
                    Inst::Class(class) => {
                        if position < text.len() && self.classes[class].contains(text[position]) {
                            next.push(pc + 1);
                        }
                    }
                    Inst::Split(_, _) | Inst::Jump(_) | Inst::Assert(_) | Inst::Save(_) => {}
                }
            }
            std::mem::swap(&mut pending, &mut next);
            next.clear();
        }
        false
    }

    pub(crate) fn capture_from(&self, text: &[u8], from: usize) -> Option<Vec<usize>> {
        let mut pending: Vec<Thread> = Vec::new();
        let mut visited = vec![false; self.program.len()];
        let mut clist: Vec<Thread> = Vec::new();
        let mut matched: Option<Vec<usize>> = None;
        let mut position = from;
        loop {
            visited.fill(false);
            clist.clear();
            for thread in pending.drain(..) {
                self.add_capture_thread(&mut clist, thread, position, text, &mut visited);
            }
            if matched.is_none() {
                let thread = Thread {
                    pc: self.start,
                    caps: vec![usize::MAX; self.slots],
                };
                self.add_capture_thread(&mut clist, thread, position, text, &mut visited);
            }
            let mut next: Vec<Thread> = Vec::new();
            for thread in clist.drain(..) {
                match self.program[thread.pc] {
                    Inst::Match => {
                        matched = Some(thread.caps);
                        break;
                    }
                    Inst::Class(class) => {
                        if position < text.len() && self.classes[class].contains(text[position]) {
                            next.push(Thread {
                                pc: thread.pc + 1,
                                caps: thread.caps,
                            });
                        }
                    }
                    Inst::Split(_, _) | Inst::Jump(_) | Inst::Assert(_) | Inst::Save(_) => {}
                }
            }
            if position == text.len() {
                return matched;
            }
            if next.is_empty() && matched.is_some() {
                return matched;
            }
            position += 1;
            pending = next;
        }
    }

    fn add_thread(
        &self,
        list: &mut Vec<usize>,
        pc: usize,
        position: usize,
        text: &[u8],
        visited: &mut [bool],
    ) {
        let mut stack = vec![pc];
        while let Some(pc) = stack.pop() {
            if visited[pc] {
                continue;
            }
            visited[pc] = true;
            match self.program[pc] {
                Inst::Jump(target) => stack.push(target),
                Inst::Split(first, second) => {
                    stack.push(second);
                    stack.push(first);
                }
                Inst::Save(_) => stack.push(pc + 1),
                Inst::Assert(assertion) => {
                    if assertion_holds(assertion, position, text) {
                        stack.push(pc + 1);
                    }
                }
                Inst::Class(_) | Inst::Match => list.push(pc),
            }
        }
    }

    fn add_capture_thread(
        &self,
        list: &mut Vec<Thread>,
        thread: Thread,
        position: usize,
        text: &[u8],
        visited: &mut [bool],
    ) {
        let mut stack = vec![thread];
        while let Some(thread) = stack.pop() {
            if visited[thread.pc] {
                continue;
            }
            visited[thread.pc] = true;
            match self.program[thread.pc] {
                Inst::Jump(target) => stack.push(Thread {
                    pc: target,
                    caps: thread.caps,
                }),
                Inst::Split(first, second) => {
                    stack.push(Thread {
                        pc: second,
                        caps: thread.caps.clone(),
                    });
                    stack.push(Thread {
                        pc: first,
                        caps: thread.caps,
                    });
                }
                Inst::Save(slot) => {
                    let mut caps = thread.caps;
                    caps[slot] = position;
                    stack.push(Thread {
                        pc: thread.pc + 1,
                        caps,
                    });
                }
                Inst::Assert(assertion) => {
                    if assertion_holds(assertion, position, text) {
                        stack.push(Thread {
                            pc: thread.pc + 1,
                            caps: thread.caps,
                        });
                    }
                }
                Inst::Class(_) | Inst::Match => list.push(thread),
            }
        }
    }
}

struct Thread {
    pc: usize,
    caps: Vec<usize>,
}

fn assertion_holds(assertion: Assertion, position: usize, text: &[u8]) -> bool {
    match assertion {
        Assertion::Start => position == 0,
        Assertion::End => position == text.len(),
        Assertion::WordBoundary => is_word_boundary(position, text),
        Assertion::NotWordBoundary => !is_word_boundary(position, text),
    }
}

fn is_word_boundary(position: usize, text: &[u8]) -> bool {
    let before = position > 0 && is_word_byte(text[position - 1]);
    let after = position < text.len() && is_word_byte(text[position]);
    before != after
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

struct Parser<'a> {
    pattern: &'a [u8],
    index: usize,
    groups: usize,
}

impl<'a> Parser<'a> {
    fn new(pattern: &'a [u8]) -> Self {
        Self {
            pattern,
            index: 0,
            groups: 0,
        }
    }

    fn parse(&mut self) -> Result<Expr, RegexError> {
        let expr = self.parse_alt()?;
        if self.index != self.pattern.len() {
            return Err(RegexError::Syntax);
        }
        Ok(expr)
    }

    fn parse_alt(&mut self) -> Result<Expr, RegexError> {
        let mut branches = vec![self.parse_concat()?];
        while self.peek() == Some(b'|') {
            self.index += 1;
            branches.push(self.parse_concat()?);
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap_or(Expr::Empty))
        } else {
            Ok(Expr::Alt(branches))
        }
    }

    fn parse_concat(&mut self) -> Result<Expr, RegexError> {
        let mut items = Vec::new();
        while let Some(byte) = self.peek() {
            if matches!(byte, b'|' | b')') {
                break;
            }
            items.push(self.parse_repeat()?);
        }
        Ok(match items.len() {
            0 => Expr::Empty,
            1 => items.pop().unwrap_or(Expr::Empty),
            _ => Expr::Concat(items),
        })
    }

    fn parse_repeat(&mut self) -> Result<Expr, RegexError> {
        let atom = self.parse_atom()?;
        let (min, max) = match self.peek() {
            Some(b'*') => {
                self.index += 1;
                (0, None)
            }
            Some(b'+') => {
                self.index += 1;
                (1, None)
            }
            Some(b'?') => {
                self.index += 1;
                (0, Some(1))
            }
            Some(b'{') => match self.parse_repetition()? {
                Some((min, max)) => (min, max),
                None => return Ok(atom),
            },
            _ => return Ok(atom),
        };
        let greedy = if self.peek() == Some(b'?') {
            self.index += 1;
            false
        } else {
            true
        };
        if self
            .peek()
            .is_some_and(|byte| matches!(byte, b'*' | b'+' | b'?'))
        {
            return Err(RegexError::Syntax);
        }
        if max.is_some_and(|max| max < min) {
            return Err(RegexError::Syntax);
        }
        Ok(Expr::Repeat {
            node: Box::new(atom),
            min,
            max,
            greedy,
        })
    }

    fn parse_repetition(&mut self) -> Result<Option<(u32, Option<u32>)>, RegexError> {
        let start = self.index;
        self.index += 1;
        let Some(min) = self.parse_number() else {
            self.index = start;
            return Ok(None);
        };
        let max = match self.peek() {
            Some(b'}') => {
                self.index += 1;
                Some(min)
            }
            Some(b',') => {
                self.index += 1;
                let max = self.parse_number();
                if self.peek() != Some(b'}') {
                    self.index = start;
                    return Ok(None);
                }
                self.index += 1;
                max
            }
            _ => {
                self.index = start;
                return Ok(None);
            }
        };
        if min > REPEAT_LIMIT || max.is_some_and(|max| max > REPEAT_LIMIT) {
            return Err(RegexError::TooLarge);
        }
        Ok(Some((min, max)))
    }

    fn parse_number(&mut self) -> Option<u32> {
        let start = self.index;
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.index += 1;
        }
        if self.index == start {
            return None;
        }
        std::str::from_utf8(&self.pattern[start..self.index])
            .ok()?
            .parse()
            .ok()
    }

    fn parse_atom(&mut self) -> Result<Expr, RegexError> {
        let Some(byte) = self.peek() else {
            return Err(RegexError::Syntax);
        };
        match byte {
            b'(' => self.parse_group(),
            b'[' => self.parse_class(),
            b'.' => {
                self.index += 1;
                let mut class = Class::empty();
                class.add_range(0, b'\n' - 1);
                class.add_range(b'\n' + 1, u8::MAX);
                Ok(Expr::Class(class))
            }
            b'^' => {
                self.index += 1;
                Ok(Expr::Assert(Assertion::Start))
            }
            b'$' => {
                self.index += 1;
                Ok(Expr::Assert(Assertion::End))
            }
            b'\\' => self.parse_escape(),
            b'*' | b'+' | b'?' => Err(RegexError::Syntax),
            _ => {
                self.index += 1;
                Ok(literal(byte))
            }
        }
    }

    fn parse_group(&mut self) -> Result<Expr, RegexError> {
        self.index += 1;
        let capturing = if self.peek() == Some(b'?') {
            match self.pattern.get(self.index + 1) {
                Some(b':') => {
                    self.index += 2;
                    false
                }
                _ => return Err(RegexError::Syntax),
            }
        } else {
            self.groups += 1;
            true
        };
        let index = self.groups;
        let node = self.parse_alt()?;
        if self.peek() != Some(b')') {
            return Err(RegexError::Syntax);
        }
        self.index += 1;
        Ok(if capturing {
            Expr::Group {
                index,
                node: Box::new(node),
            }
        } else {
            node
        })
    }

    fn parse_class(&mut self) -> Result<Expr, RegexError> {
        self.index += 1;
        let negated = if self.peek() == Some(b'^') {
            self.index += 1;
            true
        } else {
            false
        };
        let mut class = Class::empty();
        let mut count = 0;
        loop {
            let Some(byte) = self.peek() else {
                return Err(RegexError::Syntax);
            };
            if byte == b']' {
                if count == 0 {
                    return Err(RegexError::Syntax);
                }
                self.index += 1;
                break;
            }
            if byte == b'[' && self.pattern.get(self.index + 1) == Some(&b':') {
                let Some((name, consumed)) = self.posix_class_name() else {
                    return Err(RegexError::Syntax);
                };
                class.add_class(posix_class(name).ok_or(RegexError::Syntax)?);
                self.index += consumed;
                count += 1;
                continue;
            }
            let item = self.parse_class_item()?;
            let low = match item {
                ClassItem::Class(item) => {
                    class.add_class(item);
                    count += 1;
                    continue;
                }
                ClassItem::Byte(byte) => byte,
            };
            if self.peek() == Some(b'-')
                && self
                    .pattern
                    .get(self.index + 1)
                    .is_some_and(|byte| *byte != b']')
            {
                self.index += 1;
                let ClassItem::Byte(high) = self.parse_class_item()? else {
                    return Err(RegexError::Syntax);
                };
                if high < low {
                    return Err(RegexError::Syntax);
                }
                class.add_range(low, high);
            } else {
                class.add(low);
            }
            count += 1;
        }
        if negated {
            class.negate();
        }
        Ok(Expr::Class(class))
    }

    fn posix_class_name(&self) -> Option<(&'a [u8], usize)> {
        let rest = self.pattern.get(self.index + 2..)?;
        let end = rest.windows(2).position(|window| window == b":]")?;
        Some((&rest[..end], 2 + end + 2))
    }

    fn parse_class_item(&mut self) -> Result<ClassItem, RegexError> {
        let Some(byte) = self.peek() else {
            return Err(RegexError::Syntax);
        };
        if byte != b'\\' {
            self.index += 1;
            return Ok(ClassItem::Byte(byte));
        }
        let escape = *self.pattern.get(self.index + 1).ok_or(RegexError::Syntax)?;
        let class = match escape {
            b'd' => Some(digit_class()),
            b'D' => Some(negated(digit_class())),
            b's' => Some(space_class()),
            b'S' => Some(negated(space_class())),
            b'w' => Some(word_class()),
            b'W' => Some(negated(word_class())),
            _ => None,
        };
        if let Some(class) = class {
            self.index += 2;
            return Ok(ClassItem::Class(class));
        }
        let byte = match escape {
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'f' => 0x0c,
            b'v' => 0x0b,
            b'a' => 0x07,
            b'x' => {
                let (byte, consumed) = self.hex_escape()?;
                self.index += consumed;
                return Ok(ClassItem::Byte(byte));
            }
            b'0'..=b'7' => {
                let (byte, consumed) = self.octal_escape();
                self.index += consumed;
                return Ok(ClassItem::Byte(byte));
            }
            escape if escape.is_ascii_alphanumeric() => return Err(RegexError::Syntax),
            escape => escape,
        };
        self.index += 2;
        Ok(ClassItem::Byte(byte))
    }

    fn parse_escape(&mut self) -> Result<Expr, RegexError> {
        let Some(escape) = self.pattern.get(self.index + 1).copied() else {
            return Err(RegexError::Syntax);
        };
        match escape {
            b'b' => {
                self.index += 2;
                Ok(Expr::Assert(Assertion::WordBoundary))
            }
            b'B' => {
                self.index += 2;
                Ok(Expr::Assert(Assertion::NotWordBoundary))
            }
            b'A' => {
                self.index += 2;
                Ok(Expr::Assert(Assertion::Start))
            }
            b'z' => {
                self.index += 2;
                Ok(Expr::Assert(Assertion::End))
            }
            b'Q' => {
                self.index += 2;
                let start = self.index;
                let end = loop {
                    if self.index + 1 >= self.pattern.len() {
                        break None;
                    }
                    if self.pattern[self.index] == b'\\' && self.pattern[self.index + 1] == b'E' {
                        break Some(self.index);
                    }
                    self.index += 1;
                };
                let quoted = if let Some(end) = end {
                    let quoted = self.pattern[start..end].to_vec();
                    self.index = end + 2;
                    quoted
                } else {
                    self.index = self.pattern.len();
                    self.pattern[start..].to_vec()
                };
                Ok(literal_run(&quoted))
            }
            b'd' | b'D' | b's' | b'S' | b'w' | b'W' => {
                let class = match escape {
                    b'd' => digit_class(),
                    b'D' => negated(digit_class()),
                    b's' => space_class(),
                    b'S' => negated(space_class()),
                    b'w' => word_class(),
                    _ => negated(word_class()),
                };
                self.index += 2;
                Ok(Expr::Class(class))
            }
            b'x' => {
                let (byte, consumed) = self.hex_escape()?;
                self.index += consumed;
                Ok(literal(byte))
            }
            b'0'..=b'7' => {
                let (byte, consumed) = self.octal_escape();
                self.index += consumed;
                Ok(literal(byte))
            }
            b'8' | b'9' | b'p' | b'P' => Err(RegexError::Syntax),
            escape if escape.is_ascii_alphabetic() => Err(RegexError::Syntax),
            escape => {
                self.index += 2;
                Ok(literal(escape))
            }
        }
    }

    fn hex_escape(&self) -> Result<(u8, usize), RegexError> {
        if self.pattern.get(self.index + 2) == Some(&b'{') {
            let rest = &self.pattern[self.index + 3..];
            let end = rest
                .iter()
                .position(|byte| *byte == b'}')
                .ok_or(RegexError::Syntax)?;
            let digits = std::str::from_utf8(&rest[..end]).map_err(|_| RegexError::Syntax)?;
            let value = u32::from_str_radix(digits, 16).map_err(|_| RegexError::Syntax)?;
            let byte = u8::try_from(value).map_err(|_| RegexError::Syntax)?;
            return Ok((byte, 3 + end + 1));
        }
        let high = *self.pattern.get(self.index + 2).ok_or(RegexError::Syntax)?;
        let low = *self.pattern.get(self.index + 3).ok_or(RegexError::Syntax)?;
        let digits = [high, low];
        let digits = std::str::from_utf8(&digits).map_err(|_| RegexError::Syntax)?;
        let value = u32::from_str_radix(digits, 16).map_err(|_| RegexError::Syntax)?;
        let byte = u8::try_from(value).map_err(|_| RegexError::Syntax)?;
        Ok((byte, 4))
    }

    fn octal_escape(&self) -> (u8, usize) {
        let mut value = 0u32;
        let mut consumed = 0;
        while consumed < 3 {
            let Some(byte) = self.pattern.get(self.index + 1 + consumed) else {
                break;
            };
            if !(b'0'..=b'7').contains(byte) {
                break;
            }
            value = value * 8 + u32::from(byte - b'0');
            consumed += 1;
        }
        (u8::try_from(value).unwrap_or(0), consumed + 1)
    }

    fn peek(&self) -> Option<u8> {
        self.pattern.get(self.index).copied()
    }
}

enum ClassItem {
    Byte(u8),
    Class(Class),
}

fn literal_run(bytes: &[u8]) -> Expr {
    let mut items: Vec<Expr> = bytes.iter().map(|byte| literal(*byte)).collect();
    match items.len() {
        0 => Expr::Empty,
        1 => items.pop().unwrap_or(Expr::Empty),
        _ => Expr::Concat(items),
    }
}

fn literal(byte: u8) -> Expr {
    let mut class = Class::empty();
    class.add(byte);
    Expr::Class(class)
}

fn digit_class() -> Class {
    let mut class = Class::empty();
    class.add_range(b'0', b'9');
    class
}

fn space_class() -> Class {
    let mut class = Class::empty();
    for byte in [b' ', b'\t', b'\n', 0x0b, 0x0c, b'\r'] {
        class.add(byte);
    }
    class
}

fn word_class() -> Class {
    let mut class = Class::empty();
    class.add_range(b'0', b'9');
    class.add_range(b'A', b'Z');
    class.add_range(b'a', b'z');
    class.add(b'_');
    class
}

fn negated(mut class: Class) -> Class {
    class.negate();
    class
}

fn posix_class(name: &[u8]) -> Option<Class> {
    let mut class = Class::empty();
    match name {
        b"alnum" => {
            class.add_range(b'0', b'9');
            class.add_range(b'A', b'Z');
            class.add_range(b'a', b'z');
        }
        b"alpha" => {
            class.add_range(b'A', b'Z');
            class.add_range(b'a', b'z');
        }
        b"ascii" => class.add_range(0, 0x7f),
        b"blank" => {
            class.add(b' ');
            class.add(b'\t');
        }
        b"cntrl" => {
            class.add_range(0, 0x1f);
            class.add(0x7f);
        }
        b"digit" => class.add_range(b'0', b'9'),
        b"graph" => class.add_range(0x21, 0x7e),
        b"lower" => class.add_range(b'a', b'z'),
        b"print" => class.add_range(0x20, 0x7e),
        b"punct" => {
            class.add_range(0x21, 0x2f);
            class.add_range(0x3a, 0x40);
            class.add_range(0x5b, 0x60);
            class.add_range(0x7b, 0x7e);
        }
        b"space" => return Some(space_class()),
        b"upper" => class.add_range(b'A', b'Z'),
        b"word" => return Some(word_class()),
        b"xdigit" => {
            class.add_range(b'0', b'9');
            class.add_range(b'A', b'F');
            class.add_range(b'a', b'f');
        }
        _ => return None,
    }
    Some(class)
}

fn fold_case(expr: &mut Expr) {
    match expr {
        Expr::Class(class) => class.fold_ascii_case(),
        Expr::Group { node, .. } | Expr::Repeat { node, .. } => fold_case(node),
        Expr::Concat(items) | Expr::Alt(items) => {
            for item in items {
                fold_case(item);
            }
        }
        Expr::Empty | Expr::Assert(_) => {}
    }
}

struct Compiler {
    insts: Vec<Inst>,
    classes: Vec<Class>,
}

impl Compiler {
    fn new() -> Self {
        Self {
            insts: Vec::new(),
            classes: Vec::new(),
        }
    }

    fn compile_program(&mut self, expr: &Expr) -> Result<(usize, Vec<Inst>), RegexError> {
        let save_start = self.emit(Inst::Save(0));
        let frag = self.compile(expr)?;
        let save_end = self.emit(Inst::Save(1));
        self.emit(Inst::Match);
        self.patch(&frag.out, save_end);
        Ok((save_start, std::mem::take(&mut self.insts)))
    }

    fn compile(&mut self, expr: &Expr) -> Result<Frag, RegexError> {
        match expr {
            Expr::Empty => {
                let index = self.emit(Inst::Jump(0));
                Ok(Frag {
                    start: index,
                    out: vec![Hole::Jump(index)],
                })
            }
            Expr::Class(class) => {
                let class_index = self.class(*class);
                let index = self.emit(Inst::Class(class_index));
                Ok(Frag {
                    start: index,
                    out: Vec::new(),
                })
            }
            Expr::Assert(assertion) => {
                let index = self.emit(Inst::Assert(*assertion));
                Ok(Frag {
                    start: index,
                    out: Vec::new(),
                })
            }
            Expr::Group { index, node } => {
                let open = self.emit(Inst::Save(index * 2));
                let frag = self.compile(node)?;
                let close = self.emit(Inst::Save(index * 2 + 1));
                self.patch(&frag.out, close);
                Ok(Frag {
                    start: open,
                    out: Vec::new(),
                })
            }
            Expr::Concat(items) => {
                let mut items = items.iter();
                let Some(first) = items.next() else {
                    return self.compile(&Expr::Empty);
                };
                let mut frag = self.compile(first)?;
                for item in items {
                    let next = self.compile(item)?;
                    self.patch(&frag.out, next.start);
                    frag = Frag {
                        start: frag.start,
                        out: next.out,
                    };
                }
                Ok(frag)
            }
            Expr::Alt(branches) => {
                if branches.is_empty() {
                    return self.compile(&Expr::Empty);
                }
                let count = branches.len();
                let mut splits = Vec::new();
                let mut starts = Vec::new();
                let mut out = Vec::new();
                for (index, branch) in branches.iter().enumerate() {
                    if index + 1 < count {
                        splits.push(self.emit(Inst::Split(0, 0)));
                    }
                    let frag = self.compile(branch)?;
                    starts.push(frag.start);
                    if index + 1 < count {
                        let jump = self.emit(Inst::Jump(0));
                        self.patch(&frag.out, jump);
                        out.push(Hole::Jump(jump));
                    } else {
                        out.extend(frag.out);
                    }
                }
                for (index, split) in splits.iter().copied().enumerate() {
                    self.patch_split_first(split, starts[index]);
                    let second = splits.get(index + 1).copied().unwrap_or(starts[count - 1]);
                    self.patch_split_second(split, second);
                }
                let start = splits.first().copied().unwrap_or(starts[count - 1]);
                Ok(Frag { start, out })
            }
            Expr::Repeat {
                node,
                min,
                max,
                greedy,
            } => self.compile_repeat(node, *min, *max, *greedy),
        }
    }

    fn compile_repeat(
        &mut self,
        node: &Expr,
        min: u32,
        max: Option<u32>,
        greedy: bool,
    ) -> Result<Frag, RegexError> {
        let mut required: Option<Frag> = None;
        for _ in 0..min {
            let copy = self.compile(node)?;
            required = Some(match required {
                None => copy,
                Some(previous) => {
                    self.patch(&previous.out, copy.start);
                    Frag {
                        start: previous.start,
                        out: copy.out,
                    }
                }
            });
        }
        if let Some(max) = max {
            let mut splits = Vec::new();
            let mut copies = Vec::new();
            for _ in 0..max.saturating_sub(min) {
                splits.push(self.emit(Inst::Split(0, 0)));
                copies.push(self.compile(node)?);
            }
            let Some(first_split) = splits.first().copied() else {
                return required.map_or_else(|| self.compile(&Expr::Empty), Ok);
            };
            let mut out = Vec::new();
            for (index, split) in splits.iter().copied().enumerate() {
                let copy = &copies[index];
                if greedy {
                    self.patch_split_first(split, copy.start);
                    out.push(Hole::SplitSecond(split));
                } else {
                    self.patch_split_second(split, copy.start);
                    out.push(Hole::SplitFirst(split));
                }
                match copies.get(index + 1) {
                    Some(next) => {
                        let next_start = next.start;
                        self.patch(&copies[index].out, next_start);
                    }
                    None => out.extend(copies[index].out.iter().copied()),
                }
            }
            return Ok(match required {
                Some(previous) => {
                    self.patch(&previous.out, first_split);
                    Frag {
                        start: previous.start,
                        out,
                    }
                }
                None => Frag {
                    start: first_split,
                    out,
                },
            });
        }
        let split = self.emit(Inst::Split(0, 0));
        let copy = self.compile(node)?;
        let jump = self.emit(Inst::Jump(0));
        self.patch(&copy.out, jump);
        self.patch(&[Hole::Jump(jump)], split);
        let exit = if greedy {
            self.patch_split_first(split, copy.start);
            Hole::SplitSecond(split)
        } else {
            self.patch_split_second(split, copy.start);
            Hole::SplitFirst(split)
        };
        Ok(match required {
            Some(previous) => {
                self.patch(&previous.out, split);
                Frag {
                    start: previous.start,
                    out: vec![exit],
                }
            }
            None => Frag {
                start: split,
                out: vec![exit],
            },
        })
    }

    fn class(&mut self, class: Class) -> usize {
        if let Some(index) = self.classes.iter().position(|known| *known == class) {
            return index;
        }
        let index = self.classes.len();
        self.classes.push(class);
        index
    }

    fn emit(&mut self, inst: Inst) -> usize {
        self.insts.push(inst);
        self.insts.len() - 1
    }

    fn patch(&mut self, holes: &[Hole], target: usize) {
        for hole in holes {
            match *hole {
                Hole::Jump(index) => self.insts[index] = Inst::Jump(target),
                Hole::SplitFirst(index) => self.patch_split_first(index, target),
                Hole::SplitSecond(index) => self.patch_split_second(index, target),
            }
        }
    }

    fn patch_split_first(&mut self, index: usize, target: usize) {
        if let Inst::Split(_, second) = self.insts[index] {
            self.insts[index] = Inst::Split(target, second);
        }
    }

    fn patch_split_second(&mut self, index: usize, target: usize) {
        if let Inst::Split(first, _) = self.insts[index] {
            self.insts[index] = Inst::Split(first, target);
        }
    }
}

fn analyze(expr: &Expr) -> Vec<u64> {
    let mut windows = Vec::new();
    collect_required(expr, &mut windows);
    windows.sort_unstable();
    windows.dedup();
    windows
}

fn collect_required(expr: &Expr, out: &mut Vec<u64>) {
    match expr {
        Expr::Empty | Expr::Assert(_) | Expr::Class(_) => {}
        Expr::Group { node, .. } => collect_required(node, out),
        Expr::Concat(items) => {
            let mut run: Vec<u8> = Vec::new();
            for item in items {
                if let Expr::Class(class) = item
                    && let Some(byte) = single_byte(class)
                {
                    run.push(byte.to_ascii_lowercase());
                    continue;
                }
                flush_run(&run, out);
                run.clear();
                collect_required(item, out);
            }
            flush_run(&run, out);
        }
        Expr::Alt(branches) => {
            let mut branches = branches.iter();
            let Some(first) = branches.next() else {
                return;
            };
            let mut common = analyze(first);
            for branch in branches {
                let other = analyze(branch);
                common.retain(|ngram| other.contains(ngram));
            }
            out.extend(common);
        }
        Expr::Repeat { node, min, .. } => {
            if *min >= 1 {
                collect_required(node, out);
            }
        }
    }
}

fn flush_run(run: &[u8], out: &mut Vec<u64>) {
    if run.len() < NGRAM_SIZE {
        return;
    }
    for window in run.windows(NGRAM_SIZE) {
        out.push(ngram_key(window));
    }
}

fn single_byte(class: &Class) -> Option<u8> {
    let mut found: Option<u8> = None;
    for byte in 0..=u8::MAX {
        if !class.contains(byte) {
            continue;
        }
        let canonical = byte.to_ascii_lowercase();
        if found.is_some_and(|previous| previous != canonical) {
            return None;
        }
        found = Some(canonical);
    }
    found
}

// https://source.chromium.org/chromium/chromium/src/+/main:third_party/re2/re2/re2.cc;l=971
#[must_use]
pub(crate) fn valid_rewrite(rewrite: &str, groups: usize) -> bool {
    let bytes = rewrite.as_bytes();
    let mut index = 0;
    let mut max_token = None;
    while index < bytes.len() {
        if bytes[index] != b'\\' {
            index += 1;
            continue;
        }
        index += 1;
        let Some(next) = bytes.get(index) else {
            return false;
        };
        if *next == b'\\' {
            index += 1;
            continue;
        }
        if !next.is_ascii_digit() {
            return false;
        }
        let token = usize::from(*next - b'0');
        max_token = Some(max_token.map_or(token, |current: usize| current.max(token)));
        index += 1;
    }
    max_token.is_none_or(|token| token <= groups)
}

impl Regex {
    // https://source.chromium.org/chromium/chromium/src/+/main:third_party/re2/re2/re2.cc;l=712 — `RE2::Replace` rewrites only the first match
    pub(crate) fn replace_first(&self, text: &str, rewrite: &str) -> Option<String> {
        let caps = self.capture_from(text.as_bytes(), 0)?;
        let start = caps[0];
        let end = caps[1];
        let mut output = String::with_capacity(text.len());
        output.push_str(&text[..start]);
        write_rewrite(&mut output, rewrite, text, &caps);
        output.push_str(&text[end..]);
        Some(output)
    }
}

fn write_rewrite(output: &mut String, rewrite: &str, text: &str, caps: &[usize]) {
    let bytes = rewrite.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'\\' {
            let next = rewrite[index..].chars().next().unwrap_or_default();
            output.push(next);
            index += next.len_utf8();
            continue;
        }
        index += 1;
        let Some(next) = bytes.get(index) else {
            break;
        };
        if *next == b'\\' {
            output.push('\\');
            index += 1;
            continue;
        }
        if !next.is_ascii_digit() {
            index += 1;
            continue;
        }
        let group = usize::from(*next - b'0');
        let slot = group * 2;
        if slot + 1 < caps.len() {
            let start = caps[slot];
            let end = caps[slot + 1];
            if start != usize::MAX && end != usize::MAX && start <= end {
                output.push_str(&text[start..end]);
            }
        }
        index += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::{Regex, RegexError, RegexSupport, regex_support, valid_rewrite};

    fn is_match(pattern: &str, text: &str) -> bool {
        Regex::compile(pattern, true)
            .expect("valid pattern")
            .is_match(text.as_bytes())
    }

    #[test]
    fn catches_anchoring_a_literal_pattern() {
        assert!(is_match("bcd", "abcdef"));
        assert!(!is_match("bcd", "abcef"));
    }

    #[test]
    fn catches_matching_a_newline_with_dot() {
        assert!(is_match("a.c", "abc"));
        assert!(!is_match("a.c", "a\nc"));
    }

    #[test]
    fn catches_treating_a_word_boundary_as_a_literal() {
        assert!(is_match("^abc", "abc"));
        assert!(!is_match("^abc", "xabc"));
        assert!(is_match("abc$", "xabc"));
        assert!(!is_match("abc$", "abcx"));
        assert!(is_match(r"a\b", "a b"));
        assert!(!is_match(r"a\b", "ab"));
        assert!(is_match(r"a\Bb", "ab"));
    }

    #[test]
    fn catches_preferring_the_last_alternation_branch() {
        assert!(is_match("(foo|bar)baz", "barbaz"));
        assert!(!is_match("(foo|bar)baz", "quxbaz"));
        let regex = Regex::compile("(a+)(b+)", true).expect("pattern");
        let caps = regex.capture_from(b"xxaaabb", 0).expect("captures");
        assert_eq!(&b"xxaaabb"[caps[2]..caps[3]], b"aaa");
        assert_eq!(&b"xxaaabb"[caps[4]..caps[5]], b"bb");
    }

    #[test]
    fn catches_dropping_the_lower_repeat_bound() {
        assert!(is_match("a{2,3}", "aa"));
        assert!(!is_match("a{2,3}", "a"));
        assert!(is_match("a{2}", "xaay"));
        assert!(is_match("colou?r", "color"));
        assert!(is_match("a+b*", "aabbb"));
        assert_eq!(
            Regex::compile("a**", true).expect_err("rejects a**"),
            RegexError::Syntax
        );
        assert_eq!(
            Regex::compile("a{1001}", true).expect_err("rejects a huge repeat"),
            RegexError::TooLarge
        );
    }

    #[test]
    fn catches_reading_a_class_escape_as_a_literal() {
        assert!(is_match(r"[\d]+", "12ab"));
        assert!(!is_match(r"^[\d]+$", "12ab"));
        assert!(is_match(r"^[[:alpha:]]+$", "abc"));
        assert!(is_match(r"^[^a-z]+$", "12"));
        assert!(is_match(r"^a\.c$", "a.c"));
        assert!(!is_match(r"^a\.c$", "abc"));
        assert!(!is_match(r"(a)\1", "aa"));
        assert!(is_match(r"(a)\1", "a\u{1}"));
        assert_eq!(
            Regex::compile(r"(?=a)", true).expect_err("no lookahead"),
            RegexError::Syntax
        );
    }

    #[test]
    fn catches_folding_the_text_instead_of_the_pattern() {
        let regex = Regex::compile("ABC", false).expect("pattern");
        assert!(regex.is_match(b"xxabcxx"));
        assert!(regex.is_match(b"xxAbCxx"));
        let regex = Regex::compile("ABC", true).expect("pattern");
        assert!(!regex.is_match(b"xxabcxx"));
        assert!(regex.is_match(b"xxABCxx"));
    }

    #[test]
    fn catches_rewriting_every_match() {
        let regex = Regex::compile(r"a+", true).expect("pattern");
        assert_eq!(
            regex.replace_first("aa b aa", "X").as_deref(),
            Some("X b aa")
        );
        let regex = Regex::compile(r"(a)(b)", true).expect("pattern");
        assert_eq!(regex.replace_first("ab", r"\2\1").as_deref(), Some("ba"));
        let regex = Regex::compile(r"z", true).expect("pattern");
        assert_eq!(regex.replace_first("ab", "x"), None);
    }

    #[test]
    fn catches_accepting_a_malformed_rewrite() {
        assert!(valid_rewrite(r"\1\9", 9));
        assert!(valid_rewrite(r"\10", 1));
        assert!(valid_rewrite(r"\\", 0));
        assert!(valid_rewrite(r"\0", 0));
        assert!(!valid_rewrite(r"abc\", 0));
        assert!(!valid_rewrite(r"\x", 0));
        assert!(!valid_rewrite(r"\2", 1));
    }

    #[test]
    fn catches_taking_ngrams_from_one_alternation_branch() {
        let regex = Regex::compile("foobar|foobaz", true).expect("pattern");
        assert_ne!(regex.required_ngrams().len(), 0);
        let regex = Regex::compile("foo[0-9]bar", true).expect("pattern");
        assert_eq!(regex.required_ngrams().len(), 0);
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-isRegexSupported
    #[test]
    fn reports_the_three_regex_support_outcomes() {
        assert_eq!(
            regex_support("[0-9]+", true, false),
            RegexSupport::Supported
        );
        assert_eq!(
            regex_support("[a-9]+", true, false),
            RegexSupport::SyntaxError
        );
        assert_eq!(
            regex_support(&"[0-9]+".repeat(1000), true, false),
            RegexSupport::MemoryLimitExceeded
        );
    }

    #[test]
    fn catches_charging_capture_groups_to_the_memory_limit() {
        let pattern = "(a)".repeat(50);
        assert_eq!(
            regex_support(&pattern, true, false),
            RegexSupport::Supported
        );
        assert_eq!(
            regex_support(&pattern, true, true),
            RegexSupport::MemoryLimitExceeded
        );
    }
}
