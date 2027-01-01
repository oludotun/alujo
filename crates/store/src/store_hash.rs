//! Hash the existing canonical JSON byte stream, preserving all receipt IDs.
//! Only the value of "contents" is cached. Reuse a cloned BLAKE3 state when
//! its prefix is unchanged, otherwise process those bytes with Rayon.
use super::{Project, Result, json};
use crate::{model::Content, rules::canonical};
use serde::Serialize;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

#[derive(Default)]
struct ContentHash {
    bytes: Arc<Vec<u8>>,
    prefix: Vec<u8>,
    state: blake3::Hasher,
}

#[derive(Default, Serialize)]
#[serde(transparent)]
pub struct OpenProject {
    value: Project,
    #[serde(skip)]
    cache: Option<ContentHash>,
}

impl Deref for OpenProject {
    type Target = Project;
    fn deref(&self) -> &Project {
        &self.value
    }
}
impl DerefMut for OpenProject {
    fn deref_mut(&mut self) -> &mut Project {
        // Legacy direct field access cannot leave a stale content digest.
        self.cache = None;
        &mut self.value
    }
}

impl OpenProject {
    pub(super) fn prepare(value: Project) -> Result<(Self, String)> {
        let mut p = Self { value, cache: None };
        let view = p.arrangement();
        let hash = p.digest(&view)?;
        Ok((p, hash))
    }

    // Keep content IDs for referential validation. This projection is used
    // only by edits which cannot inspect, create or change a content record.
    pub(super) fn arrangement(&mut self) -> Project {
        let contents = std::mem::take(&mut self.value.contents);
        let mut view = self.value.clone();
        self.value.contents = contents;
        view.contents = self
            .value
            .contents
            .keys()
            .map(|k| (k.clone(), Content::default()))
            .collect();
        view
    }

    pub(super) fn install_arrangement(&mut self, mut view: Project) {
        view.contents = std::mem::take(&mut self.value.contents);
        self.value = view;
    }

    pub(super) fn frozen_notes(&self) -> Arc<Vec<u8>> {
        self.cache
            .as_ref()
            .expect("committed project has a digest")
            .bytes
            .clone()
    }

    pub(super) fn digest(&mut self, view: &Project) -> Result<String> {
        if self.cache.is_none() {
            self.cache = Some(ContentHash {
                bytes: Arc::new(serde_json::to_vec(&canonical(json!(self.value.contents)))?),
                ..Default::default()
            });
        }
        let cache = self.cache.as_mut().unwrap();
        let doc = canonical(json!(view));
        let mut prefix = vec![b'{'];
        let mut suffix = Vec::new();
        let mut buf = &mut prefix;
        let mut first = true;
        for (name, field) in doc.as_object().unwrap() {
            if matches!(name.as_str(), "comments" | "pins") {
                continue;
            }
            if !first {
                buf.push(b',');
            }
            first = false;
            serde_json::to_writer(&mut *buf, name)?;
            buf.push(b':');
            if name == "contents" {
                buf = &mut suffix;
            } else {
                serde_json::to_writer(&mut *buf, field)?;
            }
        }
        suffix.push(b'}');
        if prefix != cache.prefix {
            let mut state = blake3::Hasher::new();
            state.update(&prefix);
            if cache.bytes.len() >= 256 * 1024 {
                state.update_rayon(&cache.bytes);
            } else {
                state.update(&cache.bytes);
            }
            cache.prefix = prefix;
            cache.state = state;
        }
        Ok(cache.state.clone().update(&suffix).finalize().to_string())
    }
}
