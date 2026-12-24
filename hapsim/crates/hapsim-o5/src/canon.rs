//! Canonical UITree text (the byte-comparable part of an O5 recording).
//!
//! One line per node, in document order: `id|type|text`.  Only nodes with a
//! non-empty `attributes.id` are included.  For `tools/apps/complex` that set
//! is exactly the `p6_*` inspector nodes, so the output matches
//! `verify_p6.py --canon`; anonymous layout nodes, the status bar and clocks
//! never enter the comparison body (DESIGN §P7-A §1.2).

use hapsim_profile::json::Json;

/// Hard cap on canonical text per step (DESIGN §P7-A §5).
pub const MAX_CANON_BYTES: usize = 1024 * 1024;

/// Build the canonical text.  `Err` means the tree is deeper than the JSON
/// parser would already have allowed, which cannot happen for a parsed tree;
/// it is returned for an explicit, total API.
pub fn canonical(tree: &Json) -> String {
    let mut out = String::new();
    walk(tree, &mut out);
    out
}

fn walk(node: &Json, out: &mut String) {
    let attrs = node.get("attributes");
    let id = attrs
        .and_then(|a| a.get("id"))
        .and_then(Json::as_str)
        .unwrap_or("");
    if !id.is_empty() {
        let kind = attrs
            .and_then(|a| a.get("type"))
            .and_then(Json::as_str)
            .unwrap_or("");
        let text = attrs
            .and_then(|a| a.get("text"))
            .and_then(Json::as_str)
            .unwrap_or("");
        out.push_str(id);
        out.push('|');
        out.push_str(kind);
        out.push('|');
        out.push_str(text);
        out.push('\n');
    }
    if let Some(Json::Arr(children)) = node.get("children") {
        for child in children {
            walk(child, out);
        }
    }
}

/// Canonical text of one step, capped at [`MAX_CANON_BYTES`].
pub fn canonical_capped(tree: &Json) -> Result<String, String> {
    let text = canonical(tree);
    if text.len() > MAX_CANON_BYTES {
        return Err(format!(
            "canonical text is {} bytes (limit {MAX_CANON_BYTES})",
            text.len()
        ));
    }
    Ok(text)
}

/// Parse `[x0,y0][x1,y1]` (uitest bounds) into an ordered rectangle.
pub fn parse_bounds(raw: &str) -> Option<(i64, i64, i64, i64)> {
    let rest = raw.strip_prefix('[')?;
    let (first, rest) = rest.split_once("][")?;
    let rest = rest.strip_suffix(']')?;
    let mut a = first.split(',');
    let x0 = a.next()?.trim().parse().ok()?;
    let y0 = a.next()?.trim().parse().ok()?;
    if a.next().is_some() {
        return None;
    }
    let mut b = rest.split(',');
    let x1 = b.next()?.trim().parse().ok()?;
    let y1 = b.next()?.trim().parse().ok()?;
    if b.next().is_some() {
        return None;
    }
    if x1 < x0 || y1 < y0 {
        return None;
    }
    Some((x0, y0, x1, y1))
}

/// The first node with a non-empty `attributes.id`, in document order.
pub fn find_node<'a>(tree: &'a Json, id: &str) -> Option<&'a Json> {
    let attrs = tree.get("attributes");
    if attrs.and_then(|a| a.get("id")).and_then(Json::as_str) == Some(id) {
        return Some(tree);
    }
    if let Some(Json::Arr(children)) = tree.get("children") {
        for child in children {
            if let Some(found) = find_node(child, id) {
                return Some(found);
            }
        }
    }
    None
}

/// Bounds of the first typed root node (`attributes.type == "root"`), falling
/// back to the outermost node's bounds.  This is the app-window region used
/// for recording crops (DESIGN §P7-A §1.1).
pub fn app_window_bounds(tree: &Json, fallback: (i64, i64, i64, i64)) -> (i64, i64, i64, i64) {
    fn find_root(node: &Json) -> Option<(i64, i64, i64, i64)> {
        let attrs = node.get("attributes")?;
        let typed = attrs.get("type").and_then(Json::as_str) == Some("root");
        if typed {
            if let Some((x0, y0, x1, y1)) = attrs
                .get("bounds")
                .and_then(Json::as_str)
                .and_then(parse_bounds)
            {
                return Some((x0, y0, x1, y1));
            }
        }
        if let Some(Json::Arr(children)) = node.get("children") {
            for child in children {
                if let Some(found) = find_root(child) {
                    return Some(found);
                }
            }
        }
        None
    }
    find_root(tree)
        .or_else(|| {
            tree.get("attributes")
                .and_then(|a| a.get("bounds"))
                .and_then(Json::as_str)
                .and_then(parse_bounds)
        })
        .unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hapsim_profile::json;

    fn tree() -> Json {
        json::parse(
            r#"{"attributes":{"id":"","type":"","bounds":"[0,0][10,20]"},"children":[
                {"attributes":{"id":"a","type":"Text","text":"hello","bounds":"[1,2][3,4]"},"children":[]},
                {"attributes":{"id":"","type":"Column","text":"","bounds":"[0,0][10,20]"},"children":[
                    {"attributes":{"id":"b","type":"Button","text":"","bounds":"[5,5][6,6]"},"children":[]}
                ]}
            ]}"#,
        )
        .unwrap()
    }

    #[test]
    fn canonical_keeps_only_named_nodes_in_document_order() {
        assert_eq!(canonical(&tree()), "a|Text|hello\nb|Button|\n");
    }

    #[test]
    fn bounds_parse_is_strict() {
        assert_eq!(parse_bounds("[0,136][1256,2662]"), Some((0, 136, 1256, 2662)));
        for bad in ["", "[0,0][1,1", "0,0][1,1]", "[1,0][0,1]", "[0,0,1,1]", "[a,0][1,1]"] {
            assert_eq!(parse_bounds(bad), None, "{bad}");
        }
    }

    #[test]
    fn app_window_prefers_the_typed_root() {
        assert_eq!(app_window_bounds(&tree(), (0, 0, 1, 1)), (0, 0, 10, 20));
    }
}
