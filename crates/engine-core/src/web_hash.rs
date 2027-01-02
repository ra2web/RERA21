//! Stream large browser downloads without a second in-memory copy of the archive.
use sha2::{Digest, Sha256};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
#[derive(Default)]
pub struct ArchiveDigest(Sha256);

#[wasm_bindgen]
impl ArchiveDigest {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, block: &[u8]) {
        self.0.update(block);
    }

    pub fn finish(self) -> String {
        format!("{:x}", self.0.finalize())
    }
}
