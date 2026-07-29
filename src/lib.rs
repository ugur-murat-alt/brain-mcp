pub mod native_store;
pub mod web;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    hash::{Hash, Hasher},
    io,
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::UNIX_EPOCH,
};

use rmcp::{
    ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerInfo},
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug)]
pub struct BrainVault {
    root: PathBuf,
    state_dir: PathBuf,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoredIndex {
    notes: BTreeMap<String, IndexedNote>,
}

#[derive(Debug, Serialize, Deserialize)]
struct IndexedNote {
    fingerprint: String,
    title: Option<String>,
    links: Vec<String>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct GraphNeighbors {
    pub path: String,
    pub outbound: Vec<String>,
    pub inbound: Vec<String>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct CaptureResult {
    pub inbox_path: String,
    pub suggested_project: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateProposal {
    pub id: String,
    pub path: String,
    pub heading: String,
    pub content: String,
    pub expected_revision: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoredProposals {
    proposals: BTreeMap<String, UpdateProposal>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct ValidationIssue {
    pub code: String,
    pub message: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct ValidationReport {
    pub path: String,
    pub issues: Vec<ValidationIssue>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct IndexRefresh {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct IndexStatus {
    pub note_count: usize,
    pub link_count: usize,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct BrainStatus {
    pub root: PathBuf,
    pub has_canonical_entry: bool,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct SearchMatch {
    pub path: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct ContextResolution {
    pub cwd: String,
    pub project_key: Option<String>,
    pub canonical_note: Option<String>,
    pub match_method: Option<String>,
    pub policy_path: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct CanonicalMatch {
    pub path: String,
    pub title: String,
    pub match_reason: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct ContextSection {
    pub heading: String,
    pub content: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct ContextPack {
    pub project_key: Option<String>,
    pub canonical_note: Option<String>,
    pub sections: Vec<ContextSection>,
}

#[derive(Debug)]
struct ProjectRoute {
    key: String,
    root: String,
    canonical_note: String,
}

impl BrainVault {
    pub fn open(root: impl AsRef<Path>) -> io::Result<Self> {
        let state_dir = default_state_dir();
        Self::open_with_state(root, state_dir)
    }

    pub fn open_with_state(
        root: impl AsRef<Path>,
        state_dir: impl AsRef<Path>,
    ) -> io::Result<Self> {
        let root = root.as_ref().canonicalize()?;
        if !root.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "vault root is not a directory",
            ));
        }
        let state_dir = state_dir.as_ref().to_path_buf();
        fs::create_dir_all(&state_dir)?;
        Ok(Self { root, state_dir })
    }

    pub fn status(&self) -> BrainStatus {
        BrainStatus {
            root: self.root.clone(),
            has_canonical_entry: self.root.join("Beyin.md").is_file(),
        }
    }

    pub fn refresh_index(&self) -> io::Result<IndexRefresh> {
        let mut index = self.load_index()?;
        let before: BTreeSet<_> = index.notes.keys().cloned().collect();
        let mut seen = BTreeSet::new();
        let mut paths = Vec::new();
        self.markdown_paths(&self.root, &mut paths)?;
        let mut added = 0;
        let mut updated = 0;
        for path in paths {
            let relative = relative_path(&self.root, &path);
            seen.insert(relative.clone());
            let fingerprint = file_fingerprint(&path)?;
            if index
                .notes
                .get(&relative)
                .is_some_and(|note| note.fingerprint == fingerprint)
            {
                continue;
            }
            let content = fs::read_to_string(&path)?;
            let note = IndexedNote {
                fingerprint,
                title: note_title(&content),
                links: wikilinks(&content),
            };
            if index.notes.insert(relative, note).is_some() {
                updated += 1;
            } else {
                added += 1;
            }
        }
        let removed = before.difference(&seen).count();
        index.notes.retain(|path, _| seen.contains(path));
        self.save_index(&index)?;
        Ok(IndexRefresh {
            added,
            updated,
            removed,
        })
    }

    pub fn index_status(&self) -> io::Result<IndexStatus> {
        let index = self.load_index()?;
        Ok(IndexStatus {
            note_count: index.notes.len(),
            link_count: index.notes.values().map(|note| note.links.len()).sum(),
        })
    }

    pub fn graph_neighbors(&self, path: &str) -> io::Result<GraphNeighbors> {
        let relative = Self::relative_markdown_path(path)?
            .to_string_lossy()
            .replace('\\', "/");
        let index = self.load_index()?;
        let note = index.notes.get(&relative).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "note is not present in index")
        })?;
        let title = note.title.as_deref();
        let mut inbound: Vec<_> = index
            .notes
            .iter()
            .filter_map(|(candidate, indexed)| {
                indexed
                    .links
                    .iter()
                    .any(|link| {
                        link == &relative
                            || link == relative.trim_end_matches(".md")
                            || title == Some(link.as_str())
                    })
                    .then(|| candidate.clone())
            })
            .collect();
        inbound.sort();
        Ok(GraphNeighbors {
            path: relative,
            outbound: note.links.clone(),
            inbound,
        })
    }

    pub fn capture(&self, text: &str, cwd: Option<&str>) -> io::Result<CaptureResult> {
        let text = text.trim();
        if text.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "capture text is required",
            ));
        }
        let suggested_project = cwd
            .map(|directory| self.resolve_context(directory))
            .transpose()?
            .and_then(|context| context.project_key);
        let relative = "Gelen-Kutusu/Brain-Capture.md";
        let target = self.root.join(relative);
        let parent = target.parent().expect("inbox has parent");
        fs::create_dir_all(parent)?;
        let entry = format!("\n- {text}\n");
        if target.exists() {
            let mut existing = fs::read_to_string(&target)?;
            existing.push_str(&entry);
            let temporary = target.with_extension("md.tmp");
            fs::write(&temporary, existing)?;
            fs::rename(temporary, &target)?;
        } else {
            fs::write(&target, format!("# Brain Capture\n{entry}"))?;
        }
        Ok(CaptureResult {
            inbox_path: relative.to_owned(),
            suggested_project,
        })
    }

    pub fn propose_section_update(
        &self,
        path: &str,
        heading: &str,
        content: &str,
    ) -> io::Result<UpdateProposal> {
        if heading.trim().is_empty() || content.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "heading and content are required",
            ));
        }
        let current = self.read(path)?;
        let expected_revision = revision(&current);
        let id = revision(&format!(
            "{path}\n{heading}\n{content}\n{expected_revision}"
        ));
        let proposal = UpdateProposal {
            id: id.clone(),
            path: path.to_owned(),
            heading: heading.to_owned(),
            content: content.trim().to_owned(),
            expected_revision,
        };
        let mut proposals = self.load_proposals()?;
        proposals.proposals.insert(id, proposal.clone());
        self.save_proposals(&proposals)?;
        Ok(proposal)
    }

    pub fn apply_proposal(&self, id: &str, confirmed: bool) -> io::Result<()> {
        if !confirmed {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "explicit confirmation is required",
            ));
        }
        let mut proposals = self.load_proposals()?;
        let proposal = proposals
            .proposals
            .get(id)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "proposal was not found"))?;
        let current = self.read(&proposal.path)?;
        if revision(&current) != proposal.expected_revision {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "target note changed since proposal",
            ));
        }
        let updated = replace_section(&current, &proposal.heading, &proposal.content);
        let target = self
            .root
            .join(Self::relative_markdown_path(&proposal.path)?);
        let temporary = target.with_extension("md.tmp");
        fs::write(&temporary, updated)?;
        fs::rename(temporary, target)?;
        proposals.proposals.remove(id);
        self.save_proposals(&proposals)?;
        Ok(())
    }

    pub fn validate_note(&self, path: &str) -> io::Result<ValidationReport> {
        let content = self.read(path)?;
        let index = self.load_index()?;
        let mut issues = Vec::new();
        if !content.starts_with("---\n") {
            issues.push(ValidationIssue {
                code: "missing-frontmatter".to_owned(),
                message: "note does not start with a frontmatter block".to_owned(),
            });
        }
        for link in wikilinks(&content) {
            let path_match =
                index.notes.contains_key(&link) || index.notes.contains_key(&format!("{link}.md"));
            let title_match = index
                .notes
                .values()
                .any(|note| note.title.as_deref() == Some(&link));
            if !path_match && !title_match {
                issues.push(ValidationIssue {
                    code: "broken-wikilink".to_owned(),
                    message: format!("wikilink target not found: {link}"),
                });
            }
        }
        Ok(ValidationReport {
            path: path.to_owned(),
            issues,
        })
    }

    pub fn search(&self, query: &str, limit: usize) -> io::Result<Vec<SearchMatch>> {
        let query = query.trim();
        if query.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let query = query.to_lowercase();
        let mut matches = Vec::new();
        self.search_directory(&self.root, &query, limit, &mut matches)?;
        Ok(matches)
    }

    pub fn native_search(
        &self,
        query: &str,
        limit: usize,
    ) -> io::Result<Vec<crate::native_store::NativeSearchResult>> {
        crate::native_store::NativeGraphStore::open(self.native_state_dir())?.search(query, limit)
    }

    pub fn memory_capture(
        &self,
        input: crate::native_store::MemoryCapture,
    ) -> io::Result<crate::native_store::MemoryItem> {
        crate::native_store::NativeGraphStore::open(self.native_state_dir())?.capture_memory(input)
    }

    pub fn memory_recall(
        &self,
        query: &str,
        scopes: &[String],
        owner_id: &str,
        limit: usize,
        now: &str,
        actor_id: Option<&str>,
        active_scope: Option<&str>,
        anchor_memory_ids: &[String],
    ) -> io::Result<Vec<crate::native_store::MemoryRecallHit>> {
        let scope_refs = scopes.iter().map(String::as_str).collect::<Vec<_>>();
        let anchor_refs = anchor_memory_ids
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        crate::native_store::NativeGraphStore::open(self.native_state_dir())?
            .recall_memory_with_owner_context(
                query,
                &scope_refs,
                Some(owner_id),
                limit,
                now,
                actor_id,
                active_scope,
                &anchor_refs,
            )
    }

    pub fn memory_owned_by(&self, memory_id: &str, owner_id: &str) -> io::Result<bool> {
        crate::native_store::NativeGraphStore::open(self.native_state_dir())?
            .memory_owned_by(memory_id, owner_id)
    }

    pub fn promotion_owned_by(&self, proposal_id: &str, owner_id: &str) -> io::Result<bool> {
        crate::native_store::NativeGraphStore::open(self.native_state_dir())?
            .promotion_owned_by(proposal_id, owner_id)
    }

    pub fn memory_checkpoint(&self, memory_id: &str) -> io::Result<String> {
        crate::native_store::NativeGraphStore::open(self.native_state_dir())?
            .memory_checkpoint(memory_id)
    }

    pub fn memory_maintain(
        &self,
        as_of: &str,
        actor_id: &str,
        owner_id: &str,
    ) -> io::Result<Vec<crate::native_store::MemoryItem>> {
        crate::native_store::NativeGraphStore::open(self.native_state_dir())?
            .apply_memory_decay_for_owner(as_of, actor_id, owner_id)
    }

    pub fn memory_archive(
        &self,
        memory_id: &str,
        actor_id: &str,
        reason: &str,
    ) -> io::Result<crate::native_store::MemoryItem> {
        crate::native_store::NativeGraphStore::open(self.native_state_dir())?
            .archive_memory(memory_id, actor_id, reason)
    }

    pub fn memory_reinforce(
        &self,
        input: crate::native_store::MemoryReinforcementInput,
    ) -> io::Result<crate::native_store::MemoryReinforcementResult> {
        crate::native_store::NativeGraphStore::open(self.native_state_dir())?
            .reinforce_memory(input)
    }

    pub fn memory_relate(
        &self,
        source_memory_id: &str,
        target_memory_id: &str,
        relation: &str,
        explanation: &str,
        created_by: &str,
    ) -> io::Result<()> {
        crate::native_store::NativeGraphStore::open(self.native_state_dir())?
            .record_memory_relation(
                source_memory_id,
                target_memory_id,
                relation,
                explanation,
                created_by,
            )
    }

    pub fn memory_propose_promotion(
        &self,
        memory_id: &str,
        proposed_by: &str,
        reason: &str,
    ) -> io::Result<crate::native_store::MemoryPromotionProposal> {
        crate::native_store::NativeGraphStore::open(self.native_state_dir())?
            .propose_memory_promotion(memory_id, proposed_by, reason)
    }

    pub fn memory_apply_promotion(
        &self,
        proposal_id: &str,
        confirm: bool,
        confirmed_by: &str,
    ) -> io::Result<crate::native_store::MemoryItem> {
        crate::native_store::NativeGraphStore::open(self.native_state_dir())?
            .apply_memory_promotion(proposal_id, confirm, confirmed_by)
    }

    fn native_state_dir(&self) -> PathBuf {
        let state_root = self
            .state_dir
            .file_name()
            .is_some_and(|name| name == "index")
            .then(|| self.state_dir.parent())
            .flatten()
            .unwrap_or(&self.state_dir);
        state_root.join("native")
    }

    pub fn resolve_context(&self, cwd: &str) -> io::Result<ContextResolution> {
        let routes = self.project_routes()?;
        let cwd = normalize_path(cwd);
        let matched = routes
            .iter()
            .filter(|route| path_contains(&route.root, &cwd))
            .max_by_key(|route| route.root.len());

        Ok(ContextResolution {
            cwd,
            project_key: matched.map(|route| route.key.clone()),
            canonical_note: matched.map(|route| route.canonical_note.clone()),
            match_method: matched.map(|_| "longest-path".to_owned()),
            policy_path: "Hafiza-Sistemi/Hafiza-Politikasi.md".to_owned(),
        })
    }

    pub fn context_pack(&self, cwd: &str) -> io::Result<ContextPack> {
        let resolution = self.resolve_context(cwd)?;
        let sections = match resolution.canonical_note.as_deref() {
            Some(note) => selected_sections(&self.read(note)?),
            None => Vec::new(),
        };
        Ok(ContextPack {
            project_key: resolution.project_key,
            canonical_note: resolution.canonical_note,
            sections,
        })
    }

    pub fn find_canonical(&self, query: &str, limit: usize) -> io::Result<Vec<CanonicalMatch>> {
        let query = query.trim().to_lowercase();
        if query.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let mut paths = Vec::new();
        self.markdown_paths(&self.root, &mut paths)?;
        let mut matches = Vec::new();
        for path in paths {
            let content = fs::read_to_string(&path)?;
            let Some(title) = note_title(&content) else {
                continue;
            };
            if title.to_lowercase() == query {
                matches.push(CanonicalMatch {
                    path: relative_path(&self.root, &path),
                    title,
                    match_reason: "exact-title".to_owned(),
                });
                if matches.len() >= limit {
                    break;
                }
            }
        }
        Ok(matches)
    }

    pub fn read(&self, relative_path: &str) -> io::Result<String> {
        let relative_path = Self::relative_markdown_path(relative_path)?;
        let candidate = self.root.join(relative_path);
        let canonical = candidate.canonicalize()?;
        if !canonical.starts_with(&self.root) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "requested path is outside the vault",
            ));
        }
        fs::read_to_string(canonical)
    }

    fn load_proposals(&self) -> io::Result<StoredProposals> {
        let path = self.state_dir.join("proposals.json");
        if !path.exists() {
            return Ok(StoredProposals::default());
        }
        serde_json::from_slice(&fs::read(path)?)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    fn save_proposals(&self, proposals: &StoredProposals) -> io::Result<()> {
        let path = self.state_dir.join("proposals.json");
        let temporary = self.state_dir.join("proposals.json.tmp");
        fs::write(
            &temporary,
            serde_json::to_vec_pretty(proposals).expect("proposals serialize"),
        )?;
        fs::rename(temporary, path)
    }

    fn load_index(&self) -> io::Result<StoredIndex> {
        let path = self.state_dir.join("index.json");
        if !path.exists() {
            return Ok(StoredIndex::default());
        }
        serde_json::from_slice(&fs::read(path)?)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    fn save_index(&self, index: &StoredIndex) -> io::Result<()> {
        let path = self.state_dir.join("index.json");
        let temporary = self.state_dir.join("index.json.tmp");
        fs::write(
            &temporary,
            serde_json::to_vec_pretty(index).expect("index serializes"),
        )?;
        fs::rename(temporary, path)
    }

    fn project_routes(&self) -> io::Result<Vec<ProjectRoute>> {
        let registry = self.read("Proje-Hafizalari/proje-kayitlari.md")?;
        Ok(registry.lines().filter_map(parse_project_route).collect())
    }

    fn markdown_paths(&self, directory: &Path, paths: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            let file_type = entry.file_type()?;
            if file_type.is_symlink() || path.file_name().is_some_and(|name| name == ".obsidian") {
                continue;
            }
            if file_type.is_dir() {
                self.markdown_paths(&path, paths)?;
            } else if file_type.is_file()
                && path.extension().is_some_and(|extension| extension == "md")
            {
                paths.push(path);
            }
        }
        Ok(())
    }

    fn search_directory(
        &self,
        directory: &Path,
        query: &str,
        limit: usize,
        matches: &mut Vec<SearchMatch>,
    ) -> io::Result<()> {
        for entry in fs::read_dir(directory)? {
            if matches.len() >= limit {
                return Ok(());
            }
            let entry = entry?;
            let path = entry.path();
            let file_type = entry.file_type()?;
            if file_type.is_symlink() || path.file_name().is_some_and(|name| name == ".obsidian") {
                continue;
            }
            if file_type.is_dir() {
                self.search_directory(&path, query, limit, matches)?;
            } else if file_type.is_file()
                && path.extension().is_some_and(|extension| extension == "md")
            {
                self.search_file(&path, query, limit, matches)?;
            }
        }
        Ok(())
    }

    fn search_file(
        &self,
        path: &Path,
        query: &str,
        limit: usize,
        matches: &mut Vec<SearchMatch>,
    ) -> io::Result<()> {
        let content = fs::read_to_string(path)?;
        let relative_path = path
            .strip_prefix(&self.root)
            .expect("search path is below vault root")
            .to_string_lossy()
            .replace('\\', "/");
        for (index, line) in content.lines().enumerate() {
            if line.to_lowercase().contains(query) {
                matches.push(SearchMatch {
                    path: relative_path.clone(),
                    line: index + 1,
                    text: line.to_owned(),
                });
                if matches.len() >= limit {
                    break;
                }
            }
        }
        Ok(())
    }

    fn relative_markdown_path(value: &str) -> io::Result<&Path> {
        let path = Path::new(value);
        if value.trim().is_empty()
            || path.is_absolute()
            || path.extension().is_none_or(|extension| extension != "md")
            || path.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "requested path is outside the vault",
            ));
        }
        Ok(path)
    }
}

