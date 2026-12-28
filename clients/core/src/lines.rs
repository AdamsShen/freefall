//! The command lines the brain sends in `computer.commands`, the same grammar
//! as the Python and Swift parsers:
//!
//! ```text
//! move X Y            click X Y [left|right|middle] [xN]    double X Y
//! drag X1 Y1 X2 Y2    scroll X Y DX DY                       type "text"
//! press KEY[+KEY]     hold KEY | release KEY                 wait MS
//! press #N            type #N "text"                         focus #N
//! open "App or folder"
//! inspect/say/done/note/task/point ...   (no input: acknowledged as noop)
//! ```
//!
//! The brain strips bullets, backticks and `click(...)` brackets, then sends
//! most lines as the model wrote them: `hotkey ctrl+t`, `click 10, 20` and
//! `type hello` arrive like that and must mean here what the brain checked.
//! Element lines always arrive in the form above.
//!
//! The Windows app consumes `Show` lines through its native overlay. Headless
//! clients only advertise capabilities supported by their actual frontend.

use serde_json::{Map, Value, json};

use freefall_protocol::{InkDraw, InkShape};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Move {
        x: i64,
        y: i64,
    },
    Click {
        x: i64,
        y: i64,
        button: Button,
        count: u32,
    },
    Double {
        x: i64,
        y: i64,
    },
    Drag {
        x1: i64,
        y1: i64,
        x2: i64,
        y2: i64,
    },
    Scroll {
        x: i64,
        y: i64,
        dx: i64,
        dy: i64,
    },
    Type {
        text: String,
    },
    Press {
        keys: Vec<String>,
    },
    Hold {
        key: String,
    },
    Release {
        key: String,
    },
    Wait {
        ms: u64,
    },
    PressElement {
        n: u32,
    },
    TypeElement {
        n: u32,
        text: String,
    },
    FocusElement {
        n: u32,
    },
    /// Open or bring forward an app, or open a folder, by name. Posts no input
    /// events, but it acts.
    Open {
        target: String,
    },
    CopyRegion { x: i64, y: i64, w: i64, h: i64 },
    /// say, done, note, task, inspect, point: nothing is posted.
    NoInput {
        verb: String,
    },
    /// A place or a drawing. Shown on the overlay, never posted.
    /// The raw line is kept so the overlay can read the coordinates.
    Show {
        line: String,
    },
}

pub const MAX_TYPE_CHARS: usize = 2_000;
pub const MAX_WAIT_MS: u64 = 10_000;
pub const MAX_OPEN_CHARS: usize = 200;

impl Line {
    pub fn is_element(&self) -> bool {
        matches!(
            self,
            Line::PressElement { .. } | Line::TypeElement { .. } | Line::FocusElement { .. }
        )
    }
    /// The frame-pixel point a pointer line acts on (first point for drag).
    pub fn point(&self) -> Option<(i64, i64)> {
        match *self {
            Line::Move { x, y } | Line::Click { x, y, .. } | Line::Double { x, y } | Line::Scroll { x, y, .. } => {
                Some((x, y))
            }
            Line::Drag { x1, y1, .. } => Some((x1, y1)),
            _ => None,
        }
    }
    pub fn posts_input(&self) -> bool {
        !matches!(self, Line::NoInput { .. } | Line::Show { .. } | Line::Wait { .. })
    }
}

/// Verbs the overlay draws. The brain sends the v1 ones even before `draw`.
pub fn is_show_verb(verb: &str) -> bool {
    matches!(
        verb,
        "point_at"
            | "el_point"
            | "circle"
            | "arrow"
            | "highlight"
            | "box"
            | "rect"
            | "rectangle"
            | "ellipse"
            | "oval"
            | "line"
            | "stroke"
            | "polyline"
            | "step"
            | "badge"
            | "label"
            | "card"
            | "callout"
            | "text"
            | "pen"
            | "marker"
            | "highlighter"
            | "erase"
            | "eraser"
            | "answer"
            | "clear"
            | "ink"
    ) || verb.starts_with("el_")
}

