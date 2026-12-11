//! Field test on real LID projects: `LID_CORPUS=<dir> cargo test -p
//! lid-conformance --test corpus -- --ignored --nocapture`.
//!
//! Every directory under `LID_CORPUS` that holds a `docs/arrows/index.yaml`
//! is a project. Hard failures (the test fails): a project lidc cannot load,
//! surfaces that disagree, or query commands that disagree with their MCP
//! twins. A project lidc refuses for its `schema_version` is skipped, as is
//! one named in `LID_CORPUS/.lid-corpus-skip` (one `name  reason` per line,
//! `#` comments): a known-malformed index. Any other load error is a
//! regression. Differences between the reference model and lid-core are listed for
//! triage, since real projects use inputs the model does not cover
//! (`.gitignore`, arrow-doc `### Tests` / `### Code` declarations).
//! The report goes to `target/corpus-report.md`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::many_single_char_names
)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use lid_conformance::model::{MODEL_CHECKS, Model};
use lid_conformance::norm::{bag, diff, only, rel, without_lines};
use lid_conformance::surfaces::{self, cli, mcp::Mcp};
use serde_json::{Value, json};

/// Project roots under `dir`: the directories holding `docs/arrows/index.yaml`,
/// shallowest first, skipping projects nested in one already found.
fn projects(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        if d.join("docs/arrows/index.yaml").is_file() {
            found.push(d);
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if p.is_dir() && !name.starts_with('.') && name != "node_modules" && name != "target" {
                stack.push(p);
            }
        }
    }
    found.sort();
    found
}

fn lidc_json(root: &Path, args: &[&str]) -> (Option<i32>, Value) {
    let mut all = vec!["--root", root.to_str().unwrap(), "--json"];
    all.extend(args);
    let out = cli::run(&all);
    let v = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    (out.status.code(), v)
}

fn relative(root: &Path, mut v: Value) -> Value {
    match &mut v {
        Value::Array(items) => items.iter_mut().for_each(|i| *i = relative(root, i.take())),
        Value::Object(map) => {
            for (k, val) in map.iter_mut() {
                if (k == "file" || k == "path") && val.is_string() {
                    *val = json!(rel(root, val.as_str().unwrap()));
                } else {
                    *val = relative(root, val.take());
                }
            }
        }
        _ => {}
    }
    v
}

