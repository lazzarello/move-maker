use anyhow::{Result, anyhow, ensure};
use chrono::{DateTime, TimeZone, Utc};
use chrono_tz::America::New_York;
use etrade::Store;
use secstr::SecUtf8;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

const NAMESPACE: &str = "move-maker";
const CACHE_KEY: &str = "production-etrade-session";
const ETRADE_NAMESPACE: &str = "etrade";
const IDLE_SECONDS: i64 = 2 * 60 * 60;

#[derive(Serialize, Deserialize)]
struct CachedSession {
    api_key: String,
    api_secret: String,
    token: Option<CachedToken>,
}

#[derive(Serialize, Deserialize)]
struct CachedToken {
    key: String,
    secret: String,
    authorized_at: i64,
    expires_at: i64,
    last_used: i64,
}

fn validate_secret(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty() && value.chars().all(|c| c.is_ascii_graphic()),
        "Missing or invalid authentication credentials; values must be printable non-space ASCII."
    );
    Ok(())
}

fn midnight_eastern(timestamp: i64) -> Result<i64> {
    let time = DateTime::<Utc>::from_timestamp(timestamp, 0)
        .ok_or_else(|| anyhow!("Invalid session timestamp."))?;
    let tomorrow = time
        .with_timezone(&New_York)
        .date_naive()
        .succ_opt()
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .ok_or_else(|| anyhow!("Invalid session expiry."))?;
    Ok(New_York
        .from_local_datetime(&tomorrow)
        .single()
        .ok_or_else(|| anyhow!("Invalid session expiry."))?
        .timestamp())
}

impl CachedToken {
    fn validate(&self) -> Result<()> {
        validate_secret(&self.key)?;
        validate_secret(&self.secret)?;
        ensure!(
            self.expires_at == midnight_eastern(self.authorized_at)?
                && self.authorized_at <= self.last_used
                && self.last_used < self.expires_at,
            "Invalid saved session lifetime; remove the Move Maker session from your OS keychain."
        );
        Ok(())
    }

    fn usable(&self, now: i64) -> bool {
        now >= self.last_used
            && now < self.expires_at
            && now.saturating_sub(self.last_used) < IDLE_SECONDS
    }
}

impl CachedSession {
    async fn restore(&mut self, now: i64) -> Result<SessionStore> {
        validate_secret(&self.api_key)?;
        validate_secret(&self.api_secret)?;
        if let Some(token) = &self.token {
            token.validate()?;
            if !token.usable(now) {
                self.token = None;
            }
        }
        let store = SessionStore::default();
        store
            .put(ETRADE_NAMESPACE, "apikey", self.api_key.as_str())
            .await?;
        store
            .put(ETRADE_NAMESPACE, "secret", self.api_secret.as_str())
            .await?;
        if let Some(token) = &self.token {
            store
                .put(ETRADE_NAMESPACE, "access_token_key", token.key.as_str())
                .await?;
            store
                .put(
                    ETRADE_NAMESPACE,
                    "access_token_secret",
                    token.secret.as_str(),
                )
                .await?;
        }
        // Restoring an existing token must not reset its authorization date.
        *store.authorized_at.lock().unwrap() = None;
        Ok(store)
    }

    async fn record_success(&mut self, store: &SessionStore, now: i64) -> Result<()> {
        let key = store
            .get(ETRADE_NAMESPACE, "access_token_key")
            .await?
            .ok_or_else(|| anyhow!("E-Trade session has no access token."))?;
        let secret = store
            .get(ETRADE_NAMESPACE, "access_token_secret")
            .await?
            .ok_or_else(|| anyhow!("E-Trade session has no access secret."))?;
        let authorized_at = *store.authorized_at.lock().unwrap();
        let mut token = match (authorized_at, self.token.take()) {
            (Some(authorized_at), _) => CachedToken {
                key: key.unsecure().to_owned(),
                secret: secret.unsecure().to_owned(),
                authorized_at,
                expires_at: midnight_eastern(authorized_at)?,
                last_used: authorized_at,
            },
            (None, Some(token))
                if token.key == key.unsecure() && token.secret == secret.unsecure() =>
            {
                token
            }
            _ => {
                return Err(anyhow!(
                    "Missing session authorization time; authorize again."
                ));
            }
        };
        if now >= token.last_used && now < token.expires_at {
            token.last_used = now;
            token.validate()?;
            self.token = Some(token);
        }
        Ok(())
    }
}

