// Smart casts that Luau's refinement doesn't see in the generated code, so their uses are
// cast: assignments, exits through functions returning `Never`, loop exits and conditions that
// need statements.

fn fail(message: String) -> Never {
    panic(message)
}

fn afterAssignment() -> Int {
    let mut x: Int? = nil;
    x = 5;
    x += 1;
    let y: Int? = 7;
    x + y
}

fn afterNeverCall(s: String?) -> Int {
    if s == nil {
        fail("no string");
    }
    s.len()
}

fn afterLoop(xs: Array<String>) -> Int {
    let mut i = 0;
    let mut found: String? = nil;
    while found == nil {
        found = xs[i];
        i += 1;
    }
    found.len()
}

fn withStatements(s: String?) -> Int {
    let mut checks = 0;
    if s != nil && {
        checks += 1;
        checks > 0
    } {
        return s.len() + checks;
    }
    0
}

print(afterAssignment(), afterNeverCall("ab"), afterLoop(["moon"]), withStatements("abc"));

// expect-output: 13	2	4	4
