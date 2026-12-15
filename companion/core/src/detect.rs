//! Heuristics that look at the visible text of a pane and decide whether
//! the program running in it is waiting for the user, and if so, how the
//! user can answer from a phone.
//!
//! The detector is deliberately conservative: a false positive wakes the
//! user up for nothing, which is worse than missing an unusual prompt
//! (that case is still covered by idle detection in the engine).

use crate::types::{AttentionKind, AttentionOption, InputAction, Key};
use regex::Regex;
use std::sync::LazyLock;

/// The result of looking at a screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detection {
    pub kind: AttentionKind,
    pub prompt: String,
    pub context: Vec<String>,
    pub options: Vec<AttentionOption>,
    pub accepts_text: bool,
}

/// Cursor position relative to the `lines` passed to `detect`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub row: usize,
    pub col: usize,
}

/// How far from the bottom of the screen a menu may end; leaves room
/// for hint lines and input boxes that TUIs draw beneath their menus.
const MAX_FOOTER_ROWS: usize = 6;
/// Maximum number of context lines to report.
const MAX_CONTEXT_ROWS: usize = 8;
/// How many rows above a menu we look for its question.
const MAX_QUESTION_DISTANCE: usize = 4;

/// Markers used to highlight the selected item in a menu.
/// `>` and `*` are only accepted for numbered menus, as they are too
/// common in ordinary output.
const STRONG_MARKERS: &[char] = &['❯', '›', '→', '➜', '➤', '▸', '▶', '►', '»'];
const WEAK_MARKERS: &[char] = &['>', '*'];

static NUMBERED_OPTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(?P<marker>[❯›→➜➤▸▶►»>*])\s*)?(?P<num>\d{1,2})[.)]\s+(?P<label>\S.*)$")
        .unwrap()
});
static YES_NO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)[\[(]\s*(?P<yes>y|yes)\s*/\s*(?P<no>n|no)\s*[\])]").unwrap());
static PRESS_TO_CONTINUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:press|hit|type)\s+(?:the\s+)?(?:<?enter>?|<?return>?|any\s+key)\b")
        .unwrap()
});
static CHOICE_PROMPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:choice|choose|select|selection|option|number|enter)\b").unwrap()
});
/// Lines that TUIs print beneath a menu to explain the keys
static HINT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:esc|escape|enter|return|cancel|confirm|select|navigate|tab|ctrl|shortcuts?|arrows?|press|space|toggle|submit)\b|[↑↓←→⏎]",
    )
    .unwrap()
});
static USE_ARROW_KEYS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s*\((?:use )?arrow keys[^)]*\)\s*$").unwrap());

/// A row of screen text with box borders removed.
#[derive(Debug, Clone)]
struct Row {
    /// Text with surrounding whitespace removed
    text: String,
    /// Number of leading whitespace columns (after any border)
    indent: usize,
    /// True if the row is a horizontal rule or box edge
    is_rule: bool,
}

impl Row {
    fn parse(line: &str) -> Self {
        let line = line.trim_end();
        let lead_ws = line.len() - line.trim_start().len();
        let after_ws = &line[lead_ws..];
        // Inside a box, indentation is measured from the left border
        let (body, base_indent) = match strip_border_prefix(after_ws) {
            Some(rest) => (rest, 0),
            None => (after_ws, line[..lead_ws].chars().count()),
        };
        let body = strip_border_suffix(body);
        let text = body.trim();
        let indent = base_indent + body.chars().take_while(|c| c.is_whitespace()).count();
        let is_rule = text.chars().count() >= 3 && text.chars().all(is_rule_char);
        Row {
            text: text.to_string(),
            indent,
            is_rule,
        }
    }

    fn is_blank(&self) -> bool {
        self.text.is_empty()
    }

    /// Something worth reading: not blank, not a rule
    fn is_content(&self) -> bool {
        !self.is_blank() && !self.is_rule
    }
}

fn is_vertical_border(c: char) -> bool {
    matches!(c, '│' | '┃' | '║' | '┆' | '┊')
}

fn strip_border_prefix(s: &str) -> Option<&str> {
    let mut chars = s.chars();
    let c = chars.next()?;
    if is_vertical_border(c) {
        Some(chars.as_str())
    } else {
        None
    }
}

fn strip_border_suffix(s: &str) -> &str {
    match s.chars().last() {
        Some(c) if is_vertical_border(c) => s[..s.len() - c.len_utf8()].trim_end(),
        _ => s,
    }
}