fn default_state_dir() -> PathBuf {
    if let Some(path) = std::env::var_os("BRAIN_MCP_STATE_DIR") {
        return PathBuf::from(path);
    }
    if let Some(path) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(path).join("brain-mcp/index");
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local/share/brain-mcp/index")
}

fn file_fingerprint(path: &Path) -> io::Result<String> {
    let metadata = fs::metadata(path)?;
    let modified = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    Ok(format!("{}:{modified}", metadata.len()))
}

fn wikilinks(content: &str) -> Vec<String> {
    let mut links = BTreeSet::new();
    let mut remainder = content;
    while let Some(start) = remainder.find("[[") {
        let after_start = &remainder[start + 2..];
        let Some(end) = after_start.find("]]") else {
            break;
        };
        let target = after_start[..end]
            .split('|')
            .next()
            .unwrap_or_default()
            .trim();
        if !target.is_empty() {
            links.insert(target.to_owned());
        }
        remainder = &after_start[end + 2..];
    }
    links.into_iter().collect()
}

fn revision(content: &str) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    content.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn replace_section(content: &str, heading: &str, replacement: &str) -> String {
    let marker = format!("## {heading}");
    let Some(start) = content.find(&marker) else {
        return format!("{}\n\n{marker}\n{replacement}\n", content.trim_end());
    };
    let after_heading = start + marker.len();
    let next = content[after_heading..]
        .find("\n## ")
        .map(|offset| after_heading + offset)
        .unwrap_or(content.len());
    format!(
        "{}{}\n{}\n{}",
        &content[..start],
        marker,
        replacement.trim(),
        &content[next..]
    )
}

