//! Pure merge/conflict planning for WebDAV sync.
//!
//! No I/O and no UI live here: given a local [`Library`] and a remote one we
//! decide which records are new, which conversations conflict, and (in
//! [`apply_merge`]) how to resolve those conflicts.
//!
//! Record identity is always the record `id`. Two conversations conflict when
//! both sides contain the same id but their `updated_at` values differ; when
//! the timestamps are equal the copies are considered equivalent and nothing
//! is touched. A conflict does not by itself imply an update: under
//! [`ConflictStrategy::PreferLocal`] the remote side is ignored entirely.

use crate::model::{Conversation, Library};

/// A conversation present on both sides with different `updated_at` values.
///
/// `title` is the local copy's title, because that is what the user is
/// currently looking at when asked how to resolve the conflict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MergeConflict {
    pub conversation_id: String,
    pub title: String,
    pub local_updated: i64,
    pub remote_updated: i64,
}

/// How to resolve conversations whose local and remote copies differ.
// The `Prefer` prefix is part of the public sync API; renaming the variants
// would make call sites read worse than the lint is worth.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ConflictStrategy {
    /// Keep the local conversation exactly as it is.
    PreferLocal,
    /// Take the remote content, even when the local copy is newer.
    PreferRemote,
    /// Take whichever side has the larger `updated_at`; ties keep local.
    #[default]
    PreferNewer,
}

/// What a merge did (or, for [`plan_merge`], what it would do).
///
/// `conversations_updated` counts conversations whose content is taken from
/// the remote side. For [`plan_merge`] that is the number the default
/// [`ConflictStrategy::PreferNewer`] would replace (i.e. remote is strictly
/// newer), not the total number of conflicts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MergePlan {
    pub folders_added: usize,
    pub tags_added: usize,
    pub prompts_added: usize,
    pub chains_added: usize,
    pub conversations_added: usize,
    pub conversations_updated: usize,
    /// Every conversation with differing timestamps, including conflicts that
    /// [`apply_merge`] resolved in favour of the local copy.
    pub conflicts: Vec<MergeConflict>,
}

/// Describes the merge of `remote` into `local` without mutating anything.
///
/// Folders, tags, prompts and conversations are matched by id. A remote
/// conversation missing locally is an addition; one present on both sides
/// with a different `updated_at` is a conflict; equal timestamps mean no
/// action. The returned `conversations_updated` count assumes
/// [`ConflictStrategy::PreferNewer`].
#[allow(dead_code)] // dry-run planning API, exercised by tests.
pub(crate) fn plan_merge(local: &Library, remote: &Library) -> MergePlan {
    let folders_added = remote
        .folders
        .iter()
        .filter(|folder| local.folder(&folder.id).is_none())
        .count();
    let tags_added = remote
        .tags
        .iter()
        .filter(|tag| local.tag(&tag.id).is_none())
        .count();
    let prompts_added = remote
        .prompts
        .iter()
        .filter(|prompt| {
            !local
                .prompts
                .iter()
                .any(|existing| existing.id == prompt.id)
        })
        .count();

    let mut plan = MergePlan {
        folders_added,
        tags_added,
        prompts_added,
        chains_added: remote
            .prompt_chains
            .iter()
            .filter(|chain| {
                !local
                    .prompt_chains
                    .iter()
                    .any(|existing| existing.id == chain.id)
            })
            .count(),
        conversations_added: 0,
        conversations_updated: 0,
        conflicts: Vec::new(),
    };

    for remote_conv in &remote.conversations {
        match local.conversation(&remote_conv.id) {
            None => plan.conversations_added += 1,
            Some(local_conv) if local_conv.updated_at != remote_conv.updated_at => {
                if remote_conv.updated_at > local_conv.updated_at {
                    plan.conversations_updated += 1;
                }
                plan.conflicts
                    .push(conflict_between(local_conv, remote_conv));
            }
            Some(_) => {}
        }
    }

    plan
}

