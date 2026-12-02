//! GitHub for the workshop (plans/addon_workshop/plan.md §9, §12 F1, F3, F6, F7): the login and the rights of the token
//! of the author, the request of a new addon in the official catalog (its URL and its search), the invitation of the
//! bot, the repo of "own GitHub", the state of a release in the index of the catalog.
//!
//! Written by the documentation of the REST API; what was not checked against GitHub yet is marked
//! `Verified: no (plan §14 #N)`. Errors: `WORKSHOP_ERR_*` codes, `CODE: detail`.

use serde::Deserialize;
use serde_json::Value;

pub const ERR_NETWORK: &str = "WORKSHOP_ERR_NETWORK";
pub const ERR_GITHUB: &str = "WORKSHOP_ERR_GITHUB";
pub const ERR_AUTH: &str = "WORKSHOP_ERR_AUTH";
pub const ERR_FORBIDDEN: &str = "WORKSHOP_ERR_FORBIDDEN";
pub const ERR_NOT_FOUND: &str = "WORKSHOP_ERR_NOT_FOUND";
pub const ERR_REPO_EXISTS: &str = "WORKSHOP_ERR_REPO_EXISTS";

const API: &str = "https://api.github.com";
const RAW: &str = "https://raw.githubusercontent.com";
/// The organization of the official catalog and its index repo.
pub const OFFICIAL_ORG: &str = "Global-War-Addons";
pub const OFFICIAL_INDEX_REPO: &str = "Global-War-Addons/index";
/// The label of the requests (`index/.github/ISSUE_TEMPLATE/new-addon.yml`) and the one of an approval.
const LABEL_NEW_ADDON: &str = "new-addon";
const LABEL_APPROVED: &str = "approved";
/// The label of the field "Addon id" in the body of the form (gwcat/newaddon.py FIELDS).
const FIELD_ADDON_ID: &str = "Addon id / id аддона";
const MAX_JSON_BYTES: u64 = 4 * 1024 * 1024;

fn werr(code: &str, detail: impl std::fmt::Display) -> String {
  let detail = detail.to_string();
  if detail.is_empty() { code.to_string() } else { format!("{}: {}", code, detail) }
}

fn client() -> &'static reqwest::Client {
  &crate::utils::http_cache::SHARED_CLIENT
}

fn request(method: reqwest::Method, url: &str, token: Option<&str>) -> reqwest::RequestBuilder {
  let mut rb = client()
    .request(method, url)
    .header("Accept", "application/vnd.github+json")
    .header("X-GitHub-Api-Version", "2022-11-28");
  if let Some(token) = token.filter(|t| !t.is_empty()) {
    rb = rb.bearer_auth(token);
  }
  rb
}

async fn send(rb: reqwest::RequestBuilder, what: &str) -> Result<reqwest::Response, String> {
  rb.send().await.map_err(|e| werr(ERR_NETWORK, format!("{}: {}", what, e)))
}

/// The error of a refused request: the code by the status, the start of the answer as the detail (no token in it).
async fn status_error(resp: reqwest::Response, what: &str) -> String {
  let status = resp.status().as_u16();
  let accepted = resp.headers().get("x-accepted-github-permissions").and_then(|v| v.to_str().ok()).map(str::to_string);
  let body: String = resp.text().await.unwrap_or_default().chars().take(300).collect::<String>().replace(['\r', '\n'], " ");
  let code = match status {
    401 => ERR_AUTH,
    403 if body.to_ascii_lowercase().contains("rate limit") => ERR_GITHUB,
    403 => ERR_FORBIDDEN,
    404 => ERR_NOT_FOUND,
    _ => ERR_GITHUB,
  };
  // F3: a fine-grained token missing a permission — GitHub names the permission it wanted
  let needs = accepted.map(|a| format!(" (needs: {})", a)).unwrap_or_default();
  werr(code, format!("{}: HTTP {}{} {}", what, status, needs, body))
}

