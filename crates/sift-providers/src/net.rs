//! Small blocking HTTP helper used only from background worker threads (never on the search
//! path). Time-boxed, no cookies, no identifiers, explicit `Sift/<version>` UA.

use std::time::Duration;

use serde_json::Value;

#[derive(Clone)]
pub struct HttpClient {
    agent: ureq::Agent,
}

impl Default for HttpClient {
    fn default() -> Self {
        Self::new(Duration::from_secs(4))
    }
}

impl HttpClient {
    pub fn new(timeout: Duration) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(3))
            .timeout(timeout)
            .user_agent(concat!("Sift/", env!("CARGO_PKG_VERSION")))
            .build();
        Self { agent }
    }

    pub fn get_text(&self, url: &str) -> Result<String, String> {
        let response = self
            .agent
            .get(url)
            .set("Accept", "application/json, text/plain, */*")
            .set("Accept-Language", "en-US,en;q=0.8")
            .call()
            .map_err(|err| format!("request to {url} failed: {err}"))?;
        response
            .into_string()
            .map_err(|err| format!("reading response from {url} failed: {err}"))
    }

    pub fn get_json(&self, url: &str) -> Result<Value, String> {
        let text = self.get_text(url)?;
        serde_json::from_str(&text).map_err(|err| format!("invalid JSON from {url}: {err}"))
    }
}
