// Smart casts from conditions and early exits, where Luau's refinement sees the same thing.

fn length(s: String?) -> Int {
    if s != nil { s.len() } else { 0 }
}

fn lengthOrFail(s: String?) -> Int {
    if s == nil {
        return -1;
    }
    s.len()
}

fn both(a: String?, b: String?) -> Int {
    if a == nil || b == nil {
        return 0;
    }
    a.len() + b.len()
}

fn nonEmpty(s: String?) -> Bool {
    s != nil && s.len() > 0
}

fn describe(s: String?) -> String {
    when s {
        nil => "nothing",
        "" => "empty",
        else => "${s.len()} bytes",
    }
}

fn shout(s: String?) -> String {
    if !(s == nil) {
        return s.upper();
    }
    "?"
}

fn exact(s: String?) -> Int {
    if s == "moon" { s.len() } else { 0 }
}

fn sum(xs: Array<String>, lookup: Map<String, Int>) -> Int {
    let mut total = 0;
    for key in xs {
        let value = lookup[key];
        if value == nil {
            continue;
        }
        total += value;
    }
    total
}

fn firstLong(xs: Array<String>) -> String {
    let mut found: String? = nil;
    let mut i = 0;
    while found == nil && i < xs.len() {
        let candidate = xs[i];
        if candidate != nil && candidate.len() > 3 {
            found = candidate;
        }
        i += 1;
    }
    if found != nil { found } else { "none" }
}

fn parse(text: String?) -> Int {
    let s = text ?: return -1;
    s.len() + text.len()
}

let lookup: MutMap<String, Int> = MutMap();
lookup["a"] = 1;
lookup["b"] = 2;
print(length("abc"), length(nil), lengthOrFail(nil), lengthOrFail("xy"));
print(both("a", "bc"), both(nil, "x"), nonEmpty(""), nonEmpty("x"), nonEmpty(nil));
print(describe(nil), describe(""), describe("moon"), shout("hi"), shout(nil));
print(exact("moon"), exact("sun"), sum(["a", "z", "b"], lookup));
print(firstLong(["a", "moon", "cake"]), firstLong([]), parse("ab"), parse(nil));

// expect-output: 3	0	-1	2
// expect-output: 3	0	false	true	false
// expect-output: nothing	empty	4 bytes	HI	?
// expect-output: 4	0	3
// expect-output: moon	none	4	-1