/// The drawing a `Show` line asks for, as the overlay's own draw action.
///
/// The brain sends the model's line as it was written (`step 2 400 300
/// "the button"`), so the client reads the shape out of the line itself.
/// Turning it into a draw action here is what lets the numbered step
/// badges reach the teaching lesson: the overlay's step shape carries the
/// number, and the lesson is built from those steps.
///
/// None when the line names a shape the overlay cannot draw: the caller
/// then leaves it alone.
pub fn show_draw(line: &str) -> Option<InkDraw> {
    let mut words = line.split_whitespace();
    let verb = words.next().unwrap_or_default().to_ascii_lowercase();
    let rest: Vec<&str> = words.collect();
    // The number and the coordinates, in the order the model wrote them.
    let numbers: Vec<i64> = rest
        .iter()
        .take_while(|part| !part.starts_with('"'))
        .filter_map(|part| int(Some(part)).ok())
        .collect();
    // The quoted label, if there is one. It may hold spaces, so it is
    // taken from the line itself and not from the split words.
    let label = quoted_text(line);
    let shape = match verb.as_str() {
        "clear" => InkShape::Clear,
        "point" | "point_at" if numbers.len() >= 2 => InkShape::Circle,
        "circle" if numbers.len() >= 3 => InkShape::Circle,
        "ellipse" | "oval" if numbers.len() >= 4 => InkShape::Ellipse,
        "rect" | "box" | "rectangle" if numbers.len() >= 4 => InkShape::Box,
        "highlight" if numbers.len() >= 4 => InkShape::Highlight,
        "arrow" | "line" if numbers.len() >= 4 => InkShape::Arrow,
        "step" if numbers.len() >= 3 => InkShape::Step,
        "label" if numbers.len() >= 2 => InkShape::Label,
        "card" if numbers.len() >= 2 => InkShape::Card,
        "answer" => InkShape::Answer,
        _ => return None,
    };
    let mut params = Map::new();
    let mut put = |key: &str, value: Value| {
        params.insert(key.to_string(), value);
    };
    match shape {
        InkShape::Circle if verb == "point" || verb == "point_at" => {
            put("x", json!(numbers[0]));
            put("y", json!(numbers[1]));
            put("r", json!(14));
        }
        InkShape::Circle => {
            put("x", json!(numbers[0]));
            put("y", json!(numbers[1]));
            put("r", json!(numbers[2]));
        }
        InkShape::Ellipse | InkShape::Box | InkShape::Highlight => {
            put("x", json!(numbers[0]));
            put("y", json!(numbers[1]));
            put("w", json!(numbers[2]));
            put("h", json!(numbers[3]));
        }
        InkShape::Arrow => {
            put("x1", json!(numbers[0]));
            put("y1", json!(numbers[1]));
            put("x2", json!(numbers[2]));
            put("y2", json!(numbers[3]));
        }
        InkShape::Step => {
            // `step K X Y "label"`: the number comes first, then the point.
            put("number", json!(numbers[0]));
            put("x", json!(numbers[1]));
            put("y", json!(numbers[2]));
        }
        InkShape::Label => {
            put("x", json!(numbers[0]));
            put("y", json!(numbers[1]));
            put("text", json!(label.unwrap_or_default()));
        }
        InkShape::Card => {
            put("x", json!(numbers[0]));
            put("y", json!(numbers[1]));
            put("text", json!(label.unwrap_or_default()));
        }
        InkShape::Answer => {
            put("text", json!(label.unwrap_or_default()));
        }
        _ => {}
    }
    Some(InkDraw {
        shape,
        params,
        color: None,
        ttl_ms: None,
    })
}

