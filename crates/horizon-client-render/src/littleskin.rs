//! LittleSkin sign-in (hfutmcpc fork): the OAuth 2 authorization-code flow run
//! by the project's own login broker (hfutmchub-auth). The game asks the broker
//! to start a login, opens the returned LittleSkin page in the browser, and
//! polls the broker until the player finishes; the broker holds the OAuth app
//! secret and hands back only the tokens. The Minecraft token is then minted
//! through LittleSkin's `authserver/oauth` API and is what online-mode servers
//! verify via the `discovery.json` shipped beside the game. The account is kept
//! in `horizon-account.json` in the game folder so the next launch signs in
//! without the browser. The broker's address is configured in `littleskin.json`
//! (`broker`, e.g. `https://go.klps.top`); no secret lives on the player's PC.
use std::{
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant, SystemTime},
};

use serde_json::Value;

use crate::auth::{self, AuthSession};

const SITE: &str = "https://littleskin.cn";
const YGGDRASIL: &str = "https://littleskin.cn/api/yggdrasil";
const CONFIG_FILE: &str = "littleskin.json";
const ACCOUNT_FILE: &str = "horizon-account.json";
/// How long the game waits for the player to finish in the browser.
const LOGIN_WAIT: Duration = Duration::from_secs(300);
/// How often the game asks the broker whether the browser login finished.
const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// The login broker's public address (hfutmchub-auth behind the reverse proxy).
pub struct Config {
    pub broker: String,
}

/// Read `littleskin.json` from the game folder.
pub fn config() -> Result<Config, String> {
    let path = game_file(CONFIG_FILE);
    let text = std::fs::read_to_string(&path).map_err(|_| {
        format!(
            "{} is missing: create it with the login broker's address, e.g. {{\"broker\":\"https://go.klps.top\"}}",
            path.display()
        )
    })?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let broker = v
        .get("broker")
        .and_then(|s| s.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| format!("{} has no broker", path.display()))?;
    Ok(Config {
        broker: broker.trim_end_matches('/').to_owned(),
    })
}

fn game_file(name: &str) -> PathBuf {
    std::env::current_dir()
        .unwrap_or_default()
        .join(name)
}

/// The signed-in account as `horizon-account.json` keeps it: the Yggdrasil
/// Minecraft token the game joins servers with, and the OAuth tokens that mint
/// a new one when it expires.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedAccount {
    pub name: String,
    pub uuid: u128,
    /// The LittleSkin user id, kept for older account files; the broker flow
    /// does not need it (the profile page is the shared `/user` dashboard).
    pub uid: u64,
    pub access_token: String,
    pub client_token: String,
    pub oauth_token: String,
    pub oauth_refresh: String,
    /// Unix seconds after which the OAuth access token needs a refresh.
    pub oauth_expires_at: u64,
}

fn account_path() -> PathBuf {
    game_file(ACCOUNT_FILE)
}

pub fn saved() -> Option<SavedAccount> {
    load_from(&account_path())
}

fn load_from(path: &std::path::Path) -> Option<SavedAccount> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let field = |k: &str| v.get(k).and_then(|s| s.as_str()).map(str::to_owned);
    Some(SavedAccount {
        name: field("name")?,
        uuid: auth::parse_uuid(&field("uuid")?)?,
        uid: v.get("uid").and_then(|n| n.as_u64()).unwrap_or(0),
        access_token: field("access_token")?,
        client_token: field("client_token").unwrap_or_default(),
        oauth_token: field("oauth_token").unwrap_or_default(),
        oauth_refresh: field("oauth_refresh").unwrap_or_default(),
        oauth_expires_at: v.get("oauth_expires_at").and_then(|n| n.as_u64()).unwrap_or(0),
    })
}