fn is_rule_char(c: char) -> bool {
    matches!(
        c,
        '─' | '━'
            | '═'
            | '╌'
            | '┄'
            | '╭'
            | '╮'
            | '╯'
            | '╰'
            | '┌'
            | '┐'
            | '└'
            | '┘'
            | '├'
            | '┤'
            | '┬'
            | '┴'
            | '┼'
            | '╔'
            | '╗'
            | '╚'
            | '╝'
            | '-'
            | '='
            | '_'
            | '▔'
            | '▁'
            | ' '
    )
}

/// Look at the screen and decide whether the program is waiting for
/// the user to make a decision.
pub fn detect(lines: &[String], cursor: Option<Cursor>) -> Option<Detection> {
    let rows: Vec<Row> = lines.iter().map(|l| Row::parse(l)).collect();
    let last = rows.iter().rposition(Row::is_content)?;

    detect_numbered_menu(&rows, last, cursor)
        .or_else(|| detect_marker_menu(&rows, last))
        .or_else(|| detect_yes_no(&rows, last))
        .or_else(|| detect_press_to_continue(&rows, last))
        .or_else(|| detect_question(&rows, last, cursor))
}

/// Summarize a screen that has gone idle: returns the most recent lines
/// of output above any input area, plus quick-reply options if the
/// output ends with a numbered list (an agent asking "which of these?").
pub fn summarize_idle(lines: &[String]) -> Option<Detection> {
    let rows: Vec<Row> = lines.iter().map(|l| Row::parse(l)).collect();
    let last = rows.iter().rposition(Row::is_content)?;
    let mut end = input_area_top(&rows, last);
    // Drop a trailing bare input prompt such as `>` or `$`
    while end > 0 && !rows[end - 1].is_blank() && is_bare_prompt(&rows[end - 1].text) {
        end -= 1;
    }

    let mut context: Vec<&Row> = rows[..end]
        .iter()
        .rev()
        .filter(|r| r.is_content())
        .take(MAX_CONTEXT_ROWS)
        .collect();
    context.reverse();
    if context.is_empty() {
        return None;
    }

    // Quick replies for a trailing numbered list
    let mut options = vec![];
    let tail: Vec<&Row> = context.iter().rev().cloned().collect();
    let mut expected: Option<u32> = None;
    let mut items = vec![];
    for row in &tail {
        match NUMBERED_OPTION.captures(&row.text) {
            Some(caps) => {
                let n: u32 = caps["num"].parse().unwrap_or(0);
                if let Some(e) = expected {
                    if n + 1 != e {
                        break;
                    }
                }
                items.push((n, caps["label"].to_string()));
                expected = Some(n);
                if n == 1 {
                    break;
                }
            }
            None if items.is_empty() => {
                // Allow a short question/hint after the list
                if row.text.ends_with('?') || row.text.ends_with(':') {
                    continue;
                }
                break;
            }
            None => {
                // Continuation line of a multi-line item
                continue;
            }
        }
    }
    if items.len() >= 2 && expected == Some(1) {
        items.reverse();
        for (n, label) in items {
            options.push(AttentionOption {
                label: format!("{n}. {label}"),
                actions: vec![
                    InputAction::text(n.to_string()),
                    InputAction::key(Key::Enter),
                ],
                selected: false,
            });
        }
    }

    let prompt = context
        .iter()
        .rev()
        .find(|r| r.text.ends_with('?'))
        .or(context.last())
        .map(|r| r.text.clone())
        .unwrap_or_default();

    Some(Detection {
        kind: AttentionKind::Idle,
        prompt,
        context: context.iter().map(|r| r.text.clone()).collect(),
        options,
        accepts_text: true,
    })
}

/// The line that best previews a screen: the last line of output above
/// any input area at the bottom (agents draw an input box with a status
/// footer beneath it), skipping blank lines, rules, box edges and bare
/// prompts such as `>` or `$`. Box borders are removed.
pub(crate) fn preview(lines: &[String]) -> String {
    let rows: Vec<Row> = lines.iter().map(|l| Row::parse(l)).collect();
    let Some(last) = rows.iter().rposition(Row::is_content) else {
        return String::new();
    };
    let is_preview = |r: &&Row| r.is_content() && !is_bare_prompt(&r.text);
    let end = input_area_top(&rows, last);
    rows[..end]
        .iter()
        .rev()
        .find(is_preview)
        // Only an input area on screen: preview what it holds
        .or_else(|| rows[end..].iter().rev().find(is_preview))
        .map(|r| r.text.clone())
        .unwrap_or_default()
}

