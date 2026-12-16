use super::*;
use crate::hwped::persistence::tests::Fixture;
use crate::test_support::write_executable_fixture;
use serde_json::json;
use std::fs;

fn source() -> HwpedDocumentRef {
    HwpedDocumentRef {
        name: r"private\folder/논문 초안.HWPX".into(),
        path: None,
        data_base64: Some(BASE64.encode([b'P', b'K', 3, 4])),
    }
}

fn fixture(script: &str) -> Fixture {
    let fixture = Fixture::new();
    let body = format!(
        r#"#!/bin/sh
set -eu
if [ "$1" = "--version" ]; then echo 'ahwp 2.6.0'; exit 0; fi
printf '%s\n' "$@" > "$0.argv"
{script}
"#
    );
    write_executable_fixture(&fixture.bin, body, 0o755).unwrap();
    fixture
}

fn report(clean: bool, scrubbed: bool) -> Value {
    let mut report = json!({
        "contract":"anonymize-report-v1", "input":"/private/source.hwpx", "output":null,
        "needles":0, "findings":[], "unresolved_roles":[], "clean":clean, "scrubbed":null
    });
    if !clean {
        report["findings"] = json!([{"kind":"summary","field":"author"}]);
    }
    if scrubbed {
        report["scrubbed"] = json!({"deleted_paragraphs":1, "removed_strings":0, "metadata":{}});
        report["output"] = json!("/private/output.hwpx");
    }
    report
}

#[test]
fn anonymize_checks_exit_clean_copy_and_scrubbed_together() {
    for code in [0, 1, 2, -1] {
        for clean in [false, true] {
            for copy in [false, true] {
                for scrubbed in [false, true] {
                    let json = report(clean, scrubbed).to_string();
                    let result = anonymize::checked_report(json.as_bytes(), code, copy, 0);
                    let valid = matches!(
                        (code, clean, copy, scrubbed),
                        (0, true, false, false) | (0, true, true, true) | (1, false, _, false)
                    );
                    assert_eq!(result.is_ok(), valid, "{code} {clean} {copy} {scrubbed}");
                }
            }
        }
    }
    let mut invalid = report(true, true);
    invalid["scrubbed"] = json!({});
    assert!(anonymize::checked_report(invalid.to_string().as_bytes(), 0, true, 0).is_err());
    for field in [
        "contract",
        "needles",
        "findings",
        "clean",
        "scrubbed",
        "unresolved_roles",
    ] {
        let mut invalid = report(true, false);
        invalid.as_object_mut().unwrap().remove(field);
        assert!(anonymize::checked_report(invalid.to_string().as_bytes(), 0, false, 0).is_err());
    }
    assert!(anonymize::checked_report(b"not JSON", 1, false, 0).is_err());
    assert!(
        anonymize::checked_report(report(true, false).to_string().as_bytes(), 0, false, 1).is_err()
    );
}

#[test]
fn anonymize_passes_names_only_as_private_front_matter_and_strips_paths() {
    let f = fixture(
        r#"
[ "$1 $2 $3 $5 $7" = "paper anonymize --map --from --json" ]
[ "$#" = 8 ]
[ -f "$4" ] && [ -f "$6" ] && [ -f "$8" ]
[ "$(ls -ld "$(dirname "$6")" | cut -c1-10)" = drwx------ ]
for file in "$4" "$6"; do
    [ "$(ls -l "$file" | cut -c1-10)" = -rw------- ] || exit 3
done
cat "$4" > "$0.map"
cat "$6" > "$0.front"
cat "$0.json"
exit 1"#,
    );
    let authors = vec![
        "가상저자".to_string(),
        " A \"B\"\n---\nC ".to_string(),
        "가상저자".to_string(),
    ];
    let map = json!({"contract":"paper-map-v1"});
    let mut result = report(false, false);
    result["needles"] = json!(authors.len());
    fs::write(f.bin.with_extension("json"), result.to_string()).unwrap();
    let scan = anonymize_now(source(), Some(map.clone()), authors.clone(), false, None).unwrap();
    let value = serde_json::to_value(scan).unwrap();
    assert_eq!(value["name"], Value::Null);
    assert_eq!(value["dataBase64"], Value::Null);
    assert!(!value.to_string().contains("/private/"));
    assert_eq!(value["report"]["findings"], result["findings"]);
    assert_eq!(
        fs::read_to_string(f.bin.with_extension("map")).unwrap(),
        map.to_string()
    );
    let front = fs::read_to_string(f.bin.with_extension("front")).unwrap();
    let json = front
        .strip_prefix("---\n")
        .unwrap()
        .strip_suffix("\n---\n")
        .unwrap();
    let actual: Value = serde_json::from_str(json).unwrap();
    let argv = fs::read_to_string(f.bin.with_extension("argv")).unwrap();
    for (i, name) in authors.iter().enumerate() {
        assert_eq!(actual["authors"][i]["name"], *name);
        assert!(!argv.contains(name));
    }
    assert!(!Path::new(argv.lines().last().unwrap()).exists());
}

