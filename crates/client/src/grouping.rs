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

/// Lazy iterator over [`MessageGroup`]s. Yields each group **by value** so
/// the view can render it without a temporary `Vec` outliving the frame —
/// groups borrow only from the underlying slice (`'a`), never from each
/// other.
pub struct MessageGroups<'a> {
    messages: std::iter::Peekable<std::slice::Iter<'a, ChatMessage>>,
}

impl<'a> MessageGroups<'a> {
    pub fn new(msgs: &'a [ChatMessage]) -> Self {
        MessageGroups {
            messages: msgs.iter().peekable(),
        }
    }
}

impl<'a> Iterator for MessageGroups<'a> {
    type Item = MessageGroup<'a>;

    fn next(&mut self) -> Option<MessageGroup<'a>> {
        const GROUP_WINDOW_SECS: i64 = 300;
        let first = self.messages.next()?;
        let mut items = vec![first];
        let mut last_ts = first.sent_at;
        // Consume the rest of this author's run: same author, within window.
        while self
            .messages
            .peek()
            .is_some_and(|m| m.author.id == first.author.id)
        {
            let merge = match (last_ts, self.messages.peek().and_then(|m| m.sent_at)) {
                (Some(p), Some(t)) => (t - p).abs() <= GROUP_WINDOW_SECS,
                _ => false,
            };
            if !merge {
                break;
            }
            if let Some(m) = self.messages.next() {
                last_ts = m.sent_at;
                items.push(m);
            }
        }
        Some(MessageGroup {
            author_id: first.author.id,
            author_name: first.author.username.clone(),
            items,
            head_ts: first.sent_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{MessageGroup, MessageGroups};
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
        let groups: Vec<_> = MessageGroups::new(&msgs).collect();
        assert_eq!(shape(&groups), vec![(7, 2)]);
        assert_eq!(groups[0].author_name, "nyx");
        assert_eq!(groups[0].head_ts, Some(1000));
    }

    #[test]
    fn gap_over_five_minutes_splits_groups() {
        let msgs = vec![msg(1, 7, "nyx", Some(1000)), msg(2, 7, "nyx", Some(1301))];
        let groups: Vec<_> = MessageGroups::new(&msgs).collect();
        assert_eq!(shape(&groups), vec![(7, 1), (7, 1)]);
    }

    #[test]
    fn different_authors_never_merge() {
        let msgs = vec![
            msg(1, 7, "nyx", Some(1000)),
            msg(2, 8, "orphan", Some(1000)),
        ];
        let groups: Vec<_> = MessageGroups::new(&msgs).collect();
        assert_eq!(shape(&groups), vec![(7, 1), (8, 1)]);
    }

    #[test]
    fn unparseable_timestamp_breaks_the_run() {
        let msgs = vec![
            msg(1, 7, "nyx", Some(1000)),
            msg(2, 7, "nyx", None),
            msg(3, 7, "nyx", Some(1060)),
        ];
        let groups: Vec<_> = MessageGroups::new(&msgs).collect();
        assert_eq!(shape(&groups), vec![(7, 1), (7, 1), (7, 1)]);
    }

    #[test]
    fn empty_slice_yields_no_groups() {
        let groups: Vec<_> = MessageGroups::new(&[]).collect();
        assert!(groups.is_empty());
    }
}