/// Applies `remote` to `local` and returns the plan that was actually applied.
///
/// Missing folders, tags, prompts and conversations are appended at the end,
/// preserving the local collection order. Conflicting conversations are
/// advertised in `plan.conflicts` even when resolved, so the caller can report
/// what was overwritten; `plan.conversations_updated` counts the copies that
/// actually adopted remote content. Remote metadata for ids that already exist
/// locally is left alone.
pub(crate) fn apply_merge(
    local: &mut Library,
    remote: Library,
    strategy: ConflictStrategy,
) -> MergePlan {
    let mut plan = MergePlan {
        folders_added: 0,
        tags_added: 0,
        prompts_added: 0,
        chains_added: 0,
        conversations_added: 0,
        conversations_updated: 0,
        conflicts: Vec::new(),
    };

    for folder in remote.folders {
        if local.folder(&folder.id).is_none() {
            local.folders.push(folder);
            plan.folders_added += 1;
        }
    }
    for tag in remote.tags {
        if local.tag(&tag.id).is_none() {
            local.tags.push(tag);
            plan.tags_added += 1;
        }
    }
    for prompt in remote.prompts {
        if !local
            .prompts
            .iter()
            .any(|existing| existing.id == prompt.id)
        {
            local.prompts.push(prompt);
            plan.prompts_added += 1;
        }
    }
    for chain in remote.prompt_chains {
        if !local
            .prompt_chains
            .iter()
            .any(|existing| existing.id == chain.id)
        {
            local.prompt_chains.push(chain);
            plan.chains_added += 1;
        }
    }

    for remote_conv in remote.conversations {
        let position = local
            .conversations
            .iter()
            .position(|candidate| candidate.id == remote_conv.id);
        let Some(index) = position else {
            local.conversations.push(remote_conv);
            plan.conversations_added += 1;
            continue;
        };

        let local_conv = &mut local.conversations[index];
        if local_conv.updated_at == remote_conv.updated_at {
            continue;
        }

        plan.conflicts.push(MergeConflict {
            conversation_id: local_conv.id.clone(),
            title: local_conv.title.clone(),
            local_updated: local_conv.updated_at,
            remote_updated: remote_conv.updated_at,
        });

        let adopt_remote = match strategy {
            ConflictStrategy::PreferLocal => false,
            ConflictStrategy::PreferRemote => true,
            ConflictStrategy::PreferNewer => remote_conv.updated_at > local_conv.updated_at,
        };
        if adopt_remote {
            adopt_remote_content(local_conv, &remote_conv);
            plan.conversations_updated += 1;
        }
    }

    plan
}

#[allow(dead_code)] // only plan_merge builds conflicts before a merge runs.
fn conflict_between(local: &Conversation, remote: &Conversation) -> MergeConflict {
    MergeConflict {
        conversation_id: local.id.clone(),
        title: local.title.clone(),
        local_updated: local.updated_at,
        remote_updated: remote.updated_at,
    }
}

