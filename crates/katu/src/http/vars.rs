//! `{{var}}` substitution. Applied at send time to the URL, header
//! values, and body; the app state always keeps the raw templates, so
//! nothing resolved (tokens included) ever needs to touch a screen
//! buffer or a history file. Single pass, no nesting, no escapes.

// Consumed by the send path (exec) landing in the next commit.
#![allow(dead_code)]

use std::collections::BTreeMap;

/// One environment's variables, e.g. `base_url` → `http://localhost:8000`.
pub type Environment = BTreeMap<String, String>;

/// Every variable the input referenced that the environment lacks,
/// in first-appearance order — one send attempt reports all the holes.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("unresolved: {}", .0.iter().map(|name| format!("{{{{{name}}}}}")).collect::<Vec<_>>().join(", "))]
pub struct MissingVars(pub Vec<String>);

pub fn substitute(input: &str, env: &Environment) -> Result<String, MissingVars> {
    let mut output = String::with_capacity(input.len());
    let mut missing: Vec<String> = Vec::new();
    let mut rest = input;
    while let Some(open) = rest.find("{{") {
        output.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        match after.find("}}") {
            Some(close) if is_valid_name(&after[..close]) => {
                let name = &after[..close];
                match env.get(name) {
                    Some(value) => output.push_str(value),
                    None => {
                        if !missing.iter().any(|known| known == name) {
                            missing.push(name.to_owned());
                        }
                    }
                }
                rest = &after[close + 2..];
            }
            // Not a variable (unterminated or bad name): the braces are
            // literal text, e.g. a JSON body containing `{{`.
            _ => {
                output.push_str("{{");
                rest = after;
            }
        }
    }
    output.push_str(rest);
    if missing.is_empty() {
        Ok(output)
    } else {
        Err(MissingVars(missing))
    }
}

fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Environment {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn substitutes_variables_wherever_they_appear() {
        let env = env(&[("base_url", "http://x"), ("id", "42")]);
        assert_eq!(
            substitute("{{base_url}}/users/{{id}}?copy={{id}}", &env),
            Ok("http://x/users/42?copy=42".into())
        );
    }

    #[test]
    fn reports_every_missing_variable_once() {
        let result = substitute("{{base_url}}/{{id}}/{{base_url}}", &Environment::new());
        assert_eq!(
            result,
            Err(MissingVars(vec!["base_url".into(), "id".into()]))
        );
    }

    #[test]
    fn missing_vars_display_names_the_holes() {
        let error = MissingVars(vec!["token".into(), "base_url".into()]);
        assert_eq!(error.to_string(), "unresolved: {{token}}, {{base_url}}");
    }

    #[test]
    fn invalid_names_and_unterminated_braces_stay_literal() {
        let env = env(&[("ok", "yes")]);
        assert_eq!(
            substitute("{{not valid}} {{ok}} {{dangling", &env),
            Ok("{{not valid}} yes {{dangling".into())
        );
    }

    #[test]
    fn json_bodies_with_double_braces_pass_through() {
        assert_eq!(
            substitute("{\"nested\": {{}} }", &Environment::new()),
            Ok("{\"nested\": {{}} }".into())
        );
    }

    #[test]
    fn input_without_variables_is_unchanged() {
        assert_eq!(
            substitute("plain text", &Environment::new()),
            Ok("plain text".into())
        );
    }
}
