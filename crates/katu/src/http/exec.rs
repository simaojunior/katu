//! Request execution. Runs on a background `std::thread` and reports
//! back over an mpsc channel, so the event loop never blocks on the
//! network. A ureq call can't be aborted once started; cancellation
//! works by bumping the generation counter — the orphaned thread's
//! result arrives, fails the generation check, and is dropped.

use std::io::Read;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use super::model::{Method, RequestSpec, ResponseData};
use super::vars::{Environment, MissingVars};

/// Responses larger than this are cut off rather than ballooning the
/// process; the viewer marks truncated bodies.
pub const BODY_CAP: usize = 2 * 1024 * 1024;

/// A request after `{{var}}` substitution — the only shape that ever
/// reaches the network, so raw templates can't leak into a send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRequest {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ExecError {
    #[error("timed out after {0:?}")]
    Timeout(Duration),
    #[error("{0}")]
    Http(String),
}

/// What the background thread reports back.
pub struct Outcome {
    pub generation: u64,
    pub result: Result<ResponseData, ExecError>,
}

/// Substitutes the active environment into every part of the request,
/// reporting all unresolved variables across all fields at once. The
/// body is dropped (not an error) for body-less methods.
pub fn resolve(spec: &RequestSpec, env: &Environment) -> Result<ResolvedRequest, MissingVars> {
    let mut missing: Vec<String> = Vec::new();
    let mut substitute = |input: &str| match super::vars::substitute(input, env) {
        Ok(resolved) => resolved,
        Err(MissingVars(names)) => {
            for name in names {
                if !missing.contains(&name) {
                    missing.push(name);
                }
            }
            String::new()
        }
    };
    let url = substitute(&spec.url);
    let headers = spec
        .headers
        .iter()
        .map(|(name, value)| (name.clone(), substitute(value)))
        .collect();
    let body = if spec.method.allows_body() {
        spec.body.as_deref().map(&mut substitute)
    } else {
        None
    };
    if missing.is_empty() {
        Ok(ResolvedRequest {
            method: spec.method,
            url,
            headers,
            body,
        })
    } else {
        Err(MissingVars(missing))
    }
}

pub fn send_in_background(
    request: ResolvedRequest,
    timeout: Duration,
    generation: u64,
    outcomes: Sender<Outcome>,
) {
    std::thread::spawn(move || {
        let result = send(&request, timeout, BODY_CAP);
        // The receiver is gone when the TUI already quit — nothing to do.
        let _ = outcomes.send(Outcome { generation, result });
    });
}