fn parse_project_route(line: &str) -> Option<ProjectRoute> {
    let columns: Vec<_> = line
        .trim()
        .split('|')
        .map(|column| column.trim())
        .filter(|column| !column.is_empty())
        .collect();
    if columns.len() != 5 || columns[0] == "Proje Anahtarı" || columns[0].starts_with('-') {
        return None;
    }

    let value = |index: usize| columns[index].trim_matches('`').to_owned();
    let root = value(1);
    if root == "-" || value(4) != "aktif" {
        return None;
    }

    Some(ProjectRoute {
        key: value(0),
        root: normalize_path(&root),
        canonical_note: value(3),
    })
}

fn normalize_path(value: &str) -> String {
    let value = value.trim().replace('\\', "/");
    if value == "/" {
        value
    } else {
        value.trim_end_matches('/').to_owned()
    }
}

fn path_contains(root: &str, candidate: &str) -> bool {
    candidate == root
        || candidate
            .strip_prefix(root)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn note_title(content: &str) -> Option<String> {
    content
        .lines()
        .find_map(|line| line.trim().strip_prefix("# ").map(str::to_owned))
}

fn relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .expect("path is below vault root")
        .to_string_lossy()
        .replace('\\', "/")
}

fn selected_sections(content: &str) -> Vec<ContextSection> {
    const WANTED: [&str; 4] = [
        "Mevcut Durum",
        "Kararlar",
        "Açık İşler",
        "Sonraki Oturum İçin İlk Adımlar",
    ];
    let mut sections = Vec::new();
    let mut current: Option<(String, Vec<String>)> = None;
    for line in content.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            if let Some((heading, lines)) = current.take()
                && WANTED.contains(&heading.as_str())
            {
                sections.push(ContextSection {
                    heading,
                    content: lines.join("\n").trim().to_owned(),
                });
            }
            current = Some((heading.to_owned(), Vec::new()));
        } else if let Some((_, lines)) = &mut current {
            lines.push(line.to_owned());
        }
    }
    if let Some((heading, lines)) = current
        && WANTED.contains(&heading.as_str())
    {
        sections.push(ContextSection {
            heading,
            content: lines.join("\n").trim().to_owned(),
        });
    }
    sections
}

#[derive(Clone, Debug)]
pub struct MemoryAccessPolicy {
    actor_id: Option<String>,
    owner_id: Option<String>,
    allowed_scopes: Vec<String>,
    allow_human_confirmation: bool,
}

