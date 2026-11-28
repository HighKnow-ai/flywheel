//! The Shape check (#2117): every refusal reason, a clean pass, all faults at once, and the field a
//! prose dependency proposes.

use flywheel_core::domain::shape_check::{
    shape_check, KnownRecord, ProposedField, RecordKind, ShapeCheck, ShapeCriterion, ShapeInput,
    ShapeRefusal, Size,
};
use flywheel_core::domain::story_blockers::Blocker;

fn criterion(statement: &str, has_check: bool) -> ShapeCriterion {
    ShapeCriterion {
        statement: statement.into(),
        has_check,
    }
}

fn clean() -> ShapeInput {
    ShapeInput {
        kind: RecordKind::Story,
        title: "Add the retry button".into(),
        comments: vec![],
        body: "Add the retry button.\n- [x] done\n- [ ] one\n- [ ] two\n- [ ] three".into(),
        labels: vec![],
        open_sub_issues: 0,
        criteria: vec![criterion("It retries.", true)],
        size: Some(Size::M),
        packet_tokens: Some(20_000),
        fields: vec![],
        known: vec![
            KnownRecord {
                kind: RecordKind::Story,
                id: "s-1".into(),
                key: "FLY-25".into(),
                title: "Add login".into(),
            },
            KnownRecord {
                kind: RecordKind::Epic,
                id: "e-1".into(),
                key: "FLY-E3".into(),
                title: "Billing rebuild".into(),
            },
        ],
        mirror_enabled: true,
    }
}

fn refused(input: &ShapeInput) -> Vec<ShapeRefusal> {
    match shape_check(input) {
        ShapeCheck::Refused(reasons) => reasons,
        ShapeCheck::Pass => panic!("expected a refusal"),
    }
}

fn with_body(body: &str) -> ShapeInput {
    ShapeInput {
        body: body.into(),
        ..clean()
    }
}

fn criteria(n: usize) -> Vec<ShapeCriterion> {
    (0..n).map(|i| criterion(&format!("c{i}"), true)).collect()
}

#[test]
fn a_clean_story_passes_at_every_threshold() {
    assert_eq!(shape_check(&clean()), ShapeCheck::Pass);
    let five = ShapeInput {
        criteria: criteria(5),
        ..clean()
    };
    assert_eq!(shape_check(&five), ShapeCheck::Pass);
}

#[test]
fn each_rule_refuses_with_exactly_its_reason() {
    let cases: Vec<(&str, ShapeInput, ShapeRefusal)> = vec![
        (
            "open sub-issue",
            ShapeInput {
                open_sub_issues: 2,
                ..clean()
            },
            ShapeRefusal::OpenSubIssue { count: 2 },
        ),
        (
            "open boxes",
            with_body("- [ ] a\n- [ ] b\n  - [ ] c\n* [ ] d"),
            ShapeRefusal::OpenBoxes { count: 4 },
        ),
        (
            "owner label",
            ShapeInput {
                labels: vec!["ready-for-human".into()],
                ..clean()
            },
            ShapeRefusal::Marker {
                markers: vec!["ready-for-human".into()],
            },
        ),
        (
            "hardware phrase",
            with_body("- [ ] Test it on a Hardware key."),
            ShapeRefusal::Marker {
                markers: vec!["hardware".into()],
            },
        ),
        (
            "missing criterion",
            ShapeInput {
                criteria: vec![],
                ..clean()
            },
            ShapeRefusal::MissingCriterion,
        ),
        (
            "unchecked criterion",
            ShapeInput {
                criteria: vec![criterion("It looks right.", false)],
                ..clean()
            },
            ShapeRefusal::UncheckedCriteria {
                criteria: vec!["It looks right.".into()],
            },
        ),
        (
            "size L",
            ShapeInput {
                size: Some(Size::L),
                ..clean()
            },
            ShapeRefusal::SizeL,
        ),
        (
            "six criteria",
            ShapeInput {
                criteria: criteria(6),
                ..clean()
            },
            ShapeRefusal::TooManyCriteria { count: 6 },
        ),
        (
            "packet over the soft limit",
            ShapeInput {
                packet_tokens: Some(20_001),
                ..clean()
            },
            ShapeRefusal::OversizedPacket { tokens: 20_001 },
        ),
        (
            "unresolvable prose dependency",
            with_body("Ships after the release."),
            ShapeRefusal::ProseDependency {
                text: "Ships after the release.".into(),
                proposed: vec![],
            },
        ),
    ];
    for (name, input, reason) in cases {
        assert_eq!(refused(&input), vec![reason], "{name}");
    }
}

