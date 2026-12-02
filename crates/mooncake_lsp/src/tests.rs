//! Tests of the editor features on small documents. `$0` in a fixture marks the cursor.

use std::fmt::Write as _;
use std::sync::OnceLock;

use mooncake_driver::Declarations;
use mooncake_span::{FileId, SourceDb, Span};

use crate::World;

/// A world with one document, `name`, holding `fixture` without its `$0`, and the cursor.
fn world(name: &str, fixture: &str) -> (World, FileId, u32) {
    static BASE: OnceLock<(SourceDb, Declarations)> = OnceLock::new();
    let (db, decls) = BASE.get_or_init(|| {
        let mut db = SourceDb::new();
        let decls = mooncake_driver::add_declarations(&mut db);
        (db, decls)
    });
    let offset = fixture.find("$0").unwrap_or(0);
    let text = fixture.replacen("$0", "", 1);
    let mut world = World::with_declarations(db.clone(), decls.clone());
    let file = world.open(name, text, None).unwrap();
    (world, file, u32::try_from(offset).unwrap())
}

fn script(fixture: &str) -> (World, FileId, u32) {
    world("test.server.mc", fixture)
}

fn hover(fixture: &str) -> String {
    let (world, file, offset) = script(fixture);
    world
        .hover(file, offset)
        .map_or_else(|| "(none)".to_owned(), |h| h.markdown)
}

/// The text a span covers, with its file's name when it isn't the document.
fn show_span(world: &World, file: FileId, span: Span) -> String {
    let db = world.db();
    let at = db.line_col(span.file(), span.start());
    let text = &db.text(span.file())[span.range()];
    if span.file() == file {
        format!("{}:{} `{text}`", at.line + 1, at.col + 1)
    } else {
        format!("{} `{text}`", db.name(span.file()))
    }
}

fn definition(fixture: &str) -> String {
    let (world, file, offset) = script(fixture);
    world
        .definition(file, offset)
        .map_or_else(|| "(none)".to_owned(), |span| show_span(&world, file, span))
}

fn references(fixture: &str) -> String {
    let (world, file, offset) = script(fixture);
    let mut out = String::new();
    for r in world.references(file, offset) {
        let decl = if r.decl { " (declaration)" } else { "" };
        writeln!(out, "{}{decl}", show_span(&world, file, r.span)).unwrap();
    }
    out
}

fn completions(fixture: &str) -> Vec<String> {
    let (mut world, file, offset) = script(fixture);
    world
        .completions(file, offset)
        .into_iter()
        .map(|c| c.label)
        .collect()
}

