//! Paired Peer directory and Target resolution (`PeerDirectory`, `TargetRef`).

use std::collections::BTreeSet;

use thiserror::Error;

/// Metadata for a paired remote Peer tracked by the Controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerInfo {
    pub node_id: [u8; 32],
    pub display_name: String,
    pub aliases: Vec<String>,
    pub groups: Vec<String>,
    pub is_controller_only: bool,
}

impl PeerInfo {
    /// Creates a paired Peer entry with no aliases or groups and Target capability enabled.
    pub fn new(node_id: [u8; 32], display_name: impl Into<String>) -> Self {
        Self {
            node_id,
            display_name: display_name.into(),
            aliases: Vec::new(),
            groups: Vec::new(),
            is_controller_only: false,
        }
    }

    pub fn with_aliases<I, S>(mut self, aliases: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.aliases = aliases.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_groups<I, S>(mut self, groups: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.groups = groups.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_controller_only(mut self, is_controller_only: bool) -> Self {
        self.is_controller_only = is_controller_only;
        self
    }
}

/// Concrete Target Node resolved from [`PeerDirectory`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedNode {
    pub node_id: [u8; 32],
    pub display_name: String,
    pub is_self: bool,
}

/// Resolved destination for a Command (`Node`) or fanned-out Batch (`Group`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetRef {
    Node(ResolvedNode),
    Group {
        group_name: String,
        members: Vec<ResolvedNode>,
    },
}

impl TargetRef {
    /// Human-readable label for prompts and copy formatting.
    pub fn display_label(&self) -> &str {
        match self {
            Self::Node(node) => &node.display_name,
            Self::Group { group_name, .. } => group_name,
        }
    }

    /// Returns all concrete Target Nodes represented by this reference.
    pub fn nodes(&self) -> Vec<&ResolvedNode> {
        match self {
            Self::Node(node) => vec![node],
            Self::Group { members, .. } => members.iter().collect(),
        }
    }

    pub fn is_group(&self) -> bool {
        matches!(self, Self::Group { .. })
    }
}

/// Errors produced when resolving a Target from [`PeerDirectory`].
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum TargetError {
    #[error("this device is configured as controller-only and cannot accept commands")]
    LocalNodeIsControllerOnly,
    #[error("{name} is controller-only and cannot accept commands")]
    TargetIsControllerOnly { name: String },
    #[error("unknown target `{query}`")]
    UnknownTarget { query: String },
    #[error("target `{query}` is ambiguous between: {}", candidates.join(", "))]
    AmbiguousTarget {
        query: String,
        candidates: Vec<String>,
    },
    #[error("group `{group}` has no peers that accept commands")]
    GroupHasNoValidTargets { group: String },
}

/// Directory of paired Peers and local Node identity for Target resolution.
#[derive(Debug, Clone)]
pub struct PeerDirectory {
    self_node_id: [u8; 32],
    self_display_name: String,
    self_aliases: Vec<String>,
    self_groups: Vec<String>,
    self_is_controller_only: bool,
    peers: Vec<PeerInfo>,
}

impl PeerDirectory {
    /// Creates a [`PeerDirectory`] anchored at the local Node identity.
    pub fn new(
        self_node_id: [u8; 32],
        self_display_name: impl Into<String>,
        self_is_controller_only: bool,
    ) -> Self {
        Self {
            self_node_id,
            self_display_name: self_display_name.into(),
            self_aliases: Vec::new(),
            self_groups: Vec::new(),
            self_is_controller_only,
            peers: Vec::new(),
        }
    }

