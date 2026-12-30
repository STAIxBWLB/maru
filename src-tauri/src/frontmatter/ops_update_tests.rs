use super::{update_frontmatter_content, FrontmatterValue};

struct UpdateCase<'a> {
    content: &'a str,
    key: &'a str,
    value: Option<FrontmatterValue>,
    expected_present: &'a [&'a str],
    expected_absent: &'a [&'a str],
}

fn assert_updated_content(case: UpdateCase<'_>) {
    let updated = update_frontmatter_content(case.content, case.key, case.value).unwrap();
    for expected in case.expected_present {
        assert!(
            updated.contains(expected),
            "missing expected snippet: {expected}"
        );
    }
    for unexpected in case.expected_absent {
        assert!(
            !updated.contains(unexpected),
            "found unexpected snippet: {unexpected}"
        );
    }
}

#[test]
fn test_update_frontmatter_replaces_or_adds_scalar_fields() {
    let cases = [
        UpdateCase {
            content: "---\nStatus: Draft\n---\n# Test\n",
            key: "Status",
            value: Some(FrontmatterValue::String("Active".to_string())),
            expected_present: &["Status: Active"],
            expected_absent: &["Status: Draft"],
        },
        UpdateCase {
            content: "---\nStatus: Draft\n---\n# Test\n",
            key: "Owner",
            value: Some(FrontmatterValue::String("Luca".to_string())),
            expected_present: &["Owner: Luca", "Status: Draft"],
            expected_absent: &[],
        },
        UpdateCase {
            content: "---\n\"Is A\": Note\n---\n# Test\n",
            key: "Is A",
            value: Some(FrontmatterValue::String("Project".to_string())),
            expected_present: &["\"Is A\": Project"],
            expected_absent: &["\"Is A\": Note"],
        },
        UpdateCase {
            content: "---\nStatus: Draft\n---\n# Test\n",
            key: "Reviewed",
            value: Some(FrontmatterValue::Bool(true)),
            expected_present: &["Reviewed: true"],
            expected_absent: &[],
        },
        UpdateCase {
            content: "---\nStatus: Draft\n---\n# Test\n",
            key: "Priority",
            value: Some(FrontmatterValue::Number(5.0)),
            expected_present: &["Priority: 5"],
            expected_absent: &[],
        },
        UpdateCase {
            content: "---\nStatus: Draft\n---\n# Test\n",
            key: "Score",
            value: Some(FrontmatterValue::Number(9.5)),
            expected_present: &["Score: 9.5"],
            expected_absent: &[],
        },
        UpdateCase {
            content: "---\nStatus: Draft\n---\n# Test\n",
            key: "ClearMe",
            value: Some(FrontmatterValue::Null),
            expected_present: &["ClearMe: null"],
            expected_absent: &[],
        },
    ];

    for case in cases {
        assert_updated_content(case);
    }
}

#[test]
fn test_update_frontmatter_list_and_delete_paths() {
    let list_cases = [
        UpdateCase {
            content: "---\nStatus: Draft\n---\n# Test\n",
            key: "aliases",
            value: Some(FrontmatterValue::List(vec![
                "Alias1".to_string(),
                "Alias2".to_string(),
            ])),
            expected_present: &["aliases:", "  - \"Alias1\"", "  - \"Alias2\""],
            expected_absent: &[],
        },
        UpdateCase {
            content: "---\naliases:\n  - Old1\n  - Old2\nStatus: Draft\n---\n# Test\n",
            key: "aliases",
            value: Some(FrontmatterValue::List(vec!["New1".to_string()])),
            expected_present: &["  - \"New1\"", "Status: Draft"],
            expected_absent: &["Old1", "Old2"],
        },
        UpdateCase {
            content: "---\naliases:\n  - Alias1\n  - Alias2\nStatus: Draft\n---\n# Test\n",
            key: "aliases",
            value: None,
            expected_present: &["Status: Draft"],
            expected_absent: &["aliases", "Alias1"],
        },
        UpdateCase {
            content: "---\nStatus: Draft\nOwner: Luca\n---\n# Test\n",
            key: "Owner",
            value: None,
            expected_present: &["Status: Draft"],
            expected_absent: &["Owner"],
        },
        UpdateCase {
            content: "---\nStatus: Draft\n---\n# Test\n",
            key: "tags",
            value: Some(FrontmatterValue::List(vec![])),
            expected_present: &["tags: []"],
            expected_absent: &[],
        },
    ];

    for case in list_cases {
        assert_updated_content(case);
    }
}

