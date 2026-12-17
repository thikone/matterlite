// SPDX-License-Identifier: AGPL-3.0-only

use mm_model::User;
use mm_store::Upload;

use super::*;

fn notification(text: &str) -> Notification {
    Notification {
        post: "p1".into(),
        channel: "dev".into(),
        team: "t1".into(),
        thread: PostId::default(),
        title: "Dev".into(),
        sender: "bob".into(),
        text: text.into(),
        upload: Upload::None,
        sound: Some("Bing".into()),
        forced: false,
    }
}

fn store() -> Store {
    Store::new(User {
        id: "alice".into(),
        username: "alice".into(),
        ..User::default()
    })
}

#[test]
fn the_body_is_plain_text_and_the_target_rides_along() {
    let shown = user_notification(
        &store(),
        "acct",
        &notification("**Deploy** done, see [the log](https://example.com) `ok`"),
        None,
    );
    assert_eq!(shown.title(), "Dev");
    assert_eq!(shown.body(), "@bob: Deploy done, see the log ok");
    assert!(shown.play_sound());
    let target = Target::decode(shown.data().unwrap()).unwrap();
    assert_eq!(
        target,
        Target {
            account: "acct".into(),
            channel: "dev".into(),
            thread: PostId::default(),
            post: "p1".into(),
        }
    );
}

#[test]
fn long_bodies_are_cut_and_silent_ones_stay_silent() {
    let mut quiet = notification(&"word ".repeat(200));
    quiet.sound = None;
    let shown = user_notification(&store(), "acct", &quiet, None);
    assert_eq!(shown.body().chars().count(), MAX_BODY_CHARS);
    assert!(shown.body().ends_with('…'));
    assert!(!shown.play_sound());
}

#[test]
fn a_thread_reply_targets_its_thread() {
    let mut reply = notification("ok");
    reply.thread = "root1".into();
    let shown = user_notification(&store(), "acct", &reply, Some("chat.example.com"));
    assert_eq!(
        shown.title(),
        "Dev · chat.example.com",
        "another account's server"
    );
    let target = Target::decode(shown.data().unwrap()).unwrap();
    assert_eq!(target.thread, PostId::from("root1"));
    assert_eq!(Target::decode("not json"), None);
}