#[test]
fn a_story_with_several_faults_lists_all_of_them_in_rule_order() {
    let input = ShapeInput {
        open_sub_issues: 1,
        size: Some(Size::L),
        criteria: vec![],
        labels: vec!["hardware".into()],
        ..clean()
    };
    assert_eq!(
        refused(&input),
        vec![
            ShapeRefusal::OpenSubIssue { count: 1 },
            ShapeRefusal::Marker {
                markers: vec!["hardware".into()]
            },
            ShapeRefusal::MissingCriterion,
            ShapeRefusal::SizeL,
        ]
    );
}

#[test]
fn an_epic_is_not_judged_on_criteria_size_or_packet() {
    let epic = ShapeInput {
        kind: RecordKind::Epic,
        criteria: vec![],
        size: Some(Size::L),
        packet_tokens: None,
        ..clean()
    };
    assert_eq!(shape_check(&epic), ShapeCheck::Pass);
    let epic = ShapeInput {
        open_sub_issues: 1,
        ..epic
    };
    assert_eq!(
        refused(&epic),
        vec![ShapeRefusal::OpenSubIssue { count: 1 }]
    );
}

fn proposed(body: &str) -> Vec<ProposedField> {
    match refused(&with_body(body)).as_slice() {
        [ShapeRefusal::ProseDependency { proposed, .. }] => proposed.clone(),
        other => panic!("expected one prose dependency, got {other:?}"),
    }
}

fn story_field() -> ProposedField {
    ProposedField::Story {
        id: "s-1".into(),
        key: "FLY-25".into(),
    }
}

#[test]
fn a_prose_dependency_proposes_the_field() {
    assert_eq!(
        proposed("Starts after #2065 ships."),
        vec![ProposedField::Issue { number: 2065 }]
    );
    assert_eq!(proposed("Blocked by FLY-25."), vec![story_field()]);
    assert_eq!(
        proposed("Runs after the Add login Story."),
        vec![story_field()]
    );
    assert_eq!(
        proposed("Waits on Billing rebuild."),
        vec![ProposedField::Epic {
            id: "e-1".into(),
            key: "FLY-E3".into()
        }]
    );
    assert_eq!(
        proposed("Not before 2026-12-01."),
        vec![ProposedField::NotBefore {
            date: "2026-12-01".into()
        }]
    );
}

#[test]
fn a_proposed_field_converts_to_the_blocker_the_shaping_step_writes() {
    assert_eq!(
        ProposedField::Issue { number: 7 }.blocker(),
        Some(Blocker::Issue(7))
    );
    assert_eq!(story_field().blocker(), Some(Blocker::Story("s-1".into())));
    assert_eq!(
        ProposedField::NotBefore {
            date: "2026-12-01".into()
        }
        .blocker(),
        None
    );
}

#[test]
fn an_issue_number_resolves_only_while_the_project_mirrors() {
    let input = ShapeInput {
        mirror_enabled: false,
        ..with_body("After #12.")
    };
    assert_eq!(
        refused(&input),
        vec![ShapeRefusal::ProseDependency {
            text: "After #12.".into(),
            proposed: vec![]
        }]
    );
}

#[test]
fn a_dependency_already_written_as_a_field_is_not_a_fault() {
    let input = ShapeInput {
        fields: vec![ProposedField::Issue { number: 2065 }],
        ..with_body("Starts after #2065 ships.")
    };
    assert_eq!(shape_check(&input), ShapeCheck::Pass);
}