#[test]
fn test_update_frontmatter_handles_missing_or_malformed_frontmatter() {
    let inserted = update_frontmatter_content(
        "# Test\n\nSome content here.",
        "Status",
        Some(FrontmatterValue::String("Draft".to_string())),
    )
    .unwrap();
    assert!(inserted.starts_with("---\n"));
    assert!(inserted.contains("Status: Draft"));
    assert!(inserted.contains("# Test"));

    let malformed = update_frontmatter_content(
        "---\nStatus: Draft\nNo closing fence here",
        "Status",
        Some(FrontmatterValue::String("Active".to_string())),
    );
    assert!(malformed.is_err());
    assert!(malformed.unwrap_err().contains("Malformed frontmatter"));

    let unchanged =
        update_frontmatter_content("---\nStatus: Draft\n---\n# Test\n", "Missing", None).unwrap();
    assert_eq!(unchanged, "---\nStatus: Draft\n---\n# Test\n");

    let no_frontmatter =
        update_frontmatter_content("# Test\n\nSome content.", "Missing", None).unwrap();
    assert_eq!(no_frontmatter, "# Test\n\nSome content.");
}

#[test]
fn test_update_frontmatter_canonicalizes_system_metadata_keys() {
    let cases = [
        UpdateCase {
            content: "---\nicon: rocket\n---\n# Test\n",
            key: "icon",
            value: Some(FrontmatterValue::String("star".to_string())),
            expected_present: &["_icon: star"],
            expected_absent: &["\nicon:", "rocket"],
        },
        UpdateCase {
            content: "---\nsidebar label: Projects\nsidebar_label: Legacy\n---\n# Test\n",
            key: "_sidebar_label",
            value: Some(FrontmatterValue::String("Programs".to_string())),
            expected_present: &["_sidebar_label: Programs"],
            expected_absent: &["sidebar label: Projects", "sidebar_label: Legacy"],
        },
        UpdateCase {
            content: "---\nsort: modified:desc\n_sort: title:asc\n---\n# Test\n",
            key: "_sort",
            value: None,
            expected_present: &["# Test"],
            expected_absent: &["\nsort:", "\n_sort:"],
        },
    ];

    for case in cases {
        assert_updated_content(case);
    }
}

#[test]
fn test_update_frontmatter_leaves_text_below_another_key() {
    let below = "about: |\n  Owner: example\n  kept\nmeta:\n  Owner: inner\n";
    let content = format!("---\n{below}Owner: Luca\n---\n# Test\n");
    let removed = update_frontmatter_content(&content, "Owner", None).unwrap();
    assert_eq!(removed, format!("---\n{below}---\n# Test\n"));
    let value = Some(FrontmatterValue::String("Mina".to_string()));
    let added = update_frontmatter_content(&removed, "Owner", value).unwrap();
    assert_eq!(added, format!("---\n{below}Owner: Mina\n---\n# Test\n"));
}

#[test]
fn test_update_frontmatter_leaves_keys_that_only_begin_like_this_one() {
    let other = "Owner:source: project\nmeta: {\nOwner: inner,\n  extra: kept,\n}\n";
    let content = format!("---\n{other}---\n# Test\n");
    let same = update_frontmatter_content(&content, "Owner", None).unwrap();
    assert_eq!(same, content);
    let value = Some(FrontmatterValue::String("Mina".to_string()));
    let added = update_frontmatter_content(&content, "Owner", value).unwrap();
    assert_eq!(added, format!("---\n{other}Owner: Mina\n---\n# Test\n"));
}

#[test]
fn test_update_frontmatter_saves_only_a_change_of_this_key() {
    // Each header is readable; the edited lines would change another key of it.
    for header in [
        "meta: {\nOwner: inner,\n}\nOwner: Luca\n",
        "Owner: &name Luca\nauthor: *name\n",
        "{Owner: Luca, extra: kept}\n",
        "? Owner\n: Luca\n",
        "Owner: [a,\nb]\n",
    ] {
        let content = format!("---\n{header}---\n# Test\n");
        for value in [None, Some(FrontmatterValue::Bool(true))] {
            let err = update_frontmatter_content(&content, "Owner", value).unwrap_err();
            assert!(err.starts_with("header_unsafe") && err.contains("Owner"));
        }
    }
}