fn is_bare_prompt(text: &str) -> bool {
    text.chars().count() <= 3 && !text.chars().any(char::is_alphanumeric)
}

/// Many TUIs (agents in particular) draw an input box at the bottom of
/// the screen delimited by horizontal rules. Returns the index of the
/// first row of that area, or `last + 1` if there is none.
fn input_area_top(rows: &[Row], last: usize) -> usize {
    let floor = last.saturating_sub(MAX_FOOTER_ROWS + 2);
    let mut top = last + 1;
    for idx in (floor..=last).rev() {
        if rows[idx].is_rule {
            top = idx;
        }
    }
    top
}

/// Returns the text of rows `start..end` that are worth showing
fn content_between(rows: &[Row], start: usize, end: usize) -> Vec<String> {
    rows[start..end]
        .iter()
        .filter(|r| r.is_content())
        .map(|r| r.text.clone())
        .collect()
}

/// Gathers context lines immediately above `idx`, stopping at a rule or
/// at two consecutive blank lines.
fn context_above(rows: &[Row], idx: usize) -> Vec<String> {
    let mut result = vec![];
    let mut blanks = 0;
    let mut i = idx;
    while i > 0 && result.len() < MAX_CONTEXT_ROWS {
        i -= 1;
        let row = &rows[i];
        if row.is_rule {
            break;
        }
        if row.is_blank() {
            blanks += 1;
            if blanks >= 2 && !result.is_empty() {
                break;
            }
            continue;
        }
        blanks = 0;
        result.push(row.text.clone());
    }
    result.reverse();
    result
}

/// Finds the question associated with a menu that starts at `menu_top`.
/// Returns the index of the question row.
fn question_above(rows: &[Row], menu_top: usize) -> Option<usize> {
    let mut nearest = None;
    let mut seen = 0;
    let mut i = menu_top;
    while i > 0 && seen < MAX_QUESTION_DISTANCE {
        i -= 1;
        let row = &rows[i];
        if row.is_rule {
            break;
        }
        if !row.is_content() {
            continue;
        }
        seen += 1;
        if nearest.is_none() {
            nearest = Some(i);
        }
        if row.text.ends_with('?') || row.text.ends_with(':') {
            return Some(i);
        }
    }
    nearest
}

fn footer_is_small(rows: &[Row], menu_bottom: usize, last: usize) -> bool {
    rows[menu_bottom + 1..=last]
        .iter()
        .filter(|r| r.is_content())
        .count()
        <= MAX_FOOTER_ROWS
}

/// For an interactive menu, everything below it must be key hints;
/// anything else means the program has moved on and the menu is stale.
fn footer_is_hints_only(rows: &[Row], menu_bottom: usize, last: usize) -> bool {
    footer_is_small(rows, menu_bottom, last)
        && rows[menu_bottom + 1..=last]
            .iter()
            .filter(|r| r.is_content())
            .all(|r| HINT.is_match(&r.text))
}

fn arrow_actions(from: usize, to: usize) -> Vec<InputAction> {
    let key = if to > from { Key::Down } else { Key::Up };
    let mut actions: Vec<InputAction> =
        std::iter::repeat_n(InputAction::key(key), from.abs_diff(to)).collect();
    actions.push(InputAction::key(Key::Enter));
    actions
}

struct NumberedItem {
    row: usize,
    num: u32,
    marked: bool,
    label: String,
}