#[test]
fn ordinary_prose_with_after_is_not_a_dependency() {
    assert_eq!(
        shape_check(&with_body("The button shows after the user clicks it.")),
        ShapeCheck::Pass
    );
}

fn markers_of(input: &ShapeInput) -> Vec<String> {
    refused(input)
        .into_iter()
        .find_map(|r| match r {
            ShapeRefusal::Marker { markers } => Some(markers),
            _ => None,
        })
        .unwrap_or_default()
}

fn marked(input: ShapeInput) -> bool {
    match shape_check(&input) {
        ShapeCheck::Pass => false,
        ShapeCheck::Refused(reasons) => reasons
            .iter()
            .any(|r| matches!(r, ShapeRefusal::Marker { .. })),
    }
}

#[test]
fn a_hold_phrase_in_the_body_marks_the_story_though_no_box_names_it() {
    let input = with_body("For later (the owner's call: register it, do not work on it now).");
    let found = markers_of(&input);
    assert!(
        found.contains(&"do not work on it now".to_string()),
        "{found:?}"
    );
    assert!(found.contains(&"for later".to_string()), "{found:?}");
    assert!(found.contains(&"the owner's call".to_string()), "{found:?}");
}

#[test]
fn a_hold_phrase_in_a_comment_marks_the_story() {
    let input = ShapeInput {
        comments: vec!["Held by the owner until the audit.".into()],
        ..clean()
    };
    assert_eq!(markers_of(&input), vec!["held by the owner".to_string()]);
}

#[test]
fn a_paid_or_hosted_run_marks_the_story_for_the_owners_ok() {
    for text in [
        "Run the paid eval on the tune split.",
        "Needs a hosted macOS run.",
        "Uses Vertex credentials through a workflow.",
    ] {
        assert!(marked(with_body(text)), "{text}");
    }
}

#[test]
fn an_unchecked_box_that_is_an_owner_action_or_by_hand_marks_the_story() {
    for text in [
        "- [ ] Check the menus by hand.",
        "- [ ] The owner re-runs the release.",
        "- [ ] The owner dispatches the workflow.",
        "- [ ] Move the runner to the MS-A2 on NixOS.",
        "- [ ] Test on a physical device.",
    ] {
        assert!(marked(with_body(text)), "{text}");
    }
}

#[test]
fn a_title_with_by_hand_marks_the_story_unless_the_ready_label_was_applied() {
    let titled = ShapeInput {
        title: "Check the packaged app's window by hand".into(),
        ..clean()
    };
    assert_eq!(markers_of(&titled), vec!["by hand".to_string()]);
    let relabelled = ShapeInput {
        labels: vec!["ready-for-agent".into()],
        ..titled
    };
    assert!(!marked(relabelled));
}

#[test]
fn a_marker_phrase_in_prose_that_is_no_action_does_not_mark_the_story() {
    for text in [
        "A fix that stops the count going up by hand.",
        "The label ready-for-human exists for owner work.",
        "Add the retry button.\n- [ ] one\n- [x] check the menus by hand",
    ] {
        assert!(!marked(with_body(text)), "{text}");
    }
}

#[test]
fn a_struck_through_box_is_not_an_open_box() {
    let body = "- [ ] a\n- [ ] b\n- [ ] c\n- [ ] ~~old plan~~\n- [ ] ~~older plan~~";
    assert_eq!(shape_check(&with_body(body)), ShapeCheck::Pass);
}

#[test]
fn a_dependency_stated_only_in_a_comment_is_a_prose_dependency() {
    let input = ShapeInput {
        comments: vec!["Wait for the budget reset: after 2026-12-01.".into()],
        ..clean()
    };
    assert!(refused(&input).iter().any(|r| matches!(
        r,
        ShapeRefusal::ProseDependency { proposed, .. }
            if proposed == &[ProposedField::NotBefore { date: "2026-12-01".into() }]
    )));
}
