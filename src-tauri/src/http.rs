//! Response bodies with a size limit, so a misbehaving or hostile server can't make Quayside
//! buffer an unbounded amount of memory.

use serde::de::DeserializeOwned;

#[derive(Debug, thiserror::Error)]
pub enum BodyError {
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error("The response was larger than {} MB.", .0.div_ceil(1 << 20))]
    TooLarge(u64),
    #[error("The response couldn't be read: {0}")]
    Json(#[from] serde_json::Error),
}

/// Reads at most `limit` bytes, rejecting a larger declared length before reading anything.
pub async fn read_capped(response: reqwest::Response, limit: u64) -> Result<Vec<u8>, BodyError> {
    read_capped_with(response, limit, |_, _| {}).await
}

/// Like `read_capped`, reporting bytes received so far and the declared total after each chunk.
pub async fn read_capped_with(mut response: reqwest::Response, limit: u64, mut progress: impl FnMut(u64, Option<u64>)) -> Result<Vec<u8>, BodyError> {
    let total = response.content_length();
    if total.is_some_and(|t| t > limit) {
        return Err(BodyError::TooLarge(limit));
    }
    let mut bytes = Vec::with_capacity(total.unwrap_or(0) as usize);
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() as u64 + chunk.len() as u64 > limit {
            return Err(BodyError::TooLarge(limit));
        }
        bytes.extend_from_slice(&chunk);
        progress(bytes.len() as u64, total);
    }
    Ok(bytes)
}

pub async fn text_capped(response: reqwest::Response, limit: u64) -> Result<String, BodyError> {
    let bytes = read_capped(response, limit).await?;
    Ok(String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

pub async fn json_capped<T: DeserializeOwned>(response: reqwest::Response, limit: u64) -> Result<T, BodyError> {
    Ok(serde_json::from_slice(&read_capped(response, limit).await?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(body: &'static str) -> reqwest::Response {
        ::http::Response::builder().status(200).body(body).unwrap().into()
    }

    #[tokio::test]
    async fn oversized_bodies_are_rejected() {
        assert!(matches!(read_capped(response("0123456789"), 9).await, Err(BodyError::TooLarge(9))));
        assert_eq!(read_capped(response("0123456789"), 10).await.unwrap(), b"0123456789");
    }

    #[tokio::test]
    async fn json_is_parsed_within_the_limit() {
        let value: serde_json::Value = json_capped(response(r#"{"ok":true}"#), 64).await.unwrap();
        assert_eq!(value["ok"], true);
        assert!(matches!(json_capped::<serde_json::Value>(response("not json"), 64).await, Err(BodyError::Json(_))));
    }
}
