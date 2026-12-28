// SPDX-License-Identifier: AGPL-3.0-only

use pathfinder_geometry::vector::vec2f;

use super::*;

#[test]
fn records_are_read_back_whatever_is_between_them() {
    // ReportedIssues.md CHAT-002: the area joins fragments with spaces and line breaks, and
    // other texts (a list's bullets) add their own characters
    let selection = format!(
        "{}\n• {} {}tail",
        encode(0, &(2..5)),
        encode(3, &(0..12)),
        encode(3, &(12..14))
    );
    assert_eq!(
        decode(&selection),
        [
            Selected {
                leaf: 0,
                chars: 2..5
            },
            Selected {
                leaf: 3,
                chars: 0..12
            },
            Selected {
                leaf: 3,
                chars: 12..14
            },
        ]
    );
    assert!(decode("plain text, 1,2").is_empty());
    assert!(decode("").is_empty());
}

#[test]
fn an_image_is_selected_from_before_its_middle_to_after_it() {
    // an emoji 20 wide on the line from y 100 to 120, its middle at x 60
    let bounds = RectF::new(vec2f(50., 100.), vec2f(20., 20.));
    let point = |x: f32, y: f32| vec2f(x, y);
    // on its line: from its left to its right
    assert!(covers(bounds, point(40., 110.), point(80., 110.)));
    // starting past its middle, or ending before it
    assert!(!covers(bounds, point(65., 110.), point(80., 110.)));
    assert!(!covers(bounds, point(40., 110.), point(55., 110.)));
    // from a line above to a line below, wherever
    assert!(covers(bounds, point(300., 80.), point(10., 140.)));
    // from a line above to its line, before it
    assert!(!covers(bounds, point(300., 80.), point(10., 110.)));
    // a selection ending above it
    assert!(!covers(bounds, point(10., 60.), point(300., 90.)));
}

#[test]
fn a_press_in_a_message_takes_the_other_messages_selections_away() {
    // ReportedIssues.md CHAT-002: the selection of one message stayed while another's was marked
    use warpui::elements::SelectionBound;

    let (first, second) = (PostId::new("first"), PostId::new("second"));
    let selections = TextSelections::default();
    let ranges = vec![Selected {
        leaf: 0,
        chars: 2..5,
    }];
    selections
        .area(&first)
        .start_selection_outside(SelectionBound::TopLeft, SelectionType::Simple);
    selections.select(&first, Picked::Part(ranges.clone()));
    assert_eq!(selections.post(), Some(first.clone()));

    // the press starts a drag in the second message's area, which the areas' own states keep
    selections
        .area(&second)
        .start_selection_outside(SelectionBound::TopLeft, SelectionType::Simple);
    selections.begin(&second);
    assert_eq!(selections.post(), None);
    assert!(!selections.area(&first).is_selecting());
    assert!(selections.area(&second).is_selecting());

    // a press in the message that has the selection: its area cleared itself and goes on
    selections.select(&second, Picked::Part(ranges));
    selections.begin(&second);
    assert_eq!(selections.post(), Some(second.clone()));
    selections.deselect(&second);
    assert_eq!(selections.post(), None);
    assert!(selections.area(&second).is_selecting());
}
