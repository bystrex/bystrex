//! Getting a certificate from an ACME service with the HTTP-01 check: the
//! service asks `http://<domain>/.well-known/acme-challenge/<token>` and the
//! HTTP listener answers from [`Challenges`].

use std::collections::HashMap;
use std::path::Path;
use std::sync::RwLock;
use std::time::{Duration, SystemTime};

use bystrex_core::https::HttpsConfig;
use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, ChallengeType, Identifier, NewAccount,
    NewOrder, OrderStatus, RetryPolicy,
};

use super::store::{self, ACCOUNT, CERT, KEY};

/// A certificate is renewed this long before it expires.
pub const RENEW_BEFORE: Duration = Duration::from_secs(30 * 24 * 3600);

#[derive(Debug, thiserror::Error)]
pub enum AcmeError {
    #[error("ACME: {0}")]
    Acme(#[from] instant_acme::Error),
    #[error("ACME files: {0}")]
    Io(#[from] std::io::Error),
    #[error("ACME: {0}")]
    Other(String),
}

/// Pending HTTP-01 answers: token → key authorization.
#[derive(Debug, Default)]
pub struct Challenges(RwLock<HashMap<String, String>>);

impl Challenges {
    pub fn get(&self, token: &str) -> Option<String> {
        self.0.read().ok()?.get(token).cloned()
    }

    fn set(&self, token: String, answer: String) {
        if let Ok(mut map) = self.0.write() {
            map.insert(token, answer);
        }
    }

    fn clear(&self) {
        if let Ok(mut map) = self.0.write() {
            map.clear();
        }
    }
}

/// Whether the saved certificate is missing, does not cover the domains or
/// expires within [`RENEW_BEFORE`].
pub fn due(config: &HttpsConfig, dir: &Path, now: SystemTime) -> bool {
    let Ok(chain) = std::fs::read_to_string(dir.join(CERT)) else {
        return true;
    };
    let Some((names, expires)) = store::leaf_info(&chain) else {
        return true;
    };
    let covered = config.domains.iter().all(|d| names.contains(d));
    !covered || expires <= now + RENEW_BEFORE
}

async fn account(config: &HttpsConfig, dir: &Path) -> Result<Account, AcmeError> {
    let builder = || match &config.ca_root {
        Some(root) => Account::builder_with_root(root),
        None => Account::builder(),
    };
    let path = dir.join(ACCOUNT);
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(credentials) = serde_json::from_str::<AccountCredentials>(&text) {
            return Ok(builder()?.from_credentials(credentials).await?);
        }
    }
    let contact = config.email.as_ref().map(|e| format!("mailto:{e}"));
    let contacts: Vec<&str> = contact.iter().map(String::as_str).collect();
    let (account, credentials) = builder()?
        .create(
            &NewAccount {
                contact: &contacts,
                terms_of_service_agreed: true,
                only_return_existing: false,
            },
            config.directory().to_owned(),
            None,
        )
        .await?;
    let text = serde_json::to_vec(&credentials).map_err(|e| AcmeError::Other(e.to_string()))?;
    store::write_secret(&path, &text)?;
    Ok(account)
}

/// Orders a certificate for the configured domains and saves it with its key.
pub async fn obtain(
    config: &HttpsConfig,
    dir: &Path,
    challenges: &Challenges,
) -> Result<(), AcmeError> {
    let names: Vec<Identifier> = config
        .domains
        .iter()
        .map(|d| Identifier::Dns(d.clone()))
        .collect();
    if names.is_empty() {
        return Err(AcmeError::Other("no domains in [https]".into()));
    }
    let account = account(config, dir).await?;
    let mut order = account.new_order(&NewOrder::new(&names)).await?;
    let result = async {
        let mut authorizations = order.authorizations();
        while let Some(authz) = authorizations.next().await {
            let mut authz = authz?;
            if authz.status == AuthorizationStatus::Valid {
                continue;
            }
            let mut challenge = authz
                .challenge(ChallengeType::Http01)
                .ok_or_else(|| AcmeError::Other("the service offers no HTTP-01 check".into()))?;
            let answer = challenge.key_authorization().as_str().to_owned();
            challenges.set(challenge.token.clone(), answer);
            challenge.set_ready().await?;
        }
        let retries = RetryPolicy::default();
        let status = order.poll_ready(&retries).await?;
        if status != OrderStatus::Ready {
            return Err(AcmeError::Other(format!("order status {status:?}")));
        }
        let key = order.finalize().await?;
        let chain = order.poll_certificate(&retries).await?;
        Ok((chain, key))
    }
    .await;
    challenges.clear();
    let (chain, key) = result?;
    if store::certified(&chain, &key).is_none() {
        return Err(AcmeError::Other(
            "the service returned an unusable certificate".into(),
        ));
    }
    store::write_secret(&dir.join(KEY), key.as_bytes())?;
    store::write_secret(&dir.join(CERT), chain.as_bytes())?;
    Ok(())
}
