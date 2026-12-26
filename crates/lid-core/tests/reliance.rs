//! The `reliance` check on entries copied from upstream LID v1.5.0: as
//! written they give nothing, and each way a pointer goes stale gives one
//! finding.
#![allow(clippy::unwrap_used)]

use std::fs;

use lid_core::checks::{Check, RelianceCheck, default_checks};
use lid_core::{CheckId, LidRepo};

const INDEX: &str = "schema_version: 2
arrows:
  packaging-checks:
    status: MAPPED
    detail: packaging-checks/overview.md
  project-structure:
    status: MAPPED
    detail: project-structure/overview.md
  linked-intent-dev:
    status: MAPPED
    detail: ../intent/linked-intent-dev/linked-intent-dev-design.md
    children: [core]
  core:
    status: MAPPED
    parent: linked-intent-dev
    detail: core/overview.md
";

const PACKAGING: &str = "# packaging-checks

## Relies on

- The static checks enforce the skill and command layout, the frontmatter rules, the shared version, the CHANGELOG, the marketplace manifests, and the `CLAUDE.md` symlink (`project-structure` § Skill and command files, § Versions and releases, § `CHANGELOG.md`, § Plugin marketplace manifests, § `AGENTS.md`; PROJ-STRUCT-020, -029, -044–046). Unpinned: `project-structure` states these layouts, names and formats only in sentences, with no value or file a test could read from it, so a test could only copy them.
- The size check enforces the skill size and line limits (`project-structure` § Skill and command files, *Size and line limits*; PROJ-STRUCT-092). Pinned by `test_size_check_follows_the_skill_limits` in `tools/packaging-checks/test_packaging_checks.py`.
- The Start page's Greenfield path describes what `/linked-intent-dev` does in its first phase (`core`, Phase 1 bootstrap, LID-CORE-008). Its name (`linked-intent-dev` § Plugin Structure, LID-CORE-148) is pinned by \"names each skill by the name its plugin ships it under\" in `site/tests/site.test.js`; what it does is unpinned, reliance in prose.
- The Claude Code part loads the plugins with `--plugin-dir` and reads the session's opening event and transcript (Claude Code, by Anthropic: its documentation at code.claude.com/docs; the transcript format is not published). Unpinned; the Claude Code part reports *error* on records it cannot read, so a change to them shows as an error rather than a pass (PKG-CHECK-026).
";

const FILES: [(&str, &str); 8] = [
    ("docs/arrows/index.yaml", INDEX),
    (
        "docs/intent/packaging-checks/packaging-checks-design.md",
        PACKAGING,
    ),
    (
        "docs/intent/project-structure/project-structure-design.md",
        "# project-structure\n\n## Skill and command files\n\n## Versions and releases\n\n### `CHANGELOG.md`\n\n### Plugin marketplace manifests (`.claude-plugin/`, `.cursor-plugin/`)\n\n### `AGENTS.md` (with `CLAUDE.md` as symlink alias)\n",
    ),
    (
        "docs/intent/project-structure/project-structure-specs.md",
        "# specs\n\n- [x] **PROJ-STRUCT-020**: a\n- [x] **PROJ-STRUCT-029**: a\n- [x] **PROJ-STRUCT-044**: a\n- [x] **PROJ-STRUCT-045**: a\n- [x] **PROJ-STRUCT-046**: a\n- [x] **PROJ-STRUCT-092**: a\n",
    ),
    (
        "docs/intent/linked-intent-dev/linked-intent-dev-design.md",
        "# linked-intent-dev\n\n## Plugin Structure\n",
    ),
    (
        "docs/intent/linked-intent-dev/core/core-specs.md",
        "# specs\n\n- [x] **LID-CORE-008**: a\n- [x] **LID-CORE-148**: a\n",
    ),
    (
        "tools/packaging-checks/test_packaging_checks.py",
        "def test_size_check_follows_the_skill_limits():\n    pass\n",
    ),
    (
        "site/tests/site.test.js",
        "test(\"names each skill by the name its plugin ships it under\", () => {});\n",
    ),
];

/// The findings after `from` becomes `to` in the file at `path`.
fn after(path: &str, from: &str, to: &str) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    for (file, text) in FILES {
        let text = if file == path {
            assert!(text.contains(from), "{from} is not in {file}");
            text.replacen(from, to, 1)
        } else {
            text.to_owned()
        };
        let file = dir.path().join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    let repo = LidRepo::discover(dir.path()).unwrap();
    let findings = RelianceCheck.run(&repo);
    findings.into_iter().map(|f| f.message).collect()
}

// @spec CORE-040, CORE-041, CORE-042, CORE-043, CORE-044
#[test]
fn upstream_entries_resolve_and_each_stale_pointer_is_one_finding() {
    let structure = "docs/intent/project-structure/project-structure-design.md";
    let specs = "docs/intent/project-structure/project-structure-specs.md";
    assert_eq!(after(structure, "", ""), [""; 0]);
    for (path, from, to, finding) in [
        (
            structure,
            "### Plugin marketplace manifests",
            "### Marketplace files",
            "packaging-checks: reliance entry on `project-structure` names heading \"Plugin marketplace manifests\", which docs/intent/project-structure/project-structure-design.md does not have",
        ),
        (
            specs,
            "- [x] **PROJ-STRUCT-045**: a\n",
            "",
            "packaging-checks: reliance entry on `project-structure` names PROJ-STRUCT-045, which is not defined in `project-structure`'s spec files",
        ),
        (
            "docs/intent/linked-intent-dev/core/core-specs.md",
            "LID-CORE-148",
            "LID-CORE-150",
            "packaging-checks: reliance entry on `linked-intent-dev` names LID-CORE-148, which is not defined in `linked-intent-dev`'s spec files",
        ),
        (
            "docs/intent/packaging-checks/packaging-checks-design.md",
            "Unpinned: `project-structure`",
            "Untested: `project-structure`",
            "packaging-checks: reliance entry on `project-structure` is neither pinned nor marked unpinned",
        ),
        (
            "site/tests/site.test.js",
            "names each skill",
            "names every skill",
            "packaging-checks: reliance entry is pinned by `names each skill by the name its plugin ships it under` in `site/tests/site.test.js`, which the file does not contain",
        ),
    ] {
        assert_eq!(after(path, from, to), [finding]);
    }
}

#[test]
fn reliance_runs_by_default() {
    assert!(default_checks().iter().any(|c| c.id() == CheckId::Reliance));
}
