use anyhow::{Result, anyhow};
use regex::Regex;
use std::sync::LazyLock;

/// Shared compiled regexes: the call sites used to recompile `Regex::new`
/// per call (and inside read_dir / org-repo loops), which is ~50µs each and
/// showed up in startup profiles.
pub static WHITESPACE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
pub static DASHES_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[-]+").unwrap());

/// Parse the start offset out of a `Content-Range` header value
/// ("bytes 123-456/789" -> Some(123)). Returns None for malformed values.
pub fn parse_content_range_start(value: &str) -> Option<u64> {
  let (unit, rest) = value.trim().split_once(' ')?;
  if !unit.eq_ignore_ascii_case("bytes") {
    return None;
  }
  let (range, total) = rest.split_once('/')?;
  let (start, end) = range.split_once('-')?;
  let start: u64 = start.parse().ok()?;
  let end: u64 = end.parse().ok()?;
  if end < start || (total != "*" && end >= total.parse::<u64>().ok()?) {
    return None;
  }
  Some(start)
}

pub(crate) fn stream_offset(response: &reqwest::Response) -> Result<u64> {
  match response.status() {
    reqwest::StatusCode::OK => Ok(0),
    reqwest::StatusCode::PARTIAL_CONTENT => response.headers()
      .get(reqwest::header::CONTENT_RANGE)
      .and_then(|v| v.to_str().ok())
      .and_then(parse_content_range_start)
      .ok_or_else(|| anyhow!("invalid or missing Content-Range on 206 response")),
    status => Err(anyhow!("unexpected download status {}", status)),
  }
}

#[test]
fn validate_content_range() {
  assert_eq!(parse_content_range_start("bytes 12-15/16"), Some(12));
  assert_eq!(parse_content_range_start("Bytes 0-5/*"), Some(0));
  for header in ["bytes 7", "bytes 7-6/8", "bytes 2-4/4", "bytes */1", "items 0-1/4"] {
    assert_eq!(parse_content_range_start(header), None);
  }
}

pub fn extract_total(input: &str) -> Result<(u32, u64)> {
  let re = Regex::new(r"(\d+) files, (\d+) bytes")?;
  let captures = re.captures(input).ok_or_else(|| anyhow!("Строка не соответствует ожидаемому формату"))?;

  let files = captures.get(1).unwrap().as_str().parse::<u32>()?;
  let bytes = captures.get(2).unwrap().as_str().parse::<u64>()?;

  Ok((files, bytes))
}

pub fn extract_output(input: &str) -> Result<u64> {
  let re = Regex::new(r"Archive size: (\d+) bytes")?;
  let captures = re.captures(input).ok_or_else(|| anyhow!("Строка не соответствует ожидаемому формату"))?;

  let bytes = captures.get(1).unwrap().as_str().parse::<u64>()?;

  Ok(bytes)
}
