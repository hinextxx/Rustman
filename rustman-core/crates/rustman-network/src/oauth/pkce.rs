//! One-shot IPv4 loopback redirect for explicit native-browser authorization.
use super::*;
use axum::{
    Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    routing::get,
};
use oauth2::{
    AuthUrl, AuthorizationCode, CsrfToken, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl,
};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};

pub(super) struct CodeGrant {
    pub code: AuthorizationCode,
    pub verifier: PkceCodeVerifier,
    pub redirect: RedirectUrl,
}
struct Callback {
    state: CsrfToken,
    authority: String,
    sender: Mutex<Option<oneshot::Sender<Result<AuthorizationCode, OAuthError>>>>,
}

pub(super) async fn authorize(
    config: &OAuthConfig,
    browser: &dyn OAuthBrowser,
) -> Result<CodeGrant, OAuthError> {
    validate_endpoint(&config.authorization_url)?;
    let auth =
        url::Url::parse(&config.authorization_url).map_err(|_| OAuthError::InvalidConfiguration)?;
    if auth.query_pairs().any(|(name, _)| {
        [
            "state",
            "client_id",
            "redirect_uri",
            "response_type",
            "code_challenge",
            "code_challenge_method",
            "scope",
        ]
        .contains(&name.as_ref())
    }) {
        return Err(OAuthError::InvalidConfiguration);
    }
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|_| OAuthError::Transport)?;
    let address = listener.local_addr().map_err(|_| OAuthError::Transport)?;
    let redirect = RedirectUrl::new(format!("http://{address}/oauth/callback"))
        .map_err(|_| OAuthError::InvalidConfiguration)?;
    let client = BasicClient::new(ClientId::new(config.client_id.clone()))
        .set_auth_uri(
            AuthUrl::new(config.authorization_url.clone())
                .map_err(|_| OAuthError::InvalidConfiguration)?,
        )
        .set_redirect_uri(redirect.clone());
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let (url, state) = client
        .authorize_url(CsrfToken::new_random)
        .add_scopes(
            config
                .scopes
                .split_whitespace()
                .map(|s| Scope::new(s.to_string())),
        )
        .set_pkce_challenge(challenge)
        .url();
    let (sender, receiver) = oneshot::channel();
    let callback = Arc::new(Callback {
        state,
        authority: address.to_string(),
        sender: Mutex::new(Some(sender)),
    });
    let router = Router::new()
        .route("/oauth/callback", get(receive))
        .with_state(callback);
    let stop = CancellationToken::new();
    let shutdown = stop.clone();
    let mut task = AbortOnDropHandle::new(tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
    }));
    browser
        .open(OAuthBrowserLaunch::new(url.to_string()))
        .await?;
    let code = receiver.await.map_err(|_| OAuthError::Transport)?;
    stop.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(1), &mut task).await;
    Ok(CodeGrant {
        code: code?,
        verifier,
        redirect,
    })
}

async fn receive(
    State(callback): State<Arc<Callback>>,
    headers: HeaderMap,
    Query(pairs): Query<Vec<(String, String)>>,
) -> (StatusCode, [(&'static str, &'static str); 3], &'static str) {
    let response = |status, message| {
        (
            status,
            [
                ("Cache-Control", "no-store"),
                ("Referrer-Policy", "no-referrer"),
                ("Content-Security-Policy", "default-src 'none'"),
            ],
            message,
        )
    };
    if headers.get("host").and_then(|v| v.to_str().ok()) != Some(callback.authority.as_str())
        || pairs.len() > 16
        || pairs
            .iter()
            .any(|(key, value)| key.len() > 128 || value.len() > 4096)
    {
        return response(StatusCode::BAD_REQUEST, "Invalid OAuth callback");
    }
    let one = |name: &str| {
        let values = pairs
            .iter()
            .filter(|(key, _)| key == name)
            .collect::<Vec<_>>();
        if values.len() == 1 {
            Some(values[0].1.as_str())
        } else {
            None
        }
    };
    let Some(state) = one("state") else {
        return response(StatusCode::BAD_REQUEST, "Invalid OAuth state");
    };
    if CsrfToken::new(state.to_string()) != callback.state {
        return response(StatusCode::BAD_REQUEST, "Invalid OAuth state");
    }
    let result = match (one("code"), one("error")) {
        (Some(code), None) if !code.is_empty() && !pairs.iter().any(|(key, _)| key == "error") => {
            Ok(AuthorizationCode::new(code.to_string()))
        }
        (None, Some(_)) if !pairs.iter().any(|(key, _)| key == "code") => Err(OAuthError::Rejected),
        _ => return response(StatusCode::BAD_REQUEST, "Invalid OAuth callback"),
    };
    let Ok(mut sender) = callback.sender.lock() else {
        return response(StatusCode::INTERNAL_SERVER_ERROR, "Callback unavailable");
    };
    let Some(sender) = sender.take() else {
        return response(StatusCode::GONE, "Callback already used");
    };
    let accepted = result.is_ok();
    let _ = sender.send(result);
    response(
        StatusCode::OK,
        if accepted {
            "Authorization received. Return to Rustman."
        } else {
            "Authorization denied. Return to Rustman."
        },
    )
}