/// The first quoted text of a line, without the quotes.
fn quoted_text(line: &str) -> Option<String> {
    let start = line.find('"')?;
    let rest = &line[start + 1..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Arguments, separated by spaces or commas.
fn tokens(rest: &str) -> impl Iterator<Item = &str> {
    rest.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
}

/// A whole or decimal number in the i32 range, rounded half to even like the
/// Python and Swift parsers. No exponents.
fn int(tok: Option<&str>) -> Result<i64, String> {
    let t = tok.ok_or("missing number")?;
    let unsigned = t.strip_prefix('-').unwrap_or(t);
    let (whole, part) = unsigned.split_once('.').unwrap_or((unsigned, "0"));
    if [whole, part]
        .iter()
        .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("not a number".into());
    }
    let v = t.parse::<f64>().map_err(|_| "not a number")?;
    if !(i32::MIN as f64..=i32::MAX as f64).contains(&v) {
        return Err("number out of range".into());
    }
    Ok(v.round_ties_even() as i64)
}

/// `#N` and what follows it.
fn element_id(rest: &str) -> Result<(u32, &str), String> {
    let digits = rest.strip_prefix('#').ok_or("missing #N")?;
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    let (n, tail) = digits.split_at(end);
    match n.parse::<u32>() {
        Ok(n) if (1..=100_000).contains(&n) && !tail.starts_with(is_word) => Ok((n, tail.trim())),
        _ => Err("bad element id".into()),
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_quoted(s: &str) -> bool {
    s.len() >= 2 && s.starts_with(['"', '\'']) && s.chars().next() == s.chars().last()
}

/// The text of a line: quoted (`"` or `'`, with `\\ \" \' \n \t` escapes) or as
/// written. An unknown escape stays as it is, so the client types exactly the
/// text the brain checked.
fn unquote(s: &str) -> Result<String, String> {
    let s = s.trim();
    let Some(quote) = s.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
        return Ok(s.into());
    };
    let mut escaped = false;
    let closed = s[1..].chars().any(|c| {
        let end = !escaped && c == quote;
        escaped = !escaped && c == '\\';
        end
    });
    if !closed {
        return Err("unterminated string".into());
    }
    if !is_quoted(s) {
        return Ok(s.into());
    }
    let mut out = String::new();
    let mut chars = s[1..s.len() - 1].chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(c @ ('"' | '\'' | '\\')) => out.push(c),
            Some(c) => out.extend(['\\', c]),
            None => out.push('\\'),
        }
    }
    Ok(out)
}

fn typed(text: String) -> Result<String, String> {
    match text.chars().count() {
        0 => Err("type needs text".into()),
        n if n > MAX_TYPE_CHARS => Err("text too long".into()),
        _ => Ok(text),
    }
}

/// `cmd+shift+t`, `ctrl + t`, `cmd++` (cmd and "+").
fn combo(rest: &str) -> Result<Vec<String>, String> {
    if !rest.contains('+') {
        return Ok(vec![tokens(rest).next().ok_or("missing key")?.to_ascii_lowercase()]);
    }
    let text = rest.split_whitespace().collect::<String>().to_ascii_lowercase();
    let mut keys: Vec<String> = text.split('+').map(String::from).collect();
    if text.ends_with("++") {
        keys.truncate(keys.len() - 2);
        keys.push("+".into());
    }
    if keys.iter().any(String::is_empty) {
        return Err("empty key in combo".into());
    }
    Ok(keys)
}

/// Other names the brain accepts for a verb and sends on unchanged.
fn canonical(verb: &str) -> &str {
    match verb {
        "doubleclick" | "double_click" | "dblclick" => "double",
        "rightclick" | "right_click" => "click",
        "mouse_move" | "hover" => "move",
        "key" | "hotkey" | "keypress" => "press",
        "sleep" => "wait",
        "finish" => "done",
        "write" => "type",
        v => v,
    }
}