async fn json_of(resp: reqwest::Response, what: &str) -> Result<Value, String> {
  let bytes = crate::utils::http_cache::read_body_capped(resp, what, Some(MAX_JSON_BYTES)).await.map_err(|e| werr(ERR_NETWORK, format!("{}: {:#}", what, e)))?;
  serde_json::from_slice(&bytes).map_err(|e| werr(ERR_GITHUB, format!("{}: {}", what, e)))
}

// ---------------------------------------------------------------------------------------------------------------------
// The token

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserInfo {
  pub login: String,
  /// `X-OAuth-Scopes` of a classic token; `None` — a fine-grained one (its permissions are not readable, F3).
  pub scopes: Option<Vec<String>>,
}

/// The kind of a token by its prefix (`ghp_` classic, `github_pat_` fine-grained); `None` — unknown.
pub fn token_kind(token: &str, scopes: Option<&Vec<String>>) -> Option<&'static str> {
  if token.starts_with("github_pat_") {
    Some("fine_grained")
  } else if token.starts_with("ghp_") || scopes.is_some() {
    Some("classic")
  } else {
    None
  }
}

/// `X-OAuth-Scopes: repo, workflow` -> ["repo", "workflow"].
pub fn parse_scopes(header: &str) -> Vec<String> {
  header.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// The scopes a classic token lacks for the workshop (F3): `public_repo` (or `repo`) to create public repos and push to
/// them, `workflow` because the card has `.github/workflows/*` (GitHub refuses a push that adds or changes a workflow
/// without it).
pub fn missing_scopes(scopes: &[String]) -> Vec<&'static str> {
  let mut out = Vec::new();
  if !scopes.iter().any(|s| s == "public_repo" || s == "repo") {
    out.push("public_repo");
  }
  if !scopes.iter().any(|s| s == "workflow") {
    out.push("workflow");
  }
  out
}

pub fn scopes_allow_public_repos(scopes: &[String]) -> bool {
  missing_scopes(scopes).is_empty()
}

/// `GET /user`: the login of the token and its scopes.
pub async fn user(token: &str) -> Result<UserInfo, String> {
  let resp = send(request(reqwest::Method::GET, &format!("{}/user", API), Some(token)), "user").await?;
  if !resp.status().is_success() {
    return Err(status_error(resp, "user").await);
  }
  let scopes = resp.headers().get("x-oauth-scopes").and_then(|v| v.to_str().ok()).map(parse_scopes);
  let body = json_of(resp, "user").await?;
  let login = body["login"].as_str().unwrap_or("").to_string();
  if login.is_empty() {
    return Err(werr(ERR_GITHUB, "user: no login"));
  }
  Ok(UserInfo { login, scopes })
}

/// `GET /rate_limit`: GitHub answers (works without a token).
pub async fn reachable(token: Option<&str>) -> Result<(), String> {
  let resp = send(request(reqwest::Method::GET, &format!("{}/rate_limit", API), token), "rate_limit").await?;
  if resp.status().is_success() { Ok(()) } else { Err(status_error(resp, "rate_limit").await) }
}

// ---------------------------------------------------------------------------------------------------------------------
// Repos

/// `GET /repos/{owner}/{repo}`: `Some(push)` — it exists (`push` — the token may push to it), `None` — not found.
pub async fn repo(owner: &str, name: &str, token: Option<&str>) -> Result<Option<bool>, String> {
  let url = format!("{}/repos/{}/{}", API, owner, name);
  let resp = send(request(reqwest::Method::GET, &url, token), "repo").await?;
  match resp.status().as_u16() {
    404 => Ok(None),
    s if (200..300).contains(&s) => {
      let body = json_of(resp, "repo").await?;
      let p = &body["permissions"];
      Ok(Some(p["push"].as_bool().unwrap_or(false) || p["maintain"].as_bool().unwrap_or(false) || p["admin"].as_bool().unwrap_or(false)))
    }
    _ => Err(status_error(resp, "repo").await),
  }
}