fn detect_numbered_menu(rows: &[Row], last: usize, cursor: Option<Cursor>) -> Option<Detection> {
    // Walk upwards from the bottom collecting the lowest run of
    // consecutively numbered options.
    let floor = last.saturating_sub(40);
    let mut items: Vec<NumberedItem> = vec![];
    let mut since_item = 0;
    let mut i = last + 1;
    while i > floor {
        i -= 1;
        let row = &rows[i];
        if let Some(caps) = NUMBERED_OPTION.captures(&row.text) {
            let num: u32 = caps["num"].parse().ok()?;
            let marked = caps.name("marker").is_some();
            match items.last() {
                Some(prev) if prev.num == num + 1 => {}
                Some(_) => {
                    // A different list; if we already have a complete
                    // one, stop. Otherwise start over from here.
                    if items.last().map(|p| p.num) == Some(1) && items.len() >= 2 {
                        break;
                    }
                    items.clear();
                }
                None => {}
            }
            items.push(NumberedItem {
                row: i,
                num,
                marked,
                label: caps["label"].trim().to_string(),
            });
            since_item = 0;
            if num == 1 && items.len() >= 2 {
                break;
            }
            continue;
        }
        if items.is_empty() {
            if row.is_content() && i + MAX_FOOTER_ROWS * 2 < last {
                // Too far from the bottom to be the active prompt
                return None;
            }
            continue;
        }
        // Allow descriptions/wrapped text between options
        if row.is_rule {
            items.clear();
            continue;
        }
        if row.is_content() {
            since_item += 1;
            if since_item > 2 {
                items.clear();
                since_item = 0;
            }
        }
    }

    if items.len() < 2 || items.last()?.num != 1 {
        return None;
    }
    items.reverse();
    let menu_top = items[0].row;
    let menu_bottom = items.last()?.row;
    if !footer_is_small(rows, menu_bottom, last) {
        return None;
    }

    let has_marker = items.iter().any(|it| it.marked);
    if has_marker && !footer_is_hints_only(rows, menu_bottom, last) {
        return None;
    }
    if items.iter().filter(|it| it.marked).count() > 1 {
        return None;
    }

    if !has_marker {
        // An unmarked numbered list is only a menu if it is followed by
        // a prompt line asking for the choice, with the cursor on it.
        let prompt_row = rows[menu_bottom + 1..=last]
            .iter()
            .enumerate()
            .rev()
            .find(|(_, r)| r.is_content())
            .map(|(off, r)| (menu_bottom + 1 + off, r))?;
        let (prompt_idx, prompt) = prompt_row;
        let looks_like_prompt = prompt.text.ends_with(':')
            || prompt.text.ends_with('?')
            || (CHOICE_PROMPT.is_match(&prompt.text) && prompt.text.len() < 80);
        if !looks_like_prompt {
            return None;
        }
        if let Some(cursor) = cursor {
            if cursor.row != prompt_idx {
                return None;
            }
        }
        let question = question_above(rows, menu_top)
            .map(|q| rows[q].text.clone())
            .unwrap_or_else(|| prompt.text.clone());
        let context = question_above(rows, menu_top)
            .map(|q| context_above(rows, q))
            .unwrap_or_default();
        let options = items
            .iter()
            .map(|it| AttentionOption {
                label: it.label.clone(),
                actions: vec![
                    InputAction::text(it.num.to_string()),
                    InputAction::key(Key::Enter),
                ],
                selected: false,
            })
            .collect();
        return Some(Detection {
            kind: AttentionKind::Choice,
            prompt: question,
            context,
            options,
            accepts_text: true,
        });
    }

    let selected = items.iter().position(|it| it.marked).unwrap_or(0);
    let options = items
        .iter()
        .enumerate()
        .map(|(idx, it)| AttentionOption {
            label: it.label.clone(),
            actions: arrow_actions(selected, idx),
            selected: idx == selected,
        })
        .collect();

    let (prompt, context) = match question_above(rows, menu_top) {
        Some(q) => (rows[q].text.clone(), context_above(rows, q)),
        None => ("Choose an option".to_string(), vec![]),
    };

    Some(Detection {
        kind: AttentionKind::Choice,
        prompt,
        context,
        options,
        accepts_text: false,
    })
}

/// Splits a row into (marker, label) if it starts with a strong marker.
fn strong_marker(text: &str) -> Option<&str> {
    let mut chars = text.chars();
    let c = chars.next()?;
    if !STRONG_MARKERS.contains(&c) {
        return None;
    }
    let rest = chars.as_str();
    if !rest.starts_with(' ') {
        return None;
    }
    let label = rest.trim();
    if label.is_empty() {
        None
    } else {
        Some(label)
    }
}

