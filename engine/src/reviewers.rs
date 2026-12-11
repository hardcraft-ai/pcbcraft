// SPDX-License-Identifier: Apache-2.0
//! The named reviewers of a project: who is asked to review its boards, whether their answer is
//! needed before a release, and which groups of questions are theirs. Kept in `reviewers.json` at
//! the top of the project, beside the notes; names only, no addresses (a project may be public:
//! where the invitations go is the business of the service that sends them).
//!
//! Each review gives every reviewer a key of their own, a link of their own: the page tells by it
//! who answers. The review keeps only a hash of each key, so that a key cannot be read from it.

use crate::json::Json;
use std::path::{Path, PathBuf};

pub const FILE: &str = "reviewers.json";

#[derive(Clone, Debug, PartialEq)]
pub struct Reviewer {
    pub name: String,
    /// Their answer is needed before the revision is released.
    pub required: bool,
    /// The groups of questions that are theirs (Power, Radio …): shown to them first.
    pub areas: Vec<String>,
}

impl Reviewer {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("name", self.name.as_str().into()),
            ("required", self.required.into()),
            ("areas", Json::Arr(self.areas.iter().map(|a| a.as_str().into()).collect())),
        ])
    }
}

/// Where a board's project keeps its reviewers.
pub fn file_of(board: &Path) -> PathBuf {
    crate::workspace::project_root(board)
        .filter(|r| r.is_dir())
        .unwrap_or_else(|| board.parent().unwrap_or(Path::new(".")).to_path_buf())
        .join(FILE)
}

pub fn read(board: &Path) -> Result<Vec<Reviewer>, String> {
    let f = file_of(board);
    let Ok(text) = std::fs::read_to_string(&f) else { return Ok(Vec::new()) };
    let j = Json::parse(&text).map_err(|e| format!("{}: {e}", f.display()))?;
    Ok(j.get("reviewers")
        .map(|r| r.as_arr().to_vec())
        .unwrap_or_default()
        .iter()
        .filter_map(|r| {
            Some(Reviewer {
                name: r.get("name")?.as_str()?.trim().to_string(),
                required: r.get("required").and_then(|v| v.as_bool()).unwrap_or(false),
                areas: r.get("areas").map(|a| a.as_arr().iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
            })
        })
        .filter(|r| !r.name.is_empty())
        .collect())
}

pub fn write(board: &Path, list: &[Reviewer]) -> Result<PathBuf, String> {
    let f = file_of(board);
    crate::workspace::guard(&f)?;
    let j = Json::obj(vec![("reviewers", Json::Arr(list.iter().map(Reviewer::to_json).collect()))]);
    std::fs::write(&f, j.pretty() + "\n").map_err(|e| format!("{}: {e}", f.display()))?;
    Ok(f)
}

/// Add a reviewer, or change one of the same name (names are told apart without case).
pub fn add(board: &Path, who: Reviewer) -> Result<(Vec<Reviewer>, PathBuf), String> {
    if who.name.trim().is_empty() {
        return Err("a reviewer needs a name".into());
    }
    let mut list = read(board)?;
    match list.iter_mut().find(|r| r.name.eq_ignore_ascii_case(&who.name)) {
        Some(r) => *r = who,
        None => list.push(who),
    }
    let f = write(board, &list)?;
    Ok((list, f))
}

pub fn remove(board: &Path, name: &str) -> Result<(Vec<Reviewer>, PathBuf), String> {
    let mut list = read(board)?;
    let n = list.len();
    list.retain(|r| !r.name.eq_ignore_ascii_case(name.trim()));
    if list.len() == n {
        return Err(format!("no reviewer {name}"));
    }
    let f = write(board, &list)?;
    Ok((list, f))
}

/// The hash a review keeps of a key: whoever has the review cannot make the key from it, the page
/// and the service that takes the answers tell the reviewer by it.
pub fn key_hash(key: &str) -> String {
    crate::service::sha256(key.as_bytes())
}
