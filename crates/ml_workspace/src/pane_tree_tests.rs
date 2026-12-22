// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn leaves(node: &PaneNode<u32>) -> Vec<u32> {
    node.leaves().into_iter().copied().collect()
}

/// 1 | 2 over 3: a row of 1 and a column of 2 and 3.
fn row_with_column() -> PaneNode<u32> {
    let mut node = PaneNode::Leaf(1);
    assert!(node.split(&1, 2, Direction::Right));
    assert!(node.split(&2, 3, Direction::Down));
    node
}

#[test]
fn splitting_puts_the_new_pane_on_its_side() {
    let mut node = PaneNode::Leaf(1);
    assert!(node.split(&1, 2, Direction::Right));
    assert_eq!(leaves(&node), [1, 2]);
    assert!(node.split(&1, 3, Direction::Left));
    // Along the same axis: one row of three, not a nested row.
    assert_eq!(leaves(&node), [3, 1, 2]);
    assert_eq!(node.branches().len(), 1);
    assert!(!node.split(&9, 4, Direction::Right));
}

#[test]
fn a_split_across_the_axis_nests_a_branch() {
    let node = row_with_column();
    assert_eq!(leaves(&node), [1, 2, 3]);
    let branches = node.branches();
    assert_eq!(branches.len(), 2);
    assert_eq!(branches[0].axis, Axis::Row);
    assert_eq!(branches[1].axis, Axis::Column);
}

#[test]
fn the_new_pane_takes_half_of_the_target_s_share() {
    let mut node = PaneNode::Leaf(1);
    node.split(&1, 2, Direction::Right);
    assert!(node.set_flexes(&[1.5, 0.5]));
    node.split(&2, 3, Direction::Right);
    assert_eq!(node.flexes(), [1.5, 0.25, 0.25]);
}

#[test]
fn removing_a_pane_gives_its_space_to_the_neighbour_and_collapses() {
    let mut node = PaneNode::Leaf(1);
    node.split(&1, 2, Direction::Right);
    node.split(&2, 3, Direction::Right);
    assert!(node.remove(&2));
    assert_eq!(leaves(&node), [1, 3]);
    // 2 and 3 had half a share each.
    assert_eq!(node.flexes(), [1., 1.]);
    assert!(node.remove(&3));
    assert_eq!(node, PaneNode::Leaf(1));
    // The last pane stays.
    assert!(!node.remove(&1));
}

#[test]
fn a_collapsed_branch_along_the_same_axis_merges() {
    // 1 | (2 over (3 | 4)): removing 2 leaves 3 | 4 inside the row, which merges.
    let mut node = PaneNode::Leaf(1);
    node.split(&1, 2, Direction::Right);
    node.split(&2, 3, Direction::Down);
    node.split(&3, 4, Direction::Right);
    assert_eq!(node.branches().len(), 3);
    assert!(node.remove(&2));
    assert_eq!(leaves(&node), [1, 3, 4]);
    assert_eq!(node.branches().len(), 1);
    assert_eq!(node.flexes(), [1., 0.5, 0.5]);
}

#[test]
fn neighbours_follow_the_layout() {
    let node = row_with_column();
    assert_eq!(node.neighbours(&1, Direction::Right), [&2, &3]);
    assert_eq!(node.neighbours(&2, Direction::Left), [&1]);
    assert_eq!(node.neighbours(&3, Direction::Left), [&1]);
    assert_eq!(node.neighbours(&2, Direction::Down), [&3]);
    assert_eq!(node.neighbours(&3, Direction::Up), [&2]);
    assert!(node.neighbours(&1, Direction::Left).is_empty());
    assert!(node.neighbours(&1, Direction::Up).is_empty());
    assert!(node.neighbours(&9, Direction::Up).is_empty());
}

#[test]
fn resizing_moves_the_divider_within_the_minimum() {
    let mut node = PaneNode::Leaf(1);
    node.split(&1, 2, Direction::Right);
    let divider = DividerId {
        branch: 0,
        index: 0,
    };
    // 400 px each; 100 px to the right.
    assert!(node.resize(divider, (400., 400.), 100., 200.));
    assert_eq!(node.flexes(), [1.25, 0.75]);
    // The second would be smaller than 200 px.
    assert!(!node.resize(divider, (500., 300.), 150., 200.));
    assert!(node.reset(divider));
    assert_eq!(node.flexes(), [1., 1.]);
    assert!(!node.resize(
        DividerId {
            branch: 3,
            index: 0
        },
        (400., 400.),
        10.,
        0.
    ));
}

#[test]
fn flexes_only_fit_the_same_shape() {
    let mut node = row_with_column();
    assert_eq!(node.flexes(), [1., 1., 1., 1.]);
    assert!(node.set_flexes(&[2., 1., 0.5, 1.5]));
    assert_eq!(node.flexes(), [2., 1., 0.5, 1.5]);
    assert!(!node.set_flexes(&[1., 1.]));
    assert!(!node.set_flexes(&[1., 0., 1., 1.]));
    assert_eq!(node.flexes(), [2., 1., 0.5, 1.5]);
}

#[test]
fn retain_closes_the_layout_around_gone_panes() {
    let node = row_with_column();
    let kept = node.clone().retain(&mut |pane| *pane != 2).unwrap();
    assert_eq!(leaves(&kept), [1, 3]);
    assert_eq!(kept.branches().len(), 1);
    let kept = node.clone().retain(&mut |pane| *pane == 3).unwrap();
    assert_eq!(kept, PaneNode::Leaf(3));
    assert!(node.retain(&mut |_| false).is_none());
}

#[test]
fn replace_and_map_keep_the_layout() {
    let mut node = row_with_column();
    assert!(node.replace(&2, 7));
    assert_eq!(leaves(&node), [1, 7, 3]);
    assert!(!node.replace(&2, 8));
    let mut index = 0;
    let mapped = node.map(&mut |_| {
        index += 1;
        index
    });
    assert_eq!(mapped.leaves(), [&1, &2, &3]);
    assert_eq!(mapped.flexes(), node.flexes());
    assert_eq!(node.position(&3), Some(2));
    assert!(node.contains(&7));
}

#[test]
fn the_saved_form_reads_back() {
    let mut node = row_with_column();
    node.set_flexes(&[1.5, 0.5, 1., 1.]);
    let json = serde_json::to_string(&node).unwrap();
    assert!(json.contains("\"axis\":\"row\""), "{json}");
    let back: PaneNode<u32> = serde_json::from_str(&json).unwrap();
    assert_eq!(back, node);
    let leaf: PaneNode<u32> = serde_json::from_str("5").unwrap();
    assert_eq!(leaf, PaneNode::Leaf(5));
}

#[test]
fn the_heir_is_the_pane_that_takes_the_place() {
    // (1 over 2) | 3
    let mut node = PaneNode::Leaf(1);
    node.split(&1, 3, Direction::Right);
    node.split(&1, 2, Direction::Down);
    assert_eq!(leaves(&node), [1, 2, 3]);
    assert_eq!(node.heir(&2), Some(&1));
    assert_eq!(node.heir(&1), Some(&2));
    assert_eq!(node.heir(&3), Some(&2));
    assert_eq!(PaneNode::Leaf(1).heir(&1), None);
}
