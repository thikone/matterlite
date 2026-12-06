// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn label(name: &str, description: &str, catch_all: bool) -> Label {
    Label {
        name: name.into(),
        description: description.into(),
        catch_all,
    }
}

fn set() -> LabelSet {
    LabelSet {
        labels: vec![
            label("Plumbing", "pump valve tank", false),
            label("Food", "pizza cheese dinner", false),
            label("Other", "", true),
        ],
    }
}

fn doc(text: &str) -> Vec<String> {
    text::terms(text)
}

#[test]
fn problems_name_the_first_label_to_fix() {
    assert_eq!(set().problem(), None);
    let mut s = set();
    s.labels[1].name = "  ".into();
    assert_eq!(s.problem(), Some(LabelProblem::NoName(1)));
    let mut s = set();
    s.labels[1].name = "plumbing ".into();
    assert_eq!(s.problem(), Some(LabelProblem::Duplicate(1)));
    let mut s = set();
    s.labels[2].catch_all = false;
    assert_eq!(s.problem(), Some(LabelProblem::CatchAll(0)));
    s.labels[0].catch_all = true;
    s.labels[1].catch_all = true;
    assert_eq!(s.problem(), Some(LabelProblem::CatchAll(2)));
    assert_eq!(LabelSet::starter().problem(), Some(LabelProblem::NoLabels));
}

#[test]
fn a_new_label_goes_before_the_catch_all() {
    let s = set().with_label("Garden");
    let names: Vec<&str> = s.labels.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Plumbing", "Food", "Garden", "Other"]);
    assert_eq!(s.with_label("Food"), s);
    assert_eq!(s.catch_all(), Some(3));
    assert_eq!(s.position("Garden"), Some(2));
}

#[test]
fn segments_take_the_nearest_label_and_the_rest_the_catch_all() {
    let docs = [
        doc("the pump valve leaks into the tank"),
        doc("pizza with extra cheese for dinner"),
        doc("train ticket at the station"),
        doc("tank pressure gauge and the pump seal"),
    ];
    let (_, labelled) = Labeller::fit(&docs, &set(), false);
    let labels: Vec<usize> = labelled.iter().map(|l| l.label).collect();
    assert_eq!(labels, [0, 1, 2, 0]);
    assert!(labelled[0].confidence > 0.0);
    assert_eq!(labelled[2].confidence, CATCH_ALL_SCORE);
}

#[test]
fn refining_reaches_segments_through_words_of_the_labels_segments() {
    // "gauge" and "seal" are in no description, but in Plumbing's confident segments.
    let docs = [
        doc("pump valve tank gauge seal"),
        doc("pump valve tank gauge seal"),
        doc("pizza cheese dinner oven dough"),
        doc("pizza cheese dinner oven dough"),
        doc("gauge seal"),
        doc("oven dough"),
        doc("train ticket"),
    ];
    let (_, plain) = Labeller::fit(&docs, &set(), false);
    assert_eq!(plain[4].label, 2);
    assert_eq!(plain[5].label, 2);
    let (labeller, refined) = Labeller::fit(&docs, &set(), true);
    let labels: Vec<usize> = refined.iter().map(|l| l.label).collect();
    assert_eq!(labels, [0, 0, 1, 1, 0, 1, 2]);
    // The fitted labeller labels later segments in the same space.
    assert_eq!(labeller.label(&doc("seal gauge pump")).label, 0);
    assert_eq!(labeller.label(&doc("something unheard of")).label, 2);
    // A user's choice gets the margin of that label: negative when another fits better.
    assert!(labeller.confidence(&doc("pizza dough"), 0) < 0.0);
    assert_eq!(labeller.confidence(&doc("pizza dough"), 2), CATCH_ALL_SCORE);
}

#[test]
fn a_set_of_only_the_catch_all_files_everything_there() {
    let (labeller, labelled) = Labeller::fit(&[doc("pump valve")], &LabelSet::starter(), true);
    assert_eq!(labelled[0].label, 0);
    assert_eq!(labeller.label(&doc("pizza")).label, 0);
}

#[test]
fn quantiles_interpolate_like_numpy() {
    assert_eq!(quantile(&[3.0, 1.0, 2.0, 4.0], 0.5), 2.5);
    assert_eq!(quantile(&[5.0], 0.5), 5.0);
}