/// Copies the remote content fields onto the local conversation while keeping
/// the organising metadata that only makes sense locally: `folder_id`,
/// `tag_ids`, `pinned` and `created_at`.
fn adopt_remote_content(local: &mut Conversation, remote: &Conversation) {
    local.title = remote.title.clone();
    local.source = remote.source.clone();
    local.url = remote.url.clone();
    local.messages = remote.messages.clone();
    local.origin = remote.origin.clone();
    local.updated_at = remote.updated_at;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Folder, Message, Origin, Prompt, PromptChain, Tag};

    fn conversation(id: &str, updated_at: i64) -> Conversation {
        Conversation {
            id: id.into(),
            title: format!("{id} title"),
            source: "test".into(),
            url: format!("https://example.com/{id}"),
            folder_id: crate::model::INBOX_ID.into(),
            tag_ids: Vec::new(),
            pinned: false,
            created_at: 0,
            updated_at,
            messages: vec![Message::user(format!("{id} message"))],
            origin: None,
        }
    }

    fn folder(id: &str, name: &str) -> Folder {
        Folder {
            id: id.into(),
            name: name.into(),
            icon: String::new(),
            is_default: false,
        }
    }

    fn tag(id: &str, name: &str) -> Tag {
        Tag {
            id: id.into(),
            name: name.into(),
            color: String::new(),
        }
    }

    fn prompt(id: &str, title: &str) -> Prompt {
        Prompt {
            id: id.into(),
            title: title.into(),
            content: String::new(),
            category: String::new(),
            pinned: false,
            last_used_at: 0,
            usage_count: 0,
        }
    }

    fn chain(id: &str) -> PromptChain {
        PromptChain {
            id: id.into(),
            name: format!("{id} chain"),
            prompt_ids: vec!["p1".into()],
        }
    }

    #[test]
    fn plan_merge_reports_additions_conflicts_and_remote_newer_updates() {
        let mut local_conv_b = conversation("conv_b", 20);
        local_conv_b.title = "local b".into();
        let local = Library {
            folders: vec![folder("folder_local", "Local")],
            tags: vec![tag("tag_local", "Local")],
            prompts: vec![prompt("prompt_local", "Local")],
            prompt_chains: vec![chain("chain_local")],
            conversations: vec![
                conversation("conv_a", 10),
                local_conv_b,
                conversation("conv_e", 50),
            ],
            ..Library::default()
        };

        let mut remote_conv_b = conversation("conv_b", 30);
        remote_conv_b.title = "remote b".into();
        let remote = Library {
            folders: vec![
                folder("folder_remote", "Remote"),
                folder("folder_local", "Remote local"),
            ],
            tags: vec![tag("tag_remote", "Remote")],
            prompts: vec![prompt("prompt_remote", "Remote")],
            prompt_chains: vec![chain("chain_remote"), chain("chain_local")],
            conversations: vec![
                // Equal timestamp: no action even though the content differs.
                conversation("conv_a", 10),
                remote_conv_b,
                conversation("conv_c", 5),
                // Conflict in the other direction: local is newer.
                conversation("conv_e", 40),
            ],
            ..Library::default()
        };

        let plan = plan_merge(&local, &remote);

        assert_eq!(plan.folders_added, 1);
        assert_eq!(plan.tags_added, 1);
        assert_eq!(plan.prompts_added, 1);
        assert_eq!(plan.chains_added, 1);
        assert_eq!(plan.conversations_added, 1);
        assert_eq!(plan.conversations_updated, 1);
        assert_eq!(plan.conflicts.len(), 2);
        let conflict_ids: Vec<&str> = plan
            .conflicts
            .iter()
            .map(|conflict| conflict.conversation_id.as_str())
            .collect();
        assert_eq!(conflict_ids, vec!["conv_b", "conv_e"]);
        assert_eq!(plan.conflicts[0].title, "local b");
        assert_eq!(plan.conflicts[0].local_updated, 20);
        assert_eq!(plan.conflicts[0].remote_updated, 30);
        assert_eq!(plan.conflicts[1].local_updated, 50);
        assert_eq!(plan.conflicts[1].remote_updated, 40);
    }

    #[test]
    fn apply_merge_prefer_remote_replaces_content_and_keeps_local_metadata() {
        let mut local_conv = conversation("conv", 10);
        local_conv.title = "local title".into();
        local_conv.folder_id = "folder_local".into();
        local_conv.tag_ids = vec!["tag_local".into()];
        local_conv.pinned = true;
        local_conv.created_at = 7;
        local_conv.origin = Some(Origin {
            provider: "local".into(),
            id: "local-session".into(),
            path: "/local".into(),
            updated_at: 10,
        });

        let mut remote_conv = conversation("conv", 20);
        remote_conv.title = "remote title".into();
        remote_conv.source = "remote source".into();
        remote_conv.url = "https://remote.example".into();
        remote_conv.messages = vec![Message::assistant("remote message")];
        remote_conv.origin = Some(Origin {
            provider: "remote".into(),
            id: "remote-session".into(),
            path: "/remote".into(),
            updated_at: 20,
        });
        remote_conv.folder_id = "folder_remote".into();
        remote_conv.tag_ids = vec!["tag_remote".into()];
        remote_conv.pinned = false;

        let mut local = Library {
            conversations: vec![local_conv],
            ..Library::default()
        };
        let remote = Library {
            conversations: vec![remote_conv],
            ..Library::default()
        };

        let plan = apply_merge(&mut local, remote, ConflictStrategy::PreferRemote);

        assert_eq!(plan.conversations_updated, 1);
        assert_eq!(plan.conflicts.len(), 1);
        assert_eq!(plan.conflicts[0].title, "local title");

        let merged = local.conversation("conv").expect("conversation stays");
        assert_eq!(merged.title, "remote title");
        assert_eq!(merged.source, "remote source");
        assert_eq!(merged.url, "https://remote.example");
        assert_eq!(merged.messages.len(), 1);
        assert_eq!(merged.messages[0].content, "remote message");
        assert_eq!(merged.updated_at, 20);
        assert_eq!(merged.origin.as_ref().unwrap().provider, "remote");
        // Local-only organising metadata survives.
        assert_eq!(merged.folder_id, "folder_local");
        assert_eq!(merged.tag_ids, vec!["tag_local"]);
        assert!(merged.pinned);
        assert_eq!(merged.created_at, 7);
    }

    #[test]
    fn apply_merge_prefer_local_keeps_local_content_but_merges_metadata() {
        let mut local_conv = conversation("conv", 10);
        local_conv.title = "local title".into();
        let mut remote_conv = conversation("conv", 20);
        remote_conv.title = "remote title".into();

        let mut local = Library {
            conversations: vec![local_conv],
            ..Library::default()
        };
        let remote = Library {
            folders: vec![folder("folder_remote", "Remote")],
            conversations: vec![remote_conv],
            ..Library::default()
        };

        let plan = apply_merge(&mut local, remote, ConflictStrategy::PreferLocal);

        assert_eq!(plan.conversations_updated, 0);
        assert_eq!(plan.conflicts.len(), 1);
        assert_eq!(plan.folders_added, 1);
        let merged = local.conversation("conv").expect("conversation stays");
        assert_eq!(merged.title, "local title");
        assert_eq!(merged.updated_at, 10);
        assert!(local.folder("folder_remote").is_some());
    }

    #[test]
    fn apply_merge_prefer_newer_takes_the_newer_side_and_ignores_ties() {
        let mut local_remote_wins = conversation("remote_wins", 10);
        local_remote_wins.title = "local".into();
        let mut local_local_wins = conversation("local_wins", 30);
        local_local_wins.title = "local".into();
        let mut local_tie = conversation("tie", 10);
        local_tie.title = "local".into();

        let mut remote_remote_wins = conversation("remote_wins", 20);
        remote_remote_wins.title = "remote".into();
        let mut remote_local_wins = conversation("local_wins", 20);
        remote_local_wins.title = "remote".into();
        let mut remote_tie = conversation("tie", 10);
        remote_tie.title = "remote".into();

        let mut local = Library {
            conversations: vec![local_remote_wins, local_local_wins, local_tie],
            ..Library::default()
        };
        let remote = Library {
            conversations: vec![remote_remote_wins, remote_local_wins, remote_tie],
            ..Library::default()
        };

        let plan = apply_merge(&mut local, remote, ConflictStrategy::PreferNewer);

        assert_eq!(plan.conversations_updated, 1);
        assert_eq!(plan.conflicts.len(), 2);
        assert_eq!(local.conversation("remote_wins").unwrap().title, "remote");
        assert_eq!(local.conversation("local_wins").unwrap().title, "local");
        assert_eq!(local.conversation("tie").unwrap().title, "local");
        assert_eq!(local.conversation("tie").unwrap().updated_at, 10);
    }

    #[test]
    fn apply_merge_is_idempotent_for_additions_and_remote_resolution() {
        let mut local = Library {
            folders: vec![folder("folder_local", "Local")],
            conversations: vec![conversation("conv_local", 10)],
            ..Library::default()
        };
        let remote = Library {
            folders: vec![folder("folder_remote", "Remote")],
            tags: vec![tag("tag_remote", "Remote")],
            prompts: vec![prompt("prompt_remote", "Remote")],
            prompt_chains: vec![chain("chain_remote")],
            conversations: vec![conversation("conv_remote", 20)],
            ..Library::default()
        };

        let first = apply_merge(&mut local, remote.clone(), ConflictStrategy::PreferRemote);
        assert_eq!(first.folders_added, 1);
        assert_eq!(first.tags_added, 1);
        assert_eq!(first.prompts_added, 1);
        assert_eq!(first.chains_added, 1);
        assert_eq!(first.conversations_added, 1);

        let second = apply_merge(&mut local, remote, ConflictStrategy::PreferRemote);
        assert_eq!(second.folders_added, 0);
        assert_eq!(second.tags_added, 0);
        assert_eq!(second.prompts_added, 0);
        assert_eq!(second.chains_added, 0);
        assert_eq!(second.conversations_added, 0);
        assert_eq!(second.conversations_updated, 0);
        assert!(second.conflicts.is_empty());
        assert_eq!(
            local
                .conversations
                .iter()
                .filter(|conversation| conversation.id == "conv_remote")
                .count(),
            1
        );
    }

    #[test]
    fn apply_merge_appends_missing_metadata_in_remote_order() {
        let mut local = Library {
            folders: vec![folder("inbox", "Inbox"), folder("folder_local", "Local")],
            tags: vec![tag("tag_local", "Local")],
            prompts: vec![prompt("prompt_local", "Local")],
            ..Library::default()
        };
        let remote = Library {
            folders: vec![
                folder("folder_r1", "R1"),
                // Existing id: local version wins.
                folder("inbox", "Inbox remote"),
                folder("folder_r2", "R2"),
            ],
            tags: vec![
                tag("tag_remote", "Remote"),
                tag("tag_local", "Local remote"),
            ],
            prompts: vec![prompt("prompt_remote", "Remote")],
            ..Library::default()
        };

        let plan = apply_merge(&mut local, remote, ConflictStrategy::PreferNewer);

        assert_eq!(plan.folders_added, 2);
        assert_eq!(plan.tags_added, 1);
        assert_eq!(plan.prompts_added, 1);

        let folder_ids: Vec<&str> = local.folders.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(
            folder_ids,
            vec!["inbox", "folder_local", "folder_r1", "folder_r2"]
        );
        assert_eq!(local.folder("inbox").unwrap().name, "Inbox");

        let tag_ids: Vec<&str> = local.tags.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(tag_ids, vec!["tag_local", "tag_remote"]);
        assert_eq!(local.tag("tag_local").unwrap().name, "Local");

        let prompt_ids: Vec<&str> = local.prompts.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(prompt_ids, vec!["prompt_local", "prompt_remote"]);
    }
}
