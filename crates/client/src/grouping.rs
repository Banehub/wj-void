//! Consecutive-message folding for the chat column: runs of same-author
//! messages within five minutes collapse into one visual group. Single pass,
//! fail-open on missing timestamps.

use crate::app::ChatMessage;

/// One visual run of consecutive same-author messages.
pub struct MessageGroup<'a> {
    pub author_id: i64,
    pub author_name: String,
    pub items: Vec<&'a ChatMessage>,
    /// Timestamp that opened this group, for head rendering.
    pub head_ts: Option<i64>,
}

/// Folds `msgs` (oldest first) into groups. Messages with `sent_at: None`
/// always stand alone and break any run they sit inside.
pub fn group_messages(msgs: &[ChatMessage]) -> Vec<MessageGroup<'_>> {
    const GROUP_WINDOW_SECS: i64 = 300;
    let mut out: Vec<MessageGroup<'_>> = Vec::new();
    for m in msgs {
        let prev_ts = out
            .last()
            .and_then(|g| g.items.last())
            .and_then(|p| p.sent_at);
        let merge = match (prev_ts, m.sent_at) {
            (Some(p), Some(t)) => {
                out.last().is_some_and(|g| g.author_id == m.author.id)
                    && (t - p).abs() <= GROUP_WINDOW_SECS
            }
            _ => false,
        };
        if merge {
            if let Some(g) = out.last_mut() {
                g.items.push(m);
            }
        } else {
            out.push(MessageGroup {
                author_id: m.author.id,
                author_name: m.author.username.clone(),
                items: vec![m],
                head_ts: m.sent_at,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{group_messages, MessageGroup};
    use crate::app::ChatMessage;
    use shared::UserPublic;

    fn msg(id: i64, author_id: i64, name: &str, sent_at: Option<i64>) -> ChatMessage {
        ChatMessage {
            id,
            author: UserPublic {
                id: author_id,
                username: name.into(),
                avatar_url: None,
            },
            content: format!("m{id}"),
            sent_at,
        }
    }

    fn shape(groups: &[MessageGroup<'_>]) -> Vec<(i64, usize)> {
        groups
            .iter()
            .map(|g| (g.author_id, g.items.len()))
            .collect()
    }

    #[test]
    fn same_author_within_five_minutes_merges_into_one_group() {
        let msgs = vec![msg(1, 7, "nyx", Some(1000)), msg(2, 7, "nyx", Some(1060))];
        let groups = group_messages(&msgs);
        assert_eq!(shape(&groups), vec![(7, 2)]);
        assert_eq!(groups[0].author_name, "nyx");
        assert_eq!(groups[0].head_ts, Some(1000));
    }

    #[test]
    fn gap_over_five_minutes_splits_groups() {
        let msgs = vec![msg(1, 7, "nyx", Some(1000)), msg(2, 7, "nyx", Some(1301))];
        assert_eq!(shape(&group_messages(&msgs)), vec![(7, 1), (7, 1)]);
    }

    #[test]
    fn different_authors_never_merge() {
        let msgs = vec![
            msg(1, 7, "nyx", Some(1000)),
            msg(2, 8, "orphan", Some(1000)),
        ];
        assert_eq!(shape(&group_messages(&msgs)), vec![(7, 1), (8, 1)]);
    }

    #[test]
    fn unparseable_timestamp_breaks_the_run() {
        let msgs = vec![
            msg(1, 7, "nyx", Some(1000)),
            msg(2, 7, "nyx", None),
            msg(3, 7, "nyx", Some(1060)),
        ];
        assert_eq!(shape(&group_messages(&msgs)), vec![(7, 1), (7, 1), (7, 1)]);
    }

    #[test]
    fn empty_slice_yields_no_groups() {
        assert!(group_messages(&[]).is_empty());
    }
}