impl MemoryAccessPolicy {
    #[must_use]
    pub fn locked_down() -> Self {
        Self {
            actor_id: None,
            owner_id: None,
            allowed_scopes: Vec::new(),
            allow_human_confirmation: false,
        }
    }

    pub fn new(
        actor_id: impl Into<String>,
        owner_id: impl Into<String>,
        allowed_scopes: impl IntoIterator<Item = impl Into<String>>,
        allow_human_confirmation: bool,
    ) -> io::Result<Self> {
        let actor_id = actor_id.into();
        let owner_id = owner_id.into();
        let allowed_scopes = allowed_scopes
            .into_iter()
            .map(Into::into)
            .collect::<Vec<String>>();
        if actor_id.trim().is_empty()
            || owner_id.trim().is_empty()
            || allowed_scopes.is_empty()
            || allowed_scopes.iter().any(|scope| scope.trim().is_empty())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "memory policy requires actor, owner, and at least one scope",
            ));
        }
        Ok(Self {
            actor_id: Some(actor_id),
            owner_id: Some(owner_id),
            allowed_scopes,
            allow_human_confirmation,
        })
    }

    pub fn from_env() -> io::Result<Self> {
        let Some(actor_id) = std::env::var_os("BRAIN_MCP_ACTOR_ID") else {
            return Ok(Self::locked_down());
        };
        let owner_id = std::env::var("BRAIN_MCP_OWNER_ID").map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "BRAIN_MCP_OWNER_ID is required when memory actor policy is enabled",
            )
        })?;
        let scopes = std::env::var("BRAIN_MCP_ALLOWED_SCOPES").map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "BRAIN_MCP_ALLOWED_SCOPES is required when memory actor policy is enabled",
            )
        })?;
        let actor_id = actor_id.into_string().map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "memory actor must be UTF-8")
        })?;
        let allowed_scopes = scopes
            .split(',')
            .map(str::trim)
            .filter(|scope| !scope.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let allow_human_confirmation = std::env::var("BRAIN_MCP_ALLOW_HUMAN_CONFIRMATION")
            .is_ok_and(|value| matches!(value.as_str(), "1" | "true" | "TRUE"));
        Self::new(actor_id, owner_id, allowed_scopes, allow_human_confirmation)
    }

    fn actor_id(&self) -> io::Result<&str> {
        self.actor_id.as_deref().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "memory mutation is disabled until a trusted server actor policy is configured",
            )
        })
    }

    fn owner_id(&self) -> io::Result<&str> {
        self.owner_id.as_deref().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "memory access is disabled until a trusted server owner policy is configured",
            )
        })
    }

    fn allows_scope(&self, scope: &str) -> bool {
        self.allowed_scopes.iter().any(|allowed| {
            allowed == scope
                || allowed
                    .strip_suffix('*')
                    .is_some_and(|prefix| scope.starts_with(prefix))
        })
    }

    fn authorize_actor(&self, actor_id: &str) -> io::Result<()> {
        if self.actor_id()? != actor_id {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "request actor does not match the trusted server actor",
            ));
        }
        Ok(())
    }

    fn authorize_scopes(&self, scopes: &[String]) -> io::Result<()> {
        self.owner_id()?;
        if scopes.is_empty() || scopes.iter().any(|scope| !self.allows_scope(scope)) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "requested memory scope is not allowed by server policy",
            ));
        }
        Ok(())
    }

    fn authorize_capture(&self, input: &native_store::MemoryCapture) -> io::Result<()> {
        self.authorize_actor(&input.captured_by)?;
        if self.owner_id()? != input.owner_id
            || !self.allows_scope(&input.scope)
            || input
                .interpreted_by
                .as_deref()
                .is_some_and(|actor| actor != input.captured_by)
            || matches!(
                input.authority.as_str(),
                "human_asserted" | "human_confirmed"
            )
            || input.confirmed_by.is_some()
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "capture identity, owner, scope, or human authority is not allowed by server policy",
            ));
        }
        Ok(())
    }

    fn authorize_reinforcement(
        &self,
        input: &native_store::MemoryReinforcementInput,
    ) -> io::Result<()> {
        self.authorize_actor(&input.actor_id)?;
        if input.evidence_type == "direct_user_feedback" {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "direct user feedback evidence requires a trusted human channel",
            ));
        }
        Ok(())
    }

    fn authorize_human_confirmation(&self, confirmed_by: &str) -> io::Result<()> {
        if !self.allow_human_confirmation
            || self.owner_id()? != confirmed_by
            || !confirmed_by.starts_with("user:")
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "human confirmation requires a trusted out-of-band server policy",
            ));
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct BrainMcpServer {
    tool_router: ToolRouter<Self>,
    vault: Arc<BrainVault>,
    memory_policy: MemoryAccessPolicy,
}

impl BrainMcpServer {
    #[must_use]
    pub fn new(vault: BrainVault) -> Self {
        Self::with_memory_policy(vault, MemoryAccessPolicy::locked_down())
    }

    #[must_use]
    pub fn with_memory_policy(vault: BrainVault, memory_policy: MemoryAccessPolicy) -> Self {
        Self {
            tool_router: Self::tool_router(),
            vault: Arc::new(vault),
            memory_policy,
        }
    }

    fn authorize_memory(&self, memory_id: &str) -> io::Result<()> {
        let owner_id = self.memory_policy.owner_id()?;
        if !self.vault.memory_owned_by(memory_id, owner_id)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "memory does not belong to the trusted server owner",
            ));
        }
        Ok(())
    }

    fn authorize_promotion(&self, proposal_id: &str) -> io::Result<()> {
        let owner_id = self.memory_policy.owner_id()?;
        if !self.vault.promotion_owned_by(proposal_id, owner_id)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "promotion does not belong to the trusted server owner",
            ));
        }
        Ok(())
    }
}