fn detect_marker_menu(rows: &[Row], last: usize) -> Option<Detection> {
    let floor = last.saturating_sub(MAX_FOOTER_ROWS + 30);
    let marked = (floor..=last)
        .rev()
        .find(|&i| strong_marker(&rows[i].text).is_some())?;
    let marker_indent = rows[marked].indent;
    let label_indent = marker_indent + 2;

    let is_sibling = |r: &Row| {
        r.is_content()
            && r.indent == label_indent
            && strong_marker(&r.text).is_none()
            && !WEAK_MARKERS.iter().any(|m| r.text.starts_with(*m))
    };

    let mut top = marked;
    while top > 0 && is_sibling(&rows[top - 1]) {
        top -= 1;
    }
    let mut bottom = marked;
    while bottom < last && is_sibling(&rows[bottom + 1]) {
        bottom += 1;
    }
    if bottom == top {
        return None;
    }
    if !footer_is_hints_only(rows, bottom, last) {
        return None;
    }

    let selected = marked - top;
    let options = (top..=bottom)
        .enumerate()
        .map(|(idx, row)| {
            let label = if row == marked {
                strong_marker(&rows[row].text)
                    .unwrap_or_default()
                    .to_string()
            } else {
                rows[row].text.clone()
            };
            AttentionOption {
                label,
                actions: arrow_actions(selected, idx),
                selected: idx == selected,
            }
        })
        .collect();

    let (prompt, context) = match question_above(rows, top) {
        Some(q) => {
            let text = rows[q].text.trim_start_matches(['?', '◆', '◇', '✔']).trim();
            let text = USE_ARROW_KEYS.replace(text, "").to_string();
            (text, context_above(rows, q))
        }
        None => ("Choose an option".to_string(), vec![]),
    };

    Some(Detection {
        kind: AttentionKind::Choice,
        prompt,
        context,
        options,
        accepts_text: false,
    })
}

fn last_content_rows(rows: &[Row], last: usize, n: usize) -> impl Iterator<Item = usize> + '_ {
    (0..=last).rev().filter(|&i| rows[i].is_content()).take(n)
}

fn detect_yes_no(rows: &[Row], last: usize) -> Option<Detection> {
    for idx in last_content_rows(rows, last, 2) {
        let text = &rows[idx].text;
        let Some(caps) = YES_NO.captures(text) else {
            continue;
        };
        let yes = &caps["yes"];
        let no = &caps["no"];
        let default_yes = yes.chars().next().is_some_and(char::is_uppercase)
            && !no.chars().next().is_some_and(char::is_uppercase);
        let default_no = no.chars().next().is_some_and(char::is_uppercase)
            && !yes.chars().next().is_some_and(char::is_uppercase);
        let (yes_text, no_text) = if yes.len() > 1 {
            ("yes", "no")
        } else {
            ("y", "n")
        };
        let options = vec![
            AttentionOption {
                label: "Yes".to_string(),
                actions: vec![InputAction::text(yes_text), InputAction::key(Key::Enter)],
                selected: default_yes,
            },
            AttentionOption {
                label: "No".to_string(),
                actions: vec![InputAction::text(no_text), InputAction::key(Key::Enter)],
                selected: default_no,
            },
        ];
        let mut context = context_above(rows, idx);
        context.extend(content_between(rows, idx + 1, last + 1));
        return Some(Detection {
            kind: AttentionKind::Confirm,
            prompt: text.clone(),
            context,
            options,
            accepts_text: false,
        });
    }
    None
}

fn detect_press_to_continue(rows: &[Row], last: usize) -> Option<Detection> {
    for idx in last_content_rows(rows, last, 2) {
        let text = &rows[idx].text;
        if PRESS_TO_CONTINUE.is_match(text) {
            return Some(Detection {
                kind: AttentionKind::Continue,
                prompt: text.clone(),
                context: context_above(rows, idx),
                options: vec![AttentionOption {
                    label: "Continue".to_string(),
                    actions: vec![InputAction::key(Key::Enter)],
                    selected: true,
                }],
                accepts_text: false,
            });
        }
    }
    None
}

/// Drops the lines up to the end of the last selection menu (one with a
/// selection marker). Above a question such a menu has already been
/// answered, so it is history rather than context for the question.
fn after_answered_menu(context: Vec<String>) -> Vec<String> {
    let is_marked = |text: &str| {
        strong_marker(text).is_some()
            || NUMBERED_OPTION
                .captures(text)
                .is_some_and(|c| c.name("marker").is_some())
    };
    let Some(marked) = context.iter().rposition(|l| is_marked(l)) else {
        return context;
    };
    // The options below the marked one belong to the same menu
    let end = context[marked + 1..]
        .iter()
        .position(|l| !NUMBERED_OPTION.is_match(l))
        .map_or(context.len(), |n| marked + 1 + n);
    context[end..].to_vec()
}