fn save_to(path: &std::path::Path, account: &SavedAccount) -> Result<(), String> {
    let json = serde_json::json!({
        "name": account.name,
        "uuid": format!("{:032x}", account.uuid),
        "uid": account.uid,
        "access_token": account.access_token,
        "client_token": account.client_token,
        "oauth_token": account.oauth_token,
        "oauth_refresh": account.oauth_refresh,
        "oauth_expires_at": account.oauth_expires_at,
    });
    std::fs::write(path, serde_json::to_string_pretty(&json).unwrap_or_default())
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Forget the account: the file goes and the title shows the login button again.
pub fn forget() {
    let _ = std::fs::remove_file(account_path());
    auth::clear_current();
}

/// The signed-in player's LittleSkin dashboard, opened by the title's account
/// button. hfutmcpc fork: always the dashboard (`/user`), no per-uid page.
pub fn profile_url() -> Option<String> {
    saved().map(|_| user_page())
}

fn user_page() -> String {
    format!("{SITE}/user")
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// What the login worker reports back to the title screen.
pub enum Event {
    /// Signed in; the player name the button now shows.
    Done(String),
    Failed(String),
}

/// A login in progress: the title polls `rx` once a frame.
pub struct Login {
    pub rx: mpsc::Receiver<Event>,
}

/// Start a login on the broker: it registers a one-time login id and returns
/// the LittleSkin authorize page the browser opens. The game then polls the
/// broker on a worker thread; no port is opened on the player's PC.
pub fn start_login() -> Result<(String, Login), String> {
    let cfg = config()?;
    let v = json_post(&format!("{}/api/login/start", cfg.broker), &serde_json::json!({}))?;
    let field = |k: &str| {
        v.get(k)
            .and_then(|s| s.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| format!("the login broker's start response has no {k}"))
    };
    let login_id = field("login_id")?;
    let url = field("login_url")?;
    let broker = cfg.broker.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("LittleSkin login".into())
        .spawn(move || {
            let event = match complete_login(&broker, &login_id) {
                Ok(name) => Event::Done(name),
                Err(why) => {
                    log::warn!("LittleSkin login failed: {why}");
                    Event::Failed(why)
                }
            };
            let _ = tx.send(event);
        })
        .map_err(|e| format!("cannot start the login worker: {e}"))?;
    Ok((url, Login { rx }))
}

/// The whole flow after the browser opened: poll the broker until the player
/// finishes, then pick the profile, mint the Minecraft token, keep the account.
fn complete_login(broker: &str, login_id: &str) -> Result<String, String> {
    let deadline = Instant::now() + LOGIN_WAIT;
    while Instant::now() < deadline {
        let v = json_get(&format!("{broker}/api/login/poll?login_id={login_id}"))?;
        match parse_poll(&v)? {
            Poll::Pending => std::thread::sleep(POLL_INTERVAL),
            Poll::Ready(oauth) => return finish(oauth),
            Poll::Failed(why) => return Err(why),
        }
    }
    Err("timed out waiting for the browser authorization".into())
}

/// One answer of `/api/login/poll`.
enum Poll {
    Pending,
    Ready(OAuthToken),
    Failed(String),
}

fn parse_poll(v: &Value) -> Result<Poll, String> {
    match v.get("status").and_then(|s| s.as_str()) {
        Some("pending") => Ok(Poll::Pending),
        Some("ready") => Ok(Poll::Ready(parse_oauth_token(v)?)),
        Some("failed") => Ok(Poll::Failed(
            v.get("error")
                .and_then(|e| e.as_str())
                .unwrap_or("authorization failed")
                .to_owned(),
        )),
        Some("expired") => Ok(Poll::Failed(
            "the login expired; press the button to try again".into(),
        )),
        _ => Err("the login broker returned an unknown status".into()),
    }
}

/// The OAuth tokens are in hand: pick the profile, mint the Minecraft token,
/// keep the account.
fn finish(oauth: OAuthToken) -> Result<String, String> {
    let profiles = fetch_profiles(&oauth.token)?;
    let profile = profiles
        .first()
        .ok_or("this LittleSkin account has no player profile")?;
    let uuid = auth::parse_uuid(&profile.id).ok_or("the profile's UUID is malformed")?;
    let mint = mint_token(&oauth.token, &profile.id)?;
    let account = SavedAccount {
        name: mint.name.clone(),
        uuid,
        uid: 0,
        access_token: mint.access_token,
        client_token: mint.client_token,
        oauth_token: oauth.token,
        oauth_refresh: oauth.refresh,
        oauth_expires_at: now_secs() + oauth.expires_in,
    };
    save_to(&account_path(), &account)?;
    auth::set_current(AuthSession::new(&account.name, account.uuid, &account.access_token));
    Ok(account.name)
}

struct OAuthToken {
    token: String,
    refresh: String,
    expires_in: u64,
}

fn parse_oauth_token(v: &Value) -> Result<OAuthToken, String> {
    let token = v
        .get("access_token")
        .and_then(|t| t.as_str())
        .filter(|t| !t.is_empty())
        .ok_or("the token response has no access_token")?
        .to_owned();
    Ok(OAuthToken {
        token,
        refresh: v
            .get("refresh_token")
            .and_then(|t| t.as_str())
            .unwrap_or_default()
            .to_owned(),
        expires_in: v.get("expires_in").and_then(|n| n.as_u64()).unwrap_or(0),
    })
}

/// Ask the broker to refresh the OAuth authorization (it holds the app secret).
fn refresh_oauth(cfg: &Config, refresh: &str) -> Result<OAuthToken, String> {
    let body = serde_json::json!({ "refresh_token": refresh });
    parse_oauth_token(&json_post(&format!("{}/api/oauth/refresh", cfg.broker), &body)?)
}

struct Profile {
    id: String,
}

/// The account's player profiles (`Yggdrasil.PlayerProfiles.Read`): the first
/// one is the player this fork signs in as.
fn fetch_profiles(oauth_token: &str) -> Result<Vec<Profile>, String> {
    let v = bearer_get(
        &format!("{YGGDRASIL}/sessionserver/session/minecraft/profile"),
        oauth_token,
    )?;
    let list = v
        .as_array()
        .ok_or("the profiles response is not a list")?;
    Ok(list
        .iter()
        .filter_map(|p| {
            Some(Profile {
                id: p.get("id")?.as_str()?.to_owned(),
            })
        })
        .collect())
}

struct Mint {
    access_token: String,
    client_token: String,
    name: String,
}

fn parse_mint(v: &Value) -> Result<Mint, String> {
    let field = |k: &str| {
        v.get(k)
            .and_then(|s| s.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| format!("the Minecraft token response has no {k}"))
    };
    Ok(Mint {
        access_token: field("accessToken")?,
        client_token: field("clientToken").unwrap_or_default(),
        name: v
            .pointer("/selectedProfile/name")
            .and_then(|s| s.as_str())
            .ok_or("the Minecraft token response has no selectedProfile")?
            .to_owned(),
    })
}

/// LittleSkin's `authserver/oauth`: a Yggdrasil Minecraft token for the profile,
/// the same shape `/authserver/authenticate` answers with.
fn mint_token(oauth_token: &str, uuid_undashed: &str) -> Result<Mint, String> {
    let body = serde_json::json!({ "uuid": uuid_undashed });
    parse_mint(&bearer_post_json(
        &format!("{YGGDRASIL}/authserver/oauth"),
        oauth_token,
        &body,
    )?)
}

/// Yggdrasil `/authserver/validate`: 204 while the Minecraft token is good.
fn validate_token(account: &SavedAccount) -> bool {
    let body = serde_json::json!({
        "accessToken": account.access_token,
        "clientToken": account.client_token,
    });
    matches!(
        auth::agent()
            .post(&format!("{YGGDRASIL}/authserver/validate"))
            .set("Content-Type", "application/json")
            .send_string(&body.to_string()),
        Ok(response) if response.status() == 204
    )
}

/// Yggdrasil `/authserver/refresh`: a new Minecraft token without the browser.
fn refresh_token(account: &SavedAccount) -> Result<Mint, String> {
    let body = serde_json::json!({
        "accessToken": account.access_token,
        "clientToken": account.client_token,
    });
    let text = auth::agent()
        .post(&format!("{YGGDRASIL}/authserver/refresh"))
        .set("Content-Type", "application/json")
        .send_string(&body.to_string())
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    parse_mint(&v)
}

/// Sign the saved account in at startup, on a worker thread: validate the
/// Minecraft token, refresh it, or mint a new one from the OAuth token. When
/// nothing works the account is forgotten and the login button returns.
pub fn restore() {
    let Some(account) = saved() else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("LittleSkin restore".into())
        .spawn(move || match restore_account(account) {
            Ok(name) => log::info!("LittleSkin: signed in as {name}"),
            Err(why) => {
                log::warn!("LittleSkin: could not restore the account: {why}");
                forget();
            }
        });
    if spawned.is_err() {
        log::warn!("LittleSkin: could not start the restore worker");
    }
}

fn restore_account(mut account: SavedAccount) -> Result<String, String> {
    let install = |account: &SavedAccount| {
        auth::set_current(AuthSession::new(
            &account.name,
            account.uuid,
            &account.access_token,
        ));
        account.name.clone()
    };
    if validate_token(&account) {
        return Ok(install(&account));
    }
    if let Ok(mint) = refresh_token(&account) {
        account.access_token = mint.access_token;
        if !mint.client_token.is_empty() {
            account.client_token = mint.client_token;
        }
        account.name = mint.name;
        save_to(&account_path(), &account)?;
        return Ok(install(&account));
    }
    // The Minecraft token is gone: mint a new one from the OAuth authorization.
    if account.oauth_token.is_empty() {
        return Err("no OAuth token to mint a new Minecraft token from".into());
    }
    if now_secs() + 60 >= account.oauth_expires_at {
        let cfg = config()?;
        if account.oauth_refresh.is_empty() {
            return Err("the OAuth authorization expired".into());
        }
        let oauth = refresh_oauth(&cfg, &account.oauth_refresh)?;
        account.oauth_token = oauth.token;
        if !oauth.refresh.is_empty() {
            account.oauth_refresh = oauth.refresh;
        }
        account.oauth_expires_at = now_secs() + oauth.expires_in;
    }
    let mint = mint_token(&account.oauth_token, &format!("{:032x}", account.uuid))?;
    account.access_token = mint.access_token;
    account.client_token = mint.client_token;
    account.name = mint.name;
    save_to(&account_path(), &account)?;
    Ok(install(&account))
}

fn json_get(url: &str) -> Result<Value, String> {
    match auth::agent().get(url).set("Accept", "application/json").call() {
        Ok(response) => response
            .into_string()
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())),
        Err(ureq::Error::Status(status, response)) => Err(service_error(
            status,
            &response.into_string().unwrap_or_default(),
        )),
        Err(ureq::Error::Transport(e)) => Err(e.to_string()),
    }
}