#[derive(Deserialize, JsonSchema)]
struct SearchParams {
    query: String,
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
struct ResolveContextParams {
    cwd: String,
}

#[derive(Deserialize, JsonSchema)]
struct FindCanonicalParams {
    query: String,
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
struct CaptureParams {
    text: String,
    cwd: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct MemoryCaptureParams {
    memory_type: String,
    authority: String,
    origin_actor: String,
    captured_by: String,
    interpreted_by: Option<String>,
    confirmed_by: Option<String>,
    owner_id: String,
    scope: String,
    title: String,
    body: String,
    context: Option<String>,
    why_it_matters: Option<String>,
    provenance: Option<String>,
    confidence: Option<f64>,
    freshness_at: Option<String>,
    importance: Option<f64>,
    pinned: Option<bool>,
    expires_at: Option<String>,
}

impl From<MemoryCaptureParams> for crate::native_store::MemoryCapture {
    fn from(value: MemoryCaptureParams) -> Self {
        Self {
            memory_type: value.memory_type,
            authority: value.authority,
            origin_actor: value.origin_actor,
            captured_by: value.captured_by,
            interpreted_by: value.interpreted_by,
            confirmed_by: value.confirmed_by,
            owner_id: value.owner_id,
            scope: value.scope,
            title: value.title,
            body: value.body,
            context: value.context,
            why_it_matters: value.why_it_matters,
            provenance: value.provenance,
            confidence: value.confidence,
            freshness_at: value.freshness_at,
            importance: value.importance.unwrap_or(0.5),
            pinned: value.pinned.unwrap_or(false),
            expires_at: value.expires_at,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
struct MemoryRecallParams {
    query: String,
    scopes: Vec<String>,
    limit: Option<usize>,
    now: String,
    actor_id: Option<String>,
    active_scope: Option<String>,
    anchor_memory_ids: Option<Vec<String>>,
}

#[derive(Deserialize, JsonSchema)]
struct MemoryCheckpointParams {
    memory_id: String,
}

#[derive(Deserialize, JsonSchema)]
struct MemoryMaintainParams {
    as_of: String,
    actor_id: String,
}

#[derive(Deserialize, JsonSchema)]
struct MemoryArchiveParams {
    memory_id: String,
    actor_id: String,
    reason: String,
}

#[derive(Deserialize, JsonSchema)]
struct MemoryReinforceParams {
    memory_id: String,
    evidence_id: String,
    evidence_type: String,
    actor_id: String,
    provenance: String,
    reason: String,
    strength: f64,
}

impl From<MemoryReinforceParams> for crate::native_store::MemoryReinforcementInput {
    fn from(value: MemoryReinforceParams) -> Self {
        Self {
            memory_id: value.memory_id,
            evidence_id: value.evidence_id,
            evidence_type: value.evidence_type,
            actor_id: value.actor_id,
            provenance: value.provenance,
            reason: value.reason,
            strength: value.strength,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
struct MemoryRelateParams {
    source_memory_id: String,
    target_memory_id: String,
    relation: String,
    explanation: String,
    created_by: String,
}

#[derive(Deserialize, JsonSchema)]
struct MemoryProposePromotionParams {
    memory_id: String,
    proposed_by: String,
    reason: String,
}

#[derive(Deserialize, JsonSchema)]
struct MemoryApplyPromotionParams {
    proposal_id: String,
    confirm: bool,
    confirmed_by: String,
}

#[derive(Deserialize, JsonSchema)]
struct GraphNeighborsParams {
    path: String,
}

#[derive(Deserialize, JsonSchema)]
struct ValidateParams {
    path: String,
}

#[derive(Deserialize, JsonSchema)]
struct ProposeUpdateParams {
    path: String,
    heading: String,
    content: String,
}

#[derive(Deserialize, JsonSchema)]
struct ApplyProposalParams {
    id: String,
    confirm: bool,
}

#[derive(Deserialize, JsonSchema)]
struct ReadParams {
    path: String,
}

#[tool_router]
impl BrainMcpServer {
    #[tool(
        description = "Capture a short item into the Brain inbox and suggest a project from an optional working directory."
    )]
    async fn brain_capture(
        &self,
        Parameters(CaptureParams { text, cwd }): Parameters<CaptureParams>,
    ) -> CallToolResult {
        match self.vault.capture(&text, cwd.as_deref()) {
            Ok(capture) => structured_result(json!(capture)),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain capture failed: {error}"
            ))]),
        }
    }

