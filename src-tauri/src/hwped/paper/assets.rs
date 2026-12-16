//! Only staged uploads may become images. ahwp 2.6 resolves absolute paths
//! and relative paths outside the manuscript directory without a root guard.

use crate::hwped::BASE64;
use base64::Engine as _;
use regex::Regex;
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::LazyLock;

const MAX_IMAGES: usize = 32;
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 40 * 1024 * 1024;
const PNG: &[u8] = &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
const JPEG: &[u8] = &[0xff, 0xd8, 0xff];

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HwpedPaperAsset {
    pub(in crate::hwped) name: String,
    pub(in crate::hwped) data_base64: String,
}

fn image_name(name: &str) -> bool {
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9][A-Za-z0-9._-]*\.(?i-u:png|jpe?g)\z").unwrap());
    name.len() <= 128 && !name.contains("..") && NAME.is_match(name)
}

// Match ahwp's split_front_matter. YAML values are text, never image
// references. Without a complete front matter block, check the entire input.
fn body(manuscript: &str) -> &str {
    let text = match encoding_rs::Encoding::for_bom(manuscript.as_bytes()) {
        Some((_, len)) => &manuscript[len..],
        None => manuscript,
    };
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return manuscript;
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        offset += line.len();
        if matches!(line.trim_end_matches(['\r', '\n']), "---" | "...") {
            return &rest[offset..];
        }
    }
    manuscript
}