fn json_post(url: &str, body: &Value) -> Result<Value, String> {
    match auth::agent()
        .post(url)
        .set("Content-Type", "application/json")
        .set("Accept", "application/json")
        .send_string(&body.to_string())
    {
        Ok(response) => response
            .into_string()
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())),
        Err(ureq::Error::Status(status, response)) => Err(service_error(
            status,
            &response.into_string().unwrap_or_default(),
        )),
        Err(ureq::Error::Transport(e)) => Err(e.to_string()),
    }
}

fn bearer_get(url: &str, token: &str) -> Result<Value, String> {
    match auth::agent()
        .get(url)
        .set("Authorization", &format!("Bearer {token}"))
        .set("Accept", "application/json")
        .call()
    {
        Ok(response) => response
            .into_string()
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())),
        Err(ureq::Error::Status(status, response)) => Err(service_error(
            status,
            &response.into_string().unwrap_or_default(),
        )),
        Err(ureq::Error::Transport(e)) => Err(e.to_string()),
    }
}

fn bearer_post_json(url: &str, token: &str, body: &Value) -> Result<Value, String> {
    match auth::agent()
        .post(url)
        .set("Authorization", &format!("Bearer {token}"))
        .set("Content-Type", "application/json")
        .set("Accept", "application/json")
        .send_string(&body.to_string())
    {
        Ok(response) => response
            .into_string()
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())),
        Err(ureq::Error::Status(status, response)) => Err(service_error(
            status,
            &response.into_string().unwrap_or_default(),
        )),
        Err(ureq::Error::Transport(e)) => Err(e.to_string()),
    }
}