fn detect_question(rows: &[Row], last: usize, cursor: Option<Cursor>) -> Option<Detection> {
    let row = &rows[last];
    let text = row.text.as_str();
    if !(text.ends_with('?') || text.ends_with(':')) {
        return None;
    }
    // A question only waits for an answer if the cursor sits right after it
    match cursor {
        Some(c) if c.row == last => {}
        _ => return None,
    }
    // URLs and times end in ':' when wrapped; require some words
    if text.split_whitespace().count() < 2 && !text.to_ascii_lowercase().contains("password") {
        return None;
    }
    Some(Detection {
        kind: AttentionKind::Question,
        prompt: text.to_string(),
        context: after_answered_menu(context_above(rows, last)),
        options: vec![],
        accepts_text: true,
    })
}

#[cfg(test)]
mod test {
    use super::*;
    use k9::assert_equal;

    fn screen(s: &str) -> Vec<String> {
        s.lines().map(|l| l.to_string()).collect()
    }

    fn cursor_at_end(lines: &[String]) -> Option<Cursor> {
        let row = lines.iter().rposition(|l| !l.trim().is_empty())?;
        Some(Cursor {
            row,
            col: lines[row].trim_end().chars().count() + 1,
        })
    }

    fn labels(d: &Detection) -> Vec<&str> {
        d.options.iter().map(|o| o.label.as_str()).collect()
    }

    #[test]
    fn claude_code_permission_prompt_with_box() {
        let lines = screen(
            "● I'll run the test suite now.

╭───────────────────────────────────────────────────────────────╮
│ Bash command                                                  │
│                                                               │
│   cargo test -p codec                                         │
│   Run the codec unit tests                                    │
│                                                               │
│ Do you want to proceed?                                       │
│ ❯ 1. Yes                                                      │
│   2. Yes, and don't ask again for cargo test commands         │
│   3. No, and tell Claude what to do differently (esc)         │
╰───────────────────────────────────────────────────────────────╯
",
        );
        let d = detect(&lines, None).unwrap();
        assert_equal!(d.kind, AttentionKind::Choice);
        assert_equal!(d.prompt, "Do you want to proceed?");
        assert_equal!(
            labels(&d),
            vec![
                "Yes",
                "Yes, and don't ask again for cargo test commands",
                "No, and tell Claude what to do differently (esc)"
            ]
        );
        assert_equal!(
            d.context,
            vec![
                "Bash command",
                "cargo test -p codec",
                "Run the codec unit tests"
            ]
        );
        assert!(d.options[0].selected);
        assert_equal!(d.options[0].actions, vec![InputAction::key(Key::Enter)]);
        assert_equal!(
            d.options[2].actions,
            vec![
                InputAction::key(Key::Down),
                InputAction::key(Key::Down),
                InputAction::key(Key::Enter)
            ]
        );
    }

    #[test]
    fn claude_code_permission_prompt_without_box() {
        let lines = screen(
            "────────────────────────────────────────────────────────────────
 Edit file
 src/main.rs

 Do you want to make this edit to main.rs?
 ❯ 1. Yes
   2. Yes, allow all edits during this session (shift+tab)
   3. No, and tell Claude what to do differently (esc)

",
        );
        let d = detect(&lines, None).unwrap();
        assert_equal!(d.prompt, "Do you want to make this edit to main.rs?");
        assert_equal!(d.context, vec!["Edit file", "src/main.rs"]);
        assert_equal!(d.options.len(), 3);
    }

    #[test]
    fn codex_approval_with_selection_moved() {
        let lines = screen(
            "  Allow command?

  $ rm -rf target

    1. Yes, proceed (y)
  › 2. Yes, and don't ask again for this command (a)
    3. No, and tell Codex what to do differently (esc)

  Press enter to confirm or esc to cancel
",
        );
        let d = detect(&lines, None).unwrap();
        assert_equal!(d.kind, AttentionKind::Choice);
        assert_equal!(d.prompt, "Allow command?");
        assert!(d.options[1].selected);
        assert_equal!(
            d.options[0].actions,
            vec![InputAction::key(Key::Up), InputAction::key(Key::Enter)]
        );
        assert_equal!(d.options[1].actions, vec![InputAction::key(Key::Enter)]);
    }