/// Blocking send. 4xx/5xx are *responses* here, never errors — this is
/// an API testing tool, a 500 is a result to inspect.
pub fn send(
    request: &ResolvedRequest,
    timeout: Duration,
    body_cap: usize,
) -> Result<ResponseData, ExecError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .max_redirects(5)
        .build()
        .into();
    let started = Instant::now();
    let body_bytes = request.body.as_deref().unwrap_or("").as_bytes();
    let call_result = match request.method {
        Method::Post => with_headers(agent.post(&request.url), &request.headers).send(body_bytes),
        Method::Put => with_headers(agent.put(&request.url), &request.headers).send(body_bytes),
        Method::Patch => with_headers(agent.patch(&request.url), &request.headers).send(body_bytes),
        Method::Get => with_headers(agent.get(&request.url), &request.headers).call(),
        Method::Delete => with_headers(agent.delete(&request.url), &request.headers).call(),
        Method::Head => with_headers(agent.head(&request.url), &request.headers).call(),
        Method::Options => with_headers(agent.options(&request.url), &request.headers).call(),
    };
    let mut response = call_result.map_err(|error| describe(error, timeout))?;

    let status = response.status();
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();
    // One byte past the cap distinguishes "exactly cap" from "cut off";
    // ureq's own `.limit()` hard-errors on oversize instead of truncating.
    let mut body = Vec::new();
    std::io::Read::take(response.body_mut().as_reader(), body_cap as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::TimedOut {
                ExecError::Timeout(timeout)
            } else {
                ExecError::Http(error.to_string())
            }
        })?;
    let truncated = body.len() > body_cap;
    body.truncate(body_cap);

    Ok(ResponseData {
        status: status.as_u16(),
        status_text: status.canonical_reason().unwrap_or_default().to_owned(),
        headers,
        body,
        truncated,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

fn with_headers<B>(
    mut builder: ureq::RequestBuilder<B>,
    headers: &[(String, String)],
) -> ureq::RequestBuilder<B> {
    for (name, value) in headers {
        builder = builder.header(name, value);
    }
    builder
}

fn describe(error: ureq::Error, timeout: Duration) -> ExecError {
    match error {
        ureq::Error::Timeout(_) => ExecError::Timeout(timeout),
        // ureq::Error is #[non_exhaustive]; everything else already
        // formats as a decent one-liner.
        other => ExecError::Http(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serves exactly one canned HTTP/1.1 response, then closes.
    fn one_shot_server(response: &'static str) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0u8; 4096];
                let _ = std::io::Read::read(&mut stream, &mut request);
                let _ = std::io::Write::write_all(&mut stream, response.as_bytes());
            }
        });
        format!("http://{addr}")
    }

    fn get(url: String) -> ResolvedRequest {
        ResolvedRequest {
            method: Method::Get,
            url,
            headers: Vec::new(),
            body: None,
        }
    }

    fn env(pairs: &[(&str, &str)]) -> Environment {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn get_returns_status_headers_and_body() -> Result<(), ExecError> {
        let url = one_shot_server(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\n\r\n{\"ok\":true}",
        );
        let response = send(&get(url), Duration::from_secs(5), BODY_CAP)?;
        assert_eq!(response.status, 200);
        assert_eq!(response.status_text, "OK");
        assert_eq!(response.body, b"{\"ok\":true}");
        assert!(!response.truncated);
        assert!(response
            .headers
            .iter()
            .any(|(name, value)| name == "content-type" && value == "application/json"));
        Ok(())
    }

    #[test]
    fn server_errors_are_responses_not_errors() -> Result<(), ExecError> {
        let url =
            one_shot_server("HTTP/1.1 500 Internal Server Error\r\ncontent-length: 5\r\n\r\noops!");
        let response = send(&get(url), Duration::from_secs(5), BODY_CAP)?;
        assert_eq!(response.status, 500);
        assert_eq!(response.body, b"oops!");
        Ok(())
    }

    #[test]
    fn oversized_bodies_are_capped_and_flagged() -> Result<(), ExecError> {
        let url = one_shot_server("HTTP/1.1 200 OK\r\ncontent-length: 12\r\n\r\n0123456789ab");
        let response = send(&get(url), Duration::from_secs(5), 8)?;
        assert_eq!(response.body, b"01234567");
        assert!(response.truncated);
        Ok(())
    }

    #[test]
    fn connection_refused_is_an_http_error() {
        // Port 1 on loopback: nothing listens there.
        let result = send(
            &get("http://127.0.0.1:1".into()),
            Duration::from_secs(5),
            BODY_CAP,
        );
        assert!(matches!(result, Err(ExecError::Http(_))), "{result:?}");
    }

    #[test]
    fn resolve_substitutes_url_headers_and_body() -> Result<(), MissingVars> {
        let spec = RequestSpec {
            method: Method::Post,
            url: "{{base_url}}/users".into(),
            headers: vec![("authorization".into(), "Bearer {{token}}".into())],
            body: Some("{\"env\": \"{{name}}\"}".into()),
            ..RequestSpec::default()
        };
        let resolved = resolve(
            &spec,
            &env(&[("base_url", "http://x"), ("token", "t1"), ("name", "dev")]),
        )?;
        assert_eq!(resolved.url, "http://x/users");
        assert_eq!(resolved.headers[0].1, "Bearer t1");
        assert_eq!(resolved.body.as_deref(), Some("{\"env\": \"dev\"}"));
        Ok(())
    }

    #[test]
    fn resolve_collects_missing_vars_from_every_field() {
        let spec = RequestSpec {
            method: Method::Post,
            url: "{{base_url}}/users".into(),
            headers: vec![("authorization".into(), "Bearer {{token}}".into())],
            body: Some("{{payload}}".into()),
            ..RequestSpec::default()
        };
        assert_eq!(
            resolve(&spec, &Environment::new()),
            Err(MissingVars(vec![
                "base_url".into(),
                "token".into(),
                "payload".into()
            ]))
        );
    }

    #[test]
    fn resolve_drops_the_body_for_bodyless_methods() -> Result<(), MissingVars> {
        let spec = RequestSpec {
            method: Method::Get,
            url: "http://x".into(),
            body: Some("ignored — and {{unresolved}} in it doesn't block".into()),
            ..RequestSpec::default()
        };
        assert_eq!(resolve(&spec, &Environment::new())?.body, None);
        Ok(())
    }
}
