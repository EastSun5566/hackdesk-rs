//! Comments grouped into threads. Ported from HackDesk's `useNoteComments.ts`.

use crate::{Comment, CommentStatus};

/// A comment on a note and the replies to it, the oldest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub head: Comment,
    pub replies: Vec<Comment>,
}

/// The threads of a note, the oldest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Threads {
    pub open: Vec<Thread>,
    pub resolved: Vec<Thread>,
}

impl Threads {
    /// Groups comments. Threads and replies hidden for another reason than being resolved, such as
    /// spam, are left out.
    pub fn new(comments: &[Comment]) -> Self {
        let sorted = |comments: Vec<&Comment>| {
            let mut comments: Vec<Comment> = comments.into_iter().cloned().collect();
            comments.sort_by_key(|c| c.created_at_millis.unwrap_or(0));
            comments
        };
        let mut threads = Self::default();
        for head in sorted(comments.iter().filter(|c| c.is_thread_head).collect()) {
            let replies = comments.iter().filter(|c| {
                !c.is_thread_head && c.thread_id == head.thread_id && c.status == CommentStatus::Open
            });
            let thread = Thread { replies: sorted(replies.collect()), head };
            let head = &thread.head;
            if head.thread_status == Some(CommentStatus::Hidden) {
                if head.thread_status_reason.as_deref() == Some("resolved") {
                    threads.resolved.push(thread);
                }
            } else if head.status == CommentStatus::Open {
                threads.open.push(thread);
            }
        }
        threads
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ActorKind, CommentActor};

    fn comment(id: &str, thread: &str, at: i64) -> Comment {
        Comment {
            id: id.into(),
            thread_id: thread.into(),
            actor: CommentActor { kind: ActorKind::User, display_name: None },
            body: String::new(),
            status: CommentStatus::Open,
            status_reason: None,
            is_thread_head: id == thread,
            thread_status: (id == thread).then_some(CommentStatus::Open),
            thread_status_reason: None,
            anchor: None,
            current_anchor: None,
            excerpt: None,
            created_at_millis: Some(at),
            updated_at_millis: None,
        }
    }

    fn hidden(mut comment: Comment, reason: &str) -> Comment {
        comment.thread_status = Some(CommentStatus::Hidden);
        comment.thread_status_reason = Some(reason.into());
        comment
    }

    fn ids(threads: &[Thread]) -> Vec<(&str, Vec<&str>)> {
        threads.iter().map(|t| (&*t.head.id, t.replies.iter().map(|r| &*r.id).collect())).collect()
    }

    #[test]
    fn groups_replies_under_their_thread_in_order() {
        let comments =
            [comment("b", "b", 5), comment("r2", "a", 4), comment("a", "a", 1), comment("r1", "a", 2)];
        let threads = Threads::new(&comments);
        assert_eq!(ids(&threads.open), [("a", vec!["r1", "r2"]), ("b", vec![])]);
        assert!(threads.resolved.is_empty());
    }

    #[test]
    fn keeps_resolved_threads_apart_and_leaves_out_spam() {
        let mut spam = comment("r", "a", 2);
        spam.status = CommentStatus::Hidden;
        let mut spam_thread = comment("d", "d", 9);
        spam_thread.status = CommentStatus::Hidden;
        let comments = [
            comment("a", "a", 1),
            spam,
            hidden(comment("b", "b", 3), "resolved"),
            hidden(comment("c", "c", 4), "spam"),
            spam_thread,
        ];
        let threads = Threads::new(&comments);
        assert_eq!(ids(&threads.open), [("a", vec![])]);
        assert_eq!(ids(&threads.resolved), [("b", vec![])]);
    }
}
