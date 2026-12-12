//! Deserialization helpers that mirror the C# (Newtonsoft.Json) tolerance for
//! `null` values: `null` strings become empty strings, `null` value-type fields
//! become their default, `null` lists become empty lists and `null` list
//! entries are skipped. A missing field is handled by the containing struct's
//! `#[serde(default)]`; these helpers only run for fields that are present.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};

/// Deserializes `Option<T>`, mapping JSON `null` to `T::default()`.
pub(crate) fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Deserializes a secret kind: JSON `null` becomes `"token"`, matching the C#
/// `profile.SecretKind ?? "token"` normalization. Present values (including an
/// empty string) are kept as-is.
pub(crate) fn null_to_secret_kind<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_else(|| "token".to_owned()))
}

/// Deserializes `Option<Vec<Option<T>>>`: a JSON `null` list becomes an empty
/// list and `null` entries are dropped, matching
/// `(document.Accounts ?? new()).Where(account => account != null)`.
pub(crate) fn null_list_dropping_null_entries<'de, D, T>(
    deserializer: D,
) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let values = Option::<Vec<Option<T>>>::deserialize(deserializer)?;
    Ok(values.unwrap_or_default().into_iter().flatten().collect())
}