// Clone the crate's in-memory store so we can persist its completed OAuth session.
#[derive(Clone, Default)]
pub struct SessionStore {
    memory: Arc<etrade::Memstore>,
    authorized_at: Arc<Mutex<Option<i64>>>,
}

#[async_trait::async_trait]
impl Store for SessionStore {
    async fn put(
        &self,
        namespace: impl Into<String> + Send,
        key: impl Into<String> + Send,
        value: impl Into<SecUtf8> + Send,
    ) -> Result<()> {
        let key = key.into();
        self.memory.put(namespace, key.as_str(), value).await?;
        if key == "access_token_secret" {
            *self.authorized_at.lock().unwrap() = Some(Utc::now().timestamp());
        }
        Ok(())
    }

    async fn get(
        &self,
        namespace: impl AsRef<str> + Send,
        key: impl AsRef<str> + Send,
    ) -> Result<Option<SecUtf8>> {
        self.memory.get(namespace, key).await
    }

    async fn del(
        &self,
        namespace: impl AsRef<str> + Send,
        key: impl AsRef<str> + Send,
    ) -> Result<()> {
        self.memory.del(namespace, key).await
    }
}

async fn load_cache(store: &impl Store) -> Result<Option<CachedSession>> {
    let saved = store
        .get(NAMESPACE, CACHE_KEY)
        .await
        .map_err(|_| storage_error())?;
    saved
        .map(|value| {
            serde_json::from_str(value.unsecure()).map_err(|_| {
                anyhow!(
                    "Invalid saved E-Trade session; remove the Move Maker session from your OS keychain."
                )
            })
        })
        .transpose()
}

async fn save_cache(store: &impl Store, cache: &CachedSession) -> Result<()> {
    let serialized = serde_json::to_string(cache)
        .map_err(|_| anyhow!("Could not encode the E-Trade session."))?;
    store
        .put(NAMESPACE, CACHE_KEY, serialized)
        .await
        .map_err(|_| storage_error())
}

fn storage_error() -> anyhow::Error {
    anyhow!(
        "Could not access the OS keychain. Unlock your login keychain and ensure the desktop secret service is running (Linux). No plaintext fallback is used."
    )
}

fn environment_credentials(
    key: Option<&str>,
    secret: Option<&str>,
) -> Result<Option<(String, String)>> {
    match (key, secret) {
        (None, None) => Ok(None),
        (Some(key), Some(secret)) => {
            validate_secret(key)?;
            validate_secret(secret)?;
            Ok(Some((key.to_owned(), secret.to_owned())))
        }
        _ => Err(anyhow!(
            "Set both ETRADE_API_KEY and ETRADE_API_SECRET, or unset both."
        )),
    }
}

fn credentials(
    saved: Option<CachedSession>,
    from_environment: impl FnOnce() -> Result<Option<(String, String)>>,
    from_prompt: impl FnOnce() -> Result<(String, String)>,
) -> Result<CachedSession> {
    if let Some(saved) = saved {
        return Ok(saved);
    }
    let (api_key, api_secret) = match from_environment()? {
        Some(pair) => pair,
        None => from_prompt()?,
    };
    validate_secret(&api_key)?;
    validate_secret(&api_secret)?;
    Ok(CachedSession {
        api_key,
        api_secret,
        token: None,
    })
}

pub struct Authentication {
    pub session: etrade::Session<SessionStore>,
    memory: SessionStore,
    secure: etrade::KeychainStore,
    cache: CachedSession,
}

pub async fn authenticate() -> Result<Authentication> {
    let secure = etrade::KeychainStore::new()
        .await
        .map_err(|_| storage_error())?;
    let mut cache = credentials(
        load_cache(&secure).await?,
        || {
            let variable = |name| match std::env::var(name) {
                Ok(value) => Ok(Some(value)),
                Err(std::env::VarError::NotPresent) => Ok(None),
                Err(_) => Err(anyhow!(
                    "Invalid authentication environment variable encoding."
                )),
            };
            let key = variable("ETRADE_API_KEY")?;
            let secret = variable("ETRADE_API_SECRET")?;
            environment_credentials(key.as_deref(), secret.as_deref())
        },
        || {
            Ok((
                crate::quote::prompt("Production E-Trade API key: ")?,
                crate::quote::prompt("Production E-Trade API secret (hidden): ")?,
            ))
        },
    )?;
    let memory = cache.restore(Utc::now().timestamp()).await?;
    // Save credentials even if browser authorization or the subsequent quote fails.
    save_cache(&secure, &cache).await?;
    let session = etrade::Session::new(etrade::Mode::Live, memory.clone());
    Ok(Authentication {
        session,
        memory,
        secure,
        cache,
    })
}