fn check_references(manuscript: &str, uploads: &HashSet<&str>) -> Result<(), String> {
    const UNSUPPORTED: &str = "hwped_bad_request: Unsupported paper image reference. Use ![caption](name.png) with an uploaded PNG or JPEG basename and retry.";
    // ahwp's HTML importer uses the local name, including namespaced tags.
    static HTML_IMAGE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i:<\s*(?:[^ \t\r\n<>]*:)?img(?-u:\b))").unwrap());
    // Anchor at every opening marker. Never skip a malformed outer image
    // to find a valid one nested inside. Only escaped punctuation can quote
    // brackets, a backslash, a backtick or '<' inside the caption.
    static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\A!\[(?:[^\[\]\\<`\r\n]|\\[[:punct:]])*\]\(([A-Za-z0-9._-]{1,128})\)").unwrap()
    });
    let mut rest = body(manuscript);
    if HTML_IMAGE.is_match(rest) {
        return Err(UNSUPPORTED.into());
    }
    let mut unused = uploads.clone();
    while let Some(start) = rest.find("![") {
        let candidate = &rest[start..];
        let (matched, [name]) = REFERENCE.captures(candidate).ok_or(UNSUPPORTED)?.extract();
        if !image_name(name) {
            return Err(UNSUPPORTED.into());
        }
        if !uploads.contains(name) {
            return Err("hwped_bad_request: A paper image was not uploaded. Attach it with the exact referenced name or remove the reference and retry.".into());
        }
        unused.remove(name);
        rest = &candidate[matched.len()..];
    }
    if !unused.is_empty() {
        return Err("hwped_bad_request: An uploaded image is unused. Reference it in the manuscript body or remove the upload and retry.".into());
    }
    Ok(())
}

fn decode(asset: &HwpedPaperAsset, total: usize) -> Result<Vec<u8>, String> {
    const TOO_LARGE: &str =
        "hwped_bad_request: A paper image exceeds 10 MiB. Reduce its size and retry.";
    // Bound the decoder allocation first. The last base64 quartet can
    // represent one, two or three bytes, so check the decoded length too.
    if asset.data_base64.len() > MAX_IMAGE_BYTES.div_ceil(3) * 4 {
        return Err(TOO_LARGE.into());
    }
    let bytes = BASE64.decode(&asset.data_base64).map_err(|_| {
        "hwped_bad_request: Invalid base64 image data. Upload the original PNG or JPEG again."
    })?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(TOO_LARGE.into());
    }
    if total + bytes.len() > MAX_TOTAL_BYTES {
        return Err("hwped_bad_request: Paper images exceed 40 MiB in total. Reduce the image sizes or remove some figures and retry.".into());
    }
    let png = bytes.starts_with(PNG);
    if !png && !bytes.starts_with(JPEG) {
        return Err("hwped_bad_request: Image data lacks a PNG or JPEG signature. Upload a nonempty PNG or JPEG file and retry.".into());
    }
    if png != asset.name.to_ascii_lowercase().ends_with(".png") {
        return Err("hwped_bad_request: The image extension does not match its contents. Use .png for PNG or .jpg or .jpeg for JPEG and retry.".into());
    }
    Ok(bytes)
}

pub(super) fn validate(
    manuscript: &str,
    assets: Vec<HwpedPaperAsset>,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    if assets.len() > MAX_IMAGES {
        return Err(
            "hwped_bad_request: Too many paper images. Upload at most 32 images and retry.".into(),
        );
    }
    let mut names = HashSet::new();
    for asset in &assets {
        if !image_name(&asset.name) {
            return Err("hwped_bad_request: Invalid image filename. Use a PNG or JPEG basename of at most 128 ASCII letters, digits, dots, underscores or hyphens. Start with a letter or digit and avoid consecutive dots.".into());
        }
        if !names.insert(asset.name.to_ascii_lowercase()) {
            return Err("hwped_bad_request: Duplicate image names, ignoring letter case. Rename one image and its references and retry.".into());
        }
    }
    check_references(
        manuscript,
        &assets.iter().map(|a| a.name.as_str()).collect(),
    )?;
    let mut total = 0;
    let mut decoded = Vec::with_capacity(assets.len());
    for asset in assets {
        let bytes = decode(&asset, total)?;
        total += bytes.len();
        decoded.push((asset.name, bytes));
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str, data: &[u8]) -> HwpedPaperAsset {
        HwpedPaperAsset {
            name: name.into(),
            data_base64: BASE64.encode(data),
        }
    }

    fn refused(text: &str, assets: Vec<HwpedPaperAsset>, cause: &str) {
        let message = validate(text, assets).unwrap_err();
        assert!(message.starts_with("hwped_bad_request:"), "{message}");
        assert!(message.contains(cause), "{message}");
        assert!(
            !message.contains("private") && !message.contains("flow.png"),
            "{message}"
        );
    }

    #[test]
    fn accepts_wire_format_repeated_references_and_escaped_caption_punctuation() {
        let image: HwpedPaperAsset = serde_json::from_value(serde_json::json!({
            "name": "flow.png", "dataBase64": BASE64.encode(PNG)
        }))
        .unwrap();
        let manuscript = r"![가 \[1\] \< \*x\* \\ \!\[z\]\(q\.png\)](flow.png){#fig:a}
![](2-A_B.JPEG)![again](flow.png) ![photo](plot.jpg)";
        let validated = validate(
            manuscript,
            vec![image, asset("2-A_B.JPEG", JPEG), asset("plot.jpg", JPEG)],
        )
        .unwrap();
        assert_eq!(
            validated,
            vec![
                ("flow.png".into(), PNG.to_vec()),
                ("2-A_B.JPEG".into(), JPEG.to_vec()),
                ("plot.jpg".into(), JPEG.to_vec()),
            ]
        );
    }

    #[test]
    fn checks_the_engine_body_and_never_credits_yaml_as_an_upload_use() {
        let front = "---\r\ntitle: '![title](flow.png)'\r\n...\r\n";
        assert!(validate(&format!("{front}[link](/private/doc) <image>"), vec![]).is_ok());
        refused(front, vec![asset("flow.png", PNG)], "unused");
        refused(&format!("{front}![](/private/a)"), vec![], "Unsupported");
        refused("---\ntitle: ![](/private/a)", vec![], "Unsupported");
        // ahwp trims all CR characters on the closing delimiter.
        refused(
            "---\ntitle: A\n---\r\r\n![](/private/a)\n---\n",
            vec![],
            "Unsupported",
        );
    }

    #[test]
    fn refuses_html_paths_and_other_markdown_with_or_without_uploads() {
        for syntax in [
            "![](/etc/hosts)",
            "![](../private/a.png)",
            "![](files/flow.png)",
            r"![](C:\private\flow.png)",
            "![](file:///private/a.png)",
            "![](https://host/a.png)",
            "![](data:image/png;base64,abcd)",
            "![](<flow.png>)",
            "![](flow.png \"title\")",
            "![](a..b.png)",
            "![a](pic.svg)",
            "![a][id]\n\n[id]: /private/a",
            "![[flow.png]]",
            "![unclosed",
            "![a\nb](flow.png)",
            "![a [b] c](flow.png)",
            r"![a \q](flow.png)",
            "<img src=/private/a>",
            "< X:ImG\nsrc='/private/a'>",
            "<p><x:img src='flow.png'/>",
            "<p><x:y:img src='flow.png'/>",
        ] {
            refused(syntax, vec![], "Unsupported");
            refused(
                &format!("![](flow.png)\n{syntax}"),
                vec![asset("flow.png", PNG)],
                "Unsupported",
            );
        }
    }

    #[test]
    fn a_safe_inner_reference_cannot_hide_another_destination() {
        for syntax in [
            "![outer ![inner](flow.png)](/private/a)",
            "![a `](flow.png) `](</private/a>)",
            r#"![a <i x="](flow.png) "> ](</private/a>)"#,
            r#"![a \\<i x="](flow.png) "> ](</private/a>)"#,
            r"![a \](flow.png)](/private/a)",
            "![a](flow.png) ![b](/private/a)",
        ] {
            refused(syntax, vec![asset("flow.png", PNG)], "Unsupported");
        }
    }

    #[test]
    fn matches_uploads_exactly_and_rejects_case_collisions() {
        refused("![](flow.png)", vec![], "not uploaded");
        refused(
            "![](Flow.png)",
            vec![asset("flow.png", PNG)],
            "not uploaded",
        );
        refused("Text", vec![asset("flow.png", PNG)], "unused");
        for other in ["flow.png", "Flow.PNG"] {
            refused(
                "![](flow.png)",
                vec![asset("flow.png", PNG), asset(other, PNG)],
                "Duplicate",
            );
        }
    }

    #[test]
    fn safe_names_are_bounded_ascii_basenames() {
        let max_name = format!("{}.PNG", "a".repeat(124));
        assert!(validate(&format!("![]({max_name})"), vec![asset(&max_name, PNG)]).is_ok());
        for name in [
            "",
            ".flow.png",
            "_flow.png",
            "-flow.png",
            "flow..png",
            "a/flow.png",
            r"a\flow.png",
            "flow png.png",
            "그림.png",
            "flow.png\n",
            "flow.svg",
            "flow.png.exe",
            &format!("a{max_name}"),
        ] {
            refused("Text", vec![asset(name, PNG)], "filename");
        }
    }

    #[test]
    fn refuses_invalid_base64_truncated_signatures_and_wrong_extensions() {
        let mut invalid = asset("flow.png", PNG);
        invalid.data_base64 = "private!".into();
        refused("![](flow.png)", vec![invalid], "base64");
        for bytes in [&[][..], &PNG[..7], &JPEG[..2], b"GIF89a"] {
            refused("![](flow.png)", vec![asset("flow.png", bytes)], "signature");
        }
        refused("![](flow.png)", vec![asset("flow.png", JPEG)], "extension");
        for name in ["x.jpg", "x.jpeg"] {
            refused(&format!("![]({name})"), vec![asset(name, PNG)], "extension");
        }
    }

    #[test]
    fn count_and_decoded_byte_limits_are_inclusive() {
        let mut images = Vec::new();
        let mut manuscript = String::new();
        for i in 0..32 {
            let name = format!("a{i}.png");
            images.push(asset(&name, PNG));
            manuscript.push_str(&format!("![]({name})"));
        }
        let accepted = validate(&manuscript, images).unwrap();
        assert_eq!(accepted.len(), 32);
        refused(
            "Text",
            (0..33).map(|_| asset("flow.png", PNG)).collect(),
            "32",
        );

        let mut bytes = vec![0; 10 * 1024 * 1024];
        bytes[..PNG.len()].copy_from_slice(PNG);
        let max = asset("flow.png", &bytes);
        let previous = 30 * 1024 * 1024;
        assert_eq!(decode(&max, previous).unwrap().len(), bytes.len());
        assert!(decode(&max, previous + 1).unwrap_err().contains("40 MiB"));
        // The first excess byte fits the same base64 length as the limit.
        bytes.push(0);
        refused("![](flow.png)", vec![asset("flow.png", &bytes)], "10 MiB");
        bytes.extend([0, 0]);
        refused("![](flow.png)", vec![asset("flow.png", &bytes)], "10 MiB");
    }
}
