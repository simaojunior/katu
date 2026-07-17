//! Response-body presentation: pretty-printed JSON with syntax hints
//! (rendered by walking the parsed tree, so no fragile regexes), plain
//! text for other UTF-8, and a hex head for binary. Lines come out
//! already colored; the caller just windows and boxes them.

use serde_json::Value;

use crate::palette::{fg, MATA, OCRE, PALHA};

use super::exec::BODY_CAP;
use super::model::ResponseData;

const RESET: &str = "\x1b[0m";
const INDENT: &str = "  ";
/// How much of a binary body the hex preview shows.
const HEX_HEAD: usize = 64;
const HEX_PER_LINE: usize = 16;

/// The response body as display lines. Computed once per response (it
/// can parse megabytes of JSON), then cached on the app state.
pub fn body_lines(response: &ResponseData) -> Vec<String> {
    let mut lines = render_body(response);
    if response.truncated {
        lines.push(format!(
            "{}— truncated at {} MB —{RESET}",
            fg(OCRE),
            BODY_CAP / (1024 * 1024),
        ));
    }
    lines
}

fn render_body(response: &ResponseData) -> Vec<String> {
    let looks_like_json = response
        .headers
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case("content-type") && value.contains("json"));
    if looks_like_json {
        // A json content-type lying about its body falls back to text.
        if let Ok(value) = serde_json::from_slice::<Value>(&response.body) {
            let mut lines = Vec::new();
            push_value(&value, 0, String::new(), "", &mut lines);
            return lines;
        }
    }
    match std::str::from_utf8(&response.body) {
        Ok(text) => text
            .lines()
            .map(|line| format!("{}{line}{RESET}", fg(PALHA)))
            .collect(),
        Err(_) => hex_preview(&response.body),
    }
}

/// One JSON value as colored lines. `prefix` carries an already-colored
/// `"key": ` for object members; `suffix` the trailing comma.
fn push_value(value: &Value, depth: usize, prefix: String, suffix: &str, lines: &mut Vec<String>) {
    let pad = INDENT.repeat(depth);
    let punct = fg(MATA);
    match value {
        Value::Object(members) if !members.is_empty() => {
            lines.push(format!("{pad}{prefix}{punct}{{{RESET}"));
            for (position, (key, member)) in members.iter().enumerate() {
                let comma = if position + 1 < members.len() {
                    ","
                } else {
                    ""
                };
                let key_prefix = format!(
                    "{}{}{RESET}{punct}: {RESET}",
                    fg(OCRE),
                    Value::String(key.clone()),
                );
                push_value(member, depth + 1, key_prefix, comma, lines);
            }
            lines.push(format!("{pad}{punct}}}{suffix}{RESET}"));
        }
        Value::Array(items) if !items.is_empty() => {
            lines.push(format!("{pad}{prefix}{punct}[{RESET}"));
            for (position, item) in items.iter().enumerate() {
                let comma = if position + 1 < items.len() { "," } else { "" };
                push_value(item, depth + 1, String::new(), comma, lines);
            }
            lines.push(format!("{pad}{punct}]{suffix}{RESET}"));
        }
        scalar => {
            let color = match scalar {
                Value::String(_) => fg(PALHA),
                _ => fg(MATA),
            };
            lines.push(format!(
                "{pad}{prefix}{color}{scalar}{punct}{suffix}{RESET}"
            ));
        }
    }
}

fn hex_preview(body: &[u8]) -> Vec<String> {
    let mut lines = vec![format!(
        "{}binary body ({} bytes) — first {} shown as hex{RESET}",
        fg(MATA),
        body.len(),
        HEX_HEAD.min(body.len()),
    )];
    for chunk in body
        .iter()
        .take(HEX_HEAD)
        .collect::<Vec<_>>()
        .chunks(HEX_PER_LINE)
    {
        let hex: Vec<String> = chunk.iter().map(|byte| format!("{byte:02x}")).collect();
        lines.push(format!("{}{}{RESET}", fg(PALHA), hex.join(" ")));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json_response(body: &str) -> ResponseData {
        ResponseData {
            status: 200,
            status_text: "OK".into(),
            headers: vec![(
                "Content-Type".into(),
                "application/json; charset=utf-8".into(),
            )],
            body: body.as_bytes().to_vec(),
            truncated: false,
            duration_ms: 1,
        }
    }

    fn stripped(lines: &[String]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                let mut plain = String::new();
                let mut in_escape = false;
                for ch in line.chars() {
                    if in_escape {
                        in_escape = ch != 'm';
                    } else if ch == '\x1b' {
                        in_escape = true;
                    } else {
                        plain.push(ch);
                    }
                }
                plain
            })
            .collect()
    }

    #[test]
    fn json_pretty_prints_with_colored_keys() {
        let lines = body_lines(&json_response("{\"id\":42,\"tags\":[\"a\"]}"));
        let plain = stripped(&lines);
        assert_eq!(
            plain,
            vec![
                "{",
                "  \"id\": 42,",
                "  \"tags\": [",
                "    \"a\"",
                "  ]",
                "}"
            ]
        );
        assert!(
            lines[1].contains(&format!("{}\"id\"", fg(OCRE))),
            "keys colored ocre: {}",
            lines[1]
        );
    }

    #[test]
    fn json_key_order_is_preserved() {
        let plain = stripped(&body_lines(&json_response("{\"zebra\":1,\"alpha\":2}")));
        assert_eq!(plain[1], "  \"zebra\": 1,");
        assert_eq!(plain[2], "  \"alpha\": 2");
    }

    #[test]
    fn a_json_content_type_with_a_broken_body_falls_back_to_text() {
        let lines = body_lines(&json_response("not { json"));
        assert_eq!(stripped(&lines), vec!["not { json"]);
    }

    #[test]
    fn plain_utf8_stays_line_by_line() {
        let mut response = json_response("hello\nworld");
        response.headers = vec![("content-type".into(), "text/plain".into())];
        assert_eq!(stripped(&body_lines(&response)), vec!["hello", "world"]);
    }

    #[test]
    fn binary_bodies_show_a_hex_head() {
        let mut response = json_response("");
        response.headers.clear();
        response.body = vec![0xff, 0x00, 0x89, b'P', b'N', b'G'];
        let plain = stripped(&body_lines(&response));
        assert!(plain[0].contains("binary body (6 bytes)"), "{plain:?}");
        assert_eq!(plain[1], "ff 00 89 50 4e 47");
    }

    #[test]
    fn truncated_bodies_get_a_footer() {
        let mut response = json_response("x");
        response.headers = vec![("content-type".into(), "text/plain".into())];
        response.truncated = true;
        let plain = stripped(&body_lines(&response));
        assert_eq!(
            plain.last().map(String::as_str),
            Some("— truncated at 2 MB —")
        );
    }

    #[test]
    fn empty_containers_render_on_one_line() {
        let plain = stripped(&body_lines(&json_response("{\"a\":{},\"b\":[]}")));
        assert_eq!(plain[1], "  \"a\": {},");
        assert_eq!(plain[2], "  \"b\": []");
    }
}