/// `POST /user/repos`: a public repo `<login>/<name>` of the token, empty. Returns `owner/name`.
// Verified: no (plan §14 #1, #4): the scopes a classic / fine-grained token needs for it
pub async fn create_repo(token: &str, name: &str, description: &str) -> Result<String, String> {
  let body = serde_json::json!({
    "name": name,
    "description": description.chars().take(300).collect::<String>(),
    "private": false,
    "auto_init": false,
    "has_issues": true,
    "has_wiki": false,
  });
  let resp = send(request(reqwest::Method::POST, &format!("{}/user/repos", API), Some(token)).json(&body), "create repo").await?;
  if resp.status().as_u16() == 422 {
    return Err(werr(ERR_REPO_EXISTS, name));
  }
  if !resp.status().is_success() {
    return Err(status_error(resp, "create repo").await);
  }
  let body = json_of(resp, "create repo").await?;
  body["full_name"].as_str().map(str::to_string).ok_or_else(|| werr(ERR_GITHUB, "create repo: no full_name"))
}

/// The repo variable `CATALOG_INDEX_REPO` of the workflows of the template (F7): created, or updated when it exists.
// Verified: no (plan §14 #4): by the docs of GitHub a classic token needs `repo` here (not `public_repo`); a failure is
// reported to the author as WORKSHOP_ERR_VARIABLE (the variable can be set by hand)
pub async fn set_repo_variable(token: &str, owner: &str, repo: &str, name: &str, value: &str) -> Result<(), String> {
  let url = format!("{}/repos/{}/{}/actions/variables", API, owner, repo);
  let body = serde_json::json!({ "name": name, "value": value });
  let resp = send(request(reqwest::Method::POST, &url, Some(token)).json(&body), "set variable").await?;
  if resp.status().is_success() {
    return Ok(());
  }
  if resp.status().as_u16() == 409 {
    let url = format!("{}/repos/{}/{}/actions/variables/{}", API, owner, repo, name);
    let resp = send(request(reqwest::Method::PATCH, &url, Some(token)).json(&body), "update variable").await?;
    return if resp.status().is_success() { Ok(()) } else { Err(status_error(resp, "update variable").await) };
  }
  Err(status_error(resp, "set variable").await)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhRelease {
  pub tag: String,
  pub draft: bool,
  pub url: String,
  pub date: Option<String>,
}

/// The releases of a repo (the newest first, one page).
pub async fn releases(owner: &str, repo: &str, token: Option<&str>) -> Result<Vec<GhRelease>, String> {
  let url = format!("{}/repos/{}/{}/releases?per_page=30", API, owner, repo);
  let resp = send(request(reqwest::Method::GET, &url, token), "releases").await?;
  if !resp.status().is_success() {
    return Err(status_error(resp, "releases").await);
  }
  let body = json_of(resp, "releases").await?;
  Ok(
    body
      .as_array()
      .map(|list| {
        list
          .iter()
          .map(|r| GhRelease {
            tag: r["tag_name"].as_str().unwrap_or("").to_string(),
            draft: r["draft"].as_bool().unwrap_or(false),
            url: r["html_url"].as_str().unwrap_or("").to_string(),
            date: r["published_at"].as_str().or_else(|| r["created_at"].as_str()).map(str::to_string),
          })
          .collect()
      })
      .unwrap_or_default(),
  )
}

// ---------------------------------------------------------------------------------------------------------------------
// The request of a new addon (F1, F2)

/// The values of the form of the request (`index/.github/ISSUE_TEMPLATE/new-addon.yml`).
#[derive(Debug, Clone, Default)]
pub struct ApplicationFields {
  pub id: String,
  pub type_name: String,
  pub name: String,
  pub summary: String,
  pub source: String,
  pub license: String,
  pub authors: String,
  pub permission: String,
  pub maintainer: String,
}

/// The URL of a new request with every field of the form filled (F1); the checkbox of the rules the player ticks.
// Verified: no (plan §14 #3): GitHub fills the dropdown `type` from the URL
pub fn application_url(f: &ApplicationFields) -> String {
  let mut url = format!(
    "https://github.com/{}/issues/new?template=new-addon.yml&title={}",
    OFFICIAL_INDEX_REPO,
    urlencoding::encode(&format!("New addon: {}", f.id))
  );
  let fields = [
    ("addon_id", f.id.as_str()),
    ("type", f.type_name.as_str()),
    ("name", f.name.as_str()),
    ("summary", f.summary.as_str()),
    ("source", f.source.as_str()),
    ("license", f.license.as_str()),
    ("authors", f.authors.as_str()),
    ("permission", f.permission.as_str()),
    ("maintainer", f.maintainer.trim_start_matches('@')),
  ];
  for (key, value) in fields {
    let value = value.trim();
    if !value.is_empty() {
      url.push('&');
      url.push_str(key);
      url.push('=');
      url.push_str(&urlencoding::encode(value));
    }
  }
  url
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueInfo {
  pub number: u64,
  pub open: bool,
  pub labels: Vec<String>,
}

impl IssueInfo {
  pub fn approved(&self) -> bool {
    self.labels.iter().any(|l| l == LABEL_APPROVED)
  }
}

#[derive(Deserialize)]
struct GhLabel {
  #[serde(default)]
  name: String,
}

#[derive(Deserialize)]
struct GhIssue {
  number: u64,
  #[serde(default)]
  state: String,
  #[serde(default)]
  title: String,
  #[serde(default)]
  body: Option<String>,
  #[serde(default)]
  labels: Vec<GhLabel>,
}

impl From<&GhIssue> for IssueInfo {
  fn from(i: &GhIssue) -> Self {
    IssueInfo { number: i.number, open: i.state == "open", labels: i.labels.iter().map(|l| l.name.clone()).collect() }
  }
}

/// The value of the field "Addon id" in the body of a form issue (`### <label>\n\n<value>`).
pub fn body_addon_id(body: &str) -> Option<String> {
  let mut lines = body.lines();
  while let Some(line) = lines.next() {
    if line.trim().strip_prefix("### ").is_some_and(|l| l.trim().eq_ignore_ascii_case(FIELD_ADDON_ID)) {
      return lines.map(str::trim).find(|l| !l.is_empty()).map(str::to_string);
    }
  }
  None
}

/// Is `issue` the request of `id`: the title of the form, or the id field of its body.
fn is_request_of(issue: &GhIssue, id: &str) -> bool {
  let title = issue.title.trim();
  title.eq_ignore_ascii_case(&format!("New addon: {}", id)) || issue.body.as_deref().and_then(body_addon_id).is_some_and(|b| b == id)
}

/// The request of `id` in the index of the official catalog (F1): `GET /search/issues` — works without a token (10
/// requests a minute), with one the limit is higher. The newest matching request.
pub async fn find_application(id: &str, token: Option<&str>) -> Result<Option<IssueInfo>, String> {
  let q = format!("repo:{} label:{} \"{}\" in:title,body", OFFICIAL_INDEX_REPO, LABEL_NEW_ADDON, id);
  let url = format!("{}/search/issues?q={}&sort=created&order=desc&per_page=30", API, urlencoding::encode(&q));
  let resp = send(request(reqwest::Method::GET, &url, token), "search issues").await?;
  if !resp.status().is_success() {
    return Err(status_error(resp, "search issues").await);
  }
  let body = json_of(resp, "search issues").await?;
  let items: Vec<GhIssue> = serde_json::from_value(body["items"].clone()).unwrap_or_default();
  Ok(items.iter().filter(|i| is_request_of(i, id)).max_by_key(|i| i.number).map(IssueInfo::from))
}

/// One request by its number.
pub async fn application(number: u64, token: Option<&str>) -> Result<Option<IssueInfo>, String> {
  let url = format!("{}/repos/{}/issues/{}", API, OFFICIAL_INDEX_REPO, number);
  let resp = send(request(reqwest::Method::GET, &url, token), "issue").await?;
  if resp.status().as_u16() == 404 {
    return Ok(None);
  }
  if !resp.status().is_success() {
    return Err(status_error(resp, "issue").await);
  }
  let body = json_of(resp, "issue").await?;
  let issue: GhIssue = serde_json::from_value(body).map_err(|e| werr(ERR_GITHUB, format!("issue: {}", e)))?;
  Ok(Some(IssueInfo::from(&issue)))
}

// ---------------------------------------------------------------------------------------------------------------------
// The invitation of the bot

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invitation {
  pub id: u64,
  pub repo: String,
}

/// `GET /user/repository_invitations`.
// Verified: no (plan §14 #2): a fine-grained token may read and accept the invitations
pub async fn invitations(token: &str) -> Result<Vec<Invitation>, String> {
  let resp = send(request(reqwest::Method::GET, &format!("{}/user/repository_invitations?per_page=100", API), Some(token)), "invitations").await?;
  if !resp.status().is_success() {
    return Err(status_error(resp, "invitations").await);
  }
  let body = json_of(resp, "invitations").await?;
  Ok(
    body
      .as_array()
      .map(|list| {
        list
          .iter()
          .filter_map(|i| Some(Invitation { id: i["id"].as_u64()?, repo: i["repository"]["full_name"].as_str()?.to_string() }))
          .collect()
      })
      .unwrap_or_default(),
  )
}

/// `PATCH /user/repository_invitations/{id}`.
// Verified: no (plan §14 #2, #5): fine-grained tokens; the 2FA the organization requires
pub async fn accept_invitation(token: &str, id: u64) -> Result<(), String> {
  let url = format!("{}/user/repository_invitations/{}", API, id);
  let resp = send(request(reqwest::Method::PATCH, &url, Some(token)), "accept invitation").await?;
  if resp.status().is_success() { Ok(()) } else { Err(status_error(resp, "accept invitation").await) }
}

/// The page of the invitation (the fallback when the token cannot accept it).
pub fn invitation_page(repo: &str) -> String {
  format!("https://github.com/{}/invitations", repo)
}

// ---------------------------------------------------------------------------------------------------------------------
// The index of a catalog (F6)

/// A raw file of a repo (`HEAD`): `None` — 404.
async fn raw_file(repo: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
  let url = format!("{}/{}/HEAD/{}", RAW, repo, path);
  let resp = send(client().get(&url), path).await?;
  if resp.status().as_u16() == 404 {
    return Ok(None);
  }
  if !resp.status().is_success() {
    return Err(status_error(resp, path).await);
  }
  let bytes = crate::utils::http_cache::read_body_capped(resp, &url, Some(MAX_JSON_BYTES)).await.map_err(|e| werr(ERR_NETWORK, format!("{}: {:#}", path, e)))?;
  Ok(Some(bytes))
}

/// `state/<id>.json` of the index repo `index_repo` (`owner/index`): `None` — no such file.
pub async fn index_state(index_repo: &str, id: &str) -> Result<Option<Value>, String> {
  match raw_file(index_repo, &format!("state/{}.json", id)).await? {
    None => Ok(None),
    Some(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|e| werr(ERR_GITHUB, format!("state/{}.json: {}", id, e))),
  }
}

/// `index.json` of the official catalog lists `id` (the parser of the catalog of the launcher).
pub async fn official_index_has(id: &str) -> Result<bool, String> {
  let url = crate::service::addon_catalog::OFFICIAL_INDEX_URL;
  let resp = send(client().get(url), "index.json").await?;
  if !resp.status().is_success() {
    return Err(status_error(resp, "index.json").await);
  }
  let bytes = crate::utils::http_cache::read_body_capped(resp, url, Some(crate::service::addon_catalog::MAX_INDEX_BYTES as u64))
    .await
    .map_err(|e| werr(ERR_NETWORK, format!("index.json: {:#}", e)))?;
  let index = crate::service::addon_catalog::parse_index_with(&bytes, false).map_err(|e| werr(ERR_GITHUB, format!("index.json: {:?}", e)))?;
  Ok(index.find(id).is_some())
}