pub fn parse(line: &str) -> Result<Line, String> {
    let line = line.trim();
    let end = line
        .find(|c: char| !(c.is_ascii_alphabetic() || c == '_'))
        .unwrap_or(line.len());
    let (word, rest) = line.split_at(end);
    if rest.starts_with(is_word) {
        return Err(format!(
            "unknown verb {}",
            line.split_whitespace().next().unwrap_or_default()
        ));
    }
    let word = word.to_ascii_lowercase();
    let right = matches!(word.as_str(), "rightclick" | "right_click");
    let verb = canonical(&word);
    let rest = rest.trim();
    if verb == "focus" || (matches!(verb, "press" | "click" | "type") && rest.starts_with('#')) {
        return element(verb, right, rest);
    }
    let quoted = rest.strip_prefix(':').unwrap_or(rest); // `type: "text"` is accepted too
    let mut toks = tokens(rest);
    Ok(match verb {
        "move" => Line::Move {
            x: int(toks.next())?,
            y: int(toks.next())?,
        },
        "click" => {
            let (x, y) = (int(toks.next())?, int(toks.next())?);
            let mut button = if right { Button::Right } else { Button::Left };
            let mut count = 1;
            for t in toks {
                match t.to_ascii_lowercase().as_str() {
                    "left" => button = Button::Left,
                    "right" => button = Button::Right,
                    "middle" => button = Button::Middle,
                    "x1" => count = 1,
                    "x2" => count = 2,
                    "x3" => count = 3,
                    _ => return Err(format!("unknown click option {t}")),
                }
            }
            Line::Click { x, y, button, count }
        }
        "double" => Line::Double {
            x: int(toks.next())?,
            y: int(toks.next())?,
        },
        "drag" => Line::Drag {
            x1: int(toks.next())?,
            y1: int(toks.next())?,
            x2: int(toks.next())?,
            y2: int(toks.next())?,
        },
        "scroll" => Line::Scroll {
            x: int(toks.next())?,
            y: int(toks.next())?,
            dx: int(toks.next())?,
            dy: int(toks.next())?,
        },
        "type" => Line::Type {
            text: typed(unquote(quoted)?)?,
        },
        "press" => Line::Press { keys: combo(rest)? },
        "hold" | "release" => {
            let mut key = toks.next().ok_or("missing key")?.to_ascii_lowercase();
            if key == "mouse" {
                // hold mouse [left|right|middle] / release mouse [...]: a button, left by default.
                let button = toks
                    .next()
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_else(|| "left".into());
                if !matches!(button.as_str(), "left" | "right" | "middle") {
                    return Err(format!("unknown mouse button {button:?}"));
                }
                key = format!("mouse_{button}");
            }
            if verb == "hold" {
                Line::Hold { key }
            } else {
                Line::Release { key }
            }
        }
        "wait" => match int(toks.next())? {
            ms if (0..=MAX_WAIT_MS as i64).contains(&ms) => Line::Wait { ms: ms as u64 },
            _ => return Err("wait out of range".into()),
        },
        "copy" => {
            let (x, y, w, h) = (int(toks.next())?, int(toks.next())?, int(toks.next())?, int(toks.next())?);
            if x < 0 || y < 0 || w < 8 || h < 8 || toks.next().is_some() {
                return Err("copy needs nonnegative X Y and W H of at least 8".into());
            }
            Line::CopyRegion { x, y, w, h }
        }
        "open" => {
            let target = unquote(quoted)?;
            if target.trim().is_empty()
                || target.chars().count() > MAX_OPEN_CHARS
                || target.chars().any(char::is_control)
            {
                return Err("open needs an app or folder name".into());
            }
            Line::Open { target }
        }
        "inspect" | "say" | "done" | "note" | "task" => Line::NoInput { verb: verb.into() },
        "point" if rest.starts_with(|c: char| c.is_ascii_digit() || c == '#') => Line::Show { line: line.into() },
        "point" => Line::NoInput { verb: verb.into() },
        other if is_show_verb(other) => Line::Show { line: line.into() },
        "" => return Err("empty line".into()),
        other => return Err(format!("unknown verb {other}")),
    })
}

