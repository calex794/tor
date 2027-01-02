//! DROP-07b: bounded, strictly read-only listing of private FREE namespaces.
//! Listing is not proof that an object is orphaned or safe to delete. S3
//! errors, malformed pagination and provider clock uncertainty fail closed.
use super::chapter_s3_metrics::{self as metrics, Operation, Scope};
use aws_sdk_s3::{primitives::DateTime, Client};

use crate::domain::provider::{valid_private_bucket, StorageError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FreeListNamespace {
    Single,
    Pack,
}

impl FreeListNamespace {
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Single => "private/free-chapters/",
            Self::Pack => "private/free-packs/",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ListedFreeObject {
    pub object_key: String,
    pub size_bytes: u64,
    pub modified_at_unix: Option<i64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FreeListPage {
    pub listed: Vec<ListedFreeObject>,
    pub next_token: Option<String>,
}

pub struct S3FreeInventoryLister {
    client: Client,
}

impl S3FreeInventoryLister {
    pub fn new(client: Client) -> Self {
        Self { client }
    }

    /// An opaque S3 pagination token is scoped to caller-selected bucket and
    /// namespace. Never accept one supplied by a browser, user or public API.
    pub async fn list_page(
        &self,
        bucket: &str,
        namespace: FreeListNamespace,
        continuation: Option<&str>,
        limit: u32,
    ) -> Result<FreeListPage, StorageError> {
        if !valid_private_bucket(bucket)
            || !(1..=128).contains(&limit)
            || continuation.is_some_and(|token| {
                token.is_empty() || token.len() > 1024 || token.chars().any(char::is_control)
            })
        {
            return Err(StorageError::Invalid);
        }
        let max_keys = i32::try_from(limit).map_err(|_| StorageError::Invalid)?;
        let max_items = usize::try_from(limit).map_err(|_| StorageError::Invalid)?;
        let mut request = self
            .client
            .list_objects_v2()
            .bucket(bucket)
            .prefix(namespace.prefix())
            .max_keys(max_keys);
        if let Some(token) = continuation {
            request = request.continuation_token(token);
        }
        let scope = match namespace {
            FreeListNamespace::Single => Scope::FreeSingle,
            FreeListNamespace::Pack => Scope::FreePack,
        };
        metrics::request(scope, Operation::List);
        let response = request
            .send()
            .await
            .map_err(|_| StorageError::Unavailable)?;
        let contents = response.contents();
        if contents.len() > max_items {
            return Err(StorageError::Corrupt);
        }
        let mut listed = Vec::with_capacity(contents.len());
        let mut previous: Option<&str> = None;
        for object in contents {
            let key = object.key().ok_or(StorageError::Corrupt)?;
            if !key.starts_with(namespace.prefix())
                || key.len() > 260
                || key.contains("//")
                || key
                    .split('/')
                    .any(|segment| segment == "." || segment == "..")
                || key.bytes().any(|byte| {
                    !(byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.'))
                })
                || previous.is_some_and(|last| key <= last)
            {
                return Err(StorageError::Corrupt);
            }
            let size = object.size().ok_or(StorageError::Corrupt)?;
            if !(0..=16_777_216).contains(&size) {
                return Err(StorageError::Corrupt);
            }
            listed.push(ListedFreeObject {
                object_key: key.to_owned(),
                size_bytes: u64::try_from(size).map_err(|_| StorageError::Corrupt)?,
                modified_at_unix: object.last_modified().map(DateTime::secs),
            });
            previous = Some(key);
        }
        let has_more = response.is_truncated().unwrap_or(false);
        let next_token = if has_more {
            let token = response
                .next_continuation_token()
                .ok_or(StorageError::Unavailable)?;
            if token.is_empty() || token.len() > 1024 || Some(token) == continuation {
                return Err(StorageError::Unavailable);
            }
            Some(token.to_owned())
        } else {
            None
        };
        Ok(FreeListPage { listed, next_token })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_fixed_namespaces_cannot_escape_private_free_storage() {
        const PREFIXES: [&str; 2] = [
            FreeListNamespace::Single.prefix(),
            FreeListNamespace::Pack.prefix(),
        ];
        assert_eq!(PREFIXES, ["private/free-chapters/", "private/free-packs/"]);
    }
}