    #[tool(
        description = "Archive a memory non-destructively with actor and reason; pinned or human-authority memories require a user actor."
    )]
    async fn brain_memory_archive(
        &self,
        Parameters(MemoryArchiveParams {
            memory_id,
            actor_id,
            reason,
        }): Parameters<MemoryArchiveParams>,
    ) -> CallToolResult {
        if let Err(error) = self
            .memory_policy
            .authorize_actor(&actor_id)
            .and_then(|()| self.authorize_memory(&memory_id))
        {
            return CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory archive denied: {error}"
            ))]);
        }
        match self.vault.memory_archive(&memory_id, &actor_id, &reason) {
            Ok(memory) => structured_result(json!({ "memory": memory })),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory archive failed: {error}"
            ))]),
        }
    }

    #[tool(
        description = "Capture one human-readable memory into the shared native Brain store while preserving origin, capturing agent, authority, scope, provenance, and lifecycle metadata."
    )]
    async fn brain_memory_capture(
        &self,
        Parameters(input): Parameters<MemoryCaptureParams>,
    ) -> CallToolResult {
        let input: crate::native_store::MemoryCapture = input.into();
        if let Err(error) = self.memory_policy.authorize_capture(&input) {
            return CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory capture denied: {error}"
            ))]);
        }
        match self.vault.memory_capture(input) {
            Ok(memory) => structured_result(json!({ "memory": memory })),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory capture failed: {error}"
            ))]),
        }
    }

    #[tool(
        description = "Render one native memory as natural human-readable Markdown without exposing machine metadata."
    )]
    async fn brain_memory_checkpoint(
        &self,
        Parameters(MemoryCheckpointParams { memory_id }): Parameters<MemoryCheckpointParams>,
    ) -> CallToolResult {
        if let Err(error) = self.authorize_memory(&memory_id) {
            return CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory checkpoint denied: {error}"
            ))]);
        }
        match self.vault.memory_checkpoint(&memory_id) {
            Ok(markdown) => {
                structured_result(json!({ "memory_id": memory_id, "markdown": markdown }))
            }
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory checkpoint failed: {error}"
            ))]),
        }
    }

    #[tool(
        description = "Apply deterministic, non-destructive salience decay as of an explicit timestamp; pinned memories are excluded and weak candidates become stale instead of being deleted."
    )]
    async fn brain_memory_maintain(
        &self,
        Parameters(MemoryMaintainParams { as_of, actor_id }): Parameters<MemoryMaintainParams>,
    ) -> CallToolResult {
        if let Err(error) = self.memory_policy.authorize_actor(&actor_id) {
            return CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory maintenance denied: {error}"
            ))]);
        }
        let owner_id = self.memory_policy.owner_id().expect("authorized owner");
        match self.vault.memory_maintain(&as_of, &actor_id, owner_id) {
            Ok(changed) => structured_result(json!({
                "as_of": as_of,
                "changed_count": changed.len(),
                "changed": changed
            })),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory maintenance failed: {error}"
            ))]),
        }
    }

    #[tool(
        description = "Record an explained typed relation between two memories without overwriting either memory."
    )]
    async fn brain_memory_relate(
        &self,
        Parameters(MemoryRelateParams {
            source_memory_id,
            target_memory_id,
            relation,
            explanation,
            created_by,
        }): Parameters<MemoryRelateParams>,
    ) -> CallToolResult {
        if let Err(error) = self
            .memory_policy
            .authorize_actor(&created_by)
            .and_then(|()| self.authorize_memory(&source_memory_id))
            .and_then(|()| self.authorize_memory(&target_memory_id))
        {
            return CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory relation denied: {error}"
            ))]);
        }
        match self.vault.memory_relate(
            &source_memory_id,
            &target_memory_id,
            &relation,
            &explanation,
            &created_by,
        ) {
            Ok(()) => structured_result(json!({
                "source_memory_id": source_memory_id,
                "target_memory_id": target_memory_id,
                "relation": relation,
                "recorded": true
            })),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory relation failed: {error}"
            ))]),
        }
    }

    #[tool(
        description = "Create a revision-bound proposal to promote an agent candidate memory to human-confirmed authority."
    )]
    async fn brain_memory_propose_promotion(
        &self,
        Parameters(MemoryProposePromotionParams {
            memory_id,
            proposed_by,
            reason,
        }): Parameters<MemoryProposePromotionParams>,
    ) -> CallToolResult {
        if let Err(error) = self
            .memory_policy
            .authorize_actor(&proposed_by)
            .and_then(|()| self.authorize_memory(&memory_id))
        {
            return CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory promotion proposal denied: {error}"
            ))]);
        }
        match self
            .vault
            .memory_propose_promotion(&memory_id, &proposed_by, &reason)
        {
            Ok(proposal) => structured_result(json!({ "proposal": proposal })),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory promotion proposal failed: {error}"
            ))]),
        }
    }

    #[tool(
        description = "Apply a memory promotion proposal only with explicit user confirmation and a matching memory revision."
    )]
    async fn brain_memory_apply_promotion(
        &self,
        Parameters(MemoryApplyPromotionParams {
            proposal_id,
            confirm,
            confirmed_by,
        }): Parameters<MemoryApplyPromotionParams>,
    ) -> CallToolResult {
        if let Err(error) = self
            .memory_policy
            .authorize_human_confirmation(&confirmed_by)
            .and_then(|()| self.authorize_promotion(&proposal_id))
        {
            return CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory promotion denied: {error}"
            ))]);
        }
        match self
            .vault
            .memory_apply_promotion(&proposal_id, confirm, &confirmed_by)
        {
            Ok(memory) => structured_result(json!({ "memory": memory })),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory promotion apply failed: {error}"
            ))]),
        }
    }

    #[tool(
        description = "Recall human-readable memories from the shared native Brain store with deterministic explainable ranking and explicit scope filtering."
    )]
    async fn brain_memory_recall(
        &self,
        Parameters(MemoryRecallParams {
            query,
            scopes,
            limit,
            now,
            actor_id,
            active_scope,
            anchor_memory_ids,
        }): Parameters<MemoryRecallParams>,
    ) -> CallToolResult {
        let anchor_memory_ids = anchor_memory_ids.unwrap_or_default();
        let authorization = self.memory_policy.authorize_scopes(&scopes).and_then(|()| {
            let trusted_actor = self.memory_policy.actor_id()?;
            if actor_id
                .as_deref()
                .is_some_and(|requested| requested != trusted_actor)
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "recall actor does not match the trusted server actor",
                ));
            }
            if active_scope
                .as_deref()
                .is_some_and(|scope| !self.memory_policy.allows_scope(scope))
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "active recall scope is not allowed by server policy",
                ));
            }
            for memory_id in &anchor_memory_ids {
                self.authorize_memory(memory_id)?;
            }
            Ok(())
        });
        if let Err(error) = authorization {
            return CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory recall denied: {error}"
            ))]);
        }
        let owner_id = self.memory_policy.owner_id().expect("authorized owner");
        let trusted_actor = self.memory_policy.actor_id().expect("authorized actor");
        match self.vault.memory_recall(
            &query,
            &scopes,
            owner_id,
            limit.unwrap_or(10).min(100),
            &now,
            Some(trusted_actor),
            active_scope.as_deref(),
            &anchor_memory_ids,
        ) {
            Ok(hits) => structured_result(json!({ "hits": hits })),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory recall failed: {error}"
            ))]),
        }
    }

    #[tool(
        description = "Reinforce a memory from unique explicit evidence; duplicate evidence is idempotent and reinforcement never promotes authority."
    )]
    async fn brain_memory_reinforce(
        &self,
        Parameters(input): Parameters<MemoryReinforceParams>,
    ) -> CallToolResult {
        let input: crate::native_store::MemoryReinforcementInput = input.into();
        if let Err(error) = self
            .memory_policy
            .authorize_reinforcement(&input)
            .and_then(|()| self.authorize_memory(&input.memory_id))
        {
            return CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory reinforcement denied: {error}"
            ))]);
        }
        match self.vault.memory_reinforce(input) {
            Ok(result) => structured_result(json!({ "reinforcement": result })),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain memory reinforcement failed: {error}"
            ))]),
        }
    }

    #[tool(
        description = "Validate frontmatter and wikilinks in one Brain note without changing it."
    )]
    async fn brain_validate_note(
        &self,
        Parameters(ValidateParams { path }): Parameters<ValidateParams>,
    ) -> CallToolResult {
        match self.vault.validate_note(&path) {
            Ok(report) => structured_result(json!(report)),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain validation failed: {error}"
            ))]),
        }
    }

    #[tool(
        description = "Create a revision-bound proposal to replace one Markdown section; does not write the note."
    )]
    async fn brain_propose_section_update(
        &self,
        Parameters(ProposeUpdateParams {
            path,
            heading,
            content,
        }): Parameters<ProposeUpdateParams>,
    ) -> CallToolResult {
        match self.vault.propose_section_update(&path, &heading, &content) {
            Ok(proposal) => structured_result(json!(proposal)),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain update proposal failed: {error}"
            ))]),
        }
    }

    #[tool(
        description = "Atomically apply a proposed section update only when confirm is true and the target revision is unchanged."
    )]
    async fn brain_apply_proposal(
        &self,
        Parameters(ApplyProposalParams { id, confirm }): Parameters<ApplyProposalParams>,
    ) -> CallToolResult {
        match self.vault.apply_proposal(&id, confirm) {
            Ok(()) => structured_result(json!({ "applied": true, "id": id })),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain proposal apply failed: {error}"
            ))]),
        }
    }

    #[tool(
        description = "Return outgoing and incoming wikilink neighbors for an indexed Brain note."
    )]
    async fn brain_graph_neighbors(
        &self,
        Parameters(GraphNeighborsParams { path }): Parameters<GraphNeighborsParams>,
    ) -> CallToolResult {
        match self.vault.graph_neighbors(&path) {
            Ok(neighbors) => structured_result(json!(neighbors)),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain graph lookup failed: {error}"
            ))]),
        }
    }

    #[tool(description = "Return persistent Brain index status without reading the vault.")]
    async fn brain_index_status(&self) -> CallToolResult {
        match self.vault.index_status() {
            Ok(status) => structured_result(json!(status)),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain index status failed: {error}"
            ))]),
        }
    }

    #[tool(description = "Incrementally refresh the persistent Brain metadata and wikilink index.")]
    async fn brain_refresh_index(&self) -> CallToolResult {
        match self.vault.refresh_index() {
            Ok(refresh) => structured_result(json!(refresh)),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain index refresh failed: {error}"
            ))]),
        }
    }

    #[tool(description = "Return the configured Brain vault status.")]
    async fn brain_status(&self) -> CallToolResult {
        let status = self.vault.status();
        structured_result(json!({
            "root": status.root,
            "has_canonical_entry": status.has_canonical_entry,
        }))
    }

    #[tool(description = "Resolve a working directory to its canonical Brain project context.")]
    async fn brain_resolve_context(
        &self,
        Parameters(ResolveContextParams { cwd }): Parameters<ResolveContextParams>,
    ) -> CallToolResult {
        match self.vault.resolve_context(&cwd) {
            Ok(resolution) => structured_result(json!(resolution)),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain context resolution failed: {error}"
            ))]),
        }
    }

    #[tool(
        description = "Return a minimal decision, status, open-work and next-step pack for a project context."
    )]
    async fn brain_context_pack(
        &self,
        Parameters(ResolveContextParams { cwd }): Parameters<ResolveContextParams>,
    ) -> CallToolResult {
        match self.vault.context_pack(&cwd) {
            Ok(pack) => structured_result(json!(pack)),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain context pack failed: {error}"
            ))]),
        }
    }

    #[tool(description = "Find canonical Brain notes by exact Markdown title.")]
    async fn brain_find_canonical(
        &self,
        Parameters(FindCanonicalParams { query, limit }): Parameters<FindCanonicalParams>,
    ) -> CallToolResult {
        match self
            .vault
            .find_canonical(&query, limit.unwrap_or(20).min(100))
        {
            Ok(matches) => structured_result(json!({ "matches": matches })),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain canonical lookup failed: {error}"
            ))]),
        }
    }

    #[tool(description = "Search the native SQLite FTS index for Brain note titles and content.")]
    async fn brain_native_search(
        &self,
        Parameters(SearchParams { query, limit }): Parameters<SearchParams>,
    ) -> CallToolResult {
        match self
            .vault
            .native_search(&query, limit.unwrap_or(10).min(50))
        {
            Ok(matches) => structured_result(json!({ "matches": matches })),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain native search failed: {error}"
            ))]),
        }
    }

    #[tool(description = "Search Markdown notes in Brain by case-insensitive text.")]
    async fn brain_search(
        &self,
        Parameters(SearchParams { query, limit }): Parameters<SearchParams>,
    ) -> CallToolResult {
        match self.vault.search(&query, limit.unwrap_or(20).min(100)) {
            Ok(matches) => structured_result(json!({ "matches": matches })),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain search failed: {error}"
            ))]),
        }
    }

    #[tool(description = "Read one Markdown note relative to the Brain vault root.")]
    async fn brain_read(
        &self,
        Parameters(ReadParams { path }): Parameters<ReadParams>,
    ) -> CallToolResult {
        match self.vault.read(&path) {
            Ok(content) => structured_result(json!({ "path": path, "content": content })),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Brain read failed: {error}"
            ))]),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for BrainMcpServer {
    fn get_info(&self) -> ServerInfo {
        ServerInfo::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(
            Implementation::new("brain-mcp", env!("CARGO_PKG_VERSION"))
                .with_title("Brain MCP")
                .with_description(
                    "Policy-aware access to an Obsidian Brain vault and a client-independent native AI memory runtime.",
                ),
        )
    }
}