#[test]
fn anonymize_returns_only_a_requested_clean_file_under_a_neutral_name() {
    let f = fixture(
        r#"
[ "$#" = 6 ] && [ "$1 $2 $3 $5" = "paper anonymize -o --json" ] || exit 3
[ "$(basename "$4")" = blind-review.hwpx ]
if [ -f "$0.bytes" ]; then cp "$0.bytes" "$4"; fi
cat "$0.json"
exit "$(cat "$0.code")""#,
    );
    let copy = || {
        anonymize_now(source(), None, vec![], true, None).map(|v| serde_json::to_value(v).unwrap())
    };
    fs::write(f.bin.with_extension("json"), report(true, true).to_string()).unwrap();
    fs::write(f.bin.with_extension("code"), "0").unwrap();
    assert!(copy().unwrap_err().contains("without writing"));
    fs::write(f.bin.with_extension("bytes"), b"broken").unwrap();
    assert!(copy().unwrap_err().starts_with("hwp_parse_failed:"));
    fs::write(f.bin.with_extension("bytes"), [b'P', b'K', 3, 4]).unwrap();
    let result = copy().unwrap();
    assert_eq!(result["name"], "blind-review.hwpx");
    assert_eq!(result["dataBase64"], source().data_base64.unwrap());
    fs::write(
        f.bin.with_extension("json"),
        report(false, false).to_string(),
    )
    .unwrap();
    fs::write(f.bin.with_extension("code"), "1").unwrap();
    let result = copy().unwrap();
    assert!(result["name"].is_null() && result["dataBase64"].is_null());
}

#[test]
fn paper_failures_never_relay_authors_or_host_paths() {
    let f = fixture(
        r#"
echo "가상저자 A-Sensitive-Identifier /private/a.hwpx $*" >&2
echo "가상저자 A-Sensitive-Identifier /private/b.hwpx"
exit "$(cat "$0.code")""#,
    );
    for code in ["0", "1", "2"] {
        fs::write(f.bin.with_extension("code"), code).unwrap();
        let error = anonymize_now(
            source(),
            None,
            vec!["가상저자".into(), "A-Sensitive-Identifier".into()],
            false,
            None,
        )
        .unwrap_err();
        assert!(
            !error.contains("가상저자") && !error.contains("Sensitive") && !error.contains('/'),
            "{error}"
        );
        assert!(error.contains("retry"), "{error}");
    }
    for error in [
        export_now(source(), "pdf".into(), None).unwrap_err(),
        build_now(
            source(),
            json!({"contract":"paper-map-v1"}),
            "Text".into(),
            "review".into(),
            None,
            None,
        )
        .unwrap_err(),
    ] {
        assert!(
            error.starts_with("hwp_failed:") && !error.contains('/') && !error.contains("가상저자"),
            "{error}"
        );
    }
}

#[test]
fn paper_build_stages_private_images_beside_the_manuscript() {
    let f = fixture(
        r#"
[ "$1 $2 $7 $9" = "paper build --from -o" ]
dir=$(dirname "$8")
[ "$(ls -l "$dir/a.png" | cut -c1-10)" = -rw------- ]
cmp "$dir/a.png" "$0.png"
cp "$4" "${10}"
echo '{}'"#,
    );
    let png = [137, 80, 78, 71, 13, 10, 26, 10];
    fs::write(f.bin.with_extension("png"), png).unwrap();
    let image = HwpedPaperAsset {
        name: "a.png".into(),
        data_base64: BASE64.encode(png),
    };
    build_now(
        source(),
        json!({"contract":"paper-map-v1"}),
        "![figure](a.png)".into(),
        "final".into(),
        Some(vec![image]),
        None,
    )
    .unwrap();
    let argv = fs::read_to_string(f.bin.with_extension("argv")).unwrap();
    assert!(!Path::new(argv.lines().nth(7).unwrap()).exists());
}

#[test]
fn export_checks_format_signature_name_and_ordered_localized_warnings() {
    let f = fixture(
        r#"
[ "$#" = 4 ] && [ "$1 $3" = "convert -o" ] || exit 3
cp "$0.bytes" "$4"
echo ' ahwp: warning: not a prefix' >&2
echo "ahwp: warning: source=$2" >&2
echo 'ignore' >&2
echo 'ahwp: 경고: 글꼴 대체' >&2
echo 'ahwp: warning: file "/private/a b.hwpx" changed' >&2
echo 'ahwp: 경고: C:\private\file.hwp' >&2
"#,
    );
    for format in ["", "docx", "hwpx", "PDF", "../pdf"] {
        assert!(export_now(source(), format.into(), None)
            .unwrap_err()
            .starts_with("hwped_bad_request:"));
    }
    assert!(!f.bin.with_extension("argv").exists());
    for (format, bytes) in [
        ("pdf", b"%PDF-1.7".as_slice()),
        ("hwp", &[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]),
    ] {
        fs::write(f.bin.with_extension("bytes"), bytes).unwrap();
        let result =
            serde_json::to_value(export_now(source(), format.into(), None).unwrap()).unwrap();
        assert_eq!(result["name"], format!("논문_초안.{format}"));
        assert_eq!(result["dataBase64"], BASE64.encode(bytes));
        assert_eq!(
            result["warnings"],
            json!([
                "source=<path>",
                "글꼴 대체",
                "file \"<path>\" changed",
                "<path>"
            ])
        );
        let wrong = if format == "pdf" { "hwp" } else { "pdf" };
        assert!(export_now(source(), wrong.into(), None)
            .unwrap_err()
            .starts_with("hwp_parse_failed:"));
        fs::write(f.bin.with_extension("bytes"), &bytes[..4]).unwrap();
        assert!(export_now(source(), format.into(), None).is_err());
    }
}

#[test]
fn output_cap_is_shared_by_build_copy_and_export() {
    let temp = private_temp_dir(None, None).unwrap();
    let output = temp.path().join("oversize");
    fs::File::create(&output)
        .unwrap()
        .set_len(OUTPUT_LIMIT + 1)
        .unwrap();
    assert!(read_output(&output, "convert")
        .unwrap_err()
        .starts_with("hwp_output_limit:"));
}
