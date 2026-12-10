//! Where nami is on the web: two addresses, kept apart on purpose.

/// nami's public address, written into people's files where it stays: a schema's `$id` and
/// the editor's `# yaml-language-server: $schema=...` line. Nothing else may bake a host into
/// a file, so moving nami to another domain never breaks a file someone wrote.
pub const PUBLIC: &str = "https://namios.dev";

/// Where nami fetches from today: catalog, installer, updates and docs. Once the public
/// address's DNS is live this becomes [`PUBLIC`]; computers keep the catalog address they
/// were installed with, so both must be served for a while.
pub const SERVED_FROM: &str = "https://namios.dev";

/// `computer` -> .../schema/computer.json.
pub fn schema_url(kind: &str) -> String {
    format!("{PUBLIC}/schema/{kind}.json")
}

/// A docs page, where they're served today (`nami/recipes`).
pub fn docs_url(page: &str) -> String {
    format!("{SERVED_FROM}/docs/{page}")
}

/// Marks a test computer in nami's folder; the installer leaves it with `NAMI_TEST=1`.
pub const TEST_MARK: &str = "test-computer";

/// A VM, container or CI: [`TEST_MARK`] in nami's folder, or `NAMI_TEST=1`.
pub fn is_test(var_dir: &std::path::Path) -> bool {
    test_said(std::env::var("NAMI_TEST").ok().as_deref()) || crate::layout::test_mark(var_dir).exists()
}

fn test_said(v: Option<&str>) -> bool {
    v.is_some_and(|v| !matches!(v.trim(), "" | "0" | "no" | "false"))
}

/// `url` with `via=test` on a test computer, so the site doesn't count it as a person's
/// (site/worker.js, /privacy).
pub fn counted(store: &crate::store::Store, url: &str) -> String {
    if (url.starts_with("https://") || url.starts_with("http://")) && is_test(&store.var_dir()) {
        with_test(url)
    } else {
        url.to_string()
    }
}

fn with_test(url: &str) -> String {
    format!("{url}{}via=test", if url.contains('?') { '&' } else { '?' })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_computer_says_so() {
        assert_eq!(with_test("https://namios.dev/menu/nixos-unstable"), "https://namios.dev/menu/nixos-unstable?via=test");
        assert_eq!(with_test("https://namios.dev/releases/1.0/nami-1.0-x86_64-linux.tar.gz?via=update"), "https://namios.dev/releases/1.0/nami-1.0-x86_64-linux.tar.gz?via=update&via=test");
        assert!(test_said(Some("1")) && test_said(Some("yes")));
        assert!(!test_said(None) && !test_said(Some("")) && !test_said(Some("0")) && !test_said(Some("false")));
        let dir = std::env::temp_dir().join(format!("nami-test-mark-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(TEST_MARK), "").unwrap();
        assert!(is_test(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn files_get_the_public_address() {
        assert_eq!(schema_url("computer"), "https://namios.dev/schema/computer.json");
        assert!(docs_url("nami/recipes").starts_with(SERVED_FROM));
        assert!(!PUBLIC.ends_with('/') && !SERVED_FROM.ends_with('/'));
    }
}