#[test]
fn hover_shows_a_locals_type() {
    insta::assert_snapshot!(hover("let co$0unt = 1 + 2;\nprint(count);"), @r"
    ```mooncake
    let count: Int
    ```
    ");
}

#[test]
fn hover_shows_the_narrowed_type_of_a_smart_cast_read() {
    let fixture = "\
fn f(name: String?) -> Int {
    if name == nil { return 0; }
    na$0me.len()
}";
    insta::assert_snapshot!(hover(fixture), @r"
    ```mooncake
    name: String?
    ```

    Here: `String`
    ");
}

#[test]
fn hover_shows_a_methods_signature_and_docs() {
    let fixture = "\
class Counter(let mut count: Int);

impl Counter {
    /// Adds `n` to the count.
    fn add(self, n: Int) {
        self.count += n;
    }
}

let c = Counter(0);
c.a$0dd(2);";
    insta::assert_snapshot!(hover(fixture), @r"
    ```mooncake
    Counter
    fn add(self, n: Int)
    ```

    ---

    Adds `n` to the count.
    ");
}

#[test]
fn hover_shows_engine_members_and_prelude_docs() {
    insta::assert_snapshot!(hover("let p = Part();\np.Anch$0ored = true;"), @"
    ```mooncake
    BasePart
    let mut Anchored: Bool
    ```
    ");
    insta::assert_snapshot!(hover("let s = \"hi\";\nprint(s.up$0per());"), @"
    ```mooncake
    String
    fn upper() -> String
    ```

    ---

    The text with ASCII letters in upper case.
    ");
    insta::assert_snapshot!(hover("print(math.fl$0oor(1.5));"), @"
    ```mooncake
    math
    fn floor(x: Number) -> Int
    ```
    ");
}

#[test]
fn hover_on_self_shows_its_type() {
    let fixture = "\
class P(let x: Int);
impl P {
    fn get(self) -> Int { se$0lf.x }
}";
    insta::assert_snapshot!(hover(fixture), @"
    ```mooncake
    self: P
    ```
    ");
}

#[test]
fn definition_finds_locals_items_and_members() {
    insta::assert_snapshot!(definition("let x = 1;\nprint(x$0);"), @"1:5 `x`");
    insta::assert_snapshot!(definition("fn f() {}\nf$0();"), @"1:4 `f`");
    let fixture = "\
class P(let x: Int);
let p = P(1);
print(p.x$0);";
    insta::assert_snapshot!(definition(fixture), @"1:13 `x`");
    insta::assert_snapshot!(definition("let v: Vec$0tor3 = Vector3.new(1, 2, 3);"), @"engine.d.mc `Vector3`");
}

#[test]
fn references_include_the_declaration() {
    let fixture = "\
fn twice(n: Int) -> Int { n * 2 }
print(twi$0ce(1));
print(twice(twice(2)));";
    insta::assert_snapshot!(references(fixture), @"
    1:4 `twice` (declaration)
    2:7 `twice`
    3:7 `twice`
    3:13 `twice`
    ");
}

#[test]
fn a_let_constructor_parameter_is_its_field() {
    let fixture = "\
class P(let x$0: Int) {
    init { print(x); }
}
impl P {
    fn get(self) -> Int { self.x }
}";
    insta::assert_snapshot!(references(fixture), @"
    1:13 `x` (declaration)
    2:18 `x`
    5:32 `x`
    ");
}

#[test]
fn member_completion_lists_the_receivers_members() {
    let fixture = "\
class Counter(let mut count: Int);
impl Counter {
    fn add(self, n: Int) { self.count += n; }
    fn make() -> Counter { Counter(0) }
}
let c = Counter(0);
c.$0";
    insta::assert_debug_snapshot!(completions(fixture), @r#"
    [
        "add",
        "count",
    ]
    "#);
    let statics = "\
class Counter(let mut count: Int);
impl Counter {
    fn make() -> Counter { Counter(0) }
}
let c = Counter.$0";
    insta::assert_debug_snapshot!(completions(statics), @r#"
    [
        "make",
    ]
    "#);
}

#[test]
fn member_completion_on_engine_and_builtin_types() {
    let part = completions("let p = Part();\np.Anch$0");
    assert!(part.contains(&"Anchored".to_owned()), "{part:?}");
    let string = completions("let s = \"hi\";\nprint(s.$0);");
    assert!(string.contains(&"upper".to_owned()), "{string:?}");
    let math = completions("print(math.$0)");
    assert!(math.contains(&"floor".to_owned()), "{math:?}");
    let material = completions("let m = Enum.Material.$0");
    assert!(material.contains(&"Neon".to_owned()), "{material:?}");
    let vector = completions("let v = Vector3.$0");
    assert!(vector.contains(&"new".to_owned()), "{vector:?}");
}

#[test]
fn scope_completion_lists_locals_items_and_keywords() {
    let fixture = "\
fn helper() {}
let total = 1;
fn other(limit: Int) {
    let inner = limit;
    $0
}
let later = 2;";
    let items = completions(fixture);
    for name in [
        "helper", "other", "limit", "inner", "print", "while", "total",
    ] {
        assert!(
            items.contains(&name.to_owned()),
            "missing {name}: {items:?}"
        );
    }
    assert!(!items.contains(&"later".to_owned()), "{items:?}");
}

#[test]
fn semantic_tokens_classify_names() {
    let fixture = "\
/// A point.
class P(let x: Int);
fn f(p: P) -> Int {
    let mut n = p.x;
    n += 1;
    n
}";
    let (world, file, _) = script(fixture);
    let mut out = String::new();
    for token in world.semantic_tokens(file) {
        let text = &world.db().text(file)[token.span.range()];
        let modifiers: Vec<&str> = crate::modifier::NAMES
            .iter()
            .enumerate()
            .filter(|(bit, _)| token.modifiers & (1 << bit) != 0)
            .map(|(_, name)| *name)
            .collect();
        writeln!(out, "{text} {} {}", token.ty.name(), modifiers.join(",")).unwrap();
    }
    insta::assert_snapshot!(out, @"
    /// A point. comment documentation
    class keyword 
    P class declaration
    let keyword 
    x property declaration
    Int class defaultLibrary
    fn keyword 
    f function declaration
    p parameter declaration
    P class 
    -> operator 
    Int class defaultLibrary
    let keyword 
    mut keyword 
    n variable declaration,mutable
    = operator 
    p parameter 
    x property 
    n variable mutable
    += operator 
    1 number 
    n variable mutable
    ");
}

#[test]
fn symbols_outline_items_and_members() {
    let fixture = "\
sealed class Shape;
class Circle(let r: Number): Shape() {}
interface Named {
    fn name(self) -> String;
}
impl Named for Circle {
    fn name(self) -> String { \"circle\" }
}
fn area(s: Shape) -> Number { 0.0 }
let unit = Circle(1.0);";
    let (world, file, _) = script(fixture);
    let mut out = String::new();
    fn walk(out: &mut String, symbols: &[crate::Symbol], depth: usize) {
        for s in symbols {
            writeln!(out, "{}{:?} {}", "  ".repeat(depth), s.kind, s.name).unwrap();
            walk(out, &s.children, depth + 1);
        }
    }
    walk(&mut out, &world.symbols(file), 0);
    insta::assert_snapshot!(out, @"
    Class Shape
    Class Circle
      Field r
    Interface Named
      Method name
    Impl impl Named for Circle
      Method name
    Function area
    Variable unit
    ");
}

#[test]
fn diagnostics_cover_errors_and_unsupported_features() {
    let (world, file, _) = script("let x: Int = \"no\";");
    let (diagnostics, _) = world.diagnostics(file);
    assert!(!diagnostics.is_empty());
    let (world, file, _) = script("print(1);");
    let (diagnostics, unsupported) = world.diagnostics(file);
    assert!(diagnostics.is_empty() && unsupported.is_none());
}

#[test]
fn changing_a_document_reanalyzes_it() {
    let (mut world, file, _) = script("let x = 1;");
    assert!(world.diagnostics(file).0.is_empty());
    world.change(file, "let x: String = 1;".to_owned()).unwrap();
    assert!(!world.diagnostics(file).0.is_empty());
}

/// Every feature, at every few offsets of arbitrary input, must answer without panicking.
/// Fragments are glued in random orders by a fixed-seed xorshift generator. `MOONCAKE_FUZZ_ROUNDS`
/// sets the number of rounds, and with `MOONCAKE_FUZZ_DEBUG` set each input is printed.
#[test]
fn arbitrary_input_never_panics() {
    let fragments = [
        "fn ",
        "let ",
        "mut ",
        "class ",
        "impl ",
        "interface ",
        "sealed ",
        "for ",
        "in ",
        "if ",
        "else ",
        "when ",
        "is ",
        "return ",
        "self",
        "super",
        "await ",
        "x",
        "y",
        "P",
        "Part",
        "print",
        "math",
        "Enum",
        "Vector3",
        "workspace",
        "Int",
        "String?",
        "\"s ${x} $y\"",
        "1",
        "2.5",
        "{",
        "}",
        "(",
        ")",
        "[",
        "]",
        "<",
        ">",
        ",",
        ";",
        ":",
        "::",
        ".",
        "?.",
        "?:",
        "!!",
        "|",
        "||",
        "=",
        "==",
        "+",
        "->",
        "=>",
        "..",
        "@",
        "///doc\n",
        "// c\n",
        "\n",
        " ",
        "é",
        "\u{1F600}",
    ];
    let rounds: u32 = std::env::var("MOONCAKE_FUZZ_ROUNDS")
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(60);
    let debug = std::env::var_os("MOONCAKE_FUZZ_DEBUG").is_some();
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    // One world for every round, so the completion cache is built once.
    let (mut world, file, _) = script("");
    for _ in 0..rounds {
        let len = next() % 40;
        let text: String = (0..len)
            .map(|_| fragments[(next() % fragments.len() as u64) as usize])
            .collect();
        if debug {
            eprintln!("{text:?}");
        }
        world.change(file, text.clone()).unwrap();
        world.semantic_tokens(file);
        world.symbols(file);
        let offsets: Vec<u32> = text
            .char_indices()
            .map(|(at, _)| at)
            .chain([text.len()])
            .step_by(3)
            .map(|at| u32::try_from(at).unwrap())
            .collect();
        for offset in offsets {
            world.hover(file, offset);
            world.definition(file, offset);
            world.references(file, offset);
            world.completions(file, offset);
        }
    }
}