/// OAuth's `{error, error_description}` or Yggdrasil's `{error, errorMessage}`.
fn service_error(status: u16, body: &str) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let message = v
        .get("error_description")
        .or_else(|| v.get("errorMessage"))
        .and_then(|m| m.as_str());
    match (v.get("error").and_then(|e| e.as_str()), message) {
        (Some(error), Some(message)) => format!("{error}: {message}"),
        (Some(error), None) => format!("{error} (HTTP {status})"),
        (None, Some(message)) => message.to_owned(),
        (None, None) => format!("HTTP {status}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oauth_token_response_reads_the_fields() {
        let v: Value = serde_json::from_str(
            r#"{"token_type":"Bearer","expires_in":259200,"access_token":"at","refresh_token":"rt"}"#,
        )
        .unwrap();
        let token = parse_oauth_token(&v).unwrap();
        assert_eq!(token.token, "at");
        assert_eq!(token.refresh, "rt");
        assert_eq!(token.expires_in, 259200);
        assert!(parse_oauth_token(&serde_json::json!({})).is_err());
    }

    #[test]
    fn the_poll_answer_maps_each_status() {
        assert!(matches!(
            parse_poll(&serde_json::json!({"status":"pending"})).unwrap(),
            Poll::Pending
        ));
        let ready = parse_poll(&serde_json::json!({
            "status":"ready","access_token":"at","refresh_token":"rt","expires_in":60
        }))
        .unwrap();
        match ready {
            Poll::Ready(t) => {
                assert_eq!(t.token, "at");
                assert_eq!(t.refresh, "rt");
            }
            _ => panic!("ready must carry the tokens"),
        }
        match parse_poll(&serde_json::json!({"status":"failed","error":"no profile"})).unwrap() {
            Poll::Failed(why) => assert_eq!(why, "no profile"),
            _ => panic!("failed must carry the error"),
        }
        assert!(matches!(
            parse_poll(&serde_json::json!({"status":"expired"})).unwrap(),
            Poll::Failed(_)
        ));
        assert!(parse_poll(&serde_json::json!({"status":"weird"})).is_err());
        // A ready answer without tokens is an error, not a silent sign-in.
        assert!(parse_poll(&serde_json::json!({"status":"ready"})).is_err());
    }

    #[test]
    fn mint_response_is_the_authenticate_shape() {
        let v: Value = serde_json::from_str(
            r#"{"accessToken":"mc","clientToken":"ct","selectedProfile":{"id":"069a79f444e94726a5befca90e38aaf5","name":"Notch"}}"#,
        )
        .unwrap();
        let mint = parse_mint(&v).unwrap();
        assert_eq!(mint.access_token, "mc");
        assert_eq!(mint.client_token, "ct");
        assert_eq!(mint.name, "Notch");
        assert!(parse_mint(&serde_json::json!({"accessToken":"mc"})).is_err());
    }

    #[test]
    fn service_error_prefers_the_description() {
        assert_eq!(
            service_error(400, r#"{"error":"invalid_grant","error_description":"code expired"}"#),
            "invalid_grant: code expired"
        );
        assert_eq!(
            service_error(403, r#"{"error":"ForbiddenOperationException","errorMessage":"Invalid token"}"#),
            "ForbiddenOperationException: Invalid token"
        );
        assert_eq!(service_error(500, ""), "HTTP 500");
    }

    #[test]
    fn the_account_file_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(ACCOUNT_FILE);
        let account = SavedAccount {
            name: "Notch".into(),
            uuid: 0x069a79f444e94726a5befca90e38aaf5,
            uid: 42,
            access_token: "mc".into(),
            client_token: "ct".into(),
            oauth_token: "ot".into(),
            oauth_refresh: "or".into(),
            oauth_expires_at: 1_800_000_000,
        };
        save_to(&path, &account).unwrap();
        assert_eq!(load_from(&path), Some(account));
        assert_eq!(load_from(&dir.path().join("absent.json")), None);
    }

    #[test]
    fn the_profile_url_points_at_the_users_page() {
        assert_eq!(user_page(), "https://littleskin.cn/user");
    }
}