/// `press #N`, `click #N`, `type #N "text"`, `focus #N`.
fn element(verb: &str, right: bool, rest: &str) -> Result<Line, String> {
    let (n, tail) = element_id(rest)?;
    if verb == "type" {
        if !is_quoted(tail) {
            return Err("type #N needs quoted text".into());
        }
        return Ok(Line::TypeElement {
            n,
            text: typed(unquote(tail)?)?,
        });
    }
    if right || !tail.is_empty() {
        return Err(format!("{verb} #N takes no options"));
    }
    Ok(if verb == "focus" {
        Line::FocusElement { n }
    } else {
        Line::PressElement { n }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbered step badge carries the lesson's number: the app builds
    /// the teaching lesson from these, so the number has to survive.
    #[test]
    fn a_step_line_becomes_a_numbered_draw_action() {
        let draw = show_draw(r#"step 2 400 300 "the button""#).expect("a step is a drawing");
        assert_eq!(draw.shape, InkShape::Step);
        assert_eq!(draw.params["number"], serde_json::json!(2));
        assert_eq!(draw.params["x"], serde_json::json!(400));
        assert_eq!(draw.params["y"], serde_json::json!(300));
    }

    #[test]
    fn the_other_shapes_become_draw_actions_too() {
        let circle = show_draw("circle 40 18 12").expect("a circle is a drawing");
        assert_eq!(circle.shape, InkShape::Circle);
        assert_eq!(circle.params["r"], serde_json::json!(12));
        let box_ = show_draw("box 10 20 30 40").expect("a box is a drawing");
        assert_eq!(box_.shape, InkShape::Box);
        assert_eq!(box_.params["w"], serde_json::json!(30));
        let answer = show_draw(r#"answer "first the field""#).expect("an answer is a drawing");
        assert_eq!(answer.shape, InkShape::Answer);
        assert_eq!(answer.params["text"], serde_json::json!("first the field"));
    }

    /// A line the overlay cannot draw is left to the older show path.
    #[test]
    fn a_line_that_is_not_a_drawing_stays_out() {
        assert!(show_draw("step 2").is_none());
        assert!(show_draw("stroke 1 2 3 4").is_none());
        assert!(show_draw("pen 10 20 1 1").is_none());
    }

    #[test]
    fn copy_regions_are_acting_lines_with_bounded_dimensions() {
        assert_eq!(parse("copy 10 20 30 40").unwrap(), Line::CopyRegion { x: 10, y: 20, w: 30, h: 40 });
        assert!(parse("copy 0 0 8 8").unwrap().posts_input());
        for line in ["copy -1 0 8 8", "copy 0 0 7 8", "copy 0 0 8 7", "copy 0 0 8", "copy 0 0 8 8 extra"] {
            assert!(parse(line).is_err(), "{line}");
        }
    }

    #[test]
    fn parses_the_demo_script_and_elements() {
        assert_eq!(parse("move 640 360").unwrap(), Line::Move { x: 640, y: 360 });
        assert_eq!(
            parse("click 640 360 right x2").unwrap(),
            Line::Click {
                x: 640,
                y: 360,
                button: Button::Right,
                count: 2
            }
        );
        assert_eq!(
            parse(r#"type "hello \"you\"\n""#).unwrap(),
            Line::Type {
                text: "hello \"you\"\n".into()
            }
        );
        assert_eq!(
            parse("press cmd+Space").unwrap(),
            Line::Press {
                keys: vec!["cmd".into(), "space".into()]
            }
        );
        assert_eq!(parse("press #3").unwrap(), Line::PressElement { n: 3 });
        assert_eq!(parse("click #3").unwrap(), Line::PressElement { n: 3 });
        assert_eq!(
            parse(r#"type #2 "Jev""#).unwrap(),
            Line::TypeElement {
                n: 2,
                text: "Jev".into()
            }
        );
        assert_eq!(parse("focus #9").unwrap(), Line::FocusElement { n: 9 });
        assert_eq!(
            parse(r#"say "This is a dry run.""#).unwrap(),
            Line::NoInput { verb: "say".into() }
        );
        assert_eq!(parse("drag 1 2 3 4").unwrap().point(), Some((1, 2)));
        assert!(matches!(parse("circle 40 18 12").unwrap(), Line::Show { .. }));
        assert!(matches!(parse("point 10 20 \"Go\"").unwrap(), Line::Show { .. }));
        assert!(matches!(parse("point \"the button\"").unwrap(), Line::NoInput { .. }));
        assert!(!parse("clear").unwrap().posts_input());
        assert_eq!(parse("hold Control").unwrap(), Line::Hold { key: "control".into() });
        assert_eq!(
            parse("hold mouse").unwrap(),
            Line::Hold {
                key: "mouse_left".into()
            }
        );
        assert_eq!(
            parse("hold mouse right").unwrap(),
            Line::Hold {
                key: "mouse_right".into()
            }
        );
        assert_eq!(
            parse("release mouse").unwrap(),
            Line::Release {
                key: "mouse_left".into()
            }
        );
        assert_eq!(parse("release all").unwrap(), Line::Release { key: "all".into() });
        assert!(parse("hold mouse sideways").is_err());
    }

    /// Lines the Python parser accepts and sends on unchanged.
    #[test]
    fn reads_lines_as_models_write_them() {
        let click = |x, y, button| Line::Click { x, y, button, count: 1 };
        assert_eq!(parse("CLICK 10, 20").unwrap(), click(10, 20, Button::Left));
        assert_eq!(parse("click 10.6 20.5").unwrap(), click(11, 20, Button::Left)); // half to even
        assert_eq!(parse("right_click 3 4").unwrap(), click(3, 4, Button::Right));
        assert_eq!(parse("double_click 3 4").unwrap(), Line::Double { x: 3, y: 4 });
        assert_eq!(parse("hover 3 4").unwrap(), Line::Move { x: 3, y: 4 });
        assert_eq!(parse("sleep 250 ms").unwrap(), Line::Wait { ms: 250 });
        for (line, keys) in [
            ("hotkey ctrl + t", ["ctrl", "t"]),
            ("press cmd++", ["cmd", "+"]),
            ("press cmd+,", ["cmd", ","]),
        ] {
            assert_eq!(
                parse(line).unwrap(),
                Line::Press {
                    keys: keys.map(String::from).into()
                },
                "{line}"
            );
        }
        for (line, text) in [
            ("type hello", "hello"),
            ("write 'hi'", "hi"),
            (r#"type: "a""#, "a"),
            (r#"type "it\'s""#, "it's"),
            (r#"type "C:\dir""#, r"C:\dir"),
            (r#"type "a" b"#, r#""a" b"#),
        ] {
            assert_eq!(parse(line).unwrap(), Line::Type { text: text.into() }, "{line}");
        }
    }

    #[test]
    fn parses_open() {
        let open = parse(r#"open "Notepad""#).unwrap();
        assert_eq!(
            open,
            Line::Open {
                target: "Notepad".into()
            }
        );
        assert!(open.posts_input(), "open acts, so the mode gate applies");
    }

    #[test]
    fn rejects_malformed_lines() {
        for bad in [
            "",
            "click",
            "click 1",
            "click 1 2 sideways",
            "click 1 2 x9",
            "click 1e3 2",
            "click1 2",
            r#"type "cut off"#,
            r#"type """#,
            "press",
            "press a++b",
            "press +",
            "focus 3",
            "press #0",
            "press #3 x2",
            "right_click #3",
            "type #2 hello",
            "hold mouse sideways",
            "wait 99999",
            "scroll 0 0 0 2147483648",
            r#"open """#,
            "open \"a\nb\"",
            "rm -rf /",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        let long = format!("type \"{}\"", "a".repeat(MAX_TYPE_CHARS + 1));
        assert!(parse(&long).is_err());
    }
}