    #[test]
    fn inquirer_style_list() {
        let lines = screen(
            "? Which framework would you like to use? (Use arrow keys)
❯ React
  Vue
  Svelte
",
        );
        let d = detect(&lines, None).unwrap();
        assert_equal!(d.kind, AttentionKind::Choice);
        assert_equal!(d.prompt, "Which framework would you like to use?");
        assert_equal!(labels(&d), vec!["React", "Vue", "Svelte"]);
        assert_equal!(
            d.options[2].actions,
            vec![
                InputAction::key(Key::Down),
                InputAction::key(Key::Down),
                InputAction::key(Key::Enter)
            ]
        );
    }

    #[test]
    fn classic_numbered_prompt() {
        let lines = screen(
            "Select a deployment target:
1) staging
2) production
3) cancel
Enter choice [1-3]:",
        );
        let cursor = cursor_at_end(&lines);
        let d = detect(&lines, cursor).unwrap();
        assert_equal!(d.kind, AttentionKind::Choice);
        assert_equal!(d.prompt, "Select a deployment target:");
        assert_equal!(labels(&d), vec!["staging", "production", "cancel"]);
        assert_equal!(
            d.options[1].actions,
            vec![InputAction::text("2"), InputAction::key(Key::Enter)]
        );
    }

    #[test]
    fn markdown_list_in_agent_output_is_not_a_menu() {
        let lines = screen(
            "● Here is the plan:
  1. Refactor the parser
  2. Add tests
  3. Update the docs

────────────────────────────────────────────────────
>
────────────────────────────────────────────────────
  ? for shortcuts
",
        );
        let cursor = Some(Cursor { row: 6, col: 2 });
        assert_equal!(detect(&lines, cursor), None);
    }

    #[test]
    fn shell_prompt_is_not_a_question() {
        let lines = screen("david@host:~/dev$ cargo build\n   Finished dev\ndavid@host:~/dev$ ");
        assert_equal!(detect(&lines, cursor_at_end(&lines)), None);
    }

    #[test]
    fn yes_no_confirm() {
        let lines = screen(
            "The following packages will be upgraded:
  libssl3 openssl
Do you want to continue? [Y/n] ",
        );
        let d = detect(&lines, cursor_at_end(&lines)).unwrap();
        assert_equal!(d.kind, AttentionKind::Confirm);
        assert_equal!(d.prompt, "Do you want to continue? [Y/n]");
        assert!(d.options[0].selected);
        assert!(!d.options[1].selected);
        assert_equal!(
            d.options[0].actions,
            vec![InputAction::text("y"), InputAction::key(Key::Enter)]
        );
        assert_equal!(
            d.context,
            vec![
                "The following packages will be upgraded:",
                "libssl3 openssl"
            ]
        );
    }

    #[test]
    fn yes_no_spelled_out() {
        let lines = screen("Are you sure you want to continue connecting (yes/no/[fingerprint])? ");
        // "(yes/no/[fingerprint])" doesn't match the strict pattern...
        assert_equal!(
            detect(&lines, cursor_at_end(&lines)).map(|d| d.kind),
            Some(AttentionKind::Question)
        );
        let lines = screen("Overwrite existing file? (yes/no) ");
        let d = detect(&lines, cursor_at_end(&lines)).unwrap();
        assert_equal!(d.kind, AttentionKind::Confirm);
        assert_equal!(
            d.options[1].actions,
            vec![InputAction::text("no"), InputAction::key(Key::Enter)]
        );
    }

    #[test]
    fn press_enter() {
        let lines = screen("Installation complete.\nPress ENTER to continue...");
        let d = detect(&lines, None).unwrap();
        assert_equal!(d.kind, AttentionKind::Continue);
        assert_equal!(d.options[0].actions, vec![InputAction::key(Key::Enter)]);
    }

    #[test]
    fn free_form_question() {
        let lines = screen("Creating a new project\nWhat is the name of your project?");
        let d = detect(&lines, cursor_at_end(&lines)).unwrap();
        assert_equal!(d.kind, AttentionKind::Question);
        assert!(d.accepts_text);
        // Not when the cursor is elsewhere
        assert_equal!(detect(&lines, Some(Cursor { row: 0, col: 0 })), None);
    }

    #[test]
    fn idle_summary_skips_input_box_and_offers_quick_replies() {
        let lines = screen(
            "● Done. I found two ways to fix the flaky test:
  1. Increase the timeout
  2. Mock the clock
  Which would you prefer?

────────────────────────────────────────────────────
>
────────────────────────────────────────────────────
  ? for shortcuts
",
        );
        let d = summarize_idle(&lines).unwrap();
        assert_equal!(d.kind, AttentionKind::Idle);
        assert_equal!(d.prompt, "Which would you prefer?");
        assert_equal!(
            d.context,
            vec![
                "● Done. I found two ways to fix the flaky test:",
                "1. Increase the timeout",
                "2. Mock the clock",
                "Which would you prefer?"
            ]
        );
        assert_equal!(
            labels(&d),
            vec!["1. Increase the timeout", "2. Mock the clock"]
        );
        assert_equal!(
            d.options[1].actions,
            vec![InputAction::text("2"), InputAction::key(Key::Enter)]
        );
    }

    #[test]
    fn idle_summary_plain_shell() {
        let lines = screen("$ make\nbuilding...\ndone\n$ ");
        let d = summarize_idle(&lines).unwrap();
        assert_equal!(d.prompt, "done");
        assert_equal!(d.context, vec!["$ make", "building...", "done"]);
        assert!(d.options.is_empty());
    }

    #[test]
    fn idle_summary_with_bare_prompt_line() {
        let lines = screen(
            "● All tests passed. Two options for the next step:
  1. Ship the release
  2. Add more tests first
  Which would you prefer?
> ",
        );
        let d = summarize_idle(&lines).unwrap();
        assert_equal!(d.prompt, "Which would you prefer?");
        assert_equal!(
            labels(&d),
            vec!["1. Ship the release", "2. Add more tests first"]
        );
    }

    #[test]
    fn answered_menu_followed_by_new_question() {
        let lines = screen(
            " Do you want to proceed?
   1. Yes
 ❯ 2. Yes, and don't ask again for cargo test
   3. No, and tell the agent what to do differently (esc)
Selected: Yes, and don't ask again for cargo test
What should the release be called? ",
        );
        let d = detect(&lines, cursor_at_end(&lines)).unwrap();
        assert_equal!(d.kind, AttentionKind::Question);
        assert_equal!(d.prompt, "What should the release be called?");
        // The answered menu is history, not context for the question
        assert_equal!(
            d.context,
            vec!["Selected: Yes, and don't ask again for cargo test".to_string()]
        );
    }

    #[test]
    fn preview_skips_prompts_and_decoration() {
        assert_equal!(
            preview(&screen("Which would you prefer?\n>")),
            "Which would you prefer?"
        );
        assert_equal!(preview(&screen("done\n$ \n\n")), "done");
        assert_equal!(preview(&screen("hello\n│ > │\n────────────")), "hello");
        assert_equal!(preview(&screen("\n\n")), "");
        assert_equal!(preview(&screen("user@host:~$ ls\nREADME.md")), "README.md");
    }

    #[test]
    fn preview_skips_agent_input_box_and_footer() {
        let lines = screen(
            "● recap: training is expected to take about 28 hours.
  Next, I'll check the step time after about 50 steps.
────────────────────────────────────────
❯ check status
────────────────────────────────────────
  ⏵⏵ auto mode on · 2 shells · ↓ to manage",
        );
        assert_equal!(
            preview(&lines),
            "Next, I'll check the step time after about 50 steps."
        );

        let only_box = screen(
            "────────────────────
❯ draft reply
────────────────────
  ? for shortcuts",
        );
        assert_equal!(preview(&only_box), "? for shortcuts");
    }

    #[test]
    fn answered_menu_while_busy_is_stale() {
        let lines = screen(
            " Do you want to proceed?
 ❯ 1. Yes
   2. No
Selected: Yes
Running tests...",
        );
        assert_equal!(detect(&lines, cursor_at_end(&lines)), None);
    }

    #[test]
    fn menu_with_key_hint_footer() {
        let lines = screen(
            "Which database should I use?
❯ 1. Postgres
  2. SQLite
  3. Type something.

Enter to select · Tab/Arrow keys to navigate · Esc to cancel",
        );
        let d = detect(&lines, None).unwrap();
        assert_equal!(d.kind, AttentionKind::Choice);
        assert_equal!(d.options.len(), 3);
    }

    #[test]
    fn menu_far_above_bottom_is_ignored() {
        let mut s = String::from("Do you want to proceed?\n❯ 1. Yes\n  2. No\n");
        for i in 0..20 {
            s.push_str(&format!("log line {i}\n"));
        }
        assert_equal!(detect(&screen(&s), None), None);
    }
}