impl Authentication {
    pub async fn record_success(&mut self) -> Result<()> {
        self.cache
            .record_success(&self.memory, Utc::now().timestamp())
            .await?;
        save_cache(&self.secure, &self.cache).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(value: &str) -> i64 {
        DateTime::parse_from_rfc3339(value).unwrap().timestamp()
    }

    fn cached() -> CachedSession {
        let now = time("2026-07-01T12:00:00Z");
        CachedSession {
            api_key: "test-key".into(),
            api_secret: "test-secret".into(),
            token: Some(CachedToken {
                key: "test-token".into(),
                secret: "test-token-secret".into(),
                authorized_at: now,
                expires_at: midnight_eastern(now).unwrap(),
                last_used: now,
            }),
        }
    }

    #[test]
    fn expiry_is_next_eastern_midnight_including_dst_changes() {
        for (authorized, expires) in [
            ("2026-01-01T12:00:00Z", "2026-01-02T05:00:00Z"),
            ("2026-07-01T12:00:00Z", "2026-07-02T04:00:00Z"),
            ("2026-03-08T05:00:00Z", "2026-03-09T04:00:00Z"),
            ("2026-11-01T04:00:00Z", "2026-11-02T05:00:00Z"),
            ("2026-07-02T03:59:59Z", "2026-07-02T04:00:00Z"),
            ("2026-07-02T04:00:00Z", "2026-07-03T04:00:00Z"),
        ] {
            assert_eq!(midnight_eastern(time(authorized)).unwrap(), time(expires));
        }
        assert!(midnight_eastern(i64::MAX).is_err());
    }

    #[test]
    fn tokens_stop_at_midnight_two_hours_idle_or_clock_rollback() {
        let cache = cached();
        let token = cache.token.unwrap();
        assert!(token.usable(token.last_used));
        assert!(token.usable(token.last_used + IDLE_SECONDS - 1));
        assert!(!token.usable(token.last_used + IDLE_SECONDS));
        assert!(!token.usable(token.last_used - 1));
        let recent = CachedToken {
            last_used: token.expires_at - 1,
            ..token
        };
        assert!(recent.usable(recent.expires_at - 1));
        assert!(!recent.usable(recent.expires_at));
    }

    #[tokio::test]
    async fn session_round_trips_and_restores_both_token_parts() {
        let secure = etrade::Memstore::new();
        assert!(load_cache(&secure).await.unwrap().is_none());
        save_cache(&secure, &cached()).await.unwrap();
        let mut cache = load_cache(&secure).await.unwrap().unwrap();
        let now = cache.token.as_ref().unwrap().last_used + 60;
        let memory = cache.restore(now).await.unwrap();
        for (field, expected) in [
            ("apikey", "test-key"),
            ("secret", "test-secret"),
            ("access_token_key", "test-token"),
            ("access_token_secret", "test-token-secret"),
        ] {
            assert_eq!(
                memory
                    .get(ETRADE_NAMESPACE, field)
                    .await
                    .unwrap()
                    .unwrap()
                    .unsecure(),
                expected
            );
        }
        let expires_at = cache.token.as_ref().unwrap().expires_at;
        cache.record_success(&memory, now).await.unwrap();
        save_cache(&secure, &cache).await.unwrap();
        let token = load_cache(&secure).await.unwrap().unwrap().token.unwrap();
        assert_eq!(token.last_used, now);
        assert_eq!(token.expires_at, expires_at);
    }

    #[tokio::test]
    async fn stale_sessions_discard_tokens_but_retain_api_credentials() {
        for now in [
            time("2026-07-01T14:00:00Z"),
            time("2026-07-02T04:00:00Z"),
            time("2026-07-01T11:59:59Z"),
        ] {
            let mut cache = cached();
            let memory = cache.restore(now).await.unwrap();
            assert!(cache.token.is_none());
            assert!(
                memory
                    .get(ETRADE_NAMESPACE, "access_token_key")
                    .await
                    .unwrap()
                    .is_none()
            );
            assert_eq!(
                memory
                    .get(ETRADE_NAMESPACE, "apikey")
                    .await
                    .unwrap()
                    .unwrap()
                    .unsecure(),
                "test-key"
            );
        }
    }

    #[tokio::test]
    async fn newly_issued_tokens_are_saved_with_their_original_deadline() {
        let mut cache = cached();
        cache.token = None;
        let memory = cache.restore(Utc::now().timestamp()).await.unwrap();
        memory
            .put(ETRADE_NAMESPACE, "access_token_key", "new-token")
            .await
            .unwrap();
        memory
            .put(ETRADE_NAMESPACE, "access_token_secret", "new-secret")
            .await
            .unwrap();
        let issued = memory.authorized_at.lock().unwrap().unwrap();
        cache.record_success(&memory, issued).await.unwrap();
        let token = cache.token.as_ref().unwrap();
        assert_eq!(token.key, "new-token");
        assert_eq!(token.authorized_at, issued);
        assert_eq!(token.expires_at, midnight_eastern(issued).unwrap());
    }

    #[test]
    fn credentials_prefer_saved_then_environment_then_prompts() {
        let saved = credentials(
            Some(cached()),
            || panic!("must not read environment"),
            || panic!("must not prompt"),
        )
        .unwrap();
        assert_eq!(saved.api_key, "test-key");
        let environment = credentials(
            None,
            || environment_credentials(Some("env-key"), Some("env-secret")),
            || panic!("must not prompt"),
        )
        .unwrap();
        assert_eq!(environment.api_key, "env-key");
        let prompted = credentials(
            None,
            || Ok(None),
            || Ok(("prompt-key".into(), "prompt-secret".into())),
        )
        .unwrap();
        assert_eq!(prompted.api_key, "prompt-key");
    }

    #[test]
    fn environment_credentials_reject_partial_empty_and_invalid_pairs_without_leaks() {
        assert!(environment_credentials(None, None).unwrap().is_none());
        for (key, secret) in [
            (Some("sensitive-value"), None),
            (None, Some("sensitive-value")),
            (Some(""), Some("sensitive-value")),
            (Some("sensitive-value"), Some("")),
            (Some("sensitive-value"), Some("bad secret")),
        ] {
            let error = environment_credentials(key, secret)
                .unwrap_err()
                .to_string();
            assert!(!error.contains("sensitive-value"));
        }
    }

    struct UnavailableStore;

    #[async_trait::async_trait]
    impl Store for UnavailableStore {
        async fn put(
            &self,
            _: impl Into<String> + Send,
            _: impl Into<String> + Send,
            _: impl Into<SecUtf8> + Send,
        ) -> Result<()> {
            Err(anyhow!("sensitive storage details"))
        }

        async fn get(
            &self,
            _: impl AsRef<str> + Send,
            _: impl AsRef<str> + Send,
        ) -> Result<Option<SecUtf8>> {
            Err(anyhow!("sensitive storage details"))
        }

        async fn del(&self, _: impl AsRef<str> + Send, _: impl AsRef<str> + Send) -> Result<()> {
            Err(anyhow!("sensitive storage details"))
        }
    }

    #[tokio::test]
    async fn unavailable_storage_fails_safely_without_plaintext_fallback() {
        let read_error = load_cache(&UnavailableStore).await.err().unwrap();
        let write_error = save_cache(&UnavailableStore, &cached()).await.unwrap_err();
        for error in [read_error, write_error] {
            assert!(error.to_string().contains("OS keychain"));
            assert!(!error.to_string().contains("sensitive storage details"));
        }
    }

    #[tokio::test]
    async fn invalid_cache_fails_without_exposing_values() {
        let secure = etrade::Memstore::new();
        secure
            .put(NAMESPACE, CACHE_KEY, "sensitive-invalid-json")
            .await
            .unwrap();
        let error = load_cache(&secure).await.err().unwrap().to_string();
        assert!(!error.contains("sensitive-invalid-json"));
        let mut cache = cached();
        cache.token.as_mut().unwrap().expires_at += 86400;
        assert!(cache.restore(time("2026-07-01T12:00:00Z")).await.is_err());
        let mut cache = cached();
        cache.api_secret = "".into();
        assert!(cache.restore(time("2026-07-01T12:00:00Z")).await.is_err());
    }
}
