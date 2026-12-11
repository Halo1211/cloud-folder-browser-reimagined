//! Shared checksum-manifest API. Storage and cache behavior live in
//! `cfb-model`; the network crate re-exports that single implementation.

pub use cfb_model::{ChecksumManifestEntry, ChecksumManifestStore};
pub type ChecksumManifestError = cfb_model::ModelError;

#[cfg(test)]
mod tests {
    use super::ChecksumManifestStore;

    fn same_manifest_type(_: &cfb_model::ChecksumManifestStore) {}

    #[test]
    fn cfb_net_uses_the_cfb_model_manifest_store_type() {
        let store = ChecksumManifestStore::new(std::env::temp_dir().join("checksum-test.json"));
        same_manifest_type(&store);
    }
}