#[test]
fn test_update_frontmatter_edits_a_key_as_the_header_writes_it() {
    let list = Some(FrontmatterValue::List(vec!["b".to_string()]));
    for (header, value, expected) in [
        (
            "  tags: a\n  next: 1\n",
            list.clone(),
            "  tags:\n    - \"b\"\n  next: 1",
        ),
        (
            "tags:\n- a\n- c\nnext: 1\n",
            list,
            "tags:\n  - \"b\"\nnext: 1",
        ),
        ("tags:\n a: 1\nnext: 1\n", None, "next: 1"),
        ("tags : a\nnext: 1\n", None, "next: 1"),
        (
            "  next: 1\n",
            Some(FrontmatterValue::Bool(true)),
            "  next: 1\n  tags: true",
        ),
        (
            "# note\n",
            Some(FrontmatterValue::Bool(true)),
            "# note\ntags: true",
        ),
        (
            "date: {{date}}\n",
            Some(FrontmatterValue::Bool(true)),
            "date: {{date}}\ntags: true",
        ),
    ] {
        let content = format!("---\n{header}---\n# Test\n");
        let updated = update_frontmatter_content(&content, "tags", value).unwrap();
        assert_eq!(updated, format!("---\n{expected}\n---\n# Test\n"));
    }
}

#[test]
fn test_update_frontmatter_keeps_the_comments_below_the_value() {
    let set = || Some(FrontmatterValue::String("b".to_string()));
    for (header, value, expected) in [
        (
            "title: a\n # why\nnext: 1\n",
            set(),
            "title: b\n# why\nnext: 1",
        ),
        ("title: a\n  # why\nnext: 1\n", None, "# why\nnext: 1"),
        ("title:\n  - a\n  # why\n  - c\n", set(), "title: b\n# why"),
        // Not swallowed by the block above it.
        (
            "about: |\n  text\ntitle: a\n  # why\n",
            None,
            "about: |\n  text\n# why",
        ),
        (
            "title: |\n    text\n    # text\n  # why\n",
            set(),
            "title: b\n# why",
        ),
        ("title: \"a\n  # text\"\n", set(), "title: b"),
    ] {
        let content = format!("---\n{header}---\n# Test\n");
        let updated = update_frontmatter_content(&content, "title", value).unwrap();
        assert_eq!(updated, format!("---\n{expected}\n---\n# Test\n"));
    }
}

#[test]
fn test_update_frontmatter_keeps_other_properties_of_an_unreadable_header() {
    let set = || Some(FrontmatterValue::String("b".to_string()));
    // YAML cannot say whether the deeper line is text or a property.
    for header in [
        "title: a\n googleTaskId: g-1\n",
        "title: a\n  googleTaskId: g-1\n",
        "title: a\n\tgoogleTaskId:\tg-1\n",
        // The same line elsewhere does not keep this one.
        "about: x: y\nother:\n googleTaskId: g-1\ntitle: a\n googleTaskId: g-1\n",
        "title: a\n -googleTaskId: g-1\n",
        "title: a\n - googleTaskId: g-1\n",
        "title: a\n- - googleTaskId: g-1\n",
        "title: a\n -\tgoogleTaskId: g-1\n",
    ] {
        for value in [set(), None] {
            let content = format!("---\n{header}---\n# Test\n");
            let err = update_frontmatter_content(&content, "title", value).unwrap_err();
            assert!(err.starts_with("header_unsafe"), "{err}");
            assert!(err.contains("googleTaskId"), "{err}");
        }
    }
    // A key in braces or quotes, and a line that cannot be part of the value.
    for header in [
        "title: \"a\"\n - {\"project\":\"keep\"}\n",
        "about: x: y\ntitle: a\n - {\"project\":\"keep\"}\n",
        "about: x: y\ntitle:\n - [\"project\":\"keep\"]\n",
        "title: \"a\"\n - keep\n",
        "title: \"a\"\n\n keep\n",
    ] {
        for value in [set(), None] {
            let content = format!("---\n{header}---\n# Test\n");
            let err = update_frontmatter_content(&content, "title", value).unwrap_err();
            assert!(err.starts_with("header_unsafe"), "{err}");
            assert!(err.contains("keep"), "{err}");
        }
    }
    // Any other change of such a header is still saved.
    for (header, expected) in [
        (
            "about: a: b\ntitle: a\nnext: 1\n",
            "about: a: b\ntitle: b\nnext: 1",
        ),
        (
            "about: a: b\ntitle:\n  - https://a.b\n  - c\nnext: 1\n",
            "about: a: b\ntitle: b\nnext: 1",
        ),
        (
            "about: a: b\ntitle: \"a\n  c\"\nnext: 1\n",
            "about: a: b\ntitle: b\nnext: 1",
        ),
        ("title: a: b\nnext: 1\n", "title: b\nnext: 1"),
        ("title: a\ntitle: c\n", "title: b\ntitle: b"),
    ] {
        let content = format!("---\n{header}---\n# Test\n");
        let updated = update_frontmatter_content(&content, "title", set()).unwrap();
        assert_eq!(updated, format!("---\n{expected}\n---\n# Test\n"));
    }
}
