//! A Google Play purchase handed to the server (`play-verify`), which asks Google about it and
//! puts the account on the plan it pays for. The app hands every purchase it holds after buying,
//! after signing in and once a day; the server checks again on its own after that.
//!
//! The purchase token goes to the service only, never into a log or an error.

use iamb_sync::http::Project;
use serde_json::{Value, json};

use crate::{SyncAgent, SyncError, first_words, http};

/// What the server made of a purchase.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlayClaim {
    /// The account is on Merino (the purchase pays for it, or another one does).
    pub merino: bool,
    /// When this purchase's Merino ends unless it renews (ms since 1970), if it gives Merino.
    pub ends_at: Option<i64>,
}

// UniFFI hands strings over owned.
#[allow(clippy::needless_pass_by_value)]
#[uniffi::export]
impl SyncAgent {
    /// Hands a Play purchase of `product` to the server, for the account signed in here.
    ///
    /// # Errors
    /// [`SyncError::NotConfigured`], [`SyncError::SignedOut`], [`SyncError::SessionEnded`],
    /// [`SyncError::Network`] (no answer, or Google did not answer the server),
    /// [`SyncError::Stopped`] with `taken` (another account holds this purchase), `invalid` (not a
    /// purchase Google knows, or not of this product) or `not_configured` (the server has no
    /// access to Google Play yet), and [`SyncError::Failed`].
    pub fn claim_play_purchase(
        &self,
        product: String,
        token: String,
    ) -> Result<PlayClaim, SyncError> {
        let project = self.project.clone().ok_or(SyncError::NotConfigured)?;
        let tokens = self.fresh_tokens(60)?;
        claim(&project, &tokens.access_token, &product, &token)
    }
}

fn claim(
    project: &Project,
    access: &str,
    product: &str,
    token: &str,
) -> Result<PlayClaim, SyncError> {
    let url = format!(
        "{}/functions/v1/play-verify",
        project.url.trim_end_matches('/')
    );
    let body = json!({ "purchase_token": token, "product": product }).to_string();
    let mut resp = http()?
        .post(&url)
        .header("apikey", &project.public_key)
        .header("Authorization", &format!("Bearer {access}"))
        .header("Content-Type", "application/json")
        .send(body)
        .map_err(|e| SyncError::Network(first_words(&e.to_string())))?;
    let status = resp.status().as_u16();
    let answer: Value = resp
        .body_mut()
        .read_to_string()
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    answer_of(status, &answer)
}

/// The function's answer, as the app sees it.
fn answer_of(status: u16, answer: &Value) -> Result<PlayClaim, SyncError> {
    match answer.get("error").and_then(Value::as_str) {
        None if status == 200 => Ok(PlayClaim {
            merino: answer.get("plan").and_then(Value::as_str) == Some("merino"),
            ends_at: answer.get("ends_at").and_then(Value::as_i64),
        }),
        Some(code @ ("taken" | "invalid" | "not_configured")) => {
            Err(SyncError::Stopped(code.to_owned()))
        }
        Some("session_refused") => Err(SyncError::SessionEnded),
        _ if status == 401 => Err(SyncError::SessionEnded),
        _ if status == 429 => Err(SyncError::RateLimited),
        _ if status >= 500 || status == 0 => Err(SyncError::Network(format!("status {status}"))),
        Some(other) => Err(SyncError::Failed(first_words(other))),
        None => Err(SyncError::Failed(format!("status {status}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_become_claims_or_reasons() {
        let ok = answer_of(
            200,
            &json!({"error": null, "plan": "merino", "ends_at": 1_800_000_000_000_i64}),
        )
        .expect("claimed");
        assert_eq!(
            ok,
            PlayClaim {
                merino: true,
                ends_at: Some(1_800_000_000_000)
            }
        );
        let lapsed =
            answer_of(200, &json!({"error": null, "plan": null, "ends_at": null})).expect("lapsed");
        assert!(!lapsed.merino);
        assert!(
            matches!(answer_of(409, &json!({"error": "taken"})), Err(SyncError::Stopped(c)) if c == "taken")
        );
        assert!(
            matches!(answer_of(400, &json!({"error": "invalid"})), Err(SyncError::Stopped(c)) if c == "invalid")
        );
        assert!(matches!(
            answer_of(401, &json!({"error": "session_refused"})),
            Err(SyncError::SessionEnded)
        ));
        assert!(matches!(
            answer_of(502, &json!({"error": "google"})),
            Err(SyncError::Network(_))
        ));
        assert!(matches!(
            answer_of(503, &Value::Null),
            Err(SyncError::Network(_))
        ));
    }

    #[test]
    fn a_round_without_a_plan_says_so() {
        assert_eq!(
            crate::problem_code(&SyncError::Stopped("Plan".into())),
            "plan"
        );
        assert_eq!(
            crate::problem_code(&SyncError::Stopped("Revoked".into())),
            "stopped"
        );
    }

    #[test]
    fn the_purchase_goes_to_the_function_with_the_access_token() {
        let (url, server) =
            crate::tests::answer_once(r#"{"error":null,"plan":"merino","ends_at":1800000000000}"#);
        let project = Project {
            url,
            public_key: "public".into(),
        };
        let claim = claim(&project, "access.jwt", "merino", "tok.en").expect("claimed");
        assert!(claim.merino);
        let asked = server.join().expect("server");
        assert!(
            asked.starts_with("POST /functions/v1/play-verify "),
            "{asked}"
        );
        let lower = asked.to_ascii_lowercase();
        assert!(
            lower.contains("authorization: bearer access.jwt"),
            "{asked}"
        );
        assert!(lower.contains("apikey: public"), "{asked}");
        assert!(asked.contains(r#""purchase_token":"tok.en""#), "{asked}");
        assert!(asked.contains(r#""product":"merino""#), "{asked}");
    }
}
