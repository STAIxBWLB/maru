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
        // Keys that are the same text but not the same key.
        "meta: {1: {\nOwner : First,\n}, \"1\": Second}\nOwner: Third\n",
        "1: {\nOwner : First,\n}\n\"1\": Second\nOwner: Third\n",
        "meta: !a {\nOwner : First,\n}\nmeta: !b {}\nOwner: Third\n",
    ] {
        let content = format!("---\n{header}---\n# Test\n");
        for value in [None, Some(FrontmatterValue::Bool(true))] {
            let err = update_frontmatter_content(&content, "Owner", value).unwrap_err();
            assert!(err.starts_with("header_unsafe") && err.contains("Owner"));
        }
    }
}

#[test]
fn test_update_frontmatter_does_not_choose_between_a_number_and_its_text() {
    let set = || Some(FrontmatterValue::Bool(true));
    for header in [
        "1 :\n  child: keep\n\"1\": remove\n",
        "\"1\": remove\n1:\n  child: keep\n",
    ] {
        let content = format!("---\n{header}title: a\n---\n# Test\n");
        for value in [None, set()] {
            let err = update_frontmatter_content(&content, "1", value).unwrap_err();
            assert!(err.starts_with("header_unsafe"), "{err}");
        }
    }
    // One of them alone is the property that the person sees, also when it is there twice.
    for header in ["1: a\n", "\"1\": a\n", "1: a\n1: b\n"] {
        let content = format!("---\n{header}title: a\n---\n# Test\n");
        let updated = update_frontmatter_content(&content, "1", None).unwrap();
        assert_eq!(updated, "---\ntitle: a\n---\n# Test\n");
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
fn test_update_frontmatter_sets_each_line_of_a_repeated_key() {
    let value = Some(FrontmatterValue::String("b".to_string()));
    let content = "---\ntitle: a\ntitle: c\n---\n# Test\n";
    let updated = update_frontmatter_content(content, "title", value).unwrap();
    assert_eq!(updated, "---\ntitle: b\ntitle: b\n---\n# Test\n");
}

#[test]
fn test_update_frontmatter_does_not_change_an_unreadable_header() {
    // YAML cannot say which lines belong to a property, so each guess can lose one.
    for header in [
        "title: a\n googleTaskId: g-1\n",
        "title: a\n\tgoogleTaskId:\tg-1\n",
        "about: x: y\nother:\n googleTaskId: g-1\ntitle: a\n googleTaskId: g-1\n",
        "title: a\n- - googleTaskId: g-1\n",
        "title: \"a\"\n - {\"project\":\"keep\"}\n",
        "about: x: y\ntitle:\n - [\"project\":\"keep\"]\n",
        "title: \"a\"\n\n keep\n",
        // The second title is inside the braces.
        "title: root\nmeta: {\ntitle : keep,\n}\nbad: [\n",
        "about: a: b\ntitle: a\nnext: 1\n",
        "title: a: b\nnext: 1\n",
    ] {
        let content = format!("---\n{header}---\n# Test\n");
        for value in [Some(FrontmatterValue::String("b".to_string())), None] {
            let err = update_frontmatter_content(&content, "title", value).unwrap_err();
            for needle in ["header_unsafe", "title", "not valid YAML"] {
                assert!(err.contains(needle), "{needle}: {err}");
            }
        }
        // A new property is a change too; one that is nowhere needs no removal.
        let value = Some(FrontmatterValue::Bool(true));
        let err = update_frontmatter_content(&content, "Owner", value).unwrap_err();
        assert!(err.starts_with("header_unsafe"), "{err}");
        let same = update_frontmatter_content(&content, "Owner", None).unwrap();
        assert_eq!(same, content);
    }
}

#[test]
fn test_update_frontmatter_does_not_put_a_second_header_above_one_it_cannot_read() {
    let header = "---\ngoogleTaskId: g-1\ntitle: a\n---\n# Test\n";
    for (content, cause) in [
        (header.replace('\n', "\r\n"), "LF line endings"),
        (format!("\u{feff}{header}"), "without one"),
        (
            format!("\u{feff}{}", header.replace('\n', "\r\n")),
            "without one",
        ),
        (header.replacen("---\n", "--- \n", 1), "remove it"),
    ] {
        let value = || Some(FrontmatterValue::String("b".to_string()));
        for (key, value) in [("title", value()), ("title", None), ("Owner", value())] {
            let err = update_frontmatter_content(&content, key, value).unwrap_err();
            for needle in ["header_unsafe", key, cause, "nothing was saved"] {
                assert!(err.contains(needle), "{needle}: {err}");
            }
        }
        // Nothing to remove, so nothing to refuse.
        let same = update_frontmatter_content(&content, "Owner", None).unwrap();
        assert_eq!(same, content);
    }
    // No header, only other line endings.
    let value = Some(FrontmatterValue::String("b".to_string()));
    let updated = update_frontmatter_content("# Test\r\n", "title", value).unwrap();
    assert_eq!(updated, "---\ntitle: b\n---\n# Test\r\n");
}

#[test]
fn test_update_frontmatter_edits_a_header_that_ends_in_a_block_text() {
    let set = |text: &str| Some(FrontmatterValue::String(text.to_string()));
    for (header, value, expected) in [
        ("about: |\n  text\n", set("b"), "about: |\n  text\ntitle: b"),
        (
            "title: a\nabout: |\n  text\n",
            set("b"),
            "title: b\nabout: |\n  text",
        ),
        ("about: |\n  text\ntitle: a\n", None, "about: |\n  text"),
    ] {
        let content = format!("---\n{header}---\n# Test\n");
        let updated = update_frontmatter_content(&content, "title", value).unwrap();
        assert_eq!(updated, format!("---\n{expected}\n---\n# Test\n"));
    }
}

#[test]
fn test_update_frontmatter_replaces_a_list_with_a_comment_further_out() {
    let set = || Some(FrontmatterValue::String("b".to_string()));
    for (header, value, expected) in [
        (
            "tags:\n  - a\n# why\n\n  - c\nnext: 1\n",
            set(),
            "tags: b\n# why\nnext: 1",
        ),
        ("tags:\n  - a\n# why\n  - c\n", None, "# why"),
        // This comment belongs to the next property.
        (
            "tags:\n  - a\n# next\nnext: 1\n",
            set(),
            "tags: b\n# next\nnext: 1",
        ),
    ] {
        let content = format!("---\n{header}---\n# Test\n");
        let updated = update_frontmatter_content(&content, "tags", value).unwrap();
        assert_eq!(updated, format!("---\n{expected}\n---\n# Test\n"));
    }
}

#[test]
fn test_update_frontmatter_keeps_the_comment_behind_a_value() {
    let text = |text: &str| Some(FrontmatterValue::String(text.to_string()));
    let list = Some(FrontmatterValue::List(vec!["b".to_string()]));
    for (header, value, expected) in [
        ("title: a # why\n", text("b"), "title: b # why"),
        ("title: a # why\nnext: 1\n", None, "# why\nnext: 1"),
        (
            "title: \"a # b\"  # why # so\n",
            text("b"),
            "title: b # why # so",
        ),
        ("title: a # why\n", list, "title: # why\n  - \"b\""),
        // Without the first comment the second one would be text.
        (
            "title:\n  - |-\n    a\n# one\n    # two\n  - c\n",
            text("b"),
            "title: b\n# one\n# two",
        ),
        (
            "title: # all\n  - a # one\n  - \"c # d\"\n",
            text("b"),
            "title: b # all\n# one",
        ),
        // YAML reads a comment directly behind a list on one line or a quoted text.
        ("title: [a, b]# keep\n", text("b"), "title: b # keep"),
        ("title: [\"a#b\", c]# keep\n", text("b"), "title: b # keep"),
        ("title: [a#b, c]\n", text("b"), "title: b"),
        // Text, not a comment.
        ("title: a#b\n", text("b"), "title: b"),
        ("title: \"a # b\"\n", text("b"), "title: b"),
        ("title: |\n  a # b\n", text("b"), "title: b"),
    ] {
        let content = format!("---\n{header}---\n# Test\n");
        let updated = update_frontmatter_content(&content, "title", value).unwrap();
        assert_eq!(updated, format!("---\n{expected}\n---\n# Test\n"));
    }
}

/// Every property a reader gets, before and after an unrelated one is added and removed.
#[test]
fn test_update_frontmatter_keeps_what_a_reader_gets_from_a_block_text_at_the_end() {
    let meta = |content: &str| crate::vault::parse_frontmatter(content).meta;
    for header in ["about: |\n  text\n", "about: |+\n  text\n\n"] {
        let content = format!("---\n{header}---\n# Test\n");
        let value = Some(FrontmatterValue::String("b".to_string()));
        let added = update_frontmatter_content(&content, "status", value).unwrap();
        assert_eq!(added, format!("---\n{header}status: b\n---\n# Test\n"));
        assert_eq!(meta(&added)["about"], meta(&content)["about"]);
        let removed = update_frontmatter_content(&added, "status", None).unwrap();
        assert_eq!(removed, content);
    }
}

#[test]
fn test_an_empty_header_ends_at_its_second_line() {
    let content = "---\n---\ntext: a\n---\nmore\n";
    let parts = crate::vault::parse_frontmatter(content);
    assert!(parts.meta.is_empty(), "{:?}", parts.meta);
    assert_eq!(parts.body, "text: a\n---\nmore\n");
    // The text is not the header.
    let crlf = content.replace('\n', "\r\n");
    let same = update_frontmatter_content(&crlf, "text", None).unwrap();
    assert_eq!(same, crlf);
}

#[test]
fn test_removing_the_last_property_leaves_an_empty_line_that_the_next_one_takes() {
    let content = "---\nstatus: a\n---\n# Test\n";
    let empty = update_frontmatter_content(content, "status", None).unwrap();
    assert_eq!(empty, "---\n\n---\n# Test\n");
    let value = Some(FrontmatterValue::String("a".to_string()));
    let again = update_frontmatter_content(&empty, "status", value).unwrap();
    assert_eq!(again, content);
}

#[test]
fn test_a_first_property_that_starts_with_the_fence_is_not_an_empty_header() {
    let content = "---\n---custom: keep\ngoogleTaskId: g-1\n---\n# Test\n";
    let parts = crate::vault::parse_frontmatter(content);
    assert_eq!(parts.meta["googleTaskId"], "g-1");
    assert_eq!(parts.body, "# Test\n");
    let value = Some(FrontmatterValue::String("b".to_string()));
    let updated = update_frontmatter_content(content, "title", value).unwrap();
    assert_eq!(
        updated,
        "---\n---custom: keep\ngoogleTaskId: g-1\ntitle: b\n---\n# Test\n"
    );
}

#[test]
fn test_only_a_line_of_its_own_ends_a_header() {
    for close in ["---", "--- ", "---\r"] {
        let content = format!("---\ntitle: a\n{close}\n# Test\n");
        let split = crate::frontmatter::split_yaml(&content);
        assert_eq!(split, Ok(("title: a\n", "\n# Test\n")), "{close:?}");
        let value = Some(FrontmatterValue::String("b".to_string()));
        let updated = update_frontmatter_content(&content, "title", value).unwrap();
        assert_eq!(updated, format!("---\ntitle: b\n{close}\n# Test\n"));
    }
    assert!(crate::frontmatter::split_yaml("---\ntitle: a\n---").is_ok());
    for line in ["----", "---x", "--- x", " ---"] {
        let content = format!("---\ntitle: a\n{line}\n# Test\n");
        let split = crate::frontmatter::split_yaml(&content);
        assert_eq!(split, Err("frontmatter_unclosed"), "{line:?}");
    }
}

#[test]
fn test_an_edit_finds_a_property_below_a_name_that_starts_with_the_fence() {
    let value = |text: &str| Some(FrontmatterValue::String(text.to_string()));
    for first in ["\n", "# mine\n", "about: |\n  text\n"] {
        let content = format!("---\n{first}---custom: keep\nstatus: active\n---\n# Test\n");
        let parts = crate::vault::parse_frontmatter(&content);
        assert_eq!(parts.meta["---custom"], "keep");
        assert_eq!(parts.body, "# Test\n");
        let updated = update_frontmatter_content(&content, "status", value("done")).unwrap();
        assert_eq!(updated, content.replace("active", "done"));
        // Maru writes the name as it tells others to write it.
        let updated = update_frontmatter_content(&content, "---custom", value("new")).unwrap();
        let expected = content.replace("---custom: keep", "\"---custom\": new");
        assert_eq!(updated, expected);
    }
}

#[test]
fn test_a_property_below_such_a_name_is_not_reported_as_cleared() {
    let content = "---\n# mine\n---custom: keep\ndue: tomorrow\n---\n# Test\n";
    let content = content.replace('\n', "\r\n");
    let err = update_frontmatter_content(&content, "due", None).unwrap_err();
    assert!(err.starts_with("header_unsafe"), "{err}");
}

#[test]
fn test_a_long_list_with_comments_is_read_a_few_times_only() {
    let reads = |items: usize| {
        let list: String = (0..items).map(|i| format!("  - a{i} # c{i}\n")).collect();
        let content = format!("---\ntags:\n{list}---\n# Test\n");
        let value = Some(FrontmatterValue::String("b".to_string()));
        super::ops::HEADER_READS.with(|reads| reads.set(0));
        let updated = update_frontmatter_content(&content, "tags", value).unwrap();
        assert_eq!(updated.matches("# c").count(), items);
        super::ops::HEADER_READS.with(|reads| reads.get())
    };
    assert_eq!(reads(300), reads(2));
}

#[test]
fn test_an_edit_keeps_the_line_endings_of_the_other_lines() {
    let content = "---\ntitle: a\ntags: [x]\r\n---\n# Test\n";
    let value = || Some(FrontmatterValue::String("b".to_string()));
    for (key, value, expected) in [
        ("status", value(), "title: a\ntags: [x]\r\nstatus: b\n"),
        ("title", value(), "title: b\ntags: [x]\r\n"),
        ("title", None, "tags: [x]\r\n"),
    ] {
        let updated = update_frontmatter_content(content, key, value).unwrap();
        assert_eq!(updated, format!("---\n{expected}---\n# Test\n"));
    }
}

#[test]
fn test_every_reason_why_a_header_cannot_be_read_is_named() {
    let value = || Some(FrontmatterValue::String("b".to_string()));
    let (mark, endings, space) = ("byte order mark", "CRLF", "space behind");
    for (content, named) in [
        ("\u{feff}---\ntitle: a\n---\n", vec![mark]),
        ("---\r\ntitle: a\r\n---\r\n", vec![endings]),
        ("--- \ntitle: a\n---\n", vec![space]),
        ("\u{feff}---\r\ntitle: a\r\n---\r\n", vec![mark, endings]),
        ("--- \r\ntitle: a\r\n---\r\n", vec![endings, space]),
        (
            "\u{feff}--- \r\ntitle: a\r\n---\r\n",
            vec![mark, endings, space],
        ),
    ] {
        let error = update_frontmatter_content(content, "title", value()).unwrap_err();
        for cause in [mark, endings, space] {
            assert_eq!(error.contains(cause), named.contains(&cause), "{error}");
        }
    }
}

#[test]
fn test_a_comment_stays_whatever_the_other_values_spell() {
    // A line break or a letter as an escape: YAML reads a text that the header does not show.
    for project in [
        "\"ma\\\n  ru1_notes\"",
        "\"maru1_notes\"",
        "\"\\uac001_notes\"",
        "\"가1_notes\"",
        "가나다 #1",
    ] {
        let content = format!("---\nproject: {project}\ntags: [a, b] # keep\n---\n# Test\n");
        let value = Some(FrontmatterValue::List(vec!["a".to_string()]));
        let updated = update_frontmatter_content(&content, "tags", value).unwrap();
        assert!(updated.contains("# keep\n"), "{updated}");
        assert!(
            updated.starts_with(&format!("---\nproject: {project}\ntags:")),
            "{updated}"
        );
    }
}

#[test]
fn test_a_comment_that_stays_in_a_list_keeps_its_line_ending() {
    let content = "---\ntags:\n  - \"a\"\n# why\r\n  - \"b\"\nstatus: draft\n---\n# Test\n";
    for value in [
        Some(FrontmatterValue::List(vec!["a".to_string()])),
        Some(FrontmatterValue::String("a".to_string())),
        None,
    ] {
        let updated = update_frontmatter_content(content, "tags", value).unwrap();
        assert!(
            updated.ends_with("# why\r\nstatus: draft\n---\n# Test\n"),
            "{updated:?}"
        );
    }
}