fn structured_result(value: serde_json::Value) -> CallToolResult {
    let mut result = CallToolResult::structured(value);
    result.content = vec![ContentBlock::text("Brain query completed.")];
    result
}

#[cfg(test)]
mod tests {
    use std::{fs, io};

    use tempfile::tempdir;

    use super::{BrainMcpServer, BrainVault, MemoryAccessPolicy};
    use crate::native_store::MemoryCapture;

    #[test]
    fn status_reports_the_vault_root_and_canonical_entry() {
        let root = tempdir().expect("temporary vault root");
        fs::write(root.path().join("Beyin.md"), "# Beyin\n").expect("canonical entry");

        let vault = BrainVault::open(root.path()).expect("open vault");
        let status = vault.status();

        assert_eq!(status.root, root.path());
        assert!(status.has_canonical_entry);
    }

    #[test]
    fn search_finds_markdown_by_case_insensitive_content() {
        let root = tempdir().expect("temporary vault root");
        fs::create_dir(root.path().join("Bilgi-Tabani")).expect("knowledge directory");
        fs::write(root.path().join("Beyin.md"), "# Beyin\n").expect("canonical entry");
        fs::write(
            root.path().join("Bilgi-Tabani").join("Rust.md"),
            "# Rust\nMCP transport notes\n",
        )
        .expect("knowledge note");

        let vault = BrainVault::open(root.path()).expect("open vault");
        let matches = vault.search("mCp", 10).expect("search vault");

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].path, "Bilgi-Tabani/Rust.md");
        assert_eq!(matches[0].line, 2);
        assert_eq!(matches[0].text, "MCP transport notes");
    }

    #[test]
    fn mcp_server_exposes_exactly_the_brain_tools() {
        let root = tempdir().expect("temporary vault root");
        fs::write(root.path().join("Beyin.md"), "# Beyin\n").expect("canonical entry");

        let server = BrainMcpServer::new(BrainVault::open(root.path()).expect("open vault"));
        let names: Vec<_> = server
            .tool_router
            .list_all()
            .into_iter()
            .map(|tool| tool.name.into_owned())
            .collect();

        assert_eq!(
            names,
            [
                "brain_apply_proposal",
                "brain_capture",
                "brain_context_pack",
                "brain_find_canonical",
                "brain_graph_neighbors",
                "brain_index_status",
                "brain_memory_apply_promotion",
                "brain_memory_archive",
                "brain_memory_capture",
                "brain_memory_checkpoint",
                "brain_memory_maintain",
                "brain_memory_propose_promotion",
                "brain_memory_recall",
                "brain_memory_reinforce",
                "brain_memory_relate",
                "brain_native_search",
                "brain_propose_section_update",
                "brain_read",
                "brain_refresh_index",
                "brain_resolve_context",
                "brain_search",
                "brain_status",
                "brain_validate_note",
            ]
        );
    }

    #[test]
    fn read_rejects_path_traversal_outside_the_vault() {
        let root = tempdir().expect("temporary vault root");
        fs::write(root.path().join("Beyin.md"), "# Beyin\n").expect("canonical entry");

        let vault = BrainVault::open(root.path()).expect("open vault");
        let error = vault
            .read("../outside.md")
            .expect_err("path traversal must be rejected");

        assert!(error.to_string().contains("outside the vault"));
    }

    #[test]
    fn resolve_context_uses_the_longest_matching_project_root() {
        let root = tempdir().expect("temporary vault root");
        fs::create_dir_all(root.path().join("Proje-Hafizalari/brain-mcp"))
            .expect("project memory directory");
        fs::create_dir_all(root.path().join("Hafiza-Sistemi")).expect("policy directory");
        fs::write(root.path().join("Beyin.md"), "# Beyin\n").expect("canonical entry");
        fs::write(
            root.path().join("Proje-Hafizalari/proje-kayitlari.md"),
            "| Proje Anahtarı | Kanonik Kök | Git Common Dir | Proje Notu | Durum |\n\
             |---|---|---|---|---|\n\
             | `brain-mcp` | `/workspace/Brain-MCP` | `-` | `Proje-Hafizalari/brain-mcp/Brain-MCP.md` | aktif |\n",
        )
        .expect("project registry");
        fs::write(
            root.path().join("Proje-Hafizalari/brain-mcp/Brain-MCP.md"),
            "# Brain MCP\n",
        )
        .expect("project note");
        fs::write(
            root.path().join("Hafiza-Sistemi/Hafiza-Politikasi.md"),
            "# Hafıza Politikası\n",
        )
        .expect("policy note");

        let vault = BrainVault::open(root.path()).expect("open vault");
        let resolution = vault
            .resolve_context("/workspace/Brain-MCP/src")
            .expect("resolve context");

        assert_eq!(resolution.project_key.as_deref(), Some("brain-mcp"));
        assert_eq!(
            resolution.canonical_note.as_deref(),
            Some("Proje-Hafizalari/brain-mcp/Brain-MCP.md")
        );
        assert_eq!(resolution.match_method.as_deref(), Some("longest-path"));
        assert_eq!(
            resolution.policy_path,
            "Hafiza-Sistemi/Hafiza-Politikasi.md"
        );
    }

    #[test]
    fn find_canonical_prefers_an_exact_note_title_match() {
        let root = tempdir().expect("temporary vault root");
        fs::create_dir_all(root.path().join("Proje-Hafizalari/brain-mcp"))
            .expect("project memory directory");
        fs::write(root.path().join("Beyin.md"), "# Beyin\n").expect("canonical entry");
        fs::write(
            root.path().join("Proje-Hafizalari/brain-mcp/Brain-MCP.md"),
            "# Brain MCP\n\n## Kararlar\n",
        )
        .expect("project note");

        let vault = BrainVault::open(root.path()).expect("open vault");
        let matches = vault
            .find_canonical("brain mcp", 5)
            .expect("find canonical");

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].path, "Proje-Hafizalari/brain-mcp/Brain-MCP.md");
        assert_eq!(matches[0].title, "Brain MCP");
        assert_eq!(matches[0].match_reason, "exact-title");
    }

    #[test]
    fn context_pack_returns_only_the_relevant_project_sections() {
        let root = tempdir().expect("temporary vault root");
        fs::create_dir_all(root.path().join("Proje-Hafizalari/demo")).expect("project directory");
        fs::create_dir_all(root.path().join("Hafiza-Sistemi")).expect("policy directory");
        fs::write(root.path().join("Beyin.md"), "# Beyin\n").expect("entry");
        fs::write(
            root.path().join("Proje-Hafizalari/proje-kayitlari.md"),
            "| Proje Anahtarı | Kanonik Kök | Git Common Dir | Proje Notu | Durum |\n|---|---|---|---|---|\n| `demo` | `/workspace/demo` | `-` | `Proje-Hafizalari/demo/Demo.md` | aktif |\n",
        ).expect("registry");
        fs::write(
            root.path().join("Hafiza-Sistemi/Hafiza-Politikasi.md"),
            "# Politika\n",
        )
        .expect("policy");
        fs::write(
            root.path().join("Proje-Hafizalari/demo/Demo.md"),
            "# Demo\n\n## Mevcut Durum\nÇalışıyor.\n\n## Kararlar\n- Salt-okunur.\n\n## Açık İşler\n- Index.\n\n## Sonraki Oturum İçin İlk Adımlar\n1. Test et.\n\n## Gürültü\nBu bölümü döndürme.\n",
        ).expect("project note");

        let vault = BrainVault::open(root.path()).expect("open vault");
        let pack = vault
            .context_pack("/workspace/demo/src")
            .expect("context pack");

        assert_eq!(pack.project_key.as_deref(), Some("demo"));
        assert_eq!(pack.sections.len(), 4);
        assert_eq!(pack.sections[0].heading, "Mevcut Durum");
        assert_eq!(pack.sections[3].content, "1. Test et.");
    }

    #[test]
    fn refresh_index_persists_metadata_and_wikilinks_outside_the_vault() {
        let root = tempdir().expect("temporary vault root");
        let state = tempdir().expect("state directory");
        fs::write(root.path().join("Beyin.md"), "# Beyin\n[[Bilgi]]\n").expect("entry");
        fs::write(root.path().join("Bilgi.md"), "# Bilgi\n").expect("linked note");

        let vault = BrainVault::open_with_state(root.path(), state.path()).expect("open vault");
        let first = vault.refresh_index().expect("first refresh");
        let status = vault.index_status().expect("index status");

        assert_eq!(first.added, 2);
        assert_eq!(first.updated, 0);
        assert_eq!(status.note_count, 2);
        assert_eq!(status.link_count, 1);
        assert!(state.path().join("index.json").is_file());

        fs::write(root.path().join("Bilgi.md"), "# Bilgi\nGüncel\n").expect("update note");
        let second = vault.refresh_index().expect("second refresh");
        assert_eq!(second.added, 0);
        assert_eq!(second.updated, 1);
    }

    #[test]
    fn validate_note_reports_missing_frontmatter_and_broken_links() {
        let root = tempdir().expect("temporary vault root");
        let state = tempdir().expect("state directory");
        fs::write(root.path().join("Beyin.md"), "# Beyin\n[[Yok]]\n").expect("entry");
        let vault = BrainVault::open_with_state(root.path(), state.path()).expect("open vault");
        vault.refresh_index().expect("index");

        let report = vault.validate_note("Beyin.md").expect("validate note");
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.code == "missing-frontmatter")
        );
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.code == "broken-wikilink")
        );
    }

    #[test]
    fn proposal_requires_confirmation_and_rejects_stale_revisions() {
        let root = tempdir().expect("temporary vault root");
        let state = tempdir().expect("state directory");
        fs::write(
            root.path().join("Beyin.md"),
            "# Beyin\n\n## Kararlar\nEski.\n",
        )
        .expect("entry");
        let vault = BrainVault::open_with_state(root.path(), state.path()).expect("open vault");
        let proposal = vault
            .propose_section_update("Beyin.md", "Kararlar", "Yeni.")
            .expect("proposal");
        assert!(vault.apply_proposal(&proposal.id, false).is_err());
        vault
            .apply_proposal(&proposal.id, true)
            .expect("apply confirmed proposal");
        assert!(
            vault
                .read("Beyin.md")
                .expect("read")
                .contains("## Kararlar\nYeni.")
        );

        let stale = vault
            .propose_section_update("Beyin.md", "Kararlar", "Başka.")
            .expect("stale proposal");
        fs::write(
            root.path().join("Beyin.md"),
            "# Beyin\n\n## Kararlar\nDış değişiklik.\n",
        )
        .expect("external write");
        assert!(vault.apply_proposal(&stale.id, true).is_err());
    }

    #[test]
    fn memory_access_policy_rejects_request_identity_spoofing_and_human_authority() {
        let policy = MemoryAccessPolicy::new(
            "agent:hermes",
            "user:owner",
            ["shared", "project/*", "session/hermes/*"],
            false,
        )
        .expect("policy");
        let allowed = MemoryCapture {
            memory_type: "semantic".to_owned(),
            authority: "agent_interpretation".to_owned(),
            origin_actor: "user:owner".to_owned(),
            captured_by: "agent:hermes".to_owned(),
            interpreted_by: Some("agent:hermes".to_owned()),
            confirmed_by: None,
            owner_id: "user:owner".to_owned(),
            scope: "project/brain-mcp".to_owned(),
            title: "Policy test".to_owned(),
            body: "Trusted process identity request identity'den bağımsızdır.".to_owned(),
            context: None,
            why_it_matters: None,
            provenance: Some("security-test".to_owned()),
            confidence: Some(0.8),
            freshness_at: None,
            importance: 0.5,
            pinned: false,
            expires_at: None,
        };
        policy.authorize_capture(&allowed).expect("allowed capture");

        for spoofed in [
            MemoryCapture {
                captured_by: "agent:opencode".to_owned(),
                ..allowed.clone()
            },
            MemoryCapture {
                owner_id: "user:other".to_owned(),
                ..allowed.clone()
            },
            MemoryCapture {
                scope: "session/opencode/private".to_owned(),
                ..allowed.clone()
            },
            MemoryCapture {
                authority: "human_asserted".to_owned(),
                ..allowed.clone()
            },
        ] {
            assert_eq!(
                policy
                    .authorize_capture(&spoofed)
                    .expect_err("spoof must fail")
                    .kind(),
                io::ErrorKind::PermissionDenied
            );
        }
        assert_eq!(
            policy
                .authorize_human_confirmation("user:owner")
                .expect_err("human confirmation is default deny")
                .kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn capture_appends_to_inbox_and_triage_routes_by_project_context() {
        let root = tempdir().expect("temporary vault root");
        let state = tempdir().expect("state directory");
        fs::create_dir_all(root.path().join("Proje-Hafizalari")).expect("registry dir");
        fs::write(
            root.path().join("Proje-Hafizalari/proje-kayitlari.md"),
            "| Proje Anahtarı | Proje Kökü | Tür | Kanonik Not | Durum |\n| --- | --- | --- | --- | --- |\n| demo | /work/demo | proje | Proje-Hafizalari/demo.md | aktif |\n",
        ).expect("registry");
        let vault = BrainVault::open_with_state(root.path(), state.path()).expect("open vault");
        let capture = vault
            .capture("Yeni fikir", Some("/work/demo/src"))
            .expect("capture");
        assert_eq!(capture.suggested_project.as_deref(), Some("demo"));
        assert!(
            vault
                .read("Gelen-Kutusu/Brain-Capture.md")
                .expect("inbox")
                .contains("Yeni fikir")
        );
    }

    #[test]
    fn graph_neighbors_returns_inbound_and_outbound_wikilinks() {
        let root = tempdir().expect("temporary vault root");
        let state = tempdir().expect("state directory");
        fs::write(root.path().join("A.md"), "# A\n[[B]]\n").expect("a");
        fs::write(root.path().join("B.md"), "# B\n").expect("b");
        let vault = BrainVault::open_with_state(root.path(), state.path()).expect("open vault");
        vault.refresh_index().expect("index");
        let graph = vault.graph_neighbors("B.md").expect("neighbors");
        assert_eq!(graph.inbound, vec!["A.md"]);
        assert!(graph.outbound.is_empty());
    }
}
