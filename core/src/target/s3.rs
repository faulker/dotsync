//! S3-compatible target using presigned URLs (`rusty-s3`) over blocking `ureq`.

use super::{validate_key, RemoteObject, S3Secrets, Target};
use crate::{Error, Result};
use rusty_s3::actions::ListObjectsV2;
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle};
use std::time::Duration;

/// Lifetime of each presigned URL (used immediately).
const SIGN_TTL: Duration = Duration::from_secs(300);

/// An S3-compatible bucket (R2, MinIO, B2, Wasabi, AWS) plus key prefix.
pub struct S3Target {
    id: String,
    bucket: Bucket,
    creds: Credentials,
    /// Normalized: empty, or ends with `/` and has no leading `/`.
    prefix: String,
    agent: ureq::Agent,
}

impl S3Target {
    /// Builds the target. Errors on a bad endpoint URL or bucket name.
    pub fn new(
        id: &str,
        endpoint: &str,
        region: &str,
        bucket: &str,
        prefix: &str,
        path_style: bool,
        secrets: &S3Secrets,
    ) -> Result<Self> {
        let err = |message: String| Error::Target { id: id.to_string(), message };
        let url = endpoint.parse().map_err(|e| err(format!("invalid endpoint {endpoint:?}: {e}")))?;
        let style = if path_style { UrlStyle::Path } else { UrlStyle::VirtualHost };
        let bucket = Bucket::new(url, style, bucket.to_string(), region.to_string())
            .map_err(|e| err(format!("invalid bucket settings: {e}")))?;
        let mut prefix = prefix.trim_start_matches('/').to_string();
        if !prefix.is_empty() && !prefix.ends_with('/') {
            prefix.push('/');
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .into();
        Ok(S3Target {
            id: id.to_string(),
            bucket,
            creds: Credentials::new(secrets.access_key.clone(), secrets.secret_key.clone()),
            prefix,
            agent,
        })
    }

    /// Builds a target error.
    fn err(&self, message: String) -> Error {
        Error::Target { id: self.id.clone(), message }
    }

    /// Maps an HTTP status to a short, actionable message.
    fn status_message(&self, status: u16, body: &str) -> String {
        let hint = match status {
            301 | 307 => "wrong region or endpoint",
            400 => "bad request (check region and endpoint)",
            403 => "access denied (check access key, secret and bucket permissions)",
            404 => "bucket not found (check bucket name and endpoint)",
            _ => "unexpected response",
        };
        let detail: String = body.chars().take(200).collect();
        format!("S3 returned HTTP {status}: {hint}. {detail}")
    }

    /// Full bucket key for a relative key.
    fn full_key(&self, key: &str) -> String {
        format!("{}{}", self.prefix, key)
    }

    /// Lists one page; returns objects and the next continuation token.
    fn list_page(&self, prefix: &str, token: Option<&str>, max: Option<usize>) -> Result<(Vec<RemoteObject>, Option<String>)> {
        let mut action = ListObjectsV2::new(&self.bucket, Some(&self.creds));
        action.with_prefix(format!("{}{}", self.prefix, prefix));
        if let Some(t) = token {
            action.with_continuation_token(t);
        }
        if let Some(m) = max {
            action.with_max_keys(m);
        }
        let url = action.sign(SIGN_TTL);
        let mut resp = self.agent.get(url.as_str()).call().map_err(|e| self.err(format!("request failed: {e}")))?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_string().map_err(|e| self.err(format!("cannot read response: {e}")))?;
        if status != 200 {
            return Err(self.err(self.status_message(status, &body)));
        }
        let parsed = ListObjectsV2::parse_response(&body).map_err(|e| self.err(format!("cannot parse list response: {e}")))?;
        let objects = parsed
            .contents
            .into_iter()
            .filter_map(|c| {
                c.key.strip_prefix(&self.prefix).map(|k| RemoteObject { key: k.to_string(), size: c.size.unwrap_or(0) })
            })
            .collect();
        Ok((objects, parsed.next_continuation_token))
    }
}

impl Target for S3Target {
    /// The target id.
    fn id(&self) -> &str {
        &self.id
    }

    /// Lists all objects under `prefix`, following continuation tokens.
    fn list(&self, prefix: &str) -> Result<Vec<RemoteObject>> {
        let mut all = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let (mut page, next) = self.list_page(prefix, token.as_deref(), None)?;
            all.append(&mut page);
            match next {
                Some(t) if !t.is_empty() => token = Some(t),
                _ => return Ok(all),
            }
        }
    }