#[test]
#[ignore = "field test: set LID_CORPUS to a directory of real LID projects"]
fn real_projects_load_and_every_surface_agrees() {
    let Ok(dir) = std::env::var("LID_CORPUS") else {
        panic!("set LID_CORPUS")
    };
    let roots = projects(Path::new(&dir));
    assert!(!roots.is_empty(), "no LID projects under {dir}");
    let mut report = String::from(
        "# Corpus report\n\n| Project | Load | Segments | Specs | Citations | Findings (e/w/i) | Surfaces | Queries | Model diffs | Time |\n|---|---|---|---|---|---|---|---|---|---|\n",
    );
    let mut hard = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let known_skips: std::collections::BTreeMap<String, String> =
        std::fs::read_to_string(Path::new(&dir).join(".lid-corpus-skip"))
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| {
                let (n, r) = l.split_once(char::is_whitespace).unwrap_or((l, "listed"));
                (n.to_owned(), r.trim().to_owned())
            })
            .collect();
    let mut model_notes = String::new();

    for root in &roots {
        let name = root
            .strip_prefix(&dir)
            .unwrap_or(root)
            .display()
            .to_string();
        let t = Instant::now();
        let fail = |what: String, hard: &mut Vec<String>| hard.push(format!("{name}: {what}"));

        let (code, check) = lidc_json(root, &["check"]);
        let refusal = check["error"]["message"]
            .as_str()
            .filter(|_| code == Some(2));
        if let Some(msg) = refusal {
            let unsupported = msg.contains("schema_version") && msg.contains("is not supported");
            if let Some(reason) = known_skips
                .get(&name)
                .cloned()
                .or_else(|| unsupported.then(|| "unsupported schema_version".to_owned()))
            {
                skipped.push(format!("{name}: {reason}: {msg}"));
                writeln!(report, "| {name} | skipped | | | | | | | | |").unwrap();
                continue;
            }
        }
        if code == Some(2) || check.is_null() {
            let (_, err) = lidc_json(root, &["status"]);
            fail(format!("lidc cannot load it: {err}"), &mut hard);
            writeln!(report, "| {name} | **FAILED** | | | | | | | | |").unwrap();
            continue;
        }
        let repo = lid_core::LidRepo::discover(root).unwrap();
        let by = |s: &str| check["summary"]["by_severity"][s].as_u64().unwrap_or(0);

        // Surfaces.
        let core = surfaces::core::findings(root);
        let cli_b = surfaces::cli::findings(root);
        let mut surface_ok = true;
        if core != cli_b {
            surface_ok = false;
            fail(
                format!("lid-core vs lidc:\n{}", diff("core", &core, "lidc", &cli_b)),
                &mut hard,
            );
        }
        let mut m = Mcp::start();
        let mcp_b = m.findings(root);
        if core != mcp_b {
            surface_ok = false;
            fail(
                format!(
                    "lid-core vs lid-mcp:\n{}",
                    diff("core", &core, "mcp", &mcp_b)
                ),
                &mut hard,
            );
        }
        let located = bag(core
            .iter()
            .filter(|((_, _, p, _), _)| p.is_some())
            .flat_map(|(k, n)| std::iter::repeat_n(k.clone(), *n)));
        let lsp_b = surfaces::lsp::findings(root).diagnostics;
        if without_lines(&located) != without_lines(&lsp_b) {
            surface_ok = false;
            fail(
                format!(
                    "lid-core vs lid-lsp:\n{}",
                    diff(
                        "core",
                        &without_lines(&located),
                        "lsp",
                        &without_lines(&lsp_b)
                    )
                ),
                &mut hard,
            );
        }

        // Query commands vs their MCP twins.
        let mut queries_ok = true;
        let mut q = |what: String, ok: bool, hard: &mut Vec<String>| {
            if !ok {
                queries_ok = false;
                hard.push(format!("{name}: {what}"));
            }
        };
        let (_, all_specs) = lidc_json(root, &["specs"]);
        let mcp_specs = m.call("lid_list_specs", &json!({"project_root": root}));
        q(
            "lidc specs vs lid_list_specs".into(),
            relative(root, mcp_specs.json()) == all_specs,
            &mut hard,
        );
        for seg in repo.index.arrows.keys().map(ToString::to_string) {
            let (c, cli_v) = lidc_json(root, &["next-id", &seg]);
            let r = m.call(
                "lid_next_spec_id",
                &json!({"project_root": root, "segment_id": seg}),
            );
            q(
                format!("next-id {seg}"),
                (c == Some(0)) != r.failed() && (r.failed() || relative(root, r.json()) == cli_v),
                &mut hard,
            );
        }
        let mut ids: Vec<String> = repo.citations.iter().map(|c| c.id.to_string()).collect();
        ids.sort();
        ids.dedup();
        for id in ids.iter().take(200) {
            let (_, cli_v) = lidc_json(root, &["refs", id]);
            let r = m.call(
                "lid_find_spec_references",
                &json!({"project_root": root, "spec_id": id}),
            );
            let cli_entries: Vec<Value> = cli_v
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|e| json!({"file": e["file"], "line": e["line"], "kind": e["kind"]}))
                        .collect()
                })
                .unwrap_or_default();
            q(
                format!("refs {id}"),
                relative(root, r.json()) == Value::Array(cli_entries),
                &mut hard,
            );
        }
        let files: Vec<String> = Model::all_files(root).into_iter().take(400).collect();
        let mut args = vec!["impact", "--transitive"];
        args.extend(files.iter().map(String::as_str));
        let (_, cli_imp) = lidc_json(root, &args);
        let r = m.call(
            "lid_impact",
            &json!({"project_root": root, "files": files, "transitive": true}),
        );
        q(
            "lidc impact vs lid_impact".into(),
            r.json() == cli_imp,
            &mut hard,
        );

        // Reference model, for triage.
        let model = Model::load(root);
        let expected = bag(model.findings());
        let actual = only(&core, &MODEL_CHECKS);
        let model_diff = diff("model", &expected, "lid-core", &actual);
        let n_model = model_diff.lines().count();
        if n_model > 0 {
            let shown = model_diff
                .lines()
                .take(25)
                .fold(String::new(), |mut acc, l| {
                    writeln!(acc, "{l}").unwrap();
                    acc
                });
            writeln!(
                model_notes,
                "\n### {name} ({n_model} lines)\n\n```text\n{shown}```"
            )
            .unwrap();
        }
        let specs_n = repo.specs.iter().map(|f| f.specs.len()).sum::<usize>();
        writeln!(
            report,
            "| {name} | ok | {} | {specs_n} | {} | {}/{}/{} | {} | {} | {n_model} | {:.1}s |",
            repo.index.arrows.len(),
            repo.citations.len(),
            by("error"),
            by("warning"),
            by("info"),
            if surface_ok { "agree" } else { "**differ**" },
            if queries_ok { "agree" } else { "**differ**" },
            t.elapsed().as_secs_f64()
        )
        .unwrap();
    }
    report.push_str("\n## Skipped\n\n");
    if skipped.is_empty() {
        report.push_str("None.\n");
    }
    for sk in &skipped {
        writeln!(report, "- {sk}").unwrap();
    }
    report.push_str("\n## Hard failures\n\n");
    if hard.is_empty() {
        report.push_str("None.\n");
    }
    for h in &hard {
        writeln!(report, "- {}", h.replace('\n', "\n  ")).unwrap();
    }
    report.push_str("\n## Model vs lid-core differences (triage)\n");
    report.push_str(if model_notes.is_empty() {
        "\nNone.\n"
    } else {
        &model_notes
    });
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/corpus-report.md");
    std::fs::write(&out, &report).unwrap();
    eprintln!("{report}");
    assert!(
        hard.is_empty(),
        "{} hard failures; see {}",
        hard.len(),
        out.display()
    );
}
