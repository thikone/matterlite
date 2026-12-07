// SPDX-License-Identifier: AGPL-3.0-only

//! The Sense worker's language-model calls (MatterLite-Sense.md §10.1): a thread of their
//! own, so a slow local model never holds up the analysis. The worker sends one question at
//! a time ([`LlmJob`]); the answer, or why there is none, comes back as
//! [`Request::LlmAnswer`]. Neither the chat text nor the API key is ever logged.

use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mm_sense::llm::{self, Answer, Endpoint, Prompt};

use crate::sense::Request;

/// A local model can take minutes on a big batch; the answers' caps keep it bounded.
const TIMEOUT: Duration = Duration::from_secs(600);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// One question for the endpoint.
pub(crate) struct LlmJob {
    pub key: String,
    pub endpoint: Endpoint,
    pub prompt: Prompt,
}

/// The thread that asks.
pub(crate) struct LlmClient {
    jobs: Option<Sender<LlmJob>>,
    thread: Option<JoinHandle<()>>,
}

impl LlmClient {
    /// Answers go to `replies` (the Sense worker's requests).
    pub(crate) fn start(replies: Sender<Request>) -> LlmClient {
        let (jobs, receiver) = mpsc::channel::<LlmJob>();
        let thread = std::thread::Builder::new()
            .name("sense-llm".into())
            .spawn(move || {
                let client = match reqwest::blocking::Client::builder()
                    .connect_timeout(CONNECT_TIMEOUT)
                    .timeout(TIMEOUT)
                    .user_agent(concat!("MatterLite/", env!("CARGO_PKG_VERSION")))
                    .build()
                {
                    Ok(client) => client,
                    Err(error) => {
                        log::error!("sense: language model client: {error}");
                        return;
                    }
                };
                for job in receiver {
                    let started = Instant::now();
                    let result = ask(&client, &job.endpoint, &job.prompt);
                    match &result {
                        Ok(answer) => log::debug!(
                            "sense: {:?} answered by {} in {:?} ({} + {} tokens)",
                            job.prompt.task,
                            job.endpoint.model_id(),
                            started.elapsed(),
                            answer.tokens_in,
                            answer.tokens_out
                        ),
                        Err(error) => log::warn!(
                            "sense: {} gave no answer ({error})",
                            job.endpoint.model_id()
                        ),
                    }
                    let reply = Request::LlmAnswer {
                        key: job.key,
                        model: job.endpoint.model_id(),
                        result,
                    };
                    if replies.send(reply).is_err() {
                        return;
                    }
                }
            })
            .map_err(|error| log::error!("sense-llm thread: {error}"))
            .ok();
        LlmClient {
            jobs: Some(jobs),
            thread,
        }
    }

    pub(crate) fn send(&self, job: LlmJob) -> bool {
        self.jobs
            .as_ref()
            .is_some_and(|jobs| jobs.send(job).is_ok())
    }
}

impl Drop for LlmClient {
    /// Closes the queue; a question in progress isn't waited for (its answer has nowhere to
    /// go), so stopping never waits on a slow model.
    fn drop(&mut self) {
        self.jobs.take();
        self.thread.take();
    }
}

/// Sends the question and reads the answer. Errors say what went wrong without the
/// response's text, which may quote the question.
fn ask(
    client: &reqwest::blocking::Client,
    endpoint: &Endpoint,
    prompt: &Prompt,
) -> Result<Answer, String> {
    let request = llm::request(endpoint, prompt);
    let mut builder = client.post(&request.url);
    for (name, value) in &request.headers {
        builder = builder.header(name, value);
    }
    let response = builder
        .body(request.body.to_string())
        .send()
        .map_err(|error| {
            if error.is_timeout() {
                "timed out".to_owned()
            } else if error.is_connect() {
                "can't connect".to_owned()
            } else {
                "request failed".to_owned()
            }
        })?;
    let status = response.status();
    let body: serde_json::Value = response
        .json()
        .map_err(|_| format!("HTTP {status}, not JSON"))?;
    if !status.is_success() {
        // The error's type ("not_found_error", "invalid_request_error"), not its message.
        let kind = body["error"]["type"]
            .as_str()
            .or_else(|| body["error"]["code"].as_str())
            .unwrap_or_default();
        return Err(format!("HTTP {} {kind}", status.as_u16()).trim().to_owned());
    }
    llm::parse_response(endpoint.protocol, &body).map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "sense_llm_tests.rs"]
mod tests;
