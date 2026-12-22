// https://w3c.github.io/webdriver-bidi/#type-script-StackTrace

use rquickjs::{Ctx, Exception};

use crate::js::bindings;
use crate::js::world::World;
use crate::protocol::StackFrame;

// https://w3c.github.io/webdriver-bidi/#type-script-StackFrame
#[derive(Debug, PartialEq, Eq)]
pub(super) struct RawFrame<'a> {
    pub(super) function: &'a str,
    pub(super) file: &'a str,
    pub(super) line: u32,
    pub(super) column: u32,
}

// https://w3c.github.io/webdriver-bidi/#type-script-StackFrame
pub(super) fn parse_frame(line: &str) -> Option<RawFrame<'_>> {
    let rest = line.trim().strip_prefix("at ")?;
    let (function, location) = match rest.strip_suffix(')') {
        Some(inner) => {
            let open = inner.find(" (")?;
            (&inner[..open], &inner[open + 2..])
        }
        None => ("", rest),
    };
    let mut parts = location.rsplitn(3, ':');
    let column = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;
    let file = parts.next()?;
    let function = match function {
        "<anonymous>" | "<eval>" => "",
        other => other,
    };
    Some(RawFrame {
        function,
        file,
        line,
        column,
    })
}

// https://w3c.github.io/webdriver-bidi/#type-script-StackFrame
pub(super) fn call_frames(
    stack: &str,
    base_line_of: impl Fn(&str) -> Option<u32>,
) -> Vec<StackFrame> {
    let mut frames = Vec::new();
    for line in stack.lines() {
        let Some(frame) = parse_frame(line) else {
            continue;
        };
        if frame.file == crate::js::bridge::ENGINE_FILENAME {
            continue;
        }
        let (url, base_line) = match frame.file.rfind("#inline-script-") {
            Some(index) => (&frame.file[..index], base_line_of(frame.file).unwrap_or(0)),
            None => (frame.file, base_line_of(frame.file).unwrap_or(0)),
        };
        if url::Url::parse(url).is_err() {
            continue;
        }
        let line_number = if base_line == 0 {
            frame.line.saturating_sub(1)
        } else {
            (base_line + frame.line).saturating_sub(2)
        };
        frames.push(StackFrame {
            function_name: frame.function.to_owned(),
            url: url.to_owned(),
            line_number,
            column_number: frame.column.saturating_sub(1),
        });
    }
    frames
}

// https://html.spec.whatwg.org/multipage/webappapis.html#script-fetch-options
pub(crate) fn inline_script_name(
    world: &World,
    document_url: &str,
    element: crate::dom::tree::NodeId,
    base_line: u32,
) -> String {
    let name = format!("{document_url}#inline-script-{element:?}");
    world
        .doc_mut()
        .state
        .inline_script_lines
        .insert(name.clone(), base_line);
    name
}

pub(super) fn call_frames_for(world: &World, stack: &str) -> Vec<StackFrame> {
    let doc = world.doc();
    call_frames(stack, |file| {
        if let Some(line) = doc.state.inline_script_lines.get(file) {
            return Some(*line);
        }
        let key = crate::js::modules::ModuleKey::from_name(file)?;
        let module = doc.state.module_map.get(&key)?;
        module.inline.then_some(module.base_line)
    })
}

// https://w3c.github.io/webdriver-bidi/#type-script-StackTrace — JS_NewError reads the engine stack without writing Error.prepareStackTrace or Error.stackTraceLimit.
pub(super) fn current_frames(ctx: &Ctx<'_>) -> Vec<StackFrame> {
    let stack = Exception::from_message(ctx.clone(), "")
        .ok()
        .and_then(|error| error.stack())
        .unwrap_or_default();
    bindings::try_world(ctx).map_or_else(Vec::new, |world| call_frames_for(&world.borrow(), &stack))
}