    pub fn with_self_aliases<I, S>(mut self, aliases: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.self_aliases = aliases.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_self_groups<I, S>(mut self, groups: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.self_groups = groups.into_iter().map(Into::into).collect();
        self
    }

    pub fn self_node_id(&self) -> [u8; 32] {
        self.self_node_id
    }

    pub fn self_display_name(&self) -> &str {
        &self.self_display_name
    }

    pub fn self_is_controller_only(&self) -> bool {
        self.self_is_controller_only
    }

    /// Adds or updates a paired Peer keyed by `node_id`.
    pub fn upsert_peer(&mut self, peer: PeerInfo) {
        if let Some(existing) = self.peers.iter_mut().find(|p| p.node_id == peer.node_id) {
            *existing = peer;
        } else {
            self.peers.push(peer);
        }
    }

    pub fn remove_peer(&mut self, node_id: &[u8; 32]) -> bool {
        let before = self.peers.len();
        self.peers.retain(|p| &p.node_id != node_id);
        self.peers.len() != before
    }

    pub fn peers(&self) -> &[PeerInfo] {
        &self.peers
    }

    pub fn find_peer(&self, node_id: &[u8; 32]) -> Option<&PeerInfo> {
        self.peers.iter().find(|p| &p.node_id == node_id)
    }

    /// Returns all known target names, aliases, and group names (including local Node).
    pub fn all_target_names(&self) -> Vec<&str> {
        let mut names = Vec::new();
        names.push(self.self_display_name.as_str());
        for alias in &self.self_aliases {
            names.push(alias.as_str());
        }
        for group in &self.self_groups {
            names.push(group.as_str());
        }
        for peer in &self.peers {
            names.push(peer.display_name.as_str());
            for alias in &peer.aliases {
                names.push(alias.as_str());
            }
            for group in &peer.groups {
                names.push(group.as_str());
            }
        }
        names
    }

    /// Resolves an optional target name/alias/group.
    ///
    /// When `query` is `None` or empty, defaults to the local Node if it can act as a Target,
    /// or returns [`TargetError::LocalNodeIsControllerOnly`] if the local Node is `controller`-only.
    pub fn resolve(&self, query: Option<&str>) -> Result<TargetRef, TargetError> {
        let Some(raw) = query.map(str::trim).filter(|s| !s.is_empty()) else {
            return self.resolve_local();
        };

        let needle = normalize_name(raw);
        if matches!(needle.as_str(), "this device" | "local" | "here" | "self")
            && !self.has_explicit_name(&needle)
        {
            return self.resolve_local();
        }

        let mut node_matches: Vec<(ResolvedNode, bool)> = Vec::new();
        let mut seen_node_ids = BTreeSet::new();

        if self.self_matches(&needle) {
            seen_node_ids.insert(self.self_node_id);
            node_matches.push((
                ResolvedNode {
                    node_id: self.self_node_id,
                    display_name: self.self_display_name.clone(),
                    is_self: true,
                },
                self.self_is_controller_only,
            ));
        }

        for peer in &self.peers {
            if seen_node_ids.contains(&peer.node_id) {
                continue;
            }
            if peer_matches(peer, &needle) {
                seen_node_ids.insert(peer.node_id);
                node_matches.push((
                    ResolvedNode {
                        node_id: peer.node_id,
                        display_name: peer.display_name.clone(),
                        is_self: peer.node_id == self.self_node_id,
                    },
                    peer.is_controller_only,
                ));
            }
        }

        let mut group_canonical_name: Option<String> = None;
        let mut group_members: Vec<ResolvedNode> = Vec::new();
        let mut group_saw_any = false;
        let mut group_seen_ids = BTreeSet::new();

        if let Some(matched_group) = self
            .self_groups
            .iter()
            .find(|g| normalize_name(g) == needle)
        {
            group_saw_any = true;
            group_canonical_name.get_or_insert_with(|| matched_group.clone());
            if !self.self_is_controller_only {
                group_seen_ids.insert(self.self_node_id);
                group_members.push(ResolvedNode {
                    node_id: self.self_node_id,
                    display_name: self.self_display_name.clone(),
                    is_self: true,
                });
            }
        }

        for peer in &self.peers {
            if let Some(matched_group) = peer.groups.iter().find(|g| normalize_name(g) == needle) {
                group_saw_any = true;
                group_canonical_name.get_or_insert_with(|| matched_group.clone());
                if !peer.is_controller_only && group_seen_ids.insert(peer.node_id) {
                    group_members.push(ResolvedNode {
                        node_id: peer.node_id,
                        display_name: peer.display_name.clone(),
                        is_self: peer.node_id == self.self_node_id,
                    });
                }
            }
        }

        if !node_matches.is_empty() && group_saw_any {
            let mut candidates: Vec<String> = node_matches
                .iter()
                .map(|(n, _)| n.display_name.clone())
                .collect();
            if let Some(g) = group_canonical_name {
                candidates.push(format!("group {g}"));
            }
            return Err(TargetError::AmbiguousTarget {
                query: raw.to_owned(),
                candidates,
            });
        }

        if node_matches.len() > 1 {
            let candidates = node_matches
                .into_iter()
                .map(|(n, _)| n.display_name)
                .collect();
            return Err(TargetError::AmbiguousTarget {
                query: raw.to_owned(),
                candidates,
            });
        }

        if let Some((node, is_controller_only)) = node_matches.into_iter().next() {
            if is_controller_only {
                return Err(TargetError::TargetIsControllerOnly {
                    name: node.display_name,
                });
            }
            return Ok(TargetRef::Node(node));
        }

        if group_saw_any {
            let group_name = group_canonical_name.unwrap_or_else(|| raw.to_owned());
            if group_members.is_empty() {
                return Err(TargetError::GroupHasNoValidTargets { group: group_name });
            }
            return Ok(TargetRef::Group {
                group_name,
                members: group_members,
            });
        }

        Err(TargetError::UnknownTarget {
            query: raw.to_owned(),
        })
    }

    fn resolve_local(&self) -> Result<TargetRef, TargetError> {
        if self.self_is_controller_only {
            return Err(TargetError::LocalNodeIsControllerOnly);
        }
        Ok(TargetRef::Node(ResolvedNode {
            node_id: self.self_node_id,
            display_name: self.self_display_name.clone(),
            is_self: true,
        }))
    }

    fn self_matches(&self, needle: &str) -> bool {
        normalize_name(&self.self_display_name) == needle
            || self
                .self_aliases
                .iter()
                .any(|a| normalize_name(a) == needle)
    }

    fn has_explicit_name(&self, needle: &str) -> bool {
        self.self_matches(needle)
            || self.self_groups.iter().any(|g| normalize_name(g) == needle)
            || self.peers.iter().any(|p| {
                peer_matches(p, needle) || p.groups.iter().any(|g| normalize_name(g) == needle)
            })
    }
}

fn peer_matches(peer: &PeerInfo, needle: &str) -> bool {
    normalize_name(&peer.display_name) == needle
        || peer.aliases.iter().any(|a| normalize_name(a) == needle)
}

pub(crate) fn normalize_name(input: &str) -> String {
    input
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