    /// GETs an object; HTTP 404 is `None`.
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        validate_key(&self.id, key)?;
        let full = self.full_key(key);
        let url = self.bucket.get_object(Some(&self.creds), &full).sign(SIGN_TTL);
        let mut resp = self.agent.get(url.as_str()).call().map_err(|e| self.err(format!("request failed: {e}")))?;
        let status = resp.status().as_u16();
        match status {
            200 => resp
                .body_mut()
                .read_to_vec()
                .map(Some)
                .map_err(|e| self.err(format!("cannot read {key}: {e}"))),
            404 => Ok(None),
            _ => {
                let body = resp.body_mut().read_to_string().unwrap_or_default();
                Err(self.err(self.status_message(status, &body)))
            }
        }
    }

    /// PUTs an object.
    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        validate_key(&self.id, key)?;
        let full = self.full_key(key);
        let url = self.bucket.put_object(Some(&self.creds), &full).sign(SIGN_TTL);
        let mut resp = self.agent.put(url.as_str()).send(bytes).map_err(|e| self.err(format!("request failed: {e}")))?;
        let status = resp.status().as_u16();
        if (200..300).contains(&status) {
            return Ok(());
        }
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        Err(self.err(self.status_message(status, &body)))
    }

    /// DELETEs an object; 404 counts as success.
    fn delete(&self, key: &str) -> Result<()> {
        validate_key(&self.id, key)?;
        let full = self.full_key(key);
        let url = self.bucket.delete_object(Some(&self.creds), &full).sign(SIGN_TTL);
        let mut resp = self.agent.delete(url.as_str()).call().map_err(|e| self.err(format!("request failed: {e}")))?;
        let status = resp.status().as_u16();
        if (200..300).contains(&status) || status == 404 {
            return Ok(());
        }
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        Err(self.err(self.status_message(status, &body)))
    }

    /// Lists at most one key, which proves endpoint, region, bucket and
    /// credentials all work.
    fn test_connection(&self) -> Result<()> {
        self.list_page("", None, Some(1)).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test credentials (not real).
    fn secrets() -> S3Secrets {
        S3Secrets { access_key: "AKIDEXAMPLE".into(), secret_key: "secret".into() }
    }

    /// Path-style puts the bucket in the path; virtual-host in the host.
    /// A custom endpoint and prefix are honored.
    #[test]
    fn presigned_url_shape() {
        let path = S3Target::new("t", "https://s3.example.test", "auto", "bk", "/dots", true, &secrets()).unwrap();
        let u = path.bucket.get_object(Some(&path.creds), &path.full_key("zed/a.json")).sign(SIGN_TTL);
        assert_eq!(u.host_str(), Some("s3.example.test"));
        assert_eq!(u.path(), "/bk/dots/zed/a.json");
        assert!(u.query().unwrap_or("").contains("X-Amz-Signature="));

        let vh = S3Target::new("t", "https://s3.example.test", "auto", "bk", "", false, &secrets()).unwrap();
        let u = vh.bucket.put_object(Some(&vh.creds), &vh.full_key("a.json")).sign(SIGN_TTL);
        assert_eq!(u.host_str(), Some("bk.s3.example.test"));
        assert_eq!(u.path(), "/a.json");
    }

    /// A bad endpoint is a clear error, not a panic.
    #[test]
    fn bad_endpoint() {
        assert!(S3Target::new("t", "not a url", "r", "b", "", true, &secrets()).is_err());
        assert!(S3Target::new("t", "ftp://x.test", "r", "b", "", true, &secrets()).is_err());
    }

    /// Live test against a real S3-compatible bucket; skipped unless all
    /// DOTSYNC_TEST_S3_* env vars are set. Uses a unique prefix and cleans up.
    #[test]
    fn integration_round_trip() {
        let var = |n: &str| std::env::var(format!("DOTSYNC_TEST_S3_{n}")).ok();
        let (Some(endpoint), Some(region), Some(bucket), Some(access_key), Some(secret_key)) =
            (var("ENDPOINT"), var("REGION"), var("BUCKET"), var("ACCESS_KEY"), var("SECRET_KEY"))
        else {
            eprintln!("skipped: DOTSYNC_TEST_S3_{{ENDPOINT,REGION,BUCKET,ACCESS_KEY,SECRET_KEY}} not set");
            return;
        };
        let prefix = format!("dotsync-test-{}/", std::process::id());
        let t = S3Target::new("it", &endpoint, &region, &bucket, &prefix, true, &S3Secrets { access_key, secret_key }).unwrap();
        t.test_connection().unwrap();
        t.put("a/b.txt", b"hello").unwrap();
        assert_eq!(t.get("a/b.txt").unwrap().as_deref(), Some(&b"hello"[..]));
        assert_eq!(t.get("missing.txt").unwrap(), None);
        assert_eq!(t.list("a/").unwrap().len(), 1);
        t.delete("a/b.txt").unwrap();
        assert_eq!(t.get("a/b.txt").unwrap(), None);
    }
}
