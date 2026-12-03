//! Checks the examples in every diagnostic code's explanation (DESIGN.md §13.5).
//!
//! A fenced block tagged `mooncake` is compiled. `error(E0006)` or `warning(W0101)` in its info
//! string lists the codes it must produce, exactly; a block without them must produce no
//! diagnostics at all. Blocks compile as scripts with the prelude in scope; `decl` makes one a
//! declaration file and `module` a module file. `project` compiles a project: `// file: <path>`
//! lines split the block into files, paths relative to the project root, and a `mooncake.toml`
//! section is its manifest.

use std::collections::BTreeSet;

use mooncake_span::SourceDb;

/// One fenced code block.
#[derive(Debug)]
struct Example {
    /// 1-based line of the opening fence.
    line: usize,
    info: String,
    code: String,
}

fn examples(markdown: &str) -> Result<Vec<Example>, String> {
    let mut examples = Vec::new();
    let mut open: Option<Example> = None;
    for (index, line) in markdown.lines().enumerate() {
        let Some(info) = line.strip_prefix("```") else {
            if let Some(example) = &mut open {
                example.code.push_str(line);
                example.code.push('\n');
            }
            continue;
        };
        match open.take() {
            Some(example) => examples.push(example),
            None if info.trim().is_empty() => {
                return Err(format!("line {}: a code block needs a language", index + 1));
            }
            None => {
                open = Some(Example {
                    line: index + 1,
                    info: info.trim().to_owned(),
                    code: String::new(),
                });
            }
        }
    }
    match open {
        Some(example) => Err(format!("line {}: unclosed code block", example.line)),
        None => Ok(examples),
    }
}

/// What a `mooncake` block's info string asks for.
/// Which kind of file an example compiles as.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum FileKind {
    #[default]
    Script,
    Module,
    Declaration,
    Project,
}

#[derive(Debug, Default)]
struct Tags {
    kind: FileKind,
    codes: BTreeSet<String>,
}

/// Parses `mooncake,decl,error(E0001, E0101)` or `mooncake,module`. Returns `None` for other languages.
fn tags(info: &str) -> Result<Option<Tags>, String> {
    let mut parts = Vec::new();
    let mut depth = 0;
    let mut current = String::new();
    for c in info.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(c);
    }
    parts.push(current);

    let mut parts = parts.iter().map(|part| part.trim());
    if parts.next() != Some("mooncake") {
        return Ok(None);
    }
    let mut tags = Tags::default();
    for part in parts {
        if part == "decl" {
            tags.kind = FileKind::Declaration;
        } else if part == "module" {
            tags.kind = FileKind::Module;
        } else if part == "project" {
            tags.kind = FileKind::Project;
        } else if let Some(list) = part
            .strip_prefix("error(")
            .or_else(|| part.strip_prefix("warning("))
            .and_then(|rest| rest.strip_suffix(')'))
        {
            tags.codes
                .extend(list.split(',').map(|code| code.trim().to_owned()));
        } else {
            return Err(format!("unknown tag `{part}`"));
        }
    }
    Ok(Some(tags))
}

/// Compiles one example and returns the codes it produced.
fn produced_codes(
    code: &str,
    kind: FileKind,
    db: &mut SourceDb,
    decls: &mooncake_driver::Declarations,
) -> BTreeSet<String> {
    let name = match kind {
        FileKind::Script => "example.server.mc",
        FileKind::Module => "example.mc",
        FileKind::Declaration => "example.d.mc",
        FileKind::Project => return project_codes(code, db, decls),
    };
    let file = db.add(name, code).unwrap_or_else(|err| panic!("{err}"));
    mooncake_driver::analyze(db, decls, file)
        .diagnostics
        .iter()
        .map(|d| d.code().as_str().to_owned())
        .collect()
}

#[test]
fn explanation_examples_produce_their_codes() {
    let mut failures = Vec::new();
    // One database for every example, so the declaration files are parsed and resolved once.
    let mut db = SourceDb::new();
    let decls = mooncake_driver::add_declarations(&mut db);
    for doc in mooncake_driver::codes() {
        let code = doc.code().as_str();
        let examples = match examples(doc.explanation()) {
            Ok(examples) => examples,
            Err(err) => {
                failures.push(format!("{code}: {err}"));
                continue;
            }
        };
        let mut demonstrated = false;
        for example in examples {
            let tags = match tags(&example.info) {
                Ok(Some(tags)) => tags,
                Ok(None) => continue,
                Err(err) => {
                    failures.push(format!("{code}.md line {}: {err}", example.line));
                    continue;
                }
            };
            demonstrated |= tags.codes.contains(code);
            let produced = produced_codes(&example.code, tags.kind, &mut db, &decls);
            if produced != tags.codes {
                failures.push(format!(
                    "{code}.md line {}: expected {:?}, produced {:?}\n{}",
                    example.line, tags.codes, produced, example.code
                ));
            }
        }
        if !demonstrated {
            failures.push(format!("{code}.md has no example that produces {code}"));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

#[test]
fn tags_parse_lists_and_flags() {
    let parsed = tags("mooncake, decl, error(E0001, E0101)")
        .unwrap()
        .unwrap();
    assert_eq!(parsed.kind, FileKind::Declaration);
    assert_eq!(
        parsed.codes.into_iter().collect::<Vec<_>>(),
        ["E0001", "E0101"]
    );
    assert_eq!(
        tags("mooncake,module").unwrap().unwrap().kind,
        FileKind::Module
    );
    assert!(tags("text").unwrap().is_none());
    assert!(tags("mooncake,bogus").is_err());
}

/// Compiles a `project` example and returns the codes it produced.
fn project_codes(
    code: &str,
    db: &mut SourceDb,
    decls: &mooncake_driver::Declarations,
) -> BTreeSet<String> {
    let mut sections: Vec<(String, String)> = Vec::new();
    for line in code.lines() {
        if let Some(path) = line.strip_prefix("// file: ") {
            sections.push((path.trim().to_owned(), String::new()));
        } else if let Some((_, text)) = sections.last_mut() {
            text.push_str(line);
            text.push('\n');
        }
    }
    let mut project = mooncake_driver::Project {
        root: std::path::PathBuf::new(),
        manifest: mooncake_driver::Manifest::default(),
        manifest_path: None,
    };
    if let Some((_, text)) = sections.iter().find(|(path, _)| path == "mooncake.toml") {
        project.manifest = mooncake_driver::Manifest::parse(text)
            .unwrap_or_else(|err| panic!("invalid manifest in an example: {err}"));
    }
    let layout = mooncake_driver::Layout::rojo_init(&project.manifest.build.out);
    let files: Vec<mooncake_driver::ProjectFile> = sections
        .iter()
        .filter(|(path, _)| path.ends_with(".mc"))
        .map(|(path, text)| {
            let file = db
                .add(format!("example/{path}"), text.as_str())
                .unwrap_or_else(|err| panic!("{err}"));
            project.project_file(&layout, file, std::path::Path::new(path))
        })
        .collect();
    mooncake_driver::analyze_project(db, decls, &files)
        .diagnostics
        .iter()
        .map(|d| d.code().as_str().to_owned())
        .collect()
}